//! Connected Living Stage Canvas: a calm architectural drafting surface where
//! personas (with left-gutter peer collaboration arcs) flow via live cubic
//! Bézier strands into shared Work & Outcomes cards and onward into the
//! Deliverables stream. Selecting or hovering any node lights up its entire
//! connected lineage while gently softening the rest.
use super::super::{widgets, TEAL};
use super::{
    clock,
    model::{
        clip, outcome_is_withdrawn, DeliveryNode, Node, NowState, OutcomeNode, PersonaNow, WorkNode,
    },
    state_color,
    stream::{self, StreamMonitorState},
    Action, Actions, Focus, Tool, View,
};
use crate::desktop::{
    delta::{
        service::{DeltaService, Priority},
        ui::{self as delta_ui, DeltaInspectorState},
        ChangeKind, DeltaResult, DeltaVisual, FileRevision, FileRevisionLedger, RevisionSource,
    },
    design,
    flow::{CommandRunSummary, HottestHandoff, RelayTarget},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, UiBuilder, Vec2,
    WidgetText,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
    time::Duration,
};

const CORAL_ISSUE: Color32 = Color32::from_rgb(237, 133, 130);
const INDIGO_CONSENSUS: Color32 = Color32::from_rgb(142, 152, 232);
const HEADER_H: f32 = 24.0_f32;
const DELTA_HEADER_H: f32 = 24.0_f32;
const HEADER_GAP: f32 = 8.0_f32;
const MIN_GUTTER_W: f32 = 28.0_f32;
const MIN_COL1_W: f32 = 212.0_f32;
const MIN_COL2_W: f32 = 168.0_f32;
const MIN_COL3_W: f32 = 198.0_f32;
const MIN_GAP1_W: f32 = 26.0_f32;
const MIN_GAP2_W: f32 = 24.0_f32;
const MIN_STAGE_W: f32 =
    MIN_GUTTER_W + MIN_COL1_W + MIN_GAP1_W + MIN_COL2_W + MIN_GAP2_W + MIN_COL3_W;
const SIGIL_SIZE: f32 = 48.0_f32;
const SIGIL_COMPACT_SIZE: f32 = 38.0_f32;
const PERSONA_MIN_H: f32 = 106.0_f32;
const DELIVERY_CARD_H: f32 = 110.0_f32;
const DELTA_FILMSTRIP_H: f32 = 98.0_f32;
const DELTA_STEP_W: f32 = 132.0_f32;
const DELTA_STEP_H: f32 = 84.0_f32;
const DELTA_STEP_GAP: f32 = 14.0_f32;
const DELTA_PLAY_INTERVAL_SECS: f64 = 1.5_f64;
const PEER_PILL_MIN_DY: f32 = 19.0_f32;
const MAX_OUTCOME_ROWS: usize = 6;
const MAX_PEER_PILLS: usize = 6;
const MAX_FORMAT_PILLS: usize = 4;
const MAX_DELTA_FILE_CHIPS: usize = 3;

/// Shared in-place Visual Delta Stage state coordinated across Canvas, Focus Drawer, and Live Dock.
pub(crate) struct StageDeltaView {
    pub expanded: bool,
    pub selected_rev_id: Option<u64>,
    pub persona_filter: Option<String>,
    pub file_filter: Option<String>,
    pub follow_live: bool,
    pub playing: bool,
    pub last_step_at: f64,
    pub inspector: DeltaInspectorState,
}

impl Default for StageDeltaView {
    fn default() -> Self {
        Self {
            expanded: false,
            selected_rev_id: None,
            persona_filter: None,
            file_filter: None,
            follow_live: true,
            playing: false,
            last_step_at: 0.0,
            inspector: Default::default(),
        }
    }
}

impl StageDeltaView {
    pub(crate) fn open_revision(
        &mut self,
        rev_id: u64,
        persona_id: Option<String>,
        expand: bool,
    ) {
        self.selected_rev_id = Some(rev_id);
        self.persona_filter = persona_id;
        self.file_filter = None;
        self.follow_live = false;
        self.playing = false;
        if expand {
            self.expanded = true;
        }
    }

    pub(crate) fn collapse(&mut self) {
        self.expanded = false;
        self.playing = false;
    }
}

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
struct LitSet {
    personas: HashSet<String>,
    works: HashSet<String>,
    deliveries: HashSet<String>,
    outcomes: HashSet<String>,
    user: bool,
    empty: bool,
}

impl LitSet {
    fn empty_set() -> Self {
        Self {
            empty: true,
            ..Self::default()
        }
    }

    fn from_nodes(nodes: BTreeSet<Node>) -> Self {
        if nodes.is_empty() {
            return Self::empty_set();
        }
        let mut out = Self {
            empty: false,
            ..Self::default()
        };
        for node in nodes {
            match node {
                Node::Persona(id) => {
                    out.personas.insert(id);
                }
                Node::Work(id) => {
                    out.works.insert(id);
                }
                Node::Delivery(r) => {
                    out.deliveries.insert(r);
                }
                Node::Outcome(r) => {
                    out.outcomes.insert(r);
                }
                Node::User => {
                    out.user = true;
                }
            }
        }
        out
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.empty
    }

    #[inline]
    fn has_persona(&self, id: &str) -> bool {
        self.personas.contains(id)
    }

    #[inline]
    fn has_work(&self, id: &str) -> bool {
        self.works.contains(id)
    }

    #[inline]
    fn has_delivery(&self, reference: &str) -> bool {
        self.deliveries.contains(reference)
    }

    #[inline]
    fn has_outcome(&self, reference: &str) -> bool {
        self.outcomes.contains(reference)
    }
}

struct LitCache {
    records_generation: u64,
    timeline_generation: u64,
    focus: Focus,
    hovered: Option<Node>,
    lit: Arc<LitSet>,
}

struct DeliveryListCache {
    records_generation: u64,
    scope_work: Option<String>,
    delivery_filter: DeliveryFilter,
    focus: Focus,
    total: usize,
    verified: usize,
    issues: usize,
    unreviewed: usize,
    ordered_indices: Arc<Vec<usize>>,
}

struct DeltaSurfaceCache {
    ledger_generation: u64,
    records_generation: u64,
    dark: bool,
    scope_work: Option<String>,
    persona_filter: Option<String>,
    file_filter: Option<String>,
    top_files: Arc<Vec<DeltaFileChipInfo>>,
    filtered_rev_indices: Arc<Vec<usize>>,
}

#[derive(Default)]
pub(crate) struct State {
    pub delivery_filter: DeliveryFilter,
    hovered: Option<Node>,
    last_delivery_scroll_key: (Focus, DeliveryFilter, Option<String>),
    last_filmstrip_rev_id: Option<u64>,
    last_filmstrip_expanded: bool,
    lit_cache: Option<LitCache>,
    delivery_cache: Option<DeliveryListCache>,
    delta_surface_cache: Option<DeltaSurfaceCache>,
}

struct LayoutMetrics {
    header: Rect,
    body_clip: Rect,
    gutter_x0: f32,
    col1: Rect,
    col2: Rect,
    col3: Rect,
}

impl LayoutMetrics {
    fn compute(stage: Rect) -> Self {
        let avail_w = stage.width().max(MIN_STAGE_W);
        let gutter_w = if avail_w >= 780.0_f32 { 40.0_f32 } else { MIN_GUTTER_W };
        let gap1_w = if avail_w >= 820.0_f32 { 38.0_f32 } else { MIN_GAP1_W };
        let gap2_w = if avail_w >= 820.0_f32 { 34.0_f32 } else { MIN_GAP2_W };
        let min_cols_sum = MIN_COL1_W + MIN_COL2_W + MIN_COL3_W;
        let cols_w = (avail_w - gutter_w - gap1_w - gap2_w).max(min_cols_sum);
        let extra = (cols_w - min_cols_sum).max(0.0_f32);
        let col1_w = MIN_COL1_W + extra * 0.39_f32;
        let col2_w = MIN_COL2_W + extra * 0.27_f32;
        let col3_w = (cols_w - col1_w - col2_w).max(MIN_COL3_W);

        let gutter_x0 = stage.left();
        let col1_x0 = gutter_x0 + gutter_w;
        let col1_x1 = col1_x0 + col1_w;
        let col2_x0 = col1_x1 + gap1_w;
        let col2_x1 = col2_x0 + col2_w;
        let col3_x0 = col2_x1 + gap2_w;
        let col3_x1 = col3_x0 + col3_w;

        let header_right = col3_x1.max(stage.right()).max(stage.left() + 1.0_f32);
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
            header,
            body_clip,
            gutter_x0,
            col1: Rect::from_min_max(pos2(col1_x0, body_top), pos2(col1_x1, body_bottom)),
            col2: Rect::from_min_max(pos2(col2_x0, body_top), pos2(col2_x1, body_bottom)),
            col3: Rect::from_min_max(pos2(col3_x0, body_top), pos2(col3_x1, body_bottom)),
        }
    }
}

#[inline]
fn tooltips_allowed(ui: &Ui, view: &View) -> bool {
    !view.dialog_open
        && !view.overlay_open
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.ctx().memory(|m| m.top_modal_layer().is_none())
}

#[inline]
fn stage_hover_text(
    resp: egui::Response,
    allow_tooltips: bool,
    tip: impl Into<WidgetText>,
) -> egui::Response {
    if allow_tooltips {
        resp.on_hover_text(tip)
    } else {
        resp
    }
}

/// Paint the Connected Living Stage (or In-Place Visual Delta Stage) into the central panel.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    stream: &StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = widgets::palette_is_dark(p);
    let model = view.model;

    let keyboard_free = !view.dialog_open
        && !view.overlay_open
        && !ui.ctx().wants_keyboard_input()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.ctx().memory(|m| m.top_modal_layer().is_none());

    if (delta_view.expanded || *focus != Focus::None)
        && keyboard_free
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        if delta_view.expanded {
            delta_view.collapse();
        } else {
            *focus = Focus::None;
        }
    }

    let stage_rect = ui.available_rect_before_wrap();
    design::paint_cached_dot_grid(ui.painter(), stage_rect, p, 22.0_f32, true);

    if model.personas.is_empty() {
        delta_view.playing = false;
        paint_empty_workspace(ui, stage_rect, p, dark, actions);
        ui.expand_to_include_rect(stage_rect);
        return;
    }

    let scoped_works: Vec<&WorkNode> = match view.scope_work {
        Some(wid) => model.works.iter().filter(|w| w.id == wid).collect(),
        None => model.works.iter().collect(),
    };
    let scoped_personas: Vec<&PersonaNow> = match view.scope_work {
        Some(wid) => {
            let member_ids: HashSet<&str> = model
                .work(wid)
                .map(|w| w.members.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let delivery_owners: HashSet<&str> = model
                .deliveries
                .iter()
                .filter(|d| d.work == wid)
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
    // Single animation repaint coordinator lives in `stage.rs` — zero redundant repaint here.
    let ui_now = ui.ctx().input(|i| i.time);
    let any_live = scoped_personas.iter().any(|person| person.state.is_live());
    let animating = any_live || stream.is_animating(model, ui_now);
    let time = if animating { ui_now } else { 0.0_f64 };

    if delta_view.expanded {
        paint_expanded_delta_stage(
            ui,
            view,
            state,
            stream,
            ledger,
            delta_service,
            delta_view,
            &scoped_personas,
            stage_rect,
            ui_now,
            time,
            animating,
            keyboard_free,
            focus,
            actions,
            p,
            dark,
        );
        ui.expand_to_include_rect(stage_rect);
        return;
    }

    state.last_filmstrip_expanded = false;
    delta_view.playing = false;

    let has_focus = *focus != Focus::None;
    let active_lit = resolve_active_lit_cached(state, view, focus);

    let mut render_stage = |ui: &mut Ui, canvas_rect: Rect| {
        let layout = LayoutMetrics::compute(canvas_rect);

        // Recessed architectural column bays behind Col 1, Col 2, and Col 3
        paint_column_bays(ui.painter(), &layout, p, dark);

        paint_micro_header(
            ui,
            view,
            ledger,
            delta_view,
            &layout,
            any_live,
            scoped_personas.len(),
            scoped_works.len(),
            focus,
            actions,
            p,
            dark,
        );

        let mut next_hovered: Option<Node> = None;
        let mut persona_order: Vec<(&str, Rect)> = Vec::with_capacity(scoped_personas.len());
        let mut persona_rects: BTreeMap<&str, Rect> = BTreeMap::new();
        let mut work_rects: BTreeMap<&str, Rect> = BTreeMap::new();
        let mut delivery_rects: Vec<(&str, &str, &str, Rect)> = Vec::new();

        // Column 1: Persona Living Cards (strictly clipped to layout.col1)
        ui.scope_builder(
            UiBuilder::new()
                .id_salt("stage-col1-personas")
                .max_rect(layout.col1)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(layout.col1));
                paint_personas_column(
                    ui,
                    view,
                    stream,
                    ledger,
                    delta_service,
                    delta_view,
                    &scoped_personas,
                    layout.col1,
                    &active_lit,
                    has_focus,
                    state.hovered.as_ref(),
                    time,
                    animating,
                    false,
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

        // Column 2: Shared Work & Outcomes Cards (strictly clipped to layout.col2)
        ui.scope_builder(
            UiBuilder::new()
                .id_salt("stage-col2-works")
                .max_rect(layout.col2)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(layout.col2));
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

        // Column 3: Deliverables Stream (strictly clipped to layout.col3)
        ui.scope_builder(
            UiBuilder::new()
                .id_salt("stage-col3-deliveries")
                .max_rect(layout.col3)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(layout.col3));
                paint_deliveries_column(
                    ui,
                    view,
                    ledger,
                    delta_service,
                    delta_view,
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

        // Live Cubic Bézier Connection Layer + Left-Gutter Peer Collaboration Arcs + Self-Iteration Loops
        let conn_clip = layout.body_clip.intersect(ui.clip_rect());
        let conn_painter = ui.painter().with_clip_rect(conn_clip);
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
            actions,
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
            focus,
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
    };

    if stage_rect.width() < MIN_STAGE_W {
        // Guarantee mathematically zero card overlap on narrow windows via smooth horizontal pan
        let scroll_out = egui::ScrollArea::horizontal()
            .id_salt("stage-canvas-hscroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let h = (stage_rect.height() - 10.0_f32).max(180.0_f32);
                let (virtual_rect, _) = ui.allocate_exact_size(vec2(MIN_STAGE_W, h), Sense::hover());
                render_stage(ui, virtual_rect);
            });
        let can_scroll_left = scroll_out.state.offset.x > 2.0_f32;
        let can_scroll_right = scroll_out.content_size.x > scroll_out.inner_rect.width() + 2.0_f32
            && scroll_out.state.offset.x + scroll_out.inner_rect.width()
                < scroll_out.content_size.x - 2.0_f32;
        if can_scroll_left {
            paint_stage_hscroll_cue(ui.painter(), scroll_out.inner_rect, true, p);
        }
        if can_scroll_right {
            paint_stage_hscroll_cue(ui.painter(), scroll_out.inner_rect, false, p);
        }
    } else {
        render_stage(ui, stage_rect);
    }

    ui.expand_to_include_rect(stage_rect);
}

fn resolve_active_lit_cached(state: &mut State, view: &View, focus: &Focus) -> Arc<LitSet> {
    let eff_hovered = if *focus == Focus::None {
        state.hovered.as_ref()
    } else {
        None
    };
    let rec_gen = view.model.records_generation;
    let tl_gen = view.model.timeline_generation;
    if let Some(cache) = &state.lit_cache {
        if cache.records_generation == rec_gen
            && cache.timeline_generation == tl_gen
            && cache.focus == *focus
            && cache.hovered.as_ref() == eff_hovered
        {
            return Arc::clone(&cache.lit);
        }
    }
    let lit = if *focus != Focus::None {
        Arc::new(LitSet::from_nodes(view.lit(focus)))
    } else if let Some(node) = eff_hovered {
        Arc::new(LitSet::from_nodes(view.model.neighbors(node)))
    } else {
        Arc::new(LitSet::empty_set())
    };
    state.lit_cache = Some(LitCache {
        records_generation: rec_gen,
        timeline_generation: tl_gen,
        focus: focus.clone(),
        hovered: eff_hovered.cloned(),
        lit: Arc::clone(&lit),
    });
    lit
}

#[inline]
fn lit_opacity(dark: bool, is_lit: bool, lit_empty: bool, has_focus: bool) -> f32 {
    if lit_empty || is_lit {
        1.0_f32
    } else if has_focus {
        if dark { 0.38_f32 } else { 0.52_f32 }
    } else if dark {
        0.62_f32
    } else {
        0.72_f32
    }
}

fn paint_column_bays(
    painter: &egui::Painter,
    layout: &LayoutMetrics,
    p: theme::Palette,
    dark: bool,
) {
    let bay_fill = p
        .canvas
        .lerp_to_gamma(p.plinth, if dark { 0.56_f32 } else { 0.50_f32 });
    let bay_stroke = Stroke::new(
        0.75_f32,
        p.hairline.gamma_multiply(if dark { 0.52_f32 } else { 0.65_f32 }),
    );
    let corner = CornerRadius::same(10);
    for col in [layout.col1, layout.col2, layout.col3] {
        let bay = Rect::from_min_max(
            pos2(col.left() - 3.0_f32, (col.top() - 3.0_f32).max(layout.header.bottom() + 2.0_f32)),
            pos2(col.right() - 1.0_f32, col.bottom()),
        );
        if bay.width() < 24.0_f32 || bay.height() < 24.0_f32 {
            continue;
        }
        painter.rect_filled(bay, corner, bay_fill);
        painter.rect_stroke(bay, corner, bay_stroke, StrokeKind::Inside);
    }
}

fn paint_stage_hscroll_cue(
    painter: &egui::Painter,
    rect: Rect,
    is_left: bool,
    p: theme::Palette,
) {
    let solid_bg = Color32::from_rgb(p.canvas.r(), p.canvas.g(), p.canvas.b());
    let header_bot = (rect.top() + HEADER_H + 3.0_f32).min(rect.bottom());
    let btn_r = 8.0_f32;
    let badge_c = pos2(
        if is_left {
            rect.left() + 10.0_f32
        } else {
            rect.right() - 10.0_f32
        },
        rect.top() + HEADER_H * 0.5_f32,
    );

    // Header band: solid opaque backing behind the scroll cue button + subtle left/right fade
    // so Col 3 header text or pill edges never collide with or peek past the `›` button.
    let solid_w = 20.0_f32.min(rect.width() * 0.25_f32);
    let hdr_fade_w = 16.0_f32.min((rect.width() - solid_w).max(0.0_f32));
    if solid_w >= 4.0_f32 {
        let (solid_rect, hdr_fade_rect, l_col, r_col) = if is_left {
            let s_right = (rect.left() + solid_w).min(rect.right());
            (
                Rect::from_min_max(
                    pos2(rect.left() - 1.0_f32, rect.top() - 1.0_f32),
                    pos2(s_right, header_bot),
                ),
                Rect::from_min_max(
                    pos2(s_right, rect.top() - 1.0_f32),
                    pos2((s_right + hdr_fade_w).min(rect.right()), header_bot),
                ),
                solid_bg,
                Color32::TRANSPARENT,
            )
        } else {
            let s_left = (rect.right() - solid_w).max(rect.left());
            (
                Rect::from_min_max(
                    pos2(s_left, rect.top() - 1.0_f32),
                    pos2(rect.right() + 1.0_f32, header_bot),
                ),
                Rect::from_min_max(
                    pos2((s_left - hdr_fade_w).max(rect.left()), rect.top() - 1.0_f32),
                    pos2(s_left, header_bot),
                ),
                Color32::TRANSPARENT,
                solid_bg,
            )
        };
        painter.rect_filled(solid_rect, CornerRadius::ZERO, solid_bg);
        if hdr_fade_rect.width() >= 2.0_f32 {
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(hdr_fade_rect.left_top(), l_col);
            mesh.colored_vertex(hdr_fade_rect.right_top(), r_col);
            mesh.colored_vertex(hdr_fade_rect.right_bottom(), r_col);
            mesh.colored_vertex(hdr_fade_rect.left_bottom(), l_col);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
        }
    }

    // Body band below the header: subtle edge fade hinting horizontal pan availability.
    let fade_w = 24.0_f32.min(rect.width() * 0.14_f32);
    if fade_w >= 8.0_f32 && rect.bottom() > header_bot {
        let fade_rect = if is_left {
            Rect::from_min_max(pos2(rect.left(), header_bot), pos2(rect.left() + fade_w, rect.bottom()))
        } else {
            Rect::from_min_max(pos2(rect.right() - fade_w, header_bot), rect.max)
        };
        let mut mesh = egui::Mesh::default();
        let solid = p.canvas.gamma_multiply(0.92_f32);
        let (l_col, r_col) = if is_left {
            (solid, Color32::TRANSPARENT)
        } else {
            (Color32::TRANSPARENT, solid)
        };
        mesh.colored_vertex(fade_rect.left_top(), l_col);
        mesh.colored_vertex(fade_rect.right_top(), r_col);
        mesh.colored_vertex(fade_rect.right_bottom(), r_col);
        mesh.colored_vertex(fade_rect.left_bottom(), l_col);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
    }

    painter.circle_filled(badge_c, btn_r, p.panel);
    painter.circle_stroke(badge_c, btn_r, Stroke::new(0.85_f32, p.border));
    painter.text(
        badge_c,
        Align2::CENTER_CENTER,
        if is_left { "‹" } else { "›" },
        FontId::proportional(12.0_f32),
        p.ink(p.accent),
    );
}

/// Subtle 3-ring concentric geometric aura glow (3 rounded quads = 12 verts) behind live/focused cards.
fn paint_card_concentric_aura(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
    corner_r: u8,
    tone: Color32,
    dark: bool,
    intensity: f32,
) {
    let base_alpha = if dark { 0.085_f32 } else { 0.065_f32 } * intensity.clamp(0.4_f32, 1.0_f32);
    let rings: [(f32, f32); 3] = [
        (7.5_f32, base_alpha * 0.32_f32),
        (4.5_f32, base_alpha * 0.58_f32),
        (2.0_f32, base_alpha * 1.00_f32),
    ];
    let shapes = rings
        .into_iter()
        .map(|(expand, alpha)| {
            egui::epaint::RectShape::filled(
                rect.expand(expand),
                CornerRadius::same(corner_r.saturating_add(expand.round() as u8)),
                tone.gamma_multiply(alpha),
            )
            .into()
        })
        .collect();
    painter.set(slot, Shape::Vec(shapes));
}

fn paint_empty_workspace(
    ui: &mut Ui,
    stage_rect: Rect,
    p: theme::Palette,
    dark: bool,
    actions: &mut Actions,
) {
    let card_w = stage_rect.width().min(440.0_f32).max(240.0_f32);
    let height_id = ui.id().with(("stage-empty-workspace-h", card_w as i32));
    let prev_h = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(height_id))
        .unwrap_or(236.0_f32);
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
                .inner_margin(Margin::symmetric(24, 22))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.vertical_centered(|ui| {
                        // Minimal 3-node architectural flow schematic: [Astrolabe] ──▸ [Work] ──▸ [Deliverable]
                        let schem_w = inner_w.min(256.0_f32);
                        let (schem_rect, _) =
                            ui.allocate_exact_size(vec2(schem_w, 46.0_f32), Sense::hover());
                        paint_empty_stage_schematic(ui.painter(), schem_rect, p, dark);
                        ui.add_space(8.0_f32);

                        ui.label(design::safe_display("Living Stage", 26.0_f32, p.text));
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Create a persona, then give it a brief to see work, reasoning, and deliverables flow here.")
                                    .size(12.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(14.0_f32);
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
    let resp_rect = card.inner.response.rect;
    design::specimen_card_chrome(ui.painter(), resp_rect, 12.0_f32, Some(p.accent), p, dark);
    let actual_h = resp_rect.height();
    let _ = design::update_layout_height_bounded(ui.ctx(), height_id, actual_h);
}

fn paint_empty_stage_schematic(
    painter: &egui::Painter,
    rect: Rect,
    p: theme::Palette,
    dark: bool,
) {
    let cy = rect.center().y;
    let node_s = 34.0_f32;
    let left_c = pos2(rect.left() + node_s * 0.5_f32 + 4.0_f32, cy);
    let mid_c = pos2(rect.center().x, cy);
    let right_c = pos2(rect.right() - node_s * 0.5_f32 - 4.0_f32, cy);

    let paint_well = |center: Pos2, tone: Color32| -> Rect {
        let r = Rect::from_center_size(center, Vec2::splat(node_s));
        let fill = p.plinth.lerp_to_gamma(tone, if dark { 0.14_f32 } else { 0.08_f32 });
        painter.rect_filled(r, CornerRadius::same(8), fill);
        painter.rect_stroke(r, CornerRadius::same(8), Stroke::new(0.9_f32, p.border_for(tone)), StrokeKind::Inside);
        r
    };

    // Bridges: [Astrolabe] ──▸ [Work] ──▸ [Deliverable]
    for (x0, x1, tone) in [
        (left_c.x + node_s * 0.5_f32 + 4.0_f32, mid_c.x - node_s * 0.5_f32 - 4.0_f32, TEAL),
        (mid_c.x + node_s * 0.5_f32 + 4.0_f32, right_c.x - node_s * 0.5_f32 - 4.0_f32, p.accent),
    ] {
        if x1 > x0 + 8.0_f32 {
            let col = p.ink(tone).gamma_multiply(0.55_f32);
            painter.circle_filled(pos2(x0, cy), 1.8_f32, col);
            painter.line_segment([pos2(x0 + 2.0_f32, cy), pos2(x1 - 5.0_f32, cy)], Stroke::new(1.0_f32, col));
            paint_right_arrowhead(painter, pos2(x1, cy), 5.0_f32, 2.4_f32, col);
        }
    }

    // Node 1: Miniature Optical Astrolabe
    let _r1 = paint_well(left_c, TEAL);
    let teal_ink = p.ink(TEAL);
    painter.circle_stroke(left_c, 9.5_f32, Stroke::new(0.9_f32, teal_ink.gamma_multiply(0.55_f32)));
    let diamond = vec![
        pos2(left_c.x, left_c.y - 6.5_f32),
        pos2(left_c.x + 5.2_f32, left_c.y),
        pos2(left_c.x, left_c.y + 6.5_f32),
        pos2(left_c.x - 5.2_f32, left_c.y),
    ];
    painter.add(Shape::convex_polygon(diamond, teal_ink.gamma_multiply(0.28_f32), Stroke::new(1.0_f32, teal_ink)));
    painter.circle_filled(left_c, 1.8_f32, teal_ink);

    // Node 2: Work & Outcomes Prism
    let r2 = paint_well(mid_c, p.accent);
    let acc_ink = p.ink(p.accent);
    let box_r = r2.shrink(7.0_f32);
    painter.rect_stroke(box_r, CornerRadius::same(3), Stroke::new(1.0_f32, acc_ink.gamma_multiply(0.75_f32)), StrokeKind::Inside);
    painter.line_segment([pos2(box_r.left() + 4.0_f32, mid_c.y - 3.0_f32), pos2(box_r.right() - 4.0_f32, mid_c.y - 3.0_f32)], Stroke::new(1.3_f32, acc_ink));
    painter.line_segment([pos2(box_r.left() + 4.0_f32, mid_c.y + 2.5_f32), pos2(box_r.right() - 7.0_f32, mid_c.y + 2.5_f32)], Stroke::new(1.0_f32, acc_ink.gamma_multiply(0.65_f32)));

    // Node 3: Deliverable Folio Sheet
    let _r3 = paint_well(right_c, theme::GREEN);
    let grn_ink = p.ink(theme::GREEN);
    let sh = Rect::from_center_size(right_c, vec2(15.0_f32, 18.0_f32));
    painter.add(Shape::line(
        vec![
            pos2(sh.left(), sh.bottom()),
            pos2(sh.left(), sh.top()),
            pos2(sh.right() - 4.5_f32, sh.top()),
            pos2(sh.right(), sh.top() + 4.5_f32),
            pos2(sh.right(), sh.bottom()),
            pos2(sh.left(), sh.bottom()),
        ],
        Stroke::new(1.05_f32, grn_ink.gamma_multiply(0.85_f32)),
    ));
    painter.add(Shape::line(
        vec![
            pos2(right_c.x - 3.2_f32, right_c.y + 1.5_f32),
            pos2(right_c.x - 0.8_f32, right_c.y + 4.0_f32),
            pos2(right_c.x + 3.8_f32, right_c.y - 1.5_f32),
        ],
        Stroke::new(1.3_f32, grn_ink),
    ));
}

fn paint_column_medallion(
    painter: &egui::Painter,
    x: f32,
    cy: f32,
    num: &str,
    tone: Color32,
    active: bool,
    p: theme::Palette,
    dark: bool,
) -> f32 {
    let fill = if active {
        p.panel.lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.13_f32 })
    } else {
        p.plinth
    };
    let ink = if active { p.ink_on(tone, fill) } else { p.muted };
    let stroke = if active { p.border_for(tone) } else { p.hairline };
    let rect = Rect::from_min_size(pos2(x, cy - 7.5_f32), vec2(20.0_f32, 15.0_f32));
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(0.8_f32, stroke), StrokeKind::Inside);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        num,
        FontId::monospace(9.0_f32),
        ink,
    );
    rect.right() + 6.0_f32
}

fn paint_header_flow_bridge(
    painter: &egui::Painter,
    x0: f32,
    x1: f32,
    cy: f32,
    tone: Color32,
    illuminated: bool,
    p: theme::Palette,
    dark: bool,
) {
    let start_x = x0 + 4.0_f32;
    let end_x = x1 - 4.0_f32;
    if end_x - start_x < 12.0_f32 {
        return;
    }
    let col = if illuminated {
        p.ink(tone).gamma_multiply(if dark { 0.72_f32 } else { 0.66_f32 })
    } else {
        p.muted.gamma_multiply(if dark { 0.34_f32 } else { 0.42_f32 })
    };
    painter.circle_filled(pos2(start_x, cy), 1.6_f32, col);
    painter.line_segment(
        [pos2(start_x + 2.0_f32, cy), pos2(end_x - 4.5_f32, cy)],
        Stroke::new(if illuminated { 1.15_f32 } else { 0.85_f32 }, col),
    );
    paint_right_arrowhead(painter, pos2(end_x, cy), 4.8_f32, 2.3_f32, col);
}

#[allow(clippy::too_many_arguments)]
fn paint_micro_header(
    ui: &mut Ui,
    view: &View,
    ledger: &FileRevisionLedger,
    delta_view: &mut StageDeltaView,
    layout: &LayoutMetrics,
    any_live: bool,
    persona_count: usize,
    work_count: usize,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let cy = layout.header.center().y;
    let eyebrow_font = FontId::monospace(10.0_f32);
    let allow_tooltips = tooltips_allowed(ui, view);
    let visible_right = ui.clip_rect().right();
    let has_right_hscroll_cue = layout.header.right() > visible_right + 2.0_f32;
    // Right `›` scroll button spans [visible_right - 18.0, visible_right - 2.0].
    // Keep Col 3's header label strictly left of `scroll_btn_rect.left() - 8.0`.
    let hscroll_label_limit = if has_right_hscroll_cue {
        visible_right - 18.0_f32 - 8.0_f32
    } else {
        f32::INFINITY
    };
    let hscroll_cover_x = if has_right_hscroll_cue {
        visible_right - 20.0_f32
    } else {
        f32::INFINITY
    };
    let has_deliveries = !view.model.deliveries.is_empty();
    let col3_full_galley = WidgetText::from(
        RichText::new("DELIVERABLES")
            .font(eyebrow_font.clone())
            .color(p.muted)
            .extra_letter_spacing(1.1_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let col3_full_w = col3_full_galley.size().x.ceil() + 1.0_f32;
    let col3_medallion_w = 26.0_f32;

    // Right-aligned calm control pills first, keeping compact × chips so "03 DELIV" never happens.
    let mut right_x = layout.header.right();
    let has_focus = *focus != Focus::None;
    let has_scope = view.scope_work.is_some();
    let has_other_pills = has_focus || has_scope;
    let narrow_col3 = layout.col3.width() < 260.0_f32;
    let very_narrow_col3 = layout.col3.width() < 218.0_f32;
    let col3_title_reserve = col3_medallion_w + col3_full_w + 10.0_f32;

    if !ledger.revisions.is_empty() && right_x - layout.col3.left() > 120.0_f32 {
        let rev_n = ledger.revisions.len();
        let delta_galley = if !has_other_pills && !narrow_col3 {
            let solo_delta = format!("Δ {rev_n} diffs ↗");
            let (g, w) = shape_header_pill(ui, &solo_delta);
            if (right_x - layout.col3.left()) >= col3_title_reserve + w {
                g
            } else {
                shape_header_pill(ui, &format!("Δ {rev_n} ↗")).0
            }
        } else {
            shape_header_pill(ui, &format!("Δ {rev_n} ↗")).0
        };
        if let Some(res) = paint_header_pill_galley(
            ui,
            right_x,
            cy,
            delta_galley,
            TEAL,
            "Open In-Place Visual Delta Stage",
            "stage-open-delta-stage",
            allow_tooltips,
            hscroll_cover_x,
            p,
            dark,
        ) {
            if res.clicked {
                let focus_persona = match &*focus {
                    Focus::Persona(pid) if ledger.persona_revision_count(pid) > 0 => {
                        Some(pid.clone())
                    }
                    _ => None,
                };
                delta_view.persona_filter = focus_persona;
                delta_view.file_filter = None;
                delta_view.follow_live = true;
                delta_view.playing = false;
                delta_view.expanded = true;
            }
            right_x = res.rect.left() - 5.0_f32;
        }
    }
    if has_focus {
        let scope_reserve = if has_scope { 48.0_f32 } else { 0.0_f32 };
        let esc_galley = if !very_narrow_col3 {
            let (g, w) = shape_header_pill(ui, "Esc · all");
            if (right_x - layout.col3.left()) >= col3_title_reserve + w + scope_reserve {
                g
            } else {
                shape_header_pill(ui, "×").0
            }
        } else {
            shape_header_pill(ui, "×").0
        };
        if let Some(res) = paint_header_pill_galley(
            ui,
            right_x,
            cy,
            esc_galley,
            p.accent,
            "Clear focus and reveal the full Stage (Esc)",
            "stage-clear-focus",
            allow_tooltips,
            hscroll_cover_x,
            p,
            dark,
        ) {
            if res.clicked {
                *focus = Focus::None;
            }
            right_x = res.rect.left() - 5.0_f32;
        }
    }
    if let Some(wid) = view.scope_work {
        let rem_for_scope = right_x - layout.col3.left() - col3_title_reserve;
        let scope_galley = if !narrow_col3 {
            let full_scope = format!("Scope: {} ×", clip(view.model.work_title(wid), 18));
            let (g, w) = shape_header_pill(ui, &full_scope);
            if w <= rem_for_scope {
                g
            } else {
                shape_header_pill(ui, "Scope ×").0
            }
        } else {
            shape_header_pill(ui, "×").0
        };
        if let Some(res) = paint_header_pill_galley(
            ui,
            right_x,
            cy,
            scope_galley,
            TEAL,
            "Clear work filter and show all work",
            "stage-clear-scope",
            allow_tooltips,
            hscroll_cover_x,
            p,
            dark,
        ) {
            if res.clicked {
                actions.push(Action::SetScope(None));
            }
            right_x = res.rect.left() - 5.0_f32;
        }
    }

    // Compact "+ Persona" action pill right-aligned inside column 1's header.
    let add_lbl = if layout.col1.width() < 236.0_f32 { "+" } else { "+ Persona" };
    let (add_galley, add_pill_w) = shape_header_pill(ui, add_lbl);
    let col1_right_limit = if layout.col1.width() >= add_pill_w + 84.0_f32 {
        if let Some(res) = paint_header_pill_galley(
            ui,
            layout.col1.right() - 2.0_f32,
            cy,
            add_galley,
            p.accent,
            "Create a new persona",
            "stage-add-persona",
            allow_tooltips,
            hscroll_cover_x,
            p,
            dark,
        ) {
            if res.clicked {
                actions.push(Action::NewPersona);
            }
            res.rect.left() - 6.0_f32
        } else {
            layout.col1.right() - 4.0_f32
        }
    } else {
        layout.col1.right() - 4.0_f32
    };

    let header_clip = layout.header.intersect(ui.clip_rect());
    let painter = ui.painter().with_clip_rect(header_clip);

    // 01 PERSONAS medallion + title + live/total count
    let c1_text_x = paint_column_medallion(&painter, layout.col1.left(), cy, "01", TEAL, any_live, p, dark);
    let col1_label_max = (col1_right_limit - c1_text_x).max(36.0_f32);
    let col1_full_text = if persona_count > 0 {
        format!("PERSONAS · {persona_count}")
    } else {
        "PERSONAS".to_owned()
    };
    let col1_full_galley = WidgetText::from(
        RichText::new(&col1_full_text)
            .font(eyebrow_font.clone())
            .color(p.muted)
            .extra_letter_spacing(1.1_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let col1_galley = if col1_label_max >= col1_full_galley.size().x.ceil() + 1.0_f32 {
        col1_full_galley
    } else {
        WidgetText::from(
            RichText::new("PERSONAS")
                .font(eyebrow_font.clone())
                .color(p.muted)
                .extra_letter_spacing(1.1_f32),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), col1_label_max, TextStyle::Small)
    };
    let gh1 = col1_galley.size().y;
    painter.galley(pos2(c1_text_x, cy - gh1 * 0.5_f32), col1_galley, p.muted);

    // Causal Flow Bridge 01 ──▸ 02 across gap1
    paint_header_flow_bridge(
        &painter,
        layout.col1.right(),
        layout.col2.left(),
        cy,
        TEAL,
        any_live,
        p,
        dark,
    );

    // 02 WORK & OUTCOMES medallion + title
    let c2_text_x = paint_column_medallion(&painter, layout.col2.left(), cy, "02", p.accent, work_count > 0, p, dark);
    let col2_avail = (layout.col2.right() - c2_text_x - 4.0_f32).max(36.0_f32);
    let col2_full_galley = WidgetText::from(
        RichText::new("WORK & OUTCOMES")
            .font(eyebrow_font.clone())
            .color(p.muted)
            .extra_letter_spacing(1.1_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let col2_galley = if col2_avail >= col2_full_galley.size().x.ceil() + 1.0_f32 {
        col2_full_galley
    } else {
        WidgetText::from(
            RichText::new("WORK")
                .font(eyebrow_font.clone())
                .color(p.muted)
                .extra_letter_spacing(1.1_f32),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), col2_avail, TextStyle::Small)
    };
    let gh2 = col2_galley.size().y;
    painter.galley(pos2(c2_text_x, cy - gh2 * 0.5_f32), col2_galley, p.muted);

    // Causal Flow Bridge 02 ──▸ 03 across gap2
    paint_header_flow_bridge(
        &painter,
        layout.col2.right(),
        layout.col3.left(),
        cy,
        p.accent,
        has_deliveries,
        p,
        dark,
    );

    // 03 DELIVERABLES / OUTPUTS medallion + crisp title (clipped strictly left of horizontal scroll `›` cue)
    let col3_clip_right = header_clip.right().min(hscroll_label_limit);
    let col3_header_clip = Rect::from_min_max(
        header_clip.min,
        pos2(col3_clip_right.max(header_clip.left()), header_clip.bottom()),
    );
    let col3_painter = ui.painter().with_clip_rect(col3_header_clip);
    let c3_text_x = if layout.col3.left() + 20.0_f32 <= col3_clip_right {
        paint_column_medallion(
            &col3_painter,
            layout.col3.left(),
            cy,
            "03",
            theme::GREEN,
            has_deliveries,
            p,
            dark,
        )
    } else {
        col3_clip_right
    };
    let col3_avail = (right_x - c3_text_x - 4.0_f32)
        .min(layout.col3.right() - c3_text_x - 2.0_f32)
        .min(col3_clip_right - c3_text_x);
    let outputs_galley = WidgetText::from(
        RichText::new("OUTPUTS")
            .font(eyebrow_font.clone())
            .color(p.muted)
            .extra_letter_spacing(1.1_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let outputs_w = outputs_galley.size().x.ceil() + 1.0_f32;
    let col3_galley = if col3_avail >= col3_full_w {
        Some(col3_full_galley)
    } else if col3_avail >= outputs_w {
        Some(outputs_galley)
    } else if col3_avail >= 28.0_f32 {
        Some(
            WidgetText::from(
                RichText::new("OUTPUTS")
                    .font(eyebrow_font)
                    .color(p.muted)
                    .extra_letter_spacing(1.1_f32),
            )
            .into_galley(ui, Some(TextWrapMode::Truncate), col3_avail, TextStyle::Small),
        )
    } else {
        None
    };
    if let Some(col3_galley) = col3_galley {
        let gh3 = col3_galley.size().y;
        col3_painter.galley(pos2(c3_text_x, cy - gh3 * 0.5_f32), col3_galley, p.muted);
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

fn shape_header_pill(ui: &Ui, label: &str) -> (Arc<egui::Galley>, f32) {
    let galley = WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .extra_letter_spacing(0.3_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let w = galley.size().x + 14.0_f32;
    (galley, w)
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
    allow_tooltips: bool,
    p: theme::Palette,
    dark: bool,
) -> Option<PillResult> {
    let (galley, _) = shape_header_pill(ui, label);
    paint_header_pill_galley(
        ui,
        right_edge,
        cy,
        galley,
        tone,
        tip,
        id_salt,
        allow_tooltips,
        f32::INFINITY,
        p,
        dark,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_header_pill_galley(
    ui: &mut Ui,
    right_edge: f32,
    cy: f32,
    galley: Arc<egui::Galley>,
    tone: Color32,
    tip: &str,
    id_salt: &str,
    allow_tooltips: bool,
    hscroll_cover_x: f32,
    p: theme::Palette,
    dark: bool,
) -> Option<PillResult> {
    let gsz = galley.size();
    let pill_w = gsz.x + 14.0_f32;
    let pill_h = (gsz.y + 5.0_f32).clamp(18.0_f32, HEADER_H);
    let rect = Rect::from_min_size(pos2(right_edge - pill_w, cy - pill_h * 0.5_f32), vec2(pill_w, pill_h));
    if rect.left() < ui.clip_rect().left() {
        return None;
    }
    if rect.left() >= hscroll_cover_x {
        return Some(PillResult { rect, clicked: false });
    }
    let resp = stage_hover_text(
        ui.interact(rect, ui.id().with(id_salt), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand),
        allow_tooltips,
        tip,
    );
    let fill = if resp.hovered() {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let clip = if hscroll_cover_x.is_finite() {
        ui.clip_rect().intersect(Rect::from_min_max(
            ui.clip_rect().min,
            pos2(hscroll_cover_x.max(ui.clip_rect().left()), ui.clip_rect().bottom()),
        ))
    } else {
        ui.clip_rect()
    };
    let painter = ui.painter().with_clip_rect(clip);
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(0.85_f32, ink.gamma_multiply(if resp.hovered() { 0.78_f32 } else { 0.42_f32 })),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - gsz.x * 0.5_f32, rect.center().y - gsz.y * 0.5_f32),
        galley,
        ink,
    );
    Some(PillResult { rect, clicked: resp.clicked() })
}

#[allow(clippy::too_many_arguments)]
fn paint_personas_column<'a>(
    ui: &mut Ui,
    view: &View<'a>,
    stream: &StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    personas: &[&'a PersonaNow],
    col_rect: Rect,
    active_lit: &LitSet,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    animating: bool,
    in_delta_rail: bool,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    persona_order: &mut Vec<(&'a str, Rect)>,
    persona_rects: &mut BTreeMap<&'a str, Rect>,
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
        .id_salt(if in_delta_rail {
            "stage-personas-delta-rail"
        } else {
            "stage-personas"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(card_w);
            ui.spacing_mut().item_spacing.y = 10.0_f32;
            for &person in personas {
                let card_rect = paint_persona_card(
                    ui,
                    view,
                    stream,
                    ledger,
                    delta_service,
                    delta_view,
                    person,
                    card_w,
                    active_lit,
                    has_focus,
                    hovered_node,
                    time,
                    animating,
                    in_delta_rail,
                    focus,
                    actions,
                    next_hovered,
                    p,
                    dark,
                );
                if card_rect.center().y >= col_rect.top() - 2.0_f32
                    && card_rect.center().y <= col_rect.bottom() + 2.0_f32
                {
                    let pid = person.id.as_str();
                    persona_order.push((pid, card_rect));
                    persona_rects.insert(pid, card_rect);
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
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    person: &PersonaNow,
    card_w: f32,
    active_lit: &LitSet,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    animating: bool,
    in_delta_rail: bool,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let delta_filtered_self =
        in_delta_rail && delta_view.persona_filter.as_deref() == Some(person.id.as_str());
    let selected =
        matches!(focus, Focus::Persona(id) if id == &person.id) || delta_filtered_self;
    let hovered = matches!(hovered_node, Some(Node::Persona(id)) if id == &person.id);
    let is_lit = active_lit.has_persona(&person.id);
    let alpha = if in_delta_rail {
        if delta_view.persona_filter.is_none() || delta_filtered_self || hovered {
            1.0_f32
        } else if dark {
            0.62_f32
        } else {
            0.74_f32
        }
    } else {
        lit_opacity(dark, is_lit, active_lit.is_empty(), has_focus)
    };
    let persona_col = view.color(&person.id);
    let state_tone = state_color(person.state, p);

    let rev_count = ledger.persona_revision_count(&person.id);
    let tail_indices = ledger.persona_tail_indices(&person.id, 3);
    let latest_rev = tail_indices.last().and_then(|&idx| ledger.revisions.get(idx));

    let flow_p = view.flow.persona(&person.id);
    let cmd_summary = flow_p
        .and_then(|fp| fp.live_command.as_deref().or(fp.last_command.as_deref()));
    let self_iter_streak = flow_p.map_or(0, |fp| fp.self_iteration_streak);
    let is_self_loop = flow_p
        .and_then(|fp| fp.last_passed_to.as_ref())
        .is_some_and(|t| matches!(t, RelayTarget::SelfLoop { .. }));
    let docked_handoff = (!in_delta_rail)
        .then(|| view.flow.hottest_for_work(view.scope_work))
        .flatten()
        .filter(|h| h.to == person.id);

    let has_rejection_streak = person.consecutive_rejections >= 2;

    let fill = if selected {
        p.panel.lerp_to_gamma(persona_col, if dark { 0.14_f32 } else { 0.08_f32 })
    } else if hovered {
        p.panel.lerp_to_gamma(p.hover, if dark { 0.60_f32 } else { 0.45_f32 })
    } else if has_rejection_streak {
        p.panel
            .lerp_to_gamma(CORAL_ISSUE, if dark { 0.075_f32 } else { 0.048_f32 })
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
    } else if has_rejection_streak {
        let col = p.border.lerp_to_gamma(
            p.ink(CORAL_ISSUE),
            if dark { 0.72_f32 } else { 0.62_f32 },
        );
        (col, Some(Stroke::new(1.35_f32, col)))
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
        let compact_card = card_w < 248.0_f32;
        let sigil_sz = if compact_card {
            SIGIL_COMPACT_SIZE
        } else {
            SIGIL_SIZE
        };
        let col_gap_x = if compact_card { 8.0_f32 } else { 11.0_f32 };
        let inner_margin = if compact_card {
            Margin { left: 10, right: 9, top: 8, bottom: 8 }
        } else {
            Margin { left: 13, right: 12, top: 10, bottom: 10 }
        };
        let inner_w = (card_w - f32::from(inner_margin.left + inner_margin.right) - 2.0_f32).max(60.0_f32);
        let content_w = (inner_w - sigil_sz - col_gap_x).max(48.0_f32);
        let corner = CornerRadius::same(10);
        let aura_slot = (selected || person.state.is_live()).then(|| ui.painter().add(Shape::Noop));

        let mut delta_pill_hit: Option<(Rect, u64)> = None;
        let mut micro_tile_hits: Vec<(Rect, u64, usize)> = Vec::new();
        let mut expand_btn_hit: Option<(Rect, u64)> = None;
        let mut tool_tip_hit: Option<(Rect, String)> = None;
        let mut self_iter_tip_hit: Option<Rect> = None;
        let mut footer_epoch: Option<u64> = None;
        let mut rejection_pill_hit: Option<Rect> = None;
        let mut status_dot_tip_hit: Option<(Rect, &'static str)> = None;
        let mut cmd_badge_hit: Option<(Rect, u64)> = None;
        let mut handoff_callout_hit: Option<(Rect, u64)> = None;

        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, base_border))
            .corner_radius(corner)
            .shadow(widgets::folio_shadow(dark))
            .inner_margin(inner_margin)
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                ui.set_min_height((PERSONA_MIN_H - f32::from(inner_margin.top + inner_margin.bottom)).max(64.0_f32));
                ui.spacing_mut().item_spacing.y = 4.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = col_gap_x;

                    // Astrolabe Sigil (48px / 38px compact) + VAD cognitive aura ring + under-sigil `Δ N` pill
                    ui.vertical(|ui| {
                        ui.set_width(sigil_sz);
                        ui.spacing_mut().item_spacing.y = 5.0_f32;
                        ui.add_space(3.0_f32);
                        let (sigil_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(sigil_sz), Sense::hover());
                        if ui.is_rect_visible(sigil_rect) {
                            view.paint_sigil(ui, sigil_rect, &person.id);
                            paint_persona_aura_ring(
                                ui.painter(),
                                sigil_rect,
                                person,
                                persona_col,
                                has_rejection_streak,
                                time,
                                p,
                                dark,
                            );
                        }

                        if let Some(newest) = latest_rev {
                            let (pill_rect, _) =
                                ui.allocate_exact_size(vec2(sigil_sz, 19.0_f32), Sense::hover());
                            if ui.is_rect_visible(pill_rect) {
                                let pill_hovered = ui.rect_contains_pointer(pill_rect);
                                let pill_tone = if person.state.is_live() { TEAL } else { persona_col };
                                let pill_fill = if pill_hovered {
                                    p.panel.lerp_to_gamma(
                                        pill_tone,
                                        if dark { 0.26_f32 } else { 0.16_f32 },
                                    )
                                } else {
                                    widgets::dual_wash(p, dark, pill_tone)
                                };
                                let pill_ink = p.ink_on(pill_tone, pill_fill);
                                let fmt_dot_col =
                                    p.ink_on(revision_format_tone(newest, p), pill_fill);
                                let count_txt = if rev_count > 99 {
                                    "Δ99+".to_owned()
                                } else {
                                    format!("Δ {rev_count}")
                                };
                                let font_sz = if rev_count >= 100 { 8.5_f32 } else { 9.5_f32 };
                                let galley = WidgetText::from(
                                    RichText::new(&count_txt)
                                        .monospace()
                                        .size(font_sz)
                                        .strong()
                                        .color(pill_ink),
                                )
                                .into_galley(
                                    ui,
                                    Some(TextWrapMode::Extend),
                                    f32::INFINITY,
                                    TextStyle::Small,
                                );

                                let painter = ui.painter().with_clip_rect(pill_rect);
                                painter.rect_filled(pill_rect, CornerRadius::same(9), pill_fill);
                                painter.rect_stroke(
                                    pill_rect,
                                    CornerRadius::same(9),
                                    Stroke::new(
                                        if pill_hovered { 1.1_f32 } else { 0.8_f32 },
                                        pill_ink.gamma_multiply(if pill_hovered {
                                            0.82_f32
                                        } else {
                                            0.42_f32
                                        }),
                                    ),
                                    StrokeKind::Inside,
                                );
                                let dot_r = 2.3_f32;
                                let total_w = dot_r * 2.0_f32 + 3.5_f32 + galley.size().x;
                                let start_x = (pill_rect.center().x - total_w * 0.5_f32)
                                    .max(pill_rect.left() + 3.5_f32);
                                painter.circle_filled(
                                    pos2(start_x + dot_r, pill_rect.center().y),
                                    dot_r,
                                    fmt_dot_col,
                                );
                                painter.galley(
                                    pos2(
                                        start_x + dot_r * 2.0_f32 + 3.5_f32,
                                        pill_rect.center().y - galley.size().y * 0.5_f32,
                                    ),
                                    galley,
                                    pill_ink,
                                );
                            }
                            delta_pill_hit = Some((pill_rect, newest.id));
                        }
                    });

                    // Right content stack (desired height 0.0 so card grows naturally inside ScrollArea)
                    ui.allocate_ui_with_layout(
                        vec2(content_w, 0.0_f32),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(content_w);
                            ui.spacing_mut().item_spacing.y = 4.0_f32;

                            // Row 1: Name · Epoch · optional `↻ N` Self-Iteration Badge · Unified Status Pill · optional rejection pill · subtle turn/folio counter
                            let (iter_hit, rej_hit, epoch_folded, dot_hit) = paint_persona_header(
                                ui,
                                person,
                                self_iter_streak,
                                is_self_loop,
                                content_w,
                                state_tone,
                                p,
                                dark,
                            );
                            self_iter_tip_hit = iter_hit;
                            rejection_pill_hit = rej_hit;
                            status_dot_tip_hit = dot_hit;
                            footer_epoch = epoch_folded.then_some(person.epoch);

                            // Row 2: Live streaming snippet (with phosphor caret) OR coral rejection reason OR Hero "Doing Now" body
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
                            } else if let Some(reason) = has_rejection_streak
                                .then(|| {
                                    person
                                        .last_rejection_reason
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|r| !r.is_empty())
                                })
                                .flatten()
                            {
                                let char_budget =
                                    ((content_w / 7.2_f32).floor() as usize).clamp(24, 96);
                                let line = format!("Rejected: {}", clip(reason, char_budget));
                                let rej_col = p.ink_on(CORAL_ISSUE, fill);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line).size(12.0_f32).color(rej_col),
                                    )
                                    .truncate()
                                    .selectable(false),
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

                            // Inline live telemetry micro-bar: active tool+target / phase pill + 7-bar cadence sparkline + bytes/elapsed chip
                            if person.state.is_live() {
                                let pill_max_w = (content_w - 92.0_f32).max(76.0_f32);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    if let Some((pill_txt, tip)) =
                                        format_persona_tool_label(person, 38)
                                    {
                                        let pill_r =
                                            paint_tool_pill(ui, &pill_txt, pill_max_w, TEAL, p, dark);
                                        if let Some(t) = tip {
                                            tool_tip_hit = Some((pill_r, t));
                                        }
                                    } else if let Some(detail) = person
                                        .active_phase_detail
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                    {
                                        let phase_r = paint_phase_micro_chip(
                                            ui,
                                            &clip(detail, 26),
                                            pill_max_w,
                                            persona_col,
                                            p,
                                            dark,
                                        );
                                        tool_tip_hit = Some((phase_r, detail.to_owned()));
                                    } else if let Some(phase) =
                                        stream::MindPhase::from_persona(person)
                                    {
                                        paint_phase_micro_chip(
                                            ui,
                                            phase.label(),
                                            pill_max_w,
                                            persona_col,
                                            p,
                                            dark,
                                        );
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
                            } else if let Some((pill_txt, tip)) =
                                format_persona_tool_label(person, 44)
                            {
                                let pill_r = paint_tool_pill(
                                    ui,
                                    &pill_txt,
                                    (content_w - 4.0_f32).max(76.0_f32),
                                    TEAL,
                                    p,
                                    dark,
                                );
                                if let Some(t) = tip {
                                    tool_tip_hit = Some((pill_r, t));
                                }
                            }

                            // Live Command-Result Badge (19px tall, ONLY when persona has live or recent command)
                            if let Some(cmd) = cmd_summary {
                                let badge_rect = paint_command_result_badge(
                                    ui,
                                    cmd,
                                    content_w,
                                    time,
                                    animating,
                                    p,
                                    dark,
                                );
                                cmd_badge_hit = Some((badge_rect, cmd.id));
                            }

                            // Inline Visual Change Micro-Filmstrip Row (28px tall, ONLY when `rev_count > 0`)
                            if rev_count > 0 && !tail_indices.is_empty() {
                                let (strip_rect, _) =
                                    ui.allocate_exact_size(vec2(content_w, 28.0_f32), Sense::hover());
                                if ui.is_rect_visible(strip_rect) {
                                    let tile_w = 38.0_f32;
                                    let tile_h = 24.0_f32;
                                    let tile_gap = 4.0_f32;
                                    let expand_sz = 20.0_f32;
                                    let max_tiles = if content_w >= 216.0_f32 {
                                        3
                                    } else if content_w >= 144.0_f32 {
                                        2
                                    } else {
                                        1
                                    };
                                    let tile_count = tail_indices.len().min(max_tiles);
                                    let start_idx = tail_indices.len().saturating_sub(tile_count);
                                    let visible_indices = &tail_indices[start_idx..];

                                    let mut tile_x = strip_rect.left();
                                    let tile_y = strip_rect.center().y - tile_h * 0.5_f32;
                                    let mut latest_delta: Option<Arc<DeltaResult>> = None;

                                    for (idx, &rev_idx) in visible_indices.iter().enumerate() {
                                        let Some(rev) = ledger.revisions.get(rev_idx) else {
                                            continue;
                                        };
                                        let tile_rect = Rect::from_min_size(
                                            pos2(tile_x, tile_y),
                                            vec2(tile_w, tile_h),
                                        );
                                        let delta = delta_service
                                            .get_or_request(rev.delta_key(), Priority::Visible);
                                        delta_ui::paint_delta_mini_thumb(
                                            ui,
                                            tile_rect,
                                            rev,
                                            delta.as_deref(),
                                            delta_service,
                                            persona_col,
                                            p,
                                            dark,
                                        );

                                        let is_sel_rev = delta_view.selected_rev_id == Some(rev.id);
                                        let is_hov_tile = ui.rect_contains_pointer(tile_rect);
                                        if is_sel_rev || is_hov_tile {
                                            let ring_col = if is_sel_rev {
                                                p.ink_on(persona_col, p.panel)
                                            } else {
                                                p.ink(TEAL)
                                            };
                                            ui.painter().rect_stroke(
                                                tile_rect,
                                                CornerRadius::same(4),
                                                Stroke::new(
                                                    if is_sel_rev { 1.4_f32 } else { 1.1_f32 },
                                                    ring_col,
                                                ),
                                                StrokeKind::Inside,
                                            );
                                        }

                                        micro_tile_hits.push((tile_rect, rev.id, rev_idx));

                                        if idx + 1 == visible_indices.len() {
                                            latest_delta = delta;
                                        }
                                        tile_x += tile_w + tile_gap;
                                    }

                                    // Right-pinned `↗` expand icon (20×20px)
                                    let expand_rect = Rect::from_min_size(
                                        pos2(
                                            strip_rect.right() - expand_sz,
                                            strip_rect.center().y - expand_sz * 0.5_f32,
                                        ),
                                        vec2(expand_sz, expand_sz),
                                    );
                                    let expand_hov = ui.rect_contains_pointer(expand_rect);
                                    let exp_fill = if expand_hov {
                                        p.panel.lerp_to_gamma(
                                            TEAL,
                                            if dark { 0.24_f32 } else { 0.14_f32 },
                                        )
                                    } else {
                                        p.field
                                    };
                                    let exp_ink = if expand_hov {
                                        p.ink_on(TEAL, exp_fill)
                                    } else {
                                        p.muted
                                    };
                                    let painter = ui.painter().with_clip_rect(strip_rect);
                                    painter.rect_filled(expand_rect, CornerRadius::same(5), exp_fill);
                                    painter.rect_stroke(
                                        expand_rect,
                                        CornerRadius::same(5),
                                        Stroke::new(
                                            0.8_f32,
                                            if expand_hov {
                                                exp_ink.gamma_multiply(0.75_f32)
                                            } else {
                                                p.border
                                            },
                                        ),
                                        StrokeKind::Inside,
                                    );
                                    painter.text(
                                        expand_rect.center(),
                                        Align2::CENTER_CENTER,
                                        "↗",
                                        FontId::proportional(11.0_f32),
                                        exp_ink,
                                    );
                                    if let Some(newest) = latest_rev {
                                        expand_btn_hit = Some((expand_rect, newest.id));
                                    }

                                    // Right-side truncated latest filename & rev_badge + headline
                                    let text_left = tile_x + 3.0_f32;
                                    let text_right = expand_rect.left() - 5.0_f32;
                                    let text_w = (text_right - text_left).max(0.0_f32);
                                    if text_w >= 34.0_f32 {
                                        if let Some(newest) = latest_rev {
                                            let top_line = format!(
                                                "{} · {}",
                                                newest.short_name(),
                                                newest.rev_badge()
                                            );
                                            let top_galley = WidgetText::from(
                                                RichText::new(top_line)
                                                    .monospace()
                                                    .size(9.8_f32)
                                                    .strong()
                                                    .color(p.text),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(TextWrapMode::Truncate),
                                                text_w,
                                                TextStyle::Small,
                                            );

                                            let headline =
                                                revision_headline(newest, latest_delta.as_deref());
                                            let bot_galley = WidgetText::from(
                                                RichText::new(headline)
                                                    .size(9.5_f32)
                                                    .color(p.muted),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(TextWrapMode::Truncate),
                                                text_w,
                                                TextStyle::Small,
                                            );

                                            let top_y = strip_rect.top() + 1.0_f32;
                                            let bot_y = (strip_rect.bottom()
                                                - bot_galley.size().y
                                                - 0.5_f32)
                                                .max(top_y + top_galley.size().y + 1.0_f32);
                                            painter.galley(
                                                pos2(text_left, top_y),
                                                top_galley,
                                                p.text,
                                            );
                                            if bot_y + bot_galley.size().y
                                                <= strip_rect.bottom() + 2.0_f32
                                            {
                                                painter.galley(
                                                    pos2(text_left, bot_y),
                                                    bot_galley,
                                                    p.muted,
                                                );
                                            }
                                        }
                                    }
                                }
                            }

                            // Row 3: Connected footer line (inside right stack when no docked handoff callout)
                            if docked_handoff.is_none() {
                                paint_persona_footer(ui, person, footer_epoch, content_w, p);
                            }
                        },
                    );
                });

                // Zero-Overlap Docked Handoff Callout Strip on Recipient Card (flush with left accent spine, directly above Row 3 footer)
                if let Some(h) = docked_handoff {
                    let h_rect = paint_docked_handoff_callout(ui, view, h, inner_w, p, dark);
                    handoff_callout_hit = Some((h_rect, h.relay_id));
                    paint_persona_footer(ui, person, footer_epoch, inner_w, p);
                }
            });

        card_rect = frame_resp.response.rect;

        // Subtle 3-ring concentric geometric aura glow behind live/selected Persona card
        if let Some(slot) = aura_slot {
            let aura_tone = if selected { persona_col } else { TEAL };
            let intensity = if selected { 1.0_f32 } else { 0.78_f32 };
            paint_card_concentric_aura(ui.painter(), slot, card_rect, 10, aura_tone, dark, intensity);
        }

        // Unified physical-instrument specimen card chrome in BOTH Graphite Dark & Paper Light
        let top_accent = if selected {
            Some(persona_col)
        } else if has_rejection_streak {
            Some(CORAL_ISSUE)
        } else if person.state.is_live() {
            Some(TEAL)
        } else {
            None
        };
        design::specimen_card_chrome(ui.painter(), card_rect, 10.0_f32, top_accent, p, dark);

        if let Some(ring) = elevated_ring {
            ui.painter().rect_stroke(card_rect, corner, ring, StrokeKind::Inside);
        }

        // Left vertical accent spine (3px rounded bar, WCAG-calibrated via `p.ink_on`)
        let spine_col = if has_rejection_streak {
            p.ink_on(CORAL_ISSUE, fill)
        } else {
            match person.state {
                NowState::Thinking | NowState::Acting => p.ink_on(TEAL, fill),
                NowState::Ready => p.ink_on(theme::GREEN, fill),
                NowState::Waiting | NowState::Invited => p.ink_on(p.amber, fill),
                NowState::Paused => p.ink_on(CORAL_ISSUE, fill),
                NowState::Stopped | NowState::Idle => p.muted.gamma_multiply(0.45_f32),
            }
        };
        let spine_inset = 10.0_f32.min(card_rect.height() * 0.25_f32);
        let spine_rect = Rect::from_min_max(
            pos2(card_rect.left() + 3.0_f32, card_rect.top() + spine_inset),
            pos2(card_rect.left() + 6.0_f32, card_rect.bottom() - spine_inset),
        );
        ui.painter().rect_filled(spine_rect, CornerRadius::same(2), spine_col);

        // Register parent card interaction FIRST, then child widgets AFTER so egui's
        // reverse-order hit-test ALWAYS gives priority to child pills/tiles/buttons!
        let card_resp = ui
            .interact(
                card_rect,
                ui.id().with(("persona-card", &person.id, in_delta_rail)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);

        let allow_tooltips = tooltips_allowed(ui, view);
        let mut child_acted = false;
        let mut child_hovered = false;

        if let Some((tip_rect, tip_txt)) = tool_tip_hit {
            let resp = stage_hover_text(
                ui.interact(
                    tip_rect,
                    ui.id().with(("persona-tool-tip", &person.id)),
                    Sense::hover(),
                ),
                allow_tooltips,
                tip_txt,
            );
            if resp.hovered() {
                child_hovered = true;
            }
        }

        if let Some((dot_rect, dot_lbl)) = status_dot_tip_hit {
            let resp = stage_hover_text(
                ui.interact(
                    dot_rect,
                    ui.id().with(("persona-status-dot", &person.id, in_delta_rail)),
                    Sense::hover(),
                ),
                allow_tooltips,
                format!("State: {dot_lbl}"),
            );
            if resp.hovered() {
                child_hovered = true;
            }
        }

        if let Some(iter_rect) = self_iter_tip_hit {
            let resp = stage_hover_text(
                ui.interact(
                    iter_rect,
                    ui.id().with(("persona-self-iter-tip", &person.id, in_delta_rail)),
                    Sense::hover(),
                ),
                allow_tooltips,
                "Self-iterating · command/tool outputs feeding back into next turn",
            );
            if resp.hovered() {
                child_hovered = true;
            }
        }

        if let Some(rej_rect) = rejection_pill_hit {
            let rej_tip = match person
                .last_rejection_reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
            {
                Some(reason) => format!(
                    "{} consecutive rejected decisions · Click to inspect\n{}",
                    person.consecutive_rejections, reason
                ),
                None => format!(
                    "{} consecutive rejected decisions · Click to inspect",
                    person.consecutive_rejections
                ),
            };
            let resp = stage_hover_text(
                ui.interact(
                    rej_rect,
                    ui.id().with(("persona-rejection-pill", &person.id, in_delta_rail)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand),
                allow_tooltips,
                rej_tip,
            );
            if resp.hovered() {
                child_hovered = true;
            }
            if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
                if let Some(seq) = person.last_rejection_seq {
                    actions.push(Action::OpenRejection(seq));
                }
                child_acted = true;
            }
        }

        if let Some((cmd_rect, cmd_id)) = cmd_badge_hit {
            let resp = ui
                .interact(
                    cmd_rect,
                    ui.id().with(("persona-cmd-badge", &person.id, cmd_id, in_delta_rail)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let resp = if resp.hovered() {
                child_hovered = true;
                if allow_tooltips {
                    if let Some(cmd) = cmd_summary {
                        resp.on_hover_text(format_command_tooltip(cmd))
                    } else {
                        resp
                    }
                } else {
                    resp
                }
            } else {
                resp
            };
            if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
                actions.push(Action::InspectFlowRelay {
                    relay_id: cmd_id,
                    expand: false,
                });
                child_acted = true;
            }
        }

        if let Some((h_rect, relay_id)) = handoff_callout_hit {
            let resp = ui
                .interact(
                    h_rect,
                    ui.id().with(("persona-handoff-callout", &person.id, relay_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let resp = if resp.hovered() {
                child_hovered = true;
                if allow_tooltips {
                    if let Some(h) = docked_handoff {
                        resp.on_hover_text(format_handoff_tooltip(view, h))
                    } else {
                        resp
                    }
                } else {
                    resp
                }
            } else {
                resp
            };
            if resp.clicked() {
                actions.push(Action::InspectFlowRelay {
                    relay_id,
                    expand: false,
                });
                child_acted = true;
            }
        }

        if let Some((pill_rect, newest_id)) = delta_pill_hit {
            let resp = ui
                .interact(
                    pill_rect,
                    ui.id().with(("persona-delta-pill", &person.id, in_delta_rail)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let resp = if resp.hovered() {
                child_hovered = true;
                if allow_tooltips {
                    if let Some(newest) = latest_rev {
                        let tip = format!(
                            "{rev_count} visual change{} · latest: {} ({})\nClick to inspect · Double-click to expand",
                            if rev_count == 1 { "" } else { "s" },
                            newest.short_name(),
                            newest.rev_badge(),
                        );
                        resp.on_hover_text(tip)
                    } else {
                        resp
                    }
                } else {
                    resp
                }
            } else {
                resp
            };
            if resp.double_clicked() {
                *focus = Focus::Persona(person.id.clone());
                delta_view.open_revision(newest_id, Some(person.id.clone()), true);
                child_acted = true;
            } else if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
                delta_view.open_revision(newest_id, Some(person.id.clone()), in_delta_rail);
                child_acted = true;
            }
        }

        for (tile_idx, (tile_rect, rev_id, rev_idx)) in micro_tile_hits.into_iter().enumerate() {
            let resp = ui
                .interact(
                    tile_rect,
                    ui.id().with(("persona-delta-tile", &person.id, rev_id, tile_idx, in_delta_rail)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let resp = if resp.hovered() {
                child_hovered = true;
                if allow_tooltips {
                    if let Some(rev) = ledger.revisions.get(rev_idx) {
                        let delta = delta_service.get_or_request(rev.delta_key(), Priority::Visible);
                        let headline = revision_headline(rev, delta.as_deref());
                        let tip = format!(
                            "{} · {}\n{}\nClick to inspect · Double-click to expand",
                            rev.short_name(),
                            rev.rev_badge(),
                            headline,
                        );
                        resp.on_hover_text(tip)
                    } else {
                        resp
                    }
                } else {
                    resp
                }
            } else {
                resp
            };
            if resp.double_clicked() {
                *focus = Focus::Persona(person.id.clone());
                delta_view.open_revision(rev_id, Some(person.id.clone()), true);
                child_acted = true;
            } else if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
                delta_view.open_revision(rev_id, Some(person.id.clone()), in_delta_rail);
                child_acted = true;
            }
        }

        if let Some((expand_rect, newest_id)) = expand_btn_hit {
            let resp = stage_hover_text(
                ui.interact(
                    expand_rect,
                    ui.id().with(("persona-delta-expand", &person.id, in_delta_rail)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand),
                allow_tooltips,
                "Expand Visual Delta Stage for this persona",
            );
            if resp.hovered() {
                child_hovered = true;
            }
            if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
                delta_view.open_revision(newest_id, Some(person.id.clone()), true);
                child_acted = true;
            }
        }

        if card_resp.hovered() || child_hovered {
            *next_hovered = Some(Node::Persona(person.id.clone()));
        }
        if !child_acted && card_resp.clicked() {
            if in_delta_rail {
                if delta_filtered_self && matches!(focus, Focus::Persona(id) if id == &person.id) {
                    delta_view.persona_filter = None;
                    delta_view.file_filter = None;
                    delta_view.playing = false;
                    *focus = Focus::None;
                } else {
                    *focus = Focus::Persona(person.id.clone());
                    delta_view.persona_filter = Some(person.id.clone());
                    delta_view.file_filter = None;
                    delta_view.playing = false;
                    if let Some(newest) = latest_rev {
                        delta_view.selected_rev_id = Some(newest.id);
                    }
                }
            } else if selected {
                *focus = Focus::None;
            } else {
                *focus = Focus::Persona(person.id.clone());
            }
        }
    });

    card_rect
}

fn is_pure_punct_line(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with("... [truncated") || !t.chars().any(char::is_alphanumeric)
}

fn clip_mono(s: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max_chars.saturating_mul(2)));
    let mut count = 0usize;
    let mut pending_space = false;
    let mut truncated = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if count > 0 {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count >= max_chars {
                truncated = true;
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            truncated = true;
            break;
        }
        out.push(c);
        count += 1;
    }
    if truncated && max_chars > 1 {
        if let Some((idx, _)) = out.char_indices().last() {
            out.truncate(idx);
        }
        while out.ends_with([' ', ',', ';', ':']) {
            out.pop();
        }
        out.push('…');
    }
    out
}

fn path_basename(s: &str) -> &str {
    let trimmed = s.trim().trim_matches(['"', '\'']).trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(trimmed)
}

fn is_script_runner(prog: &str) -> bool {
    let lower = prog.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "python" | "python3" | "kicad6-python" | "sh" | "bash" | "zsh" | "dash" | "env"
    ) || lower.starts_with("python3.")
        || lower.ends_with("-python")
        || lower.ends_with("-python3")
}

fn split_cmd_tokens(cmd_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in cmd_line.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if c == '\\' && (q == '"' || q == '\'') {
                    escaped = true;
                } else if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\\' {
                    escaped = true;
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn extract_runner_target(prog: &str, args: &[String], depth: u8) -> Option<String> {
    if depth > 2 {
        return None;
    }
    let lower = prog.to_ascii_lowercase();
    let is_shell = matches!(lower.as_str(), "sh" | "bash" | "zsh" | "dash");
    let is_env = lower == "env";
    let mut i = 0usize;
    while i < args.len() {
        let tok = args[i].trim();
        if tok.is_empty() {
            i += 1;
            continue;
        }
        if is_env && tok.contains('=') && !tok.starts_with('-') {
            i += 1;
            continue;
        }
        if is_env && !tok.starts_with('-') {
            let sub = path_basename(tok);
            if is_script_runner(sub) {
                return extract_runner_target(sub, &args[i + 1..], depth + 1)
                    .or_else(|| Some(sub.to_owned()));
            }
            return Some(sub.to_owned());
        }
        if tok == "--" {
            if let Some(next) = args.get(i + 1) {
                let base = path_basename(next);
                if !base.is_empty() {
                    return Some(base.to_owned());
                }
            }
            return None;
        }
        if tok.starts_with('-') {
            if !is_shell && tok == "-m" {
                if let Some(module) = args.get(i + 1).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    return Some(module.to_owned());
                }
                return None;
            }
            if !is_shell && tok == "-c" {
                return None;
            }
            if is_shell && !tok.starts_with("--") && tok.contains('c') {
                if let Some(inline) = args.get(i + 1) {
                    let inner = split_cmd_tokens(inline);
                    if let Some(first) = inner.first() {
                        let first_clean = first.trim();
                        let ok_cmd = !first_clean.is_empty()
                            && !first_clean.contains('=')
                            && !first_clean
                                .chars()
                                .any(|c| matches!(c, ';' | '|' | '&' | '(' | ')' | '$'))
                            && !matches!(
                                first_clean,
                                "set"
                                    | "cd"
                                    | "export"
                                    | "if"
                                    | "for"
                                    | "while"
                                    | "echo"
                                    | "true"
                                    | "false"
                            );
                        if ok_cmd {
                            let sub = path_basename(first_clean);
                            if is_script_runner(sub) {
                                return extract_runner_target(sub, &inner[1..], depth + 1)
                                    .or_else(|| Some(sub.to_owned()));
                            }
                            return Some(sub.to_owned());
                        }
                    }
                }
                return None;
            }
            if (!is_shell && matches!(tok, "-W" | "-X"))
                || (is_shell && matches!(tok, "-o" | "+o"))
            {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        let base = path_basename(tok);
        if !base.is_empty() && base.chars().any(char::is_alphanumeric) {
            return Some(base.to_owned());
        }
        i += 1;
    }
    None
}

fn cmd_badge_program(cmd: &CommandRunSummary) -> String {
    let raw_prog = cmd.program.trim();
    let base_prog = if !raw_prog.is_empty() {
        path_basename(raw_prog)
    } else if !cmd.tool.trim().is_empty() {
        cmd.tool.trim()
    } else {
        "cmd"
    };
    if is_script_runner(base_prog) {
        let cmd_line = cmd.command_line.trim();
        if !cmd_line.is_empty() {
            let tokens = split_cmd_tokens(cmd_line);
            let args = match tokens.first() {
                Some(first) if path_basename(first).eq_ignore_ascii_case(base_prog) => &tokens[1..],
                _ => tokens.as_slice(),
            };
            if let Some(target) = extract_runner_target(base_prog, args, 0) {
                return target;
            }
        }
    }
    base_prog.to_owned()
}

fn parse_json_kv_line(line: &str) -> Option<(&str, &str)> {
    let l = line.trim();
    if !l.starts_with('"') {
        return None;
    }
    let bytes = l.as_bytes();
    let mut i = 1usize;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            break;
        }
        i += 1;
    }
    if i >= bytes.len() || i <= 1 {
        return None;
    }
    let key = &l[1..i];
    let rest = l[i + 1..].trim_start();
    let val_raw = rest.strip_prefix(':')?.trim();
    let val = val_raw.strip_suffix(',').unwrap_or(val_raw).trim();
    if val.is_empty() {
        return None;
    }
    Some((key, val))
}

fn clean_json_scalar(val: &str) -> Option<String> {
    let v = val.trim().trim_end_matches(',').trim();
    if v.is_empty() || matches!(v, "{" | "}" | "[" | "]" | "{}" | "[]") {
        return None;
    }
    let unquoted = if v.starts_with('"') && v.ends_with('"') && v.len() >= 2 {
        &v[1..v.len() - 1]
    } else if let Some(stripped) = v.strip_prefix('"') {
        stripped
    } else {
        v
    };
    let unquoted = unquoted.trim();
    if unquoted.is_empty() || !unquoted.chars().any(char::is_alphanumeric) {
        return None;
    }
    Some(unquoted.to_owned())
}

fn is_hex_digest(s: &str) -> bool {
    s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn extract_inline_json_pairs(line: &str) -> Option<String> {
    let l = line.trim();
    if !l.starts_with('{') || !l.contains("\":") {
        return None;
    }
    let bytes = l.as_bytes();
    let mut primary: Vec<String> = Vec::with_capacity(2);
    let mut fallback: Vec<String> = Vec::with_capacity(2);
    let mut i = 1usize;
    while i < bytes.len() && primary.len() < 2 {
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i + 1;
        i += 1;
        let mut esc = false;
        while i < bytes.len() {
            if esc {
                esc = false;
            } else if bytes[i] == b'\\' {
                esc = true;
            } else if bytes[i] == b'"' {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key = &l[key_start..i];
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val_raw = if bytes[i] == b'"' {
            let v_start = i;
            i += 1;
            let mut v_esc = false;
            while i < bytes.len() {
                if v_esc {
                    v_esc = false;
                } else if bytes[i] == b'\\' {
                    v_esc = true;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            &l[v_start..i]
        } else if bytes[i] == b'{' || bytes[i] == b'[' {
            i += 1;
            continue;
        } else {
            let v_start = i;
            while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']') {
                i += 1;
            }
            &l[v_start..i]
        };
        if !key.is_empty() {
            if let Some(val) = clean_json_scalar(val_raw) {
                let entry = format!("{key}: {}", clip_mono(&val, 22));
                if !is_hex_digest(&val) && val != "null" {
                    primary.push(entry);
                } else if fallback.len() < 2 {
                    fallback.push(entry);
                }
            }
        }
    }
    if !primary.is_empty() {
        Some(primary.join(" · "))
    } else if !fallback.is_empty() {
        Some(fallback.join(" · "))
    } else {
        None
    }
}

fn meaningful_cmd_line(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let mut primary: Vec<String> = Vec::with_capacity(2);
        let mut fallback: Vec<String> = Vec::with_capacity(2);
        let mut pending_array_key: Option<&str> = None;

        for raw in trimmed.lines().take(48) {
            let l = raw.trim();
            if l.starts_with("... [truncated") {
                break;
            }
            if is_pure_punct_line(l) {
                if l.starts_with(']') || l.starts_with('}') {
                    pending_array_key = None;
                }
                continue;
            }
            if let Some((key, val)) = parse_json_kv_line(l) {
                if val == "[" {
                    pending_array_key = Some(key);
                } else if val == "{" {
                    pending_array_key = None;
                } else if let Some(clean_val) = clean_json_scalar(val) {
                    pending_array_key = None;
                    let entry = format!("{key}: {}", clip_mono(&clean_val, 22));
                    if !is_hex_digest(&clean_val) && clean_val != "null" {
                        primary.push(entry);
                        if primary.len() >= 2 {
                            break;
                        }
                    } else if fallback.len() < 2 {
                        fallback.push(entry);
                    }
                } else {
                    pending_array_key = None;
                }
            } else if let Some(arr_key) = pending_array_key {
                if let Some(item) = clean_json_scalar(l) {
                    if fallback.len() < 2 {
                        fallback.push(format!("{arr_key}: {}", clip_mono(&item, 20)));
                    }
                    pending_array_key = None;
                }
            }
        }

        if !primary.is_empty() {
            return Some(primary.join(" · "));
        }
        if !fallback.is_empty() {
            return Some(fallback.join(" · "));
        }
        if let Some(first_line) = trimmed
            .lines()
            .map(str::trim)
            .find(|l| !is_pure_punct_line(l))
        {
            if let Some(inline) = extract_inline_json_pairs(first_line) {
                return Some(inline);
            }
            if let Some(clean) = clean_json_scalar(first_line) {
                return Some(clip_mono(&clean, 64));
            }
            return Some(clip_mono(first_line, 64));
        }
        return None;
    }

    trimmed
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !is_pure_punct_line(line))
        .map(|line| {
            if let Some((key, val)) = parse_json_kv_line(line) {
                if let Some(clean_val) = clean_json_scalar(val) {
                    return format!("{key}: {}", clip_mono(&clean_val, 22));
                }
            }
            extract_inline_json_pairs(line).unwrap_or_else(|| clip_mono(line, 64))
        })
}

fn fit_badge_tail(tail: &str, budget: usize) -> String {
    if tail.chars().count() <= budget {
        return tail.to_owned();
    }
    if let Some((first, _)) = tail.split_once(" · ") {
        if first.chars().count() <= budget {
            return first.to_owned();
        }
        return clip_mono(first, 64);
    }
    clip_mono(tail, 64)
}

fn format_elapsed_ms(ms: u64) -> String {
    if ms == 0 {
        "<1s".to_owned()
    } else if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1_000.0_f64)
    } else {
        let secs = ms / 1_000;
        format!("{}m{:02}s", secs / 60, secs % 60)
    }
}

fn format_command_tooltip(cmd: &CommandRunSummary) -> String {
    let cmd_line = cmd.command_line.trim();
    let header_cmd = if !cmd_line.is_empty() {
        cmd_line
    } else if !cmd.program.trim().is_empty() {
        cmd.program.trim()
    } else {
        cmd.tool.trim()
    };
    let mut out = format!("$ {}", clip(header_cmd, 140));
    let status = if cmd.is_live {
        let st = cmd.live_state.trim();
        if st.is_empty() {
            "Running".to_owned()
        } else {
            format!("Running ({st})")
        }
    } else if cmd.timed_out {
        "Timed out".to_owned()
    } else if cmd.cancelled {
        "Cancelled".to_owned()
    } else if let Some(code) = cmd.exit_code {
        format!("Exit {code}")
    } else if let Some(sig) = cmd.signal {
        format!("Signal {sig}")
    } else if cmd.problem {
        "Failed".to_owned()
    } else {
        "Completed".to_owned()
    };
    out.push('\n');
    out.push_str(&status);
    if let Some(ms) = cmd.elapsed_ms {
        out.push_str(" · ");
        out.push_str(&format_elapsed_ms(ms));
    }

    let mut lines_added = 0usize;
    if let Some(err) = cmd.error.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push('\n');
        out.push_str(&clip(err, 110));
        lines_added += 1;
    }
    let streams: [&str; 2] = if cmd.problem || cmd.exit_code.is_some_and(|c| c != 0) {
        [cmd.stderr_preview.as_str(), cmd.stdout_preview.as_str()]
    } else {
        [cmd.stdout_preview.as_str(), cmd.stderr_preview.as_str()]
    };
    for stream_text in streams {
        for line in stream_text
            .lines()
            .map(str::trim)
            .filter(|l| !is_pure_punct_line(l))
        {
            if lines_added >= 5 {
                break;
            }
            out.push('\n');
            out.push_str(&clip(line, 110));
            lines_added += 1;
        }
        if lines_added >= 5 {
            break;
        }
    }
    out.push_str("\nClick to inspect output in Flow & Outputs");
    out
}

fn format_handoff_tooltip(view: &View, h: &HottestHandoff) -> String {
    let from_name = view.model.label(&h.from);
    let to_name = view.model.label(&h.to);
    let snip = h.snippet.trim();
    let body = if !snip.is_empty() {
        clip(snip, 160)
    } else {
        clip(&h.headline, 160)
    };
    if body.is_empty() {
        format!("{from_name} → {to_name} ({})\nClick to inspect in Flow & Outputs", h.kind_badge)
    } else {
        format!(
            "{from_name} → {to_name} ({})\n{body}\nClick to inspect in Flow & Outputs",
            h.kind_badge
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_command_result_badge(
    ui: &mut Ui,
    cmd: &CommandRunSummary,
    content_w: f32,
    time: f64,
    animating: bool,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(content_w, 19.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return rect;
    }

    let is_running = cmd.is_live;
    let is_succeeded = !is_running
        && !cmd.problem
        && !cmd.timed_out
        && !cmd.cancelled
        && cmd.exit_code.is_none_or(|c| c == 0);
    let tone = if is_running {
        TEAL
    } else if is_succeeded {
        theme::GREEN
    } else {
        CORAL_ISSUE
    };

    let hovered = ui.rect_contains_pointer(rect);
    let fill = if hovered {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let border_col = if hovered {
        ink.gamma_multiply(0.78_f32)
    } else {
        widgets::dual_border(p, dark, tone)
    };

    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(if hovered { 1.05_f32 } else { 0.85_f32 }, border_col),
        StrokeKind::Inside,
    );

    let cy = rect.center().y;
    let prog_label = cmd_badge_program(cmd);

    let right_tag = if is_running {
        "RUN".to_owned()
    } else if is_succeeded {
        match cmd.exit_code {
            Some(c) => format!("{c}"),
            None => "0".to_owned(),
        }
    } else if cmd.timed_out {
        "TIMEOUT".to_owned()
    } else if cmd.cancelled {
        "STOP".to_owned()
    } else if let Some(c) = cmd.exit_code {
        format!("exit {c}")
    } else if let Some(sig) = cmd.signal {
        format!("sig {sig}")
    } else {
        "ERR".to_owned()
    };

    // Narrow fallback (< 190px): single clean truncated mono line `✓ $ <program> · 0` (never wraps or clips)
    if content_w < 190.0_f32 {
        let mut left_x = rect.left() + 6.0_f32;
        if is_running {
            let dot_c = pos2(rect.left() + 8.5_f32, cy);
            if animating {
                let pulse = ((time * 3.2_f64).sin() * 0.5_f64 + 0.5_f64) as f32;
                painter.circle_filled(dot_c, 3.8_f32 + 1.1_f32 * pulse, ink.gamma_multiply(0.22_f32));
            }
            painter.circle_filled(dot_c, 2.2_f32, ink);
            left_x = rect.left() + 14.5_f32;
        }
        let compact_txt = if is_running {
            format!("$ {prog_label} · RUN")
        } else if is_succeeded {
            format!("✓ $ {prog_label} · {right_tag}")
        } else {
            format!("✗ $ {prog_label} · {right_tag}")
        };
        let avail_w = (rect.right() - left_x - 5.0_f32).max(20.0_f32);
        let galley = WidgetText::from(RichText::new(compact_txt).monospace().size(9.3_f32).color(ink))
            .into_galley(ui, Some(TextWrapMode::Truncate), avail_w, TextStyle::Small);
        painter.galley(
            pos2(left_x, cy - galley.size().y * 0.5_f32),
            galley,
            ink,
        );
        return rect;
    }

    // Standard width (>= 190px): left status + `$ <script/program> · <tail>` | right mono tag pill + optional `↗`
    let mut right_edge = rect.right() - 5.0_f32;
    if !is_running {
        painter.text(
            pos2(right_edge - 4.0_f32, cy),
            Align2::CENTER_CENTER,
            "↗",
            FontId::proportional(10.0_f32),
            ink.gamma_multiply(0.85_f32),
        );
        right_edge -= 12.0_f32;
    }

    let tag_galley = WidgetText::from(
        RichText::new(&right_tag)
            .monospace()
            .size(8.8_f32)
            .strong()
            .color(ink),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let tag_w = tag_galley.size().x + 8.0_f32;
    let tag_h = 13.5_f32;
    let tag_rect = Rect::from_min_size(
        pos2((right_edge - tag_w).max(rect.left() + 60.0_f32), cy - tag_h * 0.5_f32),
        vec2(tag_w, tag_h),
    );
    let tag_fill = fill.lerp_to_gamma(ink, if dark { 0.16_f32 } else { 0.10_f32 });
    let tag_ink = p.ink_on(tone, tag_fill);
    painter.rect_filled(tag_rect, CornerRadius::same(4), tag_fill);
    painter.galley(
        pos2(
            tag_rect.center().x - tag_galley.size().x * 0.5_f32,
            tag_rect.center().y - tag_galley.size().y * 0.5_f32,
        ),
        tag_galley,
        tag_ink,
    );

    let left_x = if is_running {
        let dot_c = pos2(rect.left() + 8.5_f32, cy);
        if animating {
            let pulse = ((time * 3.2_f64).sin() * 0.5_f64 + 0.5_f64) as f32;
            painter.circle_filled(dot_c, 3.8_f32 + 1.1_f32 * pulse, ink.gamma_multiply(0.22_f32));
        }
        painter.circle_filled(dot_c, 2.3_f32, ink);
        rect.left() + 15.0_f32
    } else {
        rect.left() + 6.5_f32
    };
    let left_max_w = (tag_rect.left() - left_x - 5.0_f32).max(24.0_f32);
    let max_chars = (left_max_w / 5.75_f32).floor() as usize;

    let left_txt = if is_running {
        let prog_cap = max_chars.saturating_sub(13).clamp(10, 28);
        let prog_disp = clip_mono(&prog_label, prog_cap);
        format!("$ {prog_disp} · running…")
    } else {
        let glyph = if is_succeeded { "✓" } else { "✗" };
        let tail = if is_succeeded {
            meaningful_cmd_line(&cmd.stdout_preview)
                .or_else(|| meaningful_cmd_line(&cmd.stderr_preview))
        } else {
            cmd.error
                .as_deref()
                .map(str::trim)
                .filter(|s| !is_pure_punct_line(s))
                .map(|s| clip_mono(s, 64))
                .or_else(|| meaningful_cmd_line(&cmd.stderr_preview))
                .or_else(|| meaningful_cmd_line(&cmd.stdout_preview))
        };
        match tail {
            Some(t) => {
                let avail = max_chars.saturating_sub(7);
                let first_len = t.split(" · ").next().unwrap_or(&t).chars().count();
                let prog_cap = avail.saturating_sub(first_len.min(14)).clamp(10, 28);
                let prog_disp = clip_mono(&prog_label, prog_cap);
                let tail_budget = avail.saturating_sub(prog_disp.chars().count());
                let tail_disp = fit_badge_tail(&t, tail_budget);
                format!("{glyph} $ {prog_disp} · {tail_disp}")
            }
            None => format!("{glyph} $ {prog_label}"),
        }
    };

    let left_galley = WidgetText::from(RichText::new(left_txt).monospace().size(9.5_f32).color(ink))
        .into_galley(ui, Some(TextWrapMode::Truncate), left_max_w, TextStyle::Small);
    painter.galley(
        pos2(left_x, cy - left_galley.size().y * 0.5_f32),
        left_galley,
        ink,
    );
    rect
}

fn paint_docked_handoff_callout(
    ui: &mut Ui,
    view: &View,
    h: &HottestHandoff,
    width: f32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return rect;
    }

    let from_col = view.color(&h.from);
    let hovered = ui.rect_contains_pointer(rect);
    let fill = if hovered {
        p.panel.lerp_to_gamma(from_col, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        widgets::dual_wash(p, dark, from_col)
    };
    let ink = p.ink_on(from_col, fill);
    let border_col = if hovered {
        ink.gamma_multiply(0.80_f32)
    } else {
        widgets::dual_border(p, dark, from_col)
    };

    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(0.95_f32, border_col),
        StrokeKind::Inside,
    );

    let cy = rect.center().y;
    painter.circle_filled(pos2(rect.left() + 8.5_f32, cy), 2.6_f32, ink);
    painter.text(
        pos2(rect.right() - 8.5_f32, cy),
        Align2::CENTER_CENTER,
        "↗",
        FontId::proportional(10.0_f32),
        ink.gamma_multiply(0.85_f32),
    );

    let from_name = view.model.label(&h.from);
    let snip = h.snippet.trim();
    let body = if !snip.is_empty() {
        snip
    } else {
        h.headline.trim()
    };
    let text = if !body.is_empty() {
        format!("← {from_name} · \"{}\"", clip(body, 76))
    } else {
        format!("← {from_name} · {}", h.kind_badge)
    };
    let text_x = rect.left() + 15.0_f32;
    let text_max_w = (rect.right() - 16.0_f32 - text_x).max(24.0_f32);
    let galley = WidgetText::from(RichText::new(text).size(10.5_f32).color(ink))
        .into_galley(ui, Some(TextWrapMode::Truncate), text_max_w, TextStyle::Small);
    painter.galley(
        pos2(text_x, cy - galley.size().y * 0.5_f32),
        galley,
        ink,
    );
    rect
}

#[allow(clippy::too_many_arguments)]
/// VAD-calibrated outer cognitive aura ring around each Col 1 sigil:
/// - Rest: delicate valence-tinted outer hairline ring
/// - Live: slow double-arc rotating orbit (driven strictly by `time`, 0.0 Hz idle)
/// - Paused / rejection streak: crisp coral 12-tick calibration ring
#[allow(clippy::too_many_arguments)]
fn paint_persona_aura_ring(
    painter: &egui::Painter,
    sigil_rect: Rect,
    person: &PersonaNow,
    persona_col: Color32,
    has_rejection_streak: bool,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    let center = sigil_rect.center();
    let size = sigil_rect.width().min(sigil_rect.height());
    let ring_r = size * 0.545_f32;

    if has_rejection_streak || person.state == NowState::Paused {
        let coral_col = p.ink(CORAL_ISSUE).gamma_multiply(if dark { 0.78_f32 } else { 0.72_f32 });
        let r0 = ring_r - 1.2_f32;
        let r1 = ring_r + 1.4_f32;
        for i in 0..12 {
            let a = (i as f32) * (std::f32::consts::TAU / 12.0_f32);
            let p0 = center + vec2(a.cos() * r0, a.sin() * r0);
            let p1 = center + vec2(a.cos() * r1, a.sin() * r1);
            painter.line_segment([p0, p1], Stroke::new(1.1_f32, coral_col));
        }
        return;
    }

    let valence_col = match person.vad.filter(|[v, _, _]| v.is_finite()) {
        Some([v, _, _]) => {
            let pole = if v >= 0.0_f32 { p.amber } else { p.blue };
            p.ink(persona_col).lerp_to_gamma(p.ink(pole), (v.abs() * 0.85_f32).clamp(0.18_f32, 0.85_f32))
        }
        None => p.ink(persona_col),
    };

    if person.state.is_live() {
        let orbit_r = ring_r + 0.8_f32;
        let orbit_col = valence_col.lerp_to_gamma(p.ink(TEAL), 0.50_f32);
        let base_a = (time * 1.15_f64) as f32;
        let span = 1.65_f32;
        for offset in [0.0_f32, std::f32::consts::PI] {
            let a0 = base_a + offset;
            let steps = 14usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let a = a0 + span * (s as f32 / steps as f32);
                pts.push(center + vec2(a.cos() * orbit_r, a.sin() * orbit_r));
            }
            painter.add(Shape::line(
                pts,
                Stroke::new(1.35_f32, orbit_col.gamma_multiply(if dark { 0.82_f32 } else { 0.74_f32 })),
            ));
            let lead = center + vec2((a0 + span).cos() * orbit_r, (a0 + span).sin() * orbit_r);
            painter.circle_filled(lead, 1.9_f32, orbit_col);
        }
    } else {
        painter.circle_stroke(
            center,
            ring_r,
            Stroke::new(
                0.85_f32,
                valence_col.gamma_multiply(if dark { 0.28_f32 } else { 0.24_f32 }),
            ),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_header(
    ui: &mut Ui,
    person: &PersonaNow,
    self_iter_streak: u32,
    is_self_loop: bool,
    content_w: f32,
    state_tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> (Option<Rect>, Option<Rect>, bool, Option<(Rect, &'static str)>) {
    const MIN_NAME_W: f32 = 72.0_f32;
    let epoch_text = format!("E{}", person.epoch);
    let epoch_galley =
        WidgetText::from(RichText::new(&epoch_text).monospace().size(9.5_f32).color(p.muted))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let epoch_w = epoch_galley.size().x + 8.0_f32;

    let show_self_iter = self_iter_streak >= 2 || is_self_loop;
    let self_iter_tone = if person.state.is_live() {
        TEAL
    } else {
        p.amber
    };
    let self_iter_fill = widgets::dual_wash(p, dark, self_iter_tone);
    let self_iter_ink = p.ink_on(self_iter_tone, self_iter_fill);
    let self_iter_galley = show_self_iter.then(|| {
        let lbl = if self_iter_streak >= 2 {
            format!("↻ {self_iter_streak}")
        } else {
            "↻".to_owned()
        };
        WidgetText::from(
            RichText::new(lbl)
                .monospace()
                .size(9.0_f32)
                .strong()
                .color(self_iter_ink),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    });
    let self_iter_w = self_iter_galley
        .as_ref()
        .map_or(0.0_f32, |g| g.size().x + 7.0_f32 + 5.0_f32);

    let status_fill = if state_tone == p.muted {
        p.field
    } else {
        widgets::dual_wash(p, dark, state_tone)
    };
    let status_ink = p.ink_on(state_tone, status_fill);
    let status_galley = WidgetText::from(
        RichText::new(person.state.label())
            .size(10.5_f32)
            .strong()
            .color(status_ink),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let status_pill_w = status_galley.size().x + 23.0_f32;

    let show_rejection = person.consecutive_rejections >= 2;
    let rej_fill = widgets::dual_wash(p, dark, CORAL_ISSUE);
    let rej_ink = p.ink_on(CORAL_ISSUE, rej_fill);
    let rej_galley = show_rejection.then(|| {
        let rej_lbl = if content_w < 190.0_f32 {
            format!("!{}", person.consecutive_rejections)
        } else {
            format!("{} rejected", person.consecutive_rejections)
        };
        WidgetText::from(
            RichText::new(rej_lbl)
                .monospace()
                .size(9.5_f32)
                .strong()
                .color(rej_ink),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    });
    let rej_w = rej_galley
        .as_ref()
        .map_or(0.0_f32, |g| g.size().x + 12.0_f32 + 5.0_f32);

    // Adaptive density: guarantee >= 72px persona label width by folding Epoch to footer first,
    // then compacting status pill to a crisp colored status dot when still tight.
    let mut show_epoch_inline = true;
    let mut compact_status_dot = false;
    let mut used_epoch_w = epoch_w + 5.0_f32;
    let mut used_status_w = status_pill_w + 5.0_f32;

    if content_w - (used_epoch_w + used_status_w + self_iter_w + rej_w + 4.0_f32) < MIN_NAME_W {
        show_epoch_inline = false;
        used_epoch_w = 0.0_f32;
    }
    if content_w - (used_epoch_w + used_status_w + self_iter_w + rej_w + 4.0_f32) < MIN_NAME_W {
        compact_status_dot = true;
        used_status_w = 15.0_f32;
    }

    let fixed_badges_w = used_status_w + used_epoch_w + self_iter_w + rej_w + 4.0_f32;
    let counter_galley = if person.turn > 0 {
        let g = WidgetText::from(
            RichText::new(format!("{}t", person.turn))
                .monospace()
                .size(10.5_f32)
                .color(p.muted),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let cw = g.size().x + 6.0_f32;
        (content_w - fixed_badges_w - cw >= 84.0_f32).then_some(g)
    } else if !person.deliveries.is_empty() {
        let n = person.deliveries.len();
        let verbose = if n == 1 {
            "1 folio".to_owned()
        } else {
            format!("{n} folios")
        };
        let vg = WidgetText::from(RichText::new(&verbose).monospace().size(10.5_f32).color(p.muted))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        if content_w - fixed_badges_w - (vg.size().x + 6.0_f32) >= 84.0_f32 {
            Some(vg)
        } else {
            let sg = WidgetText::from(
                RichText::new(format!("{n}f"))
                    .monospace()
                    .size(10.5_f32)
                    .color(p.muted),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            (content_w - fixed_badges_w - (sg.size().x + 6.0_f32) >= 84.0_f32).then_some(sg)
        }
    } else {
        None
    };

    let counter_w = counter_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 6.0_f32);
    let name_max_w = (content_w - counter_w - fixed_badges_w)
        .max(MIN_NAME_W.min(content_w - 18.0_f32).max(40.0_f32));
    let name_galley = WidgetText::from(
        RichText::new(&person.label)
            .size(if content_w < 175.0_f32 { 13.5_f32 } else { 15.0_f32 })
            .strong()
            .color(p.text),
    )
    .into_galley(ui, Some(TextWrapMode::Truncate), name_max_w, TextStyle::Body);
    let name_w = name_galley.size().x.min(name_max_w);

    let mut self_iter_rect: Option<Rect> = None;
    let mut rejection_pill_rect: Option<Rect> = None;
    let mut status_dot_rect: Option<(Rect, &'static str)> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0_f32;
        let (nr, _) = ui.allocate_exact_size(vec2(name_w, 18.0_f32), Sense::hover());
        ui.painter().galley(
            pos2(nr.left(), nr.center().y - name_galley.size().y * 0.5_f32),
            name_galley,
            p.text,
        );

        // Epoch mono badge (folded to footer when card is compact)
        if show_epoch_inline {
            paint_epoch_badge_galley(ui, epoch_galley, p);
        }

        // Optional `↻ N` Self-Iteration badge
        if let Some(iter_galley) = self_iter_galley {
            self_iter_rect = Some(paint_self_iter_badge_galley(
                ui,
                iter_galley,
                self_iter_tone,
                self_iter_fill,
                self_iter_ink,
                p,
                dark,
            ));
        }

        // Unified Live Status Pill OR crisp compact status dot when tight
        if compact_status_dot {
            let (dot_r, _) = ui.allocate_exact_size(vec2(10.0_f32, 18.0_f32), Sense::hover());
            let c = dot_r.center();
            let dot_col = p.ink(state_tone);
            if person.state.is_live() {
                ui.painter().circle_filled(c, 4.6_f32, dot_col.gamma_multiply(0.24_f32));
            }
            ui.painter().circle_filled(c, 3.0_f32, dot_col);
            status_dot_rect = Some((dot_r, person.state.label()));
        } else {
            paint_status_pill_galley(
                ui,
                person.state,
                status_galley,
                state_tone,
                status_fill,
                status_ink,
                p,
            );
        }

        // Coral consecutive-rejection streak pill right next to the status pill
        if let Some(galley) = rej_galley {
            let sz = galley.size();
            let (rect, _) = ui.allocate_exact_size(
                vec2(sz.x + 12.0_f32, (sz.y + 4.0_f32).max(17.0_f32)),
                Sense::hover(),
            );
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(9), rej_fill);
            painter.rect_stroke(
                rect,
                CornerRadius::same(9),
                Stroke::new(0.85_f32, widgets::dual_border(p, dark, CORAL_ISSUE)),
                StrokeKind::Inside,
            );
            painter.galley(
                pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
                galley,
                rej_ink,
            );
            rejection_pill_rect = Some(rect);
        }

        if let Some(galley) = counter_galley {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let sz = galley.size();
                let (r, _) = ui.allocate_exact_size(vec2(sz.x, 18.0_f32), Sense::hover());
                ui.painter().galley(pos2(r.left(), r.center().y - sz.y * 0.5_f32), galley, p.muted);
            });
        }
    });
    (self_iter_rect, rejection_pill_rect, !show_epoch_inline, status_dot_rect)
}

fn paint_persona_footer(
    ui: &mut Ui,
    person: &PersonaNow,
    folded_epoch: Option<u64>,
    content_w: f32,
    p: theme::Palette,
) {
    let out_n = person.outcomes.len();
    let del_n = person.deliveries.len();
    let counts = match (folded_epoch, out_n, del_n) {
        (Some(ep), 0, 0) => Some(format!("E{ep}")),
        (Some(ep), o, 0) => Some(format!("E{ep} · {o} out")),
        (Some(ep), 0, d) => Some(format!("E{ep} · {d} del")),
        (Some(ep), o, d) => Some(format!("E{ep} · {o}o/{d}d")),
        (None, 0, 0) => None,
        (None, o, 0) => Some(format!("{o} out")),
        (None, 0, d) => Some(format!("{d} del")),
        (None, o, d) => Some(format!("{o} out · {d} del")),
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

fn paint_epoch_badge_galley(ui: &mut Ui, galley: Arc<egui::Galley>, p: theme::Palette) {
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

fn paint_self_iter_badge_galley(
    ui: &mut Ui,
    galley: Arc<egui::Galley>,
    tone: Color32,
    fill: Color32,
    ink: Color32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let sz = galley.size();
    let (rect, _) = ui.allocate_exact_size(vec2(sz.x + 7.0_f32, 15.0_f32), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(0.8_f32, widgets::dual_border(p, dark, tone)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
    rect
}

fn paint_status_pill_galley(
    ui: &mut Ui,
    state: NowState,
    galley: Arc<egui::Galley>,
    tone: Color32,
    fill: Color32,
    ink: Color32,
    p: theme::Palette,
) {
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

fn paint_tool_pill(
    ui: &mut Ui,
    label: &str,
    max_w: f32,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let fill = widgets::dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let icon_zone = 13.0_f32;
    let text_max = (max_w.min(ui.available_width()) - icon_zone - 11.0_f32).max(40.0_f32);
    let galley = WidgetText::from(RichText::new(label).monospace().size(10.0_f32).color(ink))
        .into_galley(ui, Some(TextWrapMode::Truncate), text_max, TextStyle::Small);
    let sz = galley.size();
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
    rect
}

fn paint_phase_micro_chip(
    ui: &mut Ui,
    label: &str,
    max_w: f32,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let fill = widgets::dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let text_max = (max_w.min(ui.available_width()) - 12.0_f32).max(36.0_f32);
    let galley = WidgetText::from(RichText::new(label).monospace().size(9.5_f32).strong().color(ink))
        .into_galley(ui, Some(TextWrapMode::Truncate), text_max, TextStyle::Small);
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
    rect
}

#[allow(clippy::too_many_arguments)]
fn paint_works_column<'a>(
    ui: &mut Ui,
    view: &View<'a>,
    works: &[&'a WorkNode],
    col_rect: Rect,
    active_lit: &LitSet,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    work_rects: &mut BTreeMap<&'a str, Rect>,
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
            for &work in works {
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
                    actions,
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
                        work_rects.insert(work.id.as_str(), anchor_rect);
                    }
                }
            }
            let content_h = (ui.cursor().min.y - start_y).max(0.0_f32);
            if can_center {
                let _ = design::update_layout_height_bounded(ui.ctx(), height_key, content_h);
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
    active_lit: &LitSet,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let model = view.model;
    let selected = matches!(focus, Focus::Work(id) if id == &work.id);
    let hovered = matches!(hovered_node, Some(Node::Work(id)) if id == &work.id);
    let is_lit = active_lit.has_work(&work.id);
    let alpha = lit_opacity(dark, is_lit, active_lit.is_empty(), has_focus);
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
        let inner_margin = if card_w < 204.0_f32 {
            Margin::symmetric(10, 9)
        } else {
            Margin::symmetric(13, 11)
        };
        let inner_w = (card_w - f32::from(inner_margin.left + inner_margin.right) - 2.0_f32).max(60.0_f32);
        let corner = CornerRadius::same(12);
        let aura_slot = (selected || work_live).then(|| ui.painter().add(Shape::Noop));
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
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0_f32;

                // Clickable top zone: status pill + optional consensus pill + counts + wrapped Work title
                let mut agree_pill_rect: Option<Rect> = None;
                let header_resp = ui
                    .vertical(|ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 5.0_f32;

                        let (phase_label, phase_tone) = if work_live {
                            ("LIVE", TEAL)
                        } else if work.is_open() {
                            ("OPEN", theme::GREEN)
                        } else {
                            ("DISSOLVED", p.muted)
                        };
                        let members_n = work.members.len();
                        let deliveries_n = work.deliveries.len();
                        let wide_threshold = if work.agreements.is_empty() {
                            265.0_f32
                        } else {
                            360.0_f32
                        };
                        let counts_text = if inner_w >= wide_threshold {
                            let p_word = if members_n == 1 { "persona" } else { "personas" };
                            let d_word = if deliveries_n == 1 { "delivery" } else { "deliveries" };
                            format!("{members_n} {p_word} · {deliveries_n} {d_word}")
                        } else {
                            format!("{members_n}p · {deliveries_n}d")
                        };

                        // Row 1: LIVE / OPEN / DISSOLVED mono pill + right counts (wrap agreements pill below when col2 < 210px)
                        let wrap_agreements = !work.agreements.is_empty() && card_w < 210.0_f32;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            paint_work_phase_pill(ui, phase_label, phase_tone, work_live, time, p, dark);

                            if !work.agreements.is_empty() && !wrap_agreements {
                                agree_pill_rect = Some(paint_work_agreements_pill(ui, work, p, dark));
                            }

                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&counts_text)
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            });
                        });
                        if wrap_agreements {
                            ui.horizontal_wrapped(|ui| {
                                agree_pill_rect = Some(paint_work_agreements_pill(ui, work, p, dark));
                            });
                        }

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

                let allow_tooltips = tooltips_allowed(ui, view);
                let pointer_on_agree = agree_pill_rect.is_some_and(|r| ui.rect_contains_pointer(r));
                let header_resp = if allow_tooltips && !pointer_on_agree && !work.need.trim().is_empty() {
                    header_resp.on_hover_text(clip(&work.need, 360))
                } else {
                    header_resp
                };
                let mut agree_acted = false;
                let mut agree_hovered = false;
                if let Some(pill_rect) = agree_pill_rect {
                    let aresp = ui
                        .interact(
                            pill_rect,
                            ui.id().with(("work-agreements-pill", &work.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let aresp = if aresp.hovered() {
                        agree_hovered = true;
                        if allow_tooltips {
                            aresp.on_hover_text(format_work_agreements_tooltip(work))
                        } else {
                            aresp
                        }
                    } else {
                        aresp
                    };
                    if aresp.clicked() {
                        *focus = Focus::Work(work.id.clone());
                        actions.push(Action::OpenTool(Tool::Agreements));
                        agree_acted = true;
                    }
                }
                if header_resp.hovered() || agree_hovered {
                    work_hovered = true;
                }
                if !agree_acted && header_resp.clicked() {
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
                                    work.outcomes_active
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
                        let extra = work.outcomes.len().saturating_sub(MAX_OUTCOME_ROWS);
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

        if let Some(slot) = aura_slot {
            let aura_tone = if selected { p.accent } else { TEAL };
            paint_card_concentric_aura(
                ui.painter(),
                slot,
                card_rect,
                12,
                aura_tone,
                dark,
                if selected { 1.0_f32 } else { 0.80_f32 },
            );
        }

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
                p.ink_on(TEAL, fill).gamma_multiply(0.32_f32 + 0.48_f32 * breath),
            );
        } else {
            design::specimen_card_chrome(
                ui.painter(),
                card_rect,
                12.0_f32,
                selected.then_some(p.accent),
                p,
                dark,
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
            *next_hovered = Some(Node::Work(work.id.clone()));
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

fn paint_work_agreements_pill(
    ui: &mut Ui,
    work: &WorkNode,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let has_active_current = work.agreements.iter().any(|a| a.is_active());
    let mut count = 0usize;
    let mut any_dissent = false;
    let mut all_endorsed = true;
    let mut total_endorsed = 0usize;
    let mut total_participants = 0usize;
    for a in &work.agreements {
        let in_cohort = if has_active_current {
            a.is_active()
        } else {
            !a.is_withdrawn()
        };
        if !in_cohort {
            continue;
        }
        count += 1;
        if a.dissented > 0 {
            any_dissent = true;
        }
        if !a.has_consensus() {
            all_endorsed = false;
        }
        total_endorsed += a.endorsed;
        total_participants += a.participants;
    }

    let (label, tone) = if count == 0 {
        (format!("{} withdrawn", work.agreements.len()), p.muted)
    } else if any_dissent {
        ("! dissent".to_owned(), CORAL_ISSUE)
    } else if all_endorsed {
        (format!("✓ {count} agreed"), theme::GREEN)
    } else if total_participants > 0 {
        (
            format!("{count} agree · {total_endorsed}/{total_participants}"),
            INDIGO_CONSENSUS,
        )
    } else if total_endorsed > 0 {
        (format!("{count} agree · {total_endorsed}"), INDIGO_CONSENSUS)
    } else {
        (format!("{count} agree"), INDIGO_CONSENSUS)
    };

    let galley = WidgetText::from(RichText::new(label).monospace().size(9.5_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let (rect, _) = ui.allocate_exact_size(
        vec2(sz.x + 12.0_f32, (sz.y + 4.0_f32).max(17.0_f32)),
        Sense::hover(),
    );
    let hovered = ui.rect_contains_pointer(rect);
    let base_fill = widgets::dual_wash(p, dark, tone);
    let fill = if hovered {
        base_fill.lerp_to_gamma(tone, if dark { 0.14_f32 } else { 0.08_f32 })
    } else {
        base_fill
    };
    let ink = p.ink_on(tone, fill);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(
            if hovered { 1.0_f32 } else { 0.8_f32 },
            ink.gamma_multiply(if hovered { 0.72_f32 } else { 0.42_f32 }),
        ),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
    rect
}

fn format_work_agreements_tooltip(work: &WorkNode) -> String {
    let total = work.agreements.len();
    let withdrawn = work.agreements.iter().filter(|a| a.is_withdrawn()).count();
    let active = total.saturating_sub(withdrawn);
    let mut lines = Vec::with_capacity(total.min(6) + 2);
    let header = if withdrawn == 0 {
        let noun = if total == 1 { "agreement" } else { "agreements" };
        format!("{total} {noun}")
    } else if active == 0 {
        format!("{withdrawn} withdrawn")
    } else {
        format!("{active} active · {withdrawn} withdrawn")
    };
    lines.push(header);
    for a in work
        .agreements
        .iter()
        .filter(|a| !a.is_withdrawn())
        .chain(work.agreements.iter().filter(|a| a.is_withdrawn()))
        .take(6)
    {
        let title = if a.title.trim().is_empty() {
            a.reference.as_str()
        } else {
            a.title.as_str()
        };
        let mut counts = if a.is_withdrawn() {
            format!("(withdrawn · {} withdrew)", a.withdrew)
        } else {
            let mut c = if a.participants > 0 {
                format!("{}/{} endorsed", a.endorsed, a.participants)
            } else {
                format!("{} endorsed", a.endorsed)
            };
            if a.dissented > 0 {
                c.push_str(&format!(" · {} dissented", a.dissented));
            }
            if a.withdrew > 0 {
                c.push_str(&format!(" · {} withdrew", a.withdrew));
            }
            c
        };
        if !a.current_brief {
            counts.push_str(" · prior brief");
        }
        lines.push(format!("· {}: {counts}", clip(title, 54)));
    }
    if total > 6 {
        lines.push(format!("+{} more", total - 6));
    }
    lines.push("Click to open Work → Agreements".to_owned());
    lines.join("\n")
}

#[allow(clippy::too_many_arguments)]
fn paint_outcome_row(
    ui: &mut Ui,
    view: &View,
    outcome: &OutcomeNode,
    width: f32,
    active_lit: &LitSet,
    time: f64,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let selected = matches!(focus, Focus::Outcome(r) if r == &outcome.reference);
    let outcome_lit = !active_lit.is_empty() && active_lit.has_outcome(&outcome.reference);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0_f32), Sense::click());
    let hovered = resp.hovered();

    let owner_col = if outcome.owner.is_empty() {
        p.muted
    } else {
        view.color(&outcome.owner)
    };
    let owner_persona = (!outcome.owner.is_empty()).then(|| view.model.persona(&outcome.owner)).flatten();
    let owner_live = owner_persona.is_some_and(|person| person.state.is_live());
    let (glyph, glyph_tone, state_tag) = outcome_state_visual(outcome, owner_live, p);
    let is_withdrawn = state_tag.is_some();
    let actively_advancing = !is_withdrawn
        && owner_live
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
        p.panel.lerp_to_gamma(p.hover, 0.80_f32)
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
    painter.circle_filled(
        dot_c,
        3.0_f32,
        if is_withdrawn { p.muted } else { owner_ink },
    );

    // State glyph
    painter.text(
        pos2(rect.left() + 18.0_f32, rect.center().y),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(10.0_f32),
        p.ink_on(glyph_tone, bg_for_contrast),
    );

    // Optional right-aligned muted state label (e.g. "withdrawn")
    let tag_galley = state_tag.map(|tag| {
        WidgetText::from(RichText::new(tag).monospace().size(9.5_f32).color(p.muted))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    });
    let tag_reserve = tag_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 8.0_f32);

    // Crisp single-line truncated outcome title
    let text_x = rect.left() + 27.0_f32;
    let text_max_w = (rect.right() - text_x - 5.0_f32 - tag_reserve).max(30.0_f32);
    let label_col = if is_withdrawn && !(selected || hovered) {
        p.muted
    } else if selected || hovered || outcome_lit {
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
    if let Some(tg) = tag_galley {
        let tsz = tg.size();
        if rect.right() - 5.0_f32 - tsz.x >= text_x + 24.0_f32 {
            painter.galley(
                pos2(rect.right() - 5.0_f32 - tsz.x, rect.center().y - tsz.y * 0.5_f32),
                tg,
                p.muted,
            );
        }
    }

    // Rich hover tooltip (built lazily on hover — zero allocations when idle)
    let allow_tooltips = tooltips_allowed(ui, view);
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let resp = if hovered {
        *next_hovered = Some(Node::Outcome(outcome.reference.clone()));
        if allow_tooltips {
            let owner_name = if outcome.owner.is_empty() {
                "Unassigned"
            } else {
                view.model.label(&outcome.owner)
            };
            let state_clean = if is_withdrawn {
                "withdrawn".to_owned()
            } else if outcome.state == "claimed_complete" {
                "complete".to_owned()
            } else {
                outcome.state.replace('_', " ")
            };
            let rem_n = outcome.remaining.len();
            let mut tip = format!("{owner_name} · {state_clean}");
            if !outcome.description.trim().is_empty() {
                tip.push('\n');
                tip.push_str(&clip(&outcome.description, 260));
            }
            if !is_withdrawn && rem_n > 0 {
                tip.push_str(&format!("\nRemaining: {rem_n}"));
                if let Some(first) = outcome.remaining.first() {
                    tip.push_str(&format!(" — {}", clip(first, 110)));
                }
            }
            resp.on_hover_text(tip)
        } else {
            resp
        }
    } else {
        resp
    };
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
) -> (&'static str, Color32, Option<&'static str>) {
    let st = outcome.state.as_str();
    let own = outcome.ownership_state.as_str();
    if outcome_is_withdrawn(outcome) {
        ("·", p.muted, Some("withdrawn"))
    } else if matches!(st, "complete" | "claimed_complete" | "achieved" | "done")
        || own == "claimed_complete"
    {
        ("●", theme::GREEN, None)
    } else if matches!(st, "partial" | "in_progress" | "active" | "working")
        || matches!(own, "ready_owner" | "waiting_owner")
    {
        ("◐", if owner_live { TEAL } else { p.amber }, None)
    } else {
        ("○", p.muted, None)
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
                        RichText::new(format!("✓ {} checked", work.deliveries_verified))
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

fn ensure_delivery_list_cache(
    state: &mut State,
    view: &View,
    focus: &Focus,
) -> (usize, usize, usize, usize, Arc<Vec<usize>>) {
    let rec_gen = view.model.records_generation;
    if let Some(cache) = &state.delivery_cache {
        if cache.records_generation == rec_gen
            && cache.scope_work.as_deref() == view.scope_work
            && cache.delivery_filter == state.delivery_filter
            && cache.focus == *focus
        {
            return (
                cache.total,
                cache.verified,
                cache.issues,
                cache.unreviewed,
                Arc::clone(&cache.ordered_indices),
            );
        }
    }

    let focus_target = match focus {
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

    let mut total = 0usize;
    let mut verified = 0usize;
    let mut issues = 0usize;
    let mut unreviewed = 0usize;
    let mut items: Vec<(u8, usize)> = Vec::new();
    let needs_sort = !matches!(focus_target, DeliveryFocusTarget::None);

    for (idx, d) in view.model.deliveries.iter().enumerate() {
        if let Some(wid) = view.scope_work {
            if d.work != wid {
                continue;
            }
        }
        total += 1;
        let is_ver = delivery_is_verified(d);
        let has_iss = delivery_has_issue(d);
        let is_unrev = delivery_is_unreviewed(d);
        if is_ver {
            verified += 1;
        }
        if has_iss {
            issues += 1;
        }
        if is_unrev {
            unreviewed += 1;
        }
        let matches_filter = match state.delivery_filter {
            DeliveryFilter::All => true,
            DeliveryFilter::Verified => is_ver,
            DeliveryFilter::Issues => has_iss,
            DeliveryFilter::Unreviewed => is_unrev,
        };
        if matches_filter {
            let prio = if needs_sort {
                delivery_focus_priority(d, &focus_target)
            } else {
                0
            };
            items.push((prio, idx));
        }
    }

    if needs_sort {
        items.sort_by_key(|&(prio, idx)| (prio, idx));
    }
    let ordered_indices = Arc::new(items.into_iter().map(|(_, idx)| idx).collect::<Vec<usize>>());

    state.delivery_cache = Some(DeliveryListCache {
        records_generation: rec_gen,
        scope_work: view.scope_work.map(str::to_owned),
        delivery_filter: state.delivery_filter,
        focus: focus.clone(),
        total,
        verified,
        issues,
        unreviewed,
        ordered_indices: Arc::clone(&ordered_indices),
    });
    (total, verified, issues, unreviewed, ordered_indices)
}

#[allow(clippy::too_many_arguments)]
fn paint_delivery_filters(
    ui: &mut Ui,
    total_n: usize,
    verified_n: usize,
    issues_n: usize,
    unrev_n: usize,
    col_w: f32,
    allow_tooltips: bool,
    state: &mut State,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let avail_w = col_w.min(ui.available_width());
    let shape_pill = |ui: &Ui, lbl: &str| {
        WidgetText::from(RichText::new(lbl).size(10.5_f32).strong())
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    };

    let shape_compact = |ui: &Ui| {
        let unrev_lbl = if unrev_n > 0 {
            format!("Review {unrev_n}")
        } else {
            "Review".to_owned()
        };
        [
            shape_pill(ui, &format!("All {total_n}")),
            shape_pill(ui, &format!("✓ {verified_n}")),
            shape_pill(ui, &format!("! {issues_n}")),
            shape_pill(ui, &unrev_lbl),
        ]
    };

    let galleys = if col_w < 330.0_f32 {
        shape_compact(ui)
    } else {
        let verbose_labels = [
            format!("All ({total_n})"),
            if verified_n > 0 {
                format!("✓ Checked ({verified_n})")
            } else {
                "✓ Checked".into()
            },
            if issues_n > 0 {
                format!("! Issues ({issues_n})")
            } else {
                "! Issues".into()
            },
            if unrev_n > 0 {
                format!("Review ({unrev_n})")
            } else {
                "Review".into()
            },
        ];
        let verbose_galleys = [
            shape_pill(ui, &verbose_labels[0]),
            shape_pill(ui, &verbose_labels[1]),
            shape_pill(ui, &verbose_labels[2]),
            shape_pill(ui, &verbose_labels[3]),
        ];
        let verbose_total_w: f32 = verbose_galleys
            .iter()
            .map(|g| g.size().x + 9.0_f32)
            .sum::<f32>()
            + 12.0_f32;
        if verbose_total_w > avail_w - 2.0_f32 {
            shape_compact(ui)
        } else {
            verbose_galleys
        }
    };

    let [g_all, g_ver, g_iss, g_unrev] = galleys;
    let filters = [
        (DeliveryFilter::All, g_all, p.muted, "All deliveries"),
        (DeliveryFilter::Verified, g_ver, theme::GREEN, "Checks passed"),
        (DeliveryFilter::Issues, g_iss, CORAL_ISSUE, "Check issues"),
        (DeliveryFilter::Unreviewed, g_unrev, p.amber, "Awaiting operator review"),
    ];

    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 20.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0_f32, 4.0_f32);
            for (kind, galley, tone, tip) in filters {
                if paint_filter_pill_galley(
                    ui,
                    galley,
                    tip,
                    tone,
                    state.delivery_filter == kind,
                    allow_tooltips,
                    p,
                    dark,
                ) {
                    if state.delivery_filter != kind {
                        state.delivery_filter = kind;
                        changed = true;
                    }
                }
            }
        });
    });
    changed
}

#[allow(clippy::too_many_arguments)]
fn paint_deliveries_column<'a>(
    ui: &mut Ui,
    view: &View<'a>,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    scoped_persona_count: usize,
    col_rect: Rect,
    state: &mut State,
    active_lit: &LitSet,
    has_focus: bool,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    delivery_rects: &mut Vec<(&'a str, &'a str, &'a str, Rect)>,
    p: theme::Palette,
    dark: bool,
) {
    let card_w = (col_rect.width() - 8.0_f32).max(80.0_f32);
    ui.spacing_mut().item_spacing.y = 6.0_f32;

    let (total_n, verified_n, issues_n, unrev_n, mut ordered_indices) =
        ensure_delivery_list_cache(state, view, focus);

    let allow_tooltips = tooltips_allowed(ui, view);
    // Inline filter bar (shown when scoped deliveries > 5 or an explicit filter is active)
    let show_filters = total_n > 5 || state.delivery_filter != DeliveryFilter::All;
    if show_filters
        && paint_delivery_filters(
            ui,
            total_n,
            verified_n,
            issues_n,
            unrev_n,
            col_rect.width(),
            allow_tooltips,
            state,
            p,
            dark,
        )
    {
        ordered_indices = ensure_delivery_list_cache(state, view, focus).4;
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
    if total_n > 0 && scoped_persona_count > 1 {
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

    let list_viewport = Rect::from_min_max(
        pos2(col_rect.left(), ui.cursor().min.y),
        pos2(col_rect.right(), col_rect.bottom().max(ui.cursor().min.y + 20.0_f32)),
    );

    if ordered_indices.is_empty() {
        ui.add_space(10.0_f32);
        let msg = if total_n == 0 {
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

    let hovered_node = state.hovered.as_ref();
    let card_metrics = DeliveryCardMetrics::compute(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0_f32;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("stage-deliveries")
            .auto_shrink([false, false]);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0_f32);
        }
        scroll.show_rows(ui, card_metrics.card_h, ordered_indices.len(), |ui, row_range| {
            ui.set_min_width(card_w);
            let start = row_range.start.min(ordered_indices.len());
            let end = row_range.end.min(ordered_indices.len()).max(start);
            for &del_idx in &ordered_indices[start..end] {
                let Some(d) = view.model.deliveries.get(del_idx) else {
                    continue;
                };
                let card_rect = paint_delivery_card(
                    ui,
                    view,
                    ledger,
                    delta_service,
                    delta_view,
                    d,
                    card_w,
                    card_metrics,
                    active_lit,
                    has_focus,
                    hovered_node,
                    focus,
                    next_hovered,
                    p,
                    dark,
                );
                let cy = card_rect.center().y;
                if cy >= list_viewport.top() && cy <= list_viewport.bottom() {
                    delivery_rects.push((
                        d.reference.as_str(),
                        d.work.as_str(),
                        d.owner.as_str(),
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

#[allow(clippy::too_many_arguments)]
fn paint_filter_pill_galley(
    ui: &mut Ui,
    galley: Arc<egui::Galley>,
    tip: &str,
    tone: Color32,
    selected: bool,
    allow_tooltips: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let fill = if selected {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        p.field
    };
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
    stage_hover_text(
        resp.on_hover_cursor(CursorIcon::PointingHand),
        allow_tooltips,
        tip,
    )
    .clicked()
}

#[allow(clippy::too_many_arguments)]
fn paint_delivery_card(
    ui: &mut Ui,
    view: &View,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    d: &DeliveryNode,
    card_w: f32,
    metrics: DeliveryCardMetrics,
    active_lit: &LitSet,
    has_focus: bool,
    hovered_node: Option<&Node>,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let selected = matches!(focus, Focus::Delivery(r) if r == &d.reference);
    let hovered = matches!(hovered_node, Some(Node::Delivery(r)) if r == &d.reference);
    let is_lit = active_lit.has_delivery(&d.reference);
    let alpha = lit_opacity(dark, is_lit, active_lit.is_empty(), has_focus);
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

            design::specimen_card_chrome(
                painter,
                rect,
                9.0_f32,
                selected.then_some(owner_col),
                p,
                dark,
            );
            if let Some(ring) = elevated_ring {
                painter.rect_stroke(rect, corner, ring, StrokeKind::Inside);
            }
        }

        let inner_rect = Rect::from_min_max(
            pos2(rect.left() + 11.0_f32, rect.top() + 7.0_f32),
            pos2((rect.right() - 11.0_f32).max(rect.left() + 12.0_f32), rect.bottom() - 7.0_f32),
        );
        let inner_w = inner_rect.width().max(56.0_f32);

        // Row 1: Owner dot + owner name · check/scope & peer review badges | right review stamp / time
        let header_rect = Rect::from_min_size(inner_rect.min, vec2(inner_w, metrics.header_h));
        let peer_pill_rect =
            paint_delivery_header(ui, view, d, header_rect, owner_col, fill, p, dark);

        // Right-pinned 72×60px visual delta thumbnail OR Format Specimen Well when width >= 215px
        let show_right_well = inner_w >= 215.0_f32;
        let matched_rev = if show_right_well {
            match_delivery_revision(d, ledger)
        } else {
            None
        };
        let thumb_w = 72.0_f32;
        let thumb_gap = 8.0_f32;
        let left_w = if show_right_well {
            (inner_w - thumb_w - thumb_gap).max(120.0_f32)
        } else {
            inner_w
        };

        // Row 2: Crisp 2-line wrapped Delivery Title (height scaled to active text line height)
        let title_rect = Rect::from_min_size(
            pos2(inner_rect.left(), inner_rect.top() + metrics.header_h + 3.0_f32),
            vec2(left_w, metrics.title_h),
        );
        let title_clip = title_rect.intersect(ui.clip_rect());
        if title_clip.is_positive() {
            let budget = (((left_w / 7.1_f32).floor() as usize).clamp(16, 64)) * 2;
            let title_galley = WidgetText::from(
                RichText::new(clip(&d.title, budget))
                    .size(12.5_f32)
                    .color(p.text),
            )
            .into_galley(ui, Some(TextWrapMode::Wrap), left_w, TextStyle::Body);
            ui.painter()
                .with_clip_rect(title_clip)
                .galley(title_rect.min, title_galley, p.text);
        }

        // Row 3: Bottom-pinned artifact format pills (up to 4 unique) + right-aligned file count
        let footer_rect = Rect::from_min_size(
            pos2(inner_rect.left(), inner_rect.bottom() - metrics.footer_h),
            vec2(left_w, metrics.footer_h),
        );
        paint_delivery_artifacts_row(ui, d, footer_rect, p, dark);

        // Paint right-pinned 72×60px visual delta thumbnail well (with 2px semantic delta bar) OR Format Specimen Well
        let mut thumb_hit: Option<(Rect, u64, &FileRevision, Option<Arc<DeltaResult>>)> = None;
        if show_right_well {
            let body_top = inner_rect.top() + metrics.header_h + 4.0_f32;
            let body_h = (inner_rect.bottom() - body_top).max(24.0_f32);
            let thumb_h = 60.0_f32.min(body_h);
            let thumb_rect = Rect::from_min_size(
                pos2(
                    inner_rect.right() - thumb_w,
                    body_top + ((body_h - thumb_h) * 0.5_f32).max(0.0_f32),
                ),
                vec2(thumb_w, thumb_h),
            );
            if let Some(rev) = matched_rev {
                let delta = delta_service.get_or_request(rev.delta_key(), Priority::Visible);
                delta_ui::paint_delta_mini_thumb(
                    ui,
                    thumb_rect,
                    rev,
                    delta.as_deref(),
                    delta_service,
                    owner_col,
                    p,
                    dark,
                );

                // Tiny `Δ` corner chip (top-right inside thumbnail well, clear of bottom-right diff pill)
                let chip_rect = Rect::from_min_size(
                    pos2(thumb_rect.right() - 16.0_f32, thumb_rect.top() + 3.0_f32),
                    vec2(13.0_f32, 13.0_f32),
                );
                let chip_bg = if dark {
                    Color32::from_rgba_unmultiplied(23, 25, 28, 224)
                } else {
                    Color32::from_rgba_unmultiplied(253, 252, 248, 232)
                };
                let chip_ink = p.ink_on(owner_col, chip_bg);
                let painter = ui.painter().with_clip_rect(thumb_rect);
                painter.rect_filled(chip_rect, CornerRadius::same(3), chip_bg);
                painter.rect_stroke(
                    chip_rect,
                    CornerRadius::same(3),
                    Stroke::new(0.7_f32, chip_ink.gamma_multiply(0.55_f32)),
                    StrokeKind::Inside,
                );
                painter.text(
                    chip_rect.center(),
                    Align2::CENTER_CENTER,
                    "Δ",
                    FontId::monospace(8.5_f32),
                    chip_ink,
                );

                // Subtle 2px semantic delta bar along the bottom edge of matched thumbnail well
                paint_delivery_delta_bar(&painter, thumb_rect, rev, delta.as_deref(), p);

                if ui.rect_contains_pointer(thumb_rect) {
                    ui.painter().rect_stroke(
                        thumb_rect,
                        CornerRadius::same(4),
                        Stroke::new(1.25_f32, p.ink_on(owner_col, fill)),
                        StrokeKind::Inside,
                    );
                }

                thumb_hit = Some((thumb_rect, rev.id, rev, delta));
            } else {
                paint_format_specimen_well(ui.painter(), thumb_rect, d, owner_col, p, dark);
            }
        }

        // Register parent card FIRST, then child widgets AFTER so child pills/thumbnails hit-test cleanly on top
        let resp = ui
            .interact(rect, ui.id().with(("del-card", &d.reference)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);

        let allow_tooltips = tooltips_allowed(ui, view);
        let mut peer_clicked = false;
        let mut peer_hovered = false;
        if let Some(pill_rect) = peer_pill_rect {
            let presp = ui
                .interact(
                    pill_rect,
                    ui.id().with(("del-card-peer", &d.reference)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let presp = if presp.hovered() {
                peer_hovered = true;
                if allow_tooltips {
                    presp.on_hover_text(format_delivery_peer_tooltip(d))
                } else {
                    presp
                }
            } else {
                presp
            };
            if presp.clicked() {
                peer_clicked = true;
            }
        }

        let mut thumb_acted = false;
        let mut thumb_hovered = false;
        if let Some((thumb_rect, rev_id, rev, delta)) = thumb_hit {
            let tresp = ui
                .interact(
                    thumb_rect,
                    ui.id().with(("del-card-thumb", &d.reference, rev_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let tresp = if tresp.hovered() {
                thumb_hovered = true;
                if allow_tooltips {
                    let headline = revision_headline(rev, delta.as_deref());
                    let tip = format!(
                        "{} · {}\n{}\nClick to inspect delivery · Double-click to expand diff",
                        rev.short_name(),
                        rev.rev_badge(),
                        headline,
                    );
                    tresp.on_hover_text(tip)
                } else {
                    tresp
                }
            } else {
                tresp
            };
            if tresp.double_clicked() {
                *focus = Focus::Delivery(d.reference.clone());
                let owner_opt = (!d.owner.is_empty()).then(|| d.owner.clone());
                delta_view.open_revision(rev_id, owner_opt, true);
                thumb_acted = true;
            } else if tresp.clicked() {
                *focus = Focus::Delivery(d.reference.clone());
                delta_view.selected_rev_id = Some(rev_id);
                delta_view.follow_live = false;
                thumb_acted = true;
            }
        }

        if resp.hovered() || thumb_hovered || peer_hovered {
            *next_hovered = Some(Node::Delivery(d.reference.clone()));
        }
        if !thumb_acted && (resp.clicked() || peer_clicked) {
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
) -> Option<Rect> {
    let header_clip = header_rect.intersect(ui.clip_rect());
    if !header_clip.is_positive() {
        return None;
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

    let has_peer_review = d.peer_supported > 0 || d.peer_concern > 0 || d.peer_inconclusive > 0;
    let peer_prepared = has_peer_review.then(|| {
        let (txt, tone) = if d.peer_concern > 0 {
            (format!("! {} peer", d.peer_concern), p.amber)
        } else if d.peer_supported > 0 {
            (format!("✓ {} peer", d.peer_supported), TEAL)
        } else {
            (format!("? {} peer", d.peer_inconclusive), p.muted)
        };
        let fill = if tone == p.muted {
            p.field
        } else {
            widgets::dual_wash(p, dark, tone)
        };
        let ink = p.ink_on(tone, fill);
        let galley = WidgetText::from(RichText::new(txt).monospace().size(9.5_f32).color(ink))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let pill_w = galley.size().x + 11.0_f32;
        (galley, pill_w, fill, ink, tone)
    });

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
    let peer_w = peer_prepared.as_ref().map_or(0.0_f32, |(_, pw, _, _, _)| pw + 5.0_f32);

    let (show_badge, show_peer) = match (badge_prepared.is_some(), peer_prepared.is_some()) {
        (true, true) => {
            if inner_w - stamp_w - badge_w - peer_w - 17.0_f32 >= 36.0_f32 {
                (true, true)
            } else if badge_tone == p.muted && inner_w - stamp_w - peer_w - 17.0_f32 >= 32.0_f32 {
                (false, true)
            } else if inner_w - stamp_w - badge_w - 17.0_f32 >= 32.0_f32 {
                (true, false)
            } else {
                (false, inner_w - stamp_w - peer_w - 17.0_f32 >= 32.0_f32)
            }
        }
        (true, false) => (inner_w - stamp_w - badge_w - 17.0_f32 >= 32.0_f32, false),
        (false, true) => (false, inner_w - stamp_w - peer_w - 17.0_f32 >= 32.0_f32),
        (false, false) => (false, false),
    };
    let used_badge_w = if show_badge { badge_w } else { 0.0_f32 };
    let used_peer_w = if show_peer { peer_w } else { 0.0_f32 };
    let owner_max_w = (inner_w - stamp_w - used_badge_w - used_peer_w - 17.0_f32).max(28.0_f32);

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
            let max_right = header_rect.right() - stamp_w - used_peer_w;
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
                x += pill_w + 5.0_f32;
            }
        }
    }

    let mut peer_pill_rect = None;
    if show_peer {
        if let Some((galley, pill_w, fill, ink, tone)) = peer_prepared {
            let max_right = header_rect.right() - stamp_w;
            if x + pill_w <= max_right + 1.0_f32 {
                let psz = galley.size();
                let pill_h = (psz.y + 4.0_f32).clamp(17.0_f32, header_rect.height() - 2.0_f32);
                let pill_rect =
                    Rect::from_min_size(pos2(x, cy - pill_h * 0.5_f32), vec2(pill_w, pill_h));
                painter.rect_filled(pill_rect, CornerRadius::same(9), fill);
                painter.rect_stroke(
                    pill_rect,
                    CornerRadius::same(9),
                    Stroke::new(
                        0.75_f32,
                        ink.gamma_multiply(if tone == p.muted { 0.25_f32 } else { 0.36_f32 }),
                    ),
                    StrokeKind::Inside,
                );
                painter.galley(
                    pos2(
                        pill_rect.center().x - psz.x * 0.5_f32,
                        pill_rect.center().y - psz.y * 0.5_f32,
                    ),
                    galley,
                    ink,
                );
                peer_pill_rect = Some(pill_rect.intersect(header_clip)).filter(|r| r.is_positive());
            }
        }
    }

    if let Some(galley) = stamp_galley {
        let sz = galley.size();
        painter.galley(pos2(header_rect.right() - sz.x, cy - sz.y * 0.5_f32), galley, stamp_col);
    }

    peer_pill_rect
}

fn format_delivery_peer_tooltip(d: &DeliveryNode) -> String {
    let total = d.peer_supported + d.peer_concern + d.peer_inconclusive;
    let noun = if total == 1 { "peer review" } else { "peer reviews" };
    format!(
        "{total} {noun}\n{} supported · {} concern · {} inconclusive",
        d.peer_supported, d.peer_concern, d.peer_inconclusive,
    )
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

fn persona_initial(name: &str) -> Option<char> {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
}

fn paint_right_arrowhead(
    painter: &egui::Painter,
    tip: Pos2,
    length: f32,
    half_height: f32,
    color: Color32,
) {
    let pts = vec![
        tip,
        pos2(tip.x - length, tip.y - half_height),
        pos2(tip.x - length, tip.y + half_height),
    ];
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

#[allow(clippy::too_many_arguments)]
fn paint_self_iteration_loops(
    painter: &egui::Painter,
    view: &View,
    layout: &LayoutMetrics,
    persona_order: &[(&str, Rect)],
    active_lit: &LitSet,
    time: f64,
    animating: bool,
    p: theme::Palette,
    dark: bool,
) {
    for &(pid, rect) in persona_order {
        let flow_p = view.flow.persona(pid);
        let streak = flow_p.map_or(0, |fp| fp.self_iteration_streak);
        let is_self_loop = flow_p
            .and_then(|fp| fp.last_passed_to.as_ref())
            .is_some_and(|t| matches!(t, RelayTarget::SelfLoop { .. }));
        if !(streak >= 2 || is_self_loop) {
            continue;
        }

        let cy = rect.center().y;
        let x = rect.left();
        // Tuck 15px left of `card.left()`, cleanly inside the wider left-gutter peer arcs.
        let loop_depth = 15.0_f32.min((x - layout.gutter_x0 - 2.0_f32).max(9.0_f32));
        let ctrl_dx = loop_depth * 1.333_f32;
        let p0 = pos2(x, cy - 9.0_f32);
        let p3 = pos2(x, cy + 9.0_f32);
        let ctrl = [
            p0,
            pos2(x - ctrl_dx, cy - 11.5_f32),
            pos2(x - ctrl_dx, cy + 11.5_f32),
            p3,
        ];

        let is_live = view.model.persona(pid).is_some_and(|pr| pr.state.is_live());
        let is_lit = active_lit.is_empty() || active_lit.has_persona(pid);
        let base_col = if is_live {
            p.amber.lerp_to_gamma(p.ink(TEAL), 0.35_f32)
        } else {
            p.amber
        };
        let alpha = if !is_lit {
            if dark { 0.16_f32 } else { 0.24_f32 }
        } else if is_live {
            0.90_f32
        } else if dark {
            0.74_f32
        } else {
            0.82_f32
        };
        let loop_col = p.ink(base_col).gamma_multiply(alpha);

        if is_live && is_lit {
            paint_bezier_solid(
                painter,
                ctrl,
                Stroke::new(3.6_f32, loop_col.gamma_multiply(0.18_f32)),
                16,
            );
        }
        paint_bezier_solid(painter, ctrl, Stroke::new(1.35_f32, loop_col), 16);
        painter.circle_filled(p0, 1.8_f32, loop_col);
        paint_right_arrowhead(
            painter,
            pos2(p3.x - 0.5_f32, p3.y),
            4.5_f32,
            2.1_f32,
            loop_col,
        );

        // Orbiting dot ONLY when `animating && is_live`; completely static at 0.0 Hz idle!
        if animating && is_live && is_lit {
            let t = ((time * 0.65_f64 + phase_for(pid)) % 1.0_f64) as f32;
            let pt = bezier_point(ctrl, t);
            let orb_col = p.ink(base_col);
            painter.circle_filled(pt, 4.0_f32, orb_col.gamma_multiply(0.22_f32));
            painter.circle_filled(pt, 2.0_f32, orb_col.gamma_multiply(0.95_f32));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_peer_arcs(
    ui: &mut Ui,
    painter: &egui::Painter,
    view: &View,
    layout: &LayoutMetrics,
    persona_order: &[(&str, Rect)],
    active_lit: &LitSet,
    time: f64,
    animating: bool,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    if persona_order.len() < 2 {
        paint_self_iteration_loops(
            painter,
            view,
            layout,
            persona_order,
            active_lit,
            time,
            animating,
            p,
            dark,
        );
        return;
    }
    let model = view.model;
    let visible_idx: BTreeMap<&str, (usize, Rect)> = persona_order
        .iter()
        .enumerate()
        .map(|(i, &(id, rect))| (id, (i, rect)))
        .collect();
    let mut arcs: Vec<PeerArc<'_>> = Vec::new();
    for (i, &(id_a, rect_a)) in persona_order.iter().enumerate() {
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
                id_a,
                id_b: persona_order[j].0,
                rect_a,
                rect_b,
                count: link.count,
                last_seq: link.last_seq,
                snippet: link.last_snippet.as_deref(),
            });
        }
    }

    // Ensure the hottest active handoff arc from `view.flow` is represented even when
    // the handoff occurred via files/deliveries/reviews before direct peer messages.
    let flow_hottest = view.flow.hottest_for_work(view.scope_work);
    if let Some(h) = flow_hottest {
        if h.from != h.to {
            if let (Some(&(i_from, r_from)), Some(&(i_to, r_to))) = (
                visible_idx.get(h.from.as_str()),
                visible_idx.get(h.to.as_str()),
            ) {
                let (idx_a, idx_b, id_a, id_b, rect_a, rect_b) = if i_from < i_to {
                    (i_from, i_to, persona_order[i_from].0, persona_order[i_to].0, r_from, r_to)
                } else {
                    (i_to, i_from, persona_order[i_to].0, persona_order[i_from].0, r_to, r_from)
                };
                if !arcs.iter().any(|a| a.idx_a == idx_a && a.idx_b == idx_b) {
                    arcs.push(PeerArc {
                        idx_a,
                        idx_b,
                        id_a,
                        id_b,
                        rect_a,
                        rect_b,
                        count: 1,
                        last_seq: h.seq.unwrap_or(0),
                        snippet: (!h.snippet.trim().is_empty()).then_some(h.snippet.as_str()),
                    });
                }
            }
        }
    }

    if arcs.is_empty() {
        paint_self_iteration_loops(
            painter,
            view,
            layout,
            persona_order,
            active_lit,
            time,
            animating,
            p,
            dark,
        );
        return;
    }

    let hottest_match: Option<(usize, &HottestHandoff, bool)> = flow_hottest.and_then(|h| {
        arcs.iter().enumerate().find_map(|(idx, arc)| {
            if h.from == arc.id_a && h.to == arc.id_b {
                Some((idx, h, true))
            } else if h.from == arc.id_b && h.to == arc.id_a {
                Some((idx, h, false))
            } else {
                None
            }
        })
    });
    let hottest_arc_idx = hottest_match.map(|(idx, _, _)| idx);

    // Identify top 6 strongest pairs for apex count pills
    let mut ranked: Vec<usize> = (0..arcs.len()).collect();
    ranked.sort_by(|&a, &b| arcs[b].count.cmp(&arcs[a].count));
    let top_pill_indices: BTreeSet<usize> = ranked.iter().copied().take(MAX_PEER_PILLS).collect();

    // Paint weaker arcs first, strongest later, and the illuminated hottest handoff arc LAST on top
    let mut draw_order: Vec<usize> = (0..arcs.len()).collect();
    draw_order.sort_by(|&a, &b| {
        let a_hot = hottest_arc_idx == Some(a);
        let b_hot = hottest_arc_idx == Some(b);
        a_hot.cmp(&b_hot).then_with(|| arcs[a].count.cmp(&arcs[b].count))
    });

    let gutter_depth = (layout.col1.left() - layout.gutter_x0 - 4.0_f32).max(12.0_f32);
    let mut placed_pills: Vec<Rect> = Vec::new();
    let mut pill_specs: Vec<(usize, [Pos2; 4], Color32, bool)> = Vec::new();
    let mut hottest_pill_spec: Option<(usize, [Pos2; 4], &HottestHandoff, bool, Color32, Color32, bool, f32)> = None;
    let mut hottest_spark: Option<([Pos2; 4], Color32, bool, bool)> = None;

    for idx in draw_order {
        let arc = &arcs[idx];
        let p0 = pos2(arc.rect_a.left(), arc.rect_a.center().y);
        let p3 = pos2(arc.rect_b.left(), arc.rect_b.center().y);
        let frac = if persona_order.len() == 2 {
            0.85_f32
        } else {
            let span = arc.idx_b.saturating_sub(arc.idx_a) as f32;
            let stagger = ((arc.idx_a % 3) as f32) * 0.06_f32;
            (0.55_f32 + 0.22_f32 * (span - 1.0_f32).min(3.0_f32) + stagger).clamp(0.55_f32, 1.25_f32)
        };
        let depth = gutter_depth * frac;
        let ctrl = [p0, pos2(p0.x - depth, p0.y), pos2(p3.x - depth, p3.y), p3];

        let col_a = p.ink(view.color(arc.id_a));
        let col_b = p.ink(view.color(arc.id_b));
        let blended = col_a.lerp_to_gamma(col_b, 0.5_f32);

        let a_lit = active_lit.has_persona(arc.id_a);
        let b_lit = active_lit.has_persona(arc.id_b);
        let endpoint_lit = !active_lit.is_empty() && (a_lit || b_lit);
        let dimmed = !active_lit.is_empty() && !endpoint_lit;
        let stroke_w = 1.2_f32 + (arc.count as f32).ln().clamp(0.0_f32, 2.2_f32);

        if let Some((hot_idx, h, forward)) = hottest_match {
            if hot_idx == idx {
                let from_base = view.color(&h.from);
                let from_col = p.ink(from_base);
                let handoff_col = from_col.lerp_to_gamma(p.ink(TEAL), 0.35_f32);
                let inner_alpha = if endpoint_lit {
                    0.94_f32
                } else if dimmed {
                    if dark { 0.22_f32 } else { 0.30_f32 }
                } else if dark {
                    0.82_f32
                } else {
                    0.88_f32
                };
                let bloom_alpha = if dimmed { 0.06_f32 } else { 0.16_f32 };

                // Optical bloom + crisp inner directional stroke
                paint_bezier_solid(
                    painter,
                    ctrl,
                    Stroke::new(stroke_w + 3.4_f32, handoff_col.gamma_multiply(bloom_alpha)),
                    22,
                );
                paint_bezier_solid(
                    painter,
                    ctrl,
                    Stroke::new((stroke_w + 0.35_f32).max(1.8_f32), handoff_col.gamma_multiply(inner_alpha)),
                    22,
                );

                // Origin dot at sender port + crisp 6×5px filled directional arrowhead at recipient port (`to`)
                let (from_pt, to_pt) = if forward { (p0, p3) } else { (p3, p0) };
                painter.circle_filled(
                    from_pt,
                    2.5_f32,
                    handoff_col.gamma_multiply(inner_alpha.max(0.35_f32)),
                );
                paint_right_arrowhead(
                    painter,
                    pos2(to_pt.x - 0.5_f32, to_pt.y),
                    6.0_f32,
                    2.5_f32,
                    handoff_col.gamma_multiply(if dimmed { 0.38_f32 } else { 0.96_f32 }),
                );

                if !dimmed {
                    hottest_spark = Some((ctrl, handoff_col, forward, true));
                }
                hottest_pill_spec = Some((idx, ctrl, h, forward, from_base, handoff_col, endpoint_lit, stroke_w));
                continue;
            }
        }

        let legacy_hottest_dir = if flow_hottest.is_none() {
            model.hottest_peer_edge.as_ref().and_then(|(from, to, _ts)| {
                if from.as_str() == arc.id_a && to.as_str() == arc.id_b {
                    Some(true)
                } else if from.as_str() == arc.id_b && to.as_str() == arc.id_a {
                    Some(false)
                } else {
                    None
                }
            })
        } else {
            None
        };

        let alpha = if endpoint_lit {
            0.85_f32
        } else if dimmed {
            if dark { 0.10_f32 } else { 0.18_f32 }
        } else if legacy_hottest_dir.is_some() {
            if dark { 0.52_f32 } else { 0.60_f32 }
        } else if dark {
            0.28_f32
        } else {
            0.40_f32
        };
        let stroke = Stroke::new(stroke_w, blended.gamma_multiply(alpha));

        paint_bezier_solid(painter, ctrl, stroke, 20);
        painter.circle_filled(p0, 2.2_f32, blended.gamma_multiply(alpha.max(0.25_f32)));
        painter.circle_filled(p3, 2.2_f32, blended.gamma_multiply(alpha.max(0.25_f32)));
        // Directional chevron along standard peer arcs so collaboration direction reads clearly
        let chev_col = blended.gamma_multiply((alpha * 1.25_f32).clamp(0.28_f32, 0.92_f32));
        if let Some(forward) = legacy_hottest_dir {
            let target = if forward { p3 } else { p0 };
            paint_right_arrowhead(painter, pos2(target.x - 0.5_f32, target.y), 4.8_f32, 2.1_f32, chev_col);
        } else {
            paint_right_arrowhead(painter, pos2(p0.x - 0.5_f32, p0.y), 4.0_f32, 1.8_f32, chev_col);
            paint_right_arrowhead(painter, pos2(p3.x - 0.5_f32, p3.y), 4.0_f32, 1.8_f32, chev_col);
        }

        if let Some(forward) = legacy_hottest_dir {
            if !dimmed {
                let spark_col = if forward { col_a } else { col_b }.lerp_to_gamma(p.ink(TEAL), 0.35_f32);
                hottest_spark = Some((ctrl, spark_col, forward, false));
            }
        }

        if top_pill_indices.contains(&idx) {
            pill_specs.push((idx, ctrl, blended, endpoint_lit));
        }
    }

    // Tucked left-gutter `↻` self-iteration loops cleanly inside peer arcs
    paint_self_iteration_loops(
        painter,
        view,
        layout,
        persona_order,
        active_lit,
        time,
        animating,
        p,
        dark,
    );

    // Live directional conversation spark along the hottest peer arc (kinetic ONLY when animating; 0.0 Hz idle!)
    if let Some((ctrl, spark_col, forward, has_flow_arrow)) = hottest_spark {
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
        } else if !has_flow_arrow {
            // Calm static marker when workspace is completely idle (0.0 Hz) and no flow arrow is shown
            let pt = bezier_point(ctrl, if forward { 0.56_f32 } else { 0.44_f32 });
            painter.circle_filled(pt, 4.2_f32, spark_col.gamma_multiply(0.18_f32));
            painter.circle_filled(pt, 2.1_f32, spark_col.gamma_multiply(0.75_f32));
        }
    }

    let max_pill_w = (layout.col1.left() - layout.gutter_x0 - 2.0_f32).max(20.0_f32);

    // Priority Pass 0: Place the illuminated hottest-handoff apex callout pill (`O→F`, ≤ 42×18px, CornerRadius 9)
    let mut hottest_pill_to_paint: Option<(Rect, Arc<egui::Galley>, Color32, bool)> = None;
    if let Some((idx, ctrl, h, forward, from_base, handoff_col, endpoint_lit, stroke_w)) = hottest_pill_spec {
        let arc = &arcs[idx];
        let from_name = model.label(&h.from);
        let to_name = model.label(&h.to);
        let pill_text = match (persona_initial(from_name), persona_initial(to_name)) {
            (Some(a), Some(b)) if a != b => format!("{a}→{b}"),
            _ => format!("→×{}", arc.count),
        };
        let hot_max_w = max_pill_w.min(42.0_f32);
        let galley = WidgetText::from(RichText::new(&pill_text).monospace().size(9.0_f32).strong())
            .into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                (hot_max_w - 8.0_f32).max(12.0_f32),
                TextStyle::Small,
            );
        let pill_w = (galley.size().x + 9.0_f32).min(hot_max_w);
        let pill_h = (galley.size().y + 4.0_f32).clamp(16.0_f32, 18.0_f32);

        let mut chosen_rect = None;
        for t in [0.50_f32, 0.38_f32, 0.62_f32, 0.28_f32, 0.72_f32, 0.22_f32, 0.78_f32] {
            let pt = bezier_point(ctrl, t);
            let min_x = layout.gutter_x0 + 1.0_f32;
            let max_x = (layout.col1.left() - pill_w - 2.0_f32).max(min_x);
            let cx_left = (pt.x - pill_w * 0.5_f32).clamp(min_x, max_x);
            let cand = Rect::from_min_size(pos2(cx_left, pt.y - pill_h * 0.5_f32), vec2(pill_w, pill_h));
            if layout.body_clip.contains_rect(cand) {
                chosen_rect = Some(cand);
                break;
            }
        }
        if let Some(pill_rect) = chosen_rect {
            placed_pills.push(pill_rect);
            let resp = ui
                .interact(
                    pill_rect,
                    ui.id().with(("peer-hottest-pill", h.relay_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let hovered = resp.hovered();
            let resp = if hovered {
                // Re-stroke arc & arrowhead vividly on hover before painting pills
                paint_bezier_solid(
                    painter,
                    ctrl,
                    Stroke::new(stroke_w + 4.0_f32, handoff_col.gamma_multiply(0.24_f32)),
                    22,
                );
                paint_bezier_solid(
                    painter,
                    ctrl,
                    Stroke::new((stroke_w + 0.6_f32).max(2.1_f32), handoff_col.gamma_multiply(0.98_f32)),
                    22,
                );
                let to_pt = if forward { ctrl[3] } else { ctrl[0] };
                paint_right_arrowhead(
                    painter,
                    pos2(to_pt.x - 0.5_f32, to_pt.y),
                    6.0_f32,
                    2.5_f32,
                    handoff_col,
                );
                if tooltips_allowed(ui, view) {
                    resp.on_hover_text(format_handoff_tooltip(view, h))
                } else {
                    resp
                }
            } else {
                resp
            };
            if resp.clicked() {
                actions.push(Action::InspectFlowRelay {
                    relay_id: h.relay_id,
                    expand: false,
                });
            }
            hottest_pill_to_paint = Some((pill_rect, galley, from_base, hovered || endpoint_lit));
        }
    }

    // Pass 1: Layout remaining apex count pills (strongest first), resolve hover/click, and re-stroke hovered arcs BEFORE painting pills.
    pill_specs.sort_by(|a, b| arcs[b.0].count.cmp(&arcs[a.0].count));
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

        let resp = ui
            .interact(pill_rect, ui.id().with(("peer-arc-pill", arc.id_a, arc.id_b)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);

        let hovered = resp.hovered();
        let resp = if hovered {
            // Re-stroke arc vividly on direct pill hover before painting pills (clean Z-order)
            let hover_w = 1.4_f32 + (arc.count as f32).ln().clamp(0.0_f32, 2.2_f32);
            paint_bezier_solid(painter, ctrl, Stroke::new(hover_w, blended.gamma_multiply(0.88_f32)), 20);
            painter.circle_filled(ctrl[0], 2.6_f32, blended.gamma_multiply(0.92_f32));
            painter.circle_filled(ctrl[3], 2.6_f32, blended.gamma_multiply(0.92_f32));
            if tooltips_allowed(ui, view) {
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
                resp.on_hover_text(tip)
            } else {
                resp
            }
        } else {
            resp
        };
        if resp.clicked() {
            *focus = Focus::Event(arc.last_seq);
        }
        pills_to_paint.push((pill_rect, galley, blended, endpoint_lit || hovered));
    }

    // Pass 2: Paint standard count apex pills above arc strokes.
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

    // Pass 3: Paint illuminated hottest-handoff apex pill (`O→F`) cleanly on top with soft halo.
    if let Some((pill_rect, galley, from_base, hovered_or_lit)) = hottest_pill_to_paint {
        let halo_col = p.ink(from_base).gamma_multiply(if dark {
            if hovered_or_lit { 0.22_f32 } else { 0.14_f32 }
        } else if hovered_or_lit {
            0.16_f32
        } else {
            0.10_f32
        });
        painter.rect_filled(pill_rect.expand(2.0_f32), CornerRadius::same(11), halo_col);

        let pill_fill = if hovered_or_lit {
            p.panel.lerp_to_gamma(from_base, if dark { 0.28_f32 } else { 0.18_f32 })
        } else {
            widgets::dual_wash(p, dark, from_base)
        };
        let ink = p.ink_on(from_base, pill_fill);
        let border_col = if hovered_or_lit {
            ink
        } else {
            widgets::dual_border(p, dark, from_base)
        };
        painter.rect_filled(pill_rect, CornerRadius::same(9), pill_fill);
        painter.rect_stroke(
            pill_rect,
            CornerRadius::same(9),
            Stroke::new(1.25_f32, border_col),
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
    persona_rects: &BTreeMap<&str, Rect>,
    work_rects: &BTreeMap<&str, Rect>,
    active_lit: &LitSet,
    focus: &Focus,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    let model = view.model;
    let mut links: BTreeSet<(&str, &str)> = BTreeSet::new();

    // Derive visible `(persona_id, work_id)` strands directly from visible works + personas (ZERO `model.edges` scan, ZERO String clones!)
    for &wid in work_rects.keys() {
        if let Some(work) = model.work(wid) {
            for m in &work.members {
                if persona_rects.contains_key(m.as_str()) {
                    links.insert((m.as_str(), wid));
                }
            }
        }
    }
    for person in scoped_personas {
        let pid = person.id.as_str();
        if !persona_rects.contains_key(pid) {
            continue;
        }
        if let Some(wid) = person.work.as_deref() {
            if work_rects.contains_key(wid) {
                links.insert((pid, wid));
            }
        }
        for wid in &person.works {
            if work_rects.contains_key(wid.as_str()) {
                links.insert((pid, wid.as_str()));
            }
        }
    }

    // Order: dimmed first (0), default middle (1), highlighted/live on top (2)
    let mut ordered: Vec<(u8, &str, &str)> = links
        .into_iter()
        .map(|(pid, wid)| {
            let is_live = model.persona(pid).is_some_and(|person| person.state.is_live());
            let both_lit = active_lit.has_persona(pid) && active_lit.has_work(wid);
            let is_peer_in_persona_focus = matches!(focus, Focus::Persona(fp) if fp.as_str() != pid);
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
        let Some(&p_rect) = persona_rects.get(pid) else { continue };
        let Some(&w_rect) = work_rects.get(wid) else { continue };
        let start = p_rect.right_center();
        let end = w_rect.left_center();
        let dx = (end.x - start.x) * 0.48_f32;
        let ctrl = [start, pos2(start.x + dx, start.y), pos2(end.x - dx, end.y), end];

        let person = model.persona(pid);
        let is_live = person.is_some_and(|pr| pr.state.is_live());
        let is_waiting = person.is_some_and(|pr| pr.state == NowState::Waiting);
        let both_lit = active_lit.has_persona(pid) && active_lit.has_work(wid);

        let base_col = p.ink(view.color(pid));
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

        let pts = sample_bezier(ctrl, 22);
        let is_selected_strand = *focus != Focus::None && both_lit;
        let show_under_glow = layer == 2 && (is_selected_strand || !design::is_software_gl());
        if show_under_glow {
            // 1-pass soft under-glow reusing the exact sampled curve points
            painter.add(Shape::line(
                pts.clone(),
                Stroke::new(width + 3.2_f32, strand_col.gamma_multiply(0.16_f32)),
            ));
        }

        let stroke = Stroke::new(width, strand_col.gamma_multiply(alpha));
        if is_waiting && !both_lit && layer != 0 {
            painter.extend(Shape::dashed_line(&pts, stroke, 4.5_f32, 3.5_f32));
        } else {
            painter.add(Shape::line(pts, stroke));
        }

        // Multi-packet kinetic energy trails (3 staggered luminous pulse packets along the Bézier strand)
        if is_live && layer != 0 {
            let streaming = person.is_some_and(|pr| pr.stream_bytes > 0 || pr.live_draft.is_some());
            let speed = if streaming { 0.50_f64 } else { 0.38_f64 };
            let phase = phase_for(pid);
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

#[allow(clippy::too_many_arguments)]
fn paint_work_delivery_strands(
    painter: &egui::Painter,
    view: &View,
    work_rects: &BTreeMap<&str, Rect>,
    delivery_rects: &[(&str, &str, &str, Rect)],
    active_lit: &LitSet,
    focus: &Focus,
    p: theme::Palette,
    dark: bool,
) {
    let mut ordered: Vec<(u8, usize)> = delivery_rects
        .iter()
        .enumerate()
        .map(|(i, &(d_ref, _, _, _))| {
            let d_lit = active_lit.has_delivery(d_ref);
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

    let soft_gl = design::is_software_gl();
    let has_focus = *focus != Focus::None;
    for (layer, i) in ordered {
        let (_, wid, owner_id, d_rect) = delivery_rects[i];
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
                let pts = sample_bezier(ctrl, 20);
                if has_focus || !soft_gl {
                    painter.add(Shape::line(
                        pts.clone(),
                        Stroke::new(4.8_f32, owner_ink.gamma_multiply(0.15_f32)),
                    ));
                }
                painter.add(Shape::line(pts, Stroke::new(2.0_f32, owner_ink.gamma_multiply(0.86_f32))));
            }
            0 => {
                let alpha = if dark { 0.10_f32 } else { 0.18_f32 };
                paint_bezier_solid(painter, ctrl, Stroke::new(0.9_f32, owner_ink.gamma_multiply(alpha)), 18);
            }
            _ => {
                let alpha = if dark { 0.34_f32 } else { 0.44_f32 };
                paint_bezier_solid(painter, ctrl, Stroke::new(1.15_f32, owner_ink.gamma_multiply(alpha)), 20);
            }
        }
    }
}

fn paint_socket_port(
    painter: &egui::Painter,
    pt: Pos2,
    radius: f32,
    bezel_col: Color32,
    engaged: bool,
    p: theme::Palette,
) {
    // Machined hollow-bezel filament socket: canvas clearance -> recessed plinth well -> crisp bezel -> center pin
    painter.circle_filled(pt, radius + 1.5_f32, p.canvas);
    painter.circle_filled(pt, radius, p.plinth);
    painter.circle_stroke(pt, radius, Stroke::new(1.35_f32, bezel_col));
    if engaged {
        painter.circle_filled(pt, (radius * 0.44_f32).max(1.5_f32), bezel_col);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_anchor_ports(
    painter: &egui::Painter,
    view: &View,
    persona_rects: &BTreeMap<&str, Rect>,
    work_rects: &BTreeMap<&str, Rect>,
    delivery_rects: &[(&str, &str, &str, Rect)],
    active_lit: &LitSet,
    p: theme::Palette,
    dark: bool,
) {
    let dimmed_alpha = if dark { 0.35_f32 } else { 0.55_f32 };

    // Persona right-edge hollow-bezel sockets — omitted when no works are visible
    if !work_rects.is_empty() {
        for (&pid, rect) in persona_rects {
            let is_live = view.model.persona(pid).is_some_and(|pr| pr.state.is_live());
            let lit = active_lit.is_empty() || active_lit.has_persona(pid);
            let col = p.ink(view.color(pid));
            let bezel = if !lit {
                p.border.gamma_multiply(dimmed_alpha)
            } else if is_live || !active_lit.is_empty() {
                col
            } else {
                p.border.lerp_to_gamma(col, 0.62_f32)
            };
            paint_socket_port(
                painter,
                rect.right_center(),
                4.0_f32,
                bezel,
                lit && (is_live || !active_lit.is_empty()),
                p,
            );
        }
    }

    // Work left & right hollow-bezel sockets — omit right port when a work has no deliveries
    for (&wid, rect) in work_rects {
        let work = view.model.work(wid);
        let lit = active_lit.is_empty() || active_lit.has_work(wid);
        let work_live = work.is_some_and(|w| {
            w.is_open()
                && w.members
                    .iter()
                    .any(|m| view.model.persona(m).is_some_and(|pr| pr.state.is_live()))
        });
        let accent_col = if work_live { p.ink(TEAL) } else { p.ink(p.accent) };
        let bezel = if !lit {
            p.border.gamma_multiply(dimmed_alpha)
        } else if !active_lit.is_empty() || work_live {
            accent_col
        } else {
            p.border.lerp_to_gamma(accent_col, 0.55_f32)
        };
        let engaged = lit && (work_live || !active_lit.is_empty());
        paint_socket_port(painter, rect.left_center(), 4.4_f32, bezel, engaged, p);
        if work.is_some_and(|w| !w.deliveries.is_empty()) {
            paint_socket_port(painter, rect.right_center(), 4.4_f32, bezel, engaged, p);
        }
    }

    // Delivery left-edge hollow-bezel sockets tinted in owner color
    for &(d_ref, _, owner_id, rect) in delivery_rects {
        let lit = active_lit.is_empty() || active_lit.has_delivery(d_ref);
        let col = if owner_id.is_empty() {
            p.muted
        } else {
            p.ink(view.color(owner_id))
        };
        let bezel = if lit {
            col.gamma_multiply(if active_lit.is_empty() { 0.80_f32 } else { 0.96_f32 })
        } else {
            p.border.gamma_multiply(dimmed_alpha)
        };
        paint_socket_port(painter, rect.left_center(), 3.6_f32, bezel, lit && !active_lit.is_empty(), p);
    }
}

/// Subtle 2px semantic delta proportion bar along the bottom edge of matched delivery thumbnails.
fn paint_delivery_delta_bar(
    painter: &egui::Painter,
    thumb_rect: Rect,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    p: theme::Palette,
) {
    let bar_rect = Rect::from_min_max(
        pos2(thumb_rect.left() + 2.0_f32, thumb_rect.bottom() - 3.0_f32),
        pos2(thumb_rect.right() - 2.0_f32, thumb_rect.bottom() - 1.0_f32),
    );
    let w = bar_rect.width();
    if w < 8.0_f32 {
        return;
    }
    painter.rect_filled(bar_rect, CornerRadius::same(1), p.plinth.gamma_multiply(0.75_f32));
    let (add_n, mod_n, rem_n) = match delta.map(|d| &d.visual) {
        Some(DeltaVisual::Code(c)) => (c.added_lines, 0usize, c.removed_lines),
        Some(DeltaVisual::Document(d)) => (d.added_lines, d.modified_sections.len(), d.removed_lines),
        Some(DeltaVisual::Metrics(m)) => (m.added_keys, m.modified_keys, m.removed_keys),
        Some(DeltaVisual::Archive(a)) => (a.added.len(), a.modified.len(), a.removed.len()),
        Some(DeltaVisual::Image(img)) => {
            let pct = img.changed_pct.unwrap_or(40.0_f32).clamp(8.0_f32, 100.0_f32) / 100.0_f32;
            let seg = Rect::from_min_max(bar_rect.min, pos2(bar_rect.left() + w * pct, bar_rect.bottom()));
            painter.rect_filled(seg, CornerRadius::same(1), p.ink(TEAL));
            return;
        }
        _ => match rev.change_kind {
            ChangeKind::Created => (1, 0, 0),
            ChangeKind::Retired => (0, 0, 1),
            ChangeKind::Modified | ChangeKind::MetadataOnly | ChangeKind::PathRecreated => (0, 1, 0),
        },
    };
    let total = add_n.saturating_add(mod_n).saturating_add(rem_n);
    if total == 0 {
        painter.rect_filled(bar_rect, CornerRadius::same(1), p.ink(TEAL).gamma_multiply(0.65_f32));
        return;
    }
    let total_f = total as f32;
    let mut x = bar_rect.left();
    for (cnt, col) in [(add_n, theme::GREEN), (mod_n, p.amber), (rem_n, CORAL_ISSUE)] {
        if cnt == 0 || x >= bar_rect.right() {
            continue;
        }
        let seg_w = ((cnt as f32 / total_f) * w).max(3.0_f32).min(bar_rect.right() - x);
        painter.rect_filled(
            Rect::from_min_max(pos2(x, bar_rect.top()), pos2(x + seg_w, bar_rect.bottom())),
            CornerRadius::same(1),
            p.ink(col),
        );
        x += seg_w;
    }
}

/// Tactile 72×60px Format Specimen Well painted on `03 DELIVERABLES` cards when no visual revision matches.
fn paint_format_specimen_well(
    painter: &egui::Painter,
    rect: Rect,
    d: &DeliveryNode,
    owner_col: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let primary = d.artifacts.first();
    let badge = primary.map_or("", |a| a.badge);
    let tone = primary
        .map(|a| Color32::from_rgb(a.color[0], a.color[1], a.color[2]))
        .unwrap_or(owner_col);
    let well_fill = p
        .plinth
        .lerp_to_gamma(tone, if dark { 0.11_f32 } else { 0.065_f32 });
    let ink = p.ink_on(tone, well_fill);
    let clip_p = painter.with_clip_rect(rect);

    clip_p.rect_filled(rect, CornerRadius::same(6), well_fill);

    // Subtle 12px architectural hairline drafting grid inside the specimen well
    let grid_col = p.hairline.gamma_multiply(if dark { 0.45_f32 } else { 0.55_f32 });
    let mut gx = rect.left() + 12.0_f32;
    while gx < rect.right() - 2.0_f32 {
        clip_p.line_segment([pos2(gx, rect.top() + 2.0_f32), pos2(gx, rect.bottom() - 16.0_f32)], Stroke::new(0.5_f32, grid_col));
        gx += 12.0_f32;
    }
    let mut gy = rect.top() + 12.0_f32;
    while gy < rect.bottom() - 16.0_f32 {
        clip_p.line_segment([pos2(rect.left() + 2.0_f32, gy), pos2(rect.right() - 2.0_f32, gy)], Stroke::new(0.5_f32, grid_col));
        gy += 12.0_f32;
    }

    // Center clean vector format specimen glyph
    let gc = pos2(rect.center().x, rect.top() + (rect.height() - 16.0_f32) * 0.5_f32 + 1.0_f32);
    let g_stroke = Stroke::new(1.25_f32, ink.gamma_multiply(0.90_f32));
    let upper_badge = badge.to_ascii_uppercase();
    if matches!(upper_badge.as_str(), "PNG" | "JPG" | "JPEG" | "WEBP" | "GIF" | "IMG" | "BMP") {
        // Framed picture glyph
        let frame = Rect::from_center_size(gc, vec2(22.0_f32, 16.0_f32));
        clip_p.rect_stroke(frame, CornerRadius::same(2), g_stroke, StrokeKind::Inside);
        clip_p.circle_filled(pos2(frame.left() + 6.0_f32, frame.top() + 5.0_f32), 1.8_f32, ink);
        clip_p.add(Shape::line(
            vec![
                pos2(frame.left() + 3.0_f32, frame.bottom() - 2.5_f32),
                pos2(frame.left() + 9.0_f32, frame.bottom() - 8.0_f32),
                pos2(frame.left() + 13.5_f32, frame.bottom() - 4.5_f32),
                pos2(frame.right() - 5.5_f32, frame.bottom() - 9.5_f32),
                pos2(frame.right() - 2.5_f32, frame.bottom() - 2.5_f32),
            ],
            g_stroke,
        ));
    } else if matches!(
        upper_badge.as_str(),
        "SVG" | "DXF" | "STEP" | "STP" | "STL" | "PCB" | "SCH" | "KICAD" | "GERBER" | "CAD"
    ) {
        // Precision CAD reticle & orbital calibration glyph
        clip_p.circle_stroke(gc, 8.5_f32, g_stroke);
        clip_p.circle_stroke(gc, 3.2_f32, Stroke::new(1.0_f32, ink.gamma_multiply(0.70_f32)));
        clip_p.line_segment([pos2(gc.x - 12.0_f32, gc.y), pos2(gc.x + 12.0_f32, gc.y)], Stroke::new(0.9_f32, ink.gamma_multiply(0.65_f32)));
        clip_p.line_segment([pos2(gc.x, gc.y - 11.0_f32), pos2(gc.x, gc.y + 11.0_f32)], Stroke::new(0.9_f32, ink.gamma_multiply(0.65_f32)));
    } else if matches!(
        upper_badge.as_str(),
        "RS" | "PY" | "JS" | "TS" | "TSX" | "JSON" | "TOML" | "YAML" | "YML" | "SH" | "SQL" | "HTML" | "CSS" | "C" | "CPP" | "GO" | "CODE"
    ) {
        // Crisp code angle brackets `</>`
        clip_p.add(Shape::line(
            vec![pos2(gc.x - 5.5_f32, gc.y - 4.8_f32), pos2(gc.x - 10.5_f32, gc.y), pos2(gc.x - 5.5_f32, gc.y + 4.8_f32)],
            g_stroke,
        ));
        clip_p.add(Shape::line(
            vec![pos2(gc.x + 5.5_f32, gc.y - 4.8_f32), pos2(gc.x + 10.5_f32, gc.y), pos2(gc.x + 5.5_f32, gc.y + 4.8_f32)],
            g_stroke,
        ));
        clip_p.line_segment([pos2(gc.x + 2.0_f32, gc.y - 6.0_f32), pos2(gc.x - 2.0_f32, gc.y + 6.0_f32)], g_stroke);
    } else if primary.is_some() {
        // Architectural document folio with folded corner
        let doc = Rect::from_center_size(gc, vec2(16.0_f32, 20.0_f32));
        clip_p.add(Shape::line(
            vec![
                pos2(doc.left(), doc.bottom()),
                pos2(doc.left(), doc.top()),
                pos2(doc.right() - 5.0_f32, doc.top()),
                pos2(doc.right(), doc.top() + 5.0_f32),
                pos2(doc.right(), doc.bottom()),
                pos2(doc.left(), doc.bottom()),
            ],
            g_stroke,
        ));
        for dy in [-3.0_f32, 1.0_f32, 5.0_f32] {
            let end_x = if dy > 3.0_f32 { doc.right() - 6.0_f32 } else { doc.right() - 3.5_f32 };
            clip_p.line_segment([pos2(doc.left() + 3.5_f32, gc.y + dy), pos2(end_x, gc.y + dy)], Stroke::new(1.0_f32, ink.gamma_multiply(0.75_f32)));
        }
    } else {
        // Record-only verified delivery seal
        clip_p.circle_stroke(gc, 8.0_f32, g_stroke);
        clip_p.add(Shape::line(
            vec![
                pos2(gc.x - 3.5_f32, gc.y + 0.5_f32),
                pos2(gc.x - 0.8_f32, gc.y + 3.2_f32),
                pos2(gc.x + 4.0_f32, gc.y - 2.6_f32),
            ],
            Stroke::new(1.35_f32, ink),
        ));
    }

    // Bottom verified digest / format micro-stamp band
    let stamp_band = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 15.0_f32), rect.max);
    let band_fill = p.panel.lerp_to_gamma(well_fill, 0.45_f32);
    clip_p.rect_filled(stamp_band, CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 }, band_fill);
    clip_p.line_segment(
        [pos2(rect.left() + 1.0_f32, stamp_band.top()), pos2(rect.right() - 1.0_f32, stamp_band.top())],
        Stroke::new(0.6_f32, p.hairline),
    );
    let rev_tag = d
        .reference
        .rsplit_once('@')
        .map(|(_, rev)| format!("r{rev}"))
        .unwrap_or_else(|| "rec".to_owned());
    let stamp = if !upper_badge.is_empty() {
        let short_b: String = upper_badge.chars().take(4).collect();
        if d.checks_passed > 0 || d.accepted == Some(true) {
            format!("✓ {short_b}·{rev_tag}")
        } else {
            format!("{short_b} · {rev_tag}")
        }
    } else if d.checks_passed > 0 || d.accepted == Some(true) {
        format!("✓ {rev_tag}")
    } else {
        rev_tag
    };
    let stamp_col = if d.checks_failed > 0 {
        p.ink_on(CORAL_ISSUE, band_fill)
    } else if d.checks_passed > 0 || d.accepted == Some(true) {
        p.ink_on(theme::GREEN, band_fill)
    } else {
        p.ink_on(tone, band_fill)
    };
    clip_p.text(
        stamp_band.center(),
        Align2::CENTER_CENTER,
        stamp,
        FontId::monospace(8.2_f32),
        stamp_col,
    );

    clip_p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(0.85_f32, p.border_for(tone).gamma_multiply(0.75_f32)),
        StrokeKind::Inside,
    );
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

fn phase_for(id: &str) -> f64 {
    let mut h = 0u64;
    for b in id.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    (h % 1000) as f64 / 1000.0_f64
}

// ---------------------------------------------------------------------------
// Visual Delta Helpers (Persona Badges, Micro-Filmstrips & Delivery Matching)
// ---------------------------------------------------------------------------

fn shorten_tool_target(target: &str) -> &str {
    let trimmed = target.trim();
    if !trimmed.contains(char::is_whitespace) && (trimmed.contains('/') || trimmed.contains('\\')) {
        let stripped = trimmed.trim_end_matches(['/', '\\']);
        stripped
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(trimmed)
    } else {
        trimmed
    }
}

fn format_persona_tool_label(
    person: &PersonaNow,
    max_chars: usize,
) -> Option<(String, Option<String>)> {
    let tool = person.tool.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    let queued_prefix = if person.tool_queued { "Queued · " } else { "" };
    if let Some(target) = person
        .tool_target
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        let short_target = shorten_tool_target(target);
        let full = format!("{queued_prefix}{tool} · {target}");
        let display = clip(&format!("{queued_prefix}{tool} · {short_target}"), max_chars);
        return Some((display, Some(full)));
    }
    if let Some(detail) = person
        .active_phase_detail
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        return Some((clip(detail, max_chars), Some(detail.to_owned())));
    }
    Some((clip(&format!("{queued_prefix}{tool}"), max_chars), None))
}

fn revision_format_tone(rev: &FileRevision, p: theme::Palette) -> Color32 {
    let ext = rev.ext();
    match ext.as_str() {
        "kicad_pcb" | "kicad_sch" | "kicad_mod" | "kicad_sym" | "kicad_pro" | "spice" | "cir"
        | "net" => p.teal,
        "json" | "jsonl" | "csv" | "tsv" | "yaml" | "yml" | "toml" | "xml" | "rpt" | "drc"
        | "erc" => p.amber,
        "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cc" | "go"
        | "sh" | "bash" | "sql" | "html" | "css" => p.blue,
        "md" | "markdown" | "txt" | "ipynb" | "pdf" => p.purple,
        "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "stl" | "obj" | "glb"
        | "gltf" => p.accent,
        _ => {
            let media = rev.current.media.to_ascii_lowercase();
            if media.contains("json") {
                p.amber
            } else if media.contains("svg") || media.starts_with("image/") {
                p.accent
            } else if media.contains("markdown") {
                p.purple
            } else if media.starts_with("text/") {
                p.blue
            } else {
                p.muted
            }
        }
    }
}

fn revision_headline(rev: &FileRevision, delta: Option<&DeltaResult>) -> String {
    if let Some(d) = delta {
        let h = d.headline.trim();
        if !h.is_empty() {
            return h.to_owned();
        }
    }
    let desc = rev.description.trim();
    if !desc.is_empty() {
        return desc.to_owned();
    }
    match rev.change_kind {
        ChangeKind::Created => "Created file".to_owned(),
        ChangeKind::PathRecreated => "Recreated file".to_owned(),
        ChangeKind::Retired => "Retired file".to_owned(),
        ChangeKind::MetadataOnly => "Updated metadata".to_owned(),
        ChangeKind::Modified => "Updated file".to_owned(),
    }
}

fn revision_visual_rank(rev: &FileRevision) -> u8 {
    let ext = rev.ext();
    match ext.as_str() {
        "kicad_pcb" | "kicad_sch" => 0,
        "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => 1,
        "json" | "jsonl" | "csv" | "tsv" | "yaml" | "yml" | "toml" | "rpt" | "drc" | "erc" => 2,
        "rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "c" | "h" | "cpp" | "go" | "md" | "markdown" => {
            3
        }
        _ => {
            let media = rev.current.media.to_ascii_lowercase();
            if media.contains("svg") || media.starts_with("image/") {
                1
            } else if media.contains("json") {
                2
            } else if media.starts_with("text/") {
                3
            } else {
                4
            }
        }
    }
}

fn consider_delivery_revision<'a>(
    best: &mut Option<((bool, u8, bool, i64), &'a FileRevision)>,
    rev: &'a FileRevision,
    exact_match: bool,
) {
    let rank = revision_visual_rank(rev);
    let has_prev = rev.previous.is_some();
    let score = (exact_match, u8::MAX.saturating_sub(rank), has_prev, rev.sort_order);
    if best.as_ref().is_none_or(|(b_score, _)| score > *b_score) {
        *best = Some((score, rev));
    }
}

fn match_delivery_revision<'a>(
    d: &DeliveryNode,
    ledger: &'a FileRevisionLedger,
) -> Option<&'a FileRevision> {
    let mut best: Option<((bool, u8, bool, i64), &'a FileRevision)> = None;

    // 1. O(1) indexed direct delivery-ref matches
    if let Some(idxs) = ledger.by_delivery_ref.get(&d.reference) {
        for &idx in idxs {
            if let Some(rev) = ledger.revisions.get(idx) {
                consider_delivery_revision(&mut best, rev, true);
            }
        }
    }

    // 2. O(1) indexed exact asset-handle matches for delivery artifacts
    for art in &d.artifacts {
        if !art.reference.is_empty() {
            if let Some(&idx) = ledger.by_asset_handle.get(&art.reference) {
                if let Some(rev) = ledger.revisions.get(idx) {
                    consider_delivery_revision(&mut best, rev, true);
                }
            }
        }
    }

    // 3. Fallback O(1) latest-by-path match only when no exact match was found
    if best.is_none() {
        for art in &d.artifacts {
            if art.path.is_empty() {
                continue;
            }
            let idxs = ledger.by_path.get(&art.path).or_else(|| {
                art.path
                    .strip_prefix("./")
                    .and_then(|stripped| ledger.by_path.get(stripped))
            });
            if let Some(latest) = idxs
                .and_then(|v| v.last().copied())
                .and_then(|idx| ledger.revisions.get(idx))
            {
                consider_delivery_revision(&mut best, latest, false);
            }
        }
    }

    best.map(|(_, rev)| rev)
}

// ---------------------------------------------------------------------------
// Enhancement B: In-Place Visual Delta Stage (ZERO Popup Windows!)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_expanded_delta_stage(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    stream: &StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    scoped_personas: &[&PersonaNow],
    stage_rect: Rect,
    ui_now: f64,
    time: f64,
    animating: bool,
    keyboard_free: bool,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let show_left_rail = stage_rect.width() >= 760.0_f32;
    let delta_rect = if show_left_rail {
        let gutter_w = 28.0_f32;
        let rail_w = 256.0_f32;
        let divider_w = 14.0_f32;
        let col1_x0 = stage_rect.left() + gutter_w;
        let col1_x1 = col1_x0 + rail_w;
        let divider_x = col1_x1 + divider_w * 0.5_f32;
        let delta_x0 = col1_x1 + divider_w;

        let rail_header = Rect::from_min_max(
            pos2(stage_rect.left(), stage_rect.top()),
            pos2(col1_x1, stage_rect.top() + DELTA_HEADER_H),
        );
        let body_top = rail_header.bottom() + HEADER_GAP;
        let body_bottom = stage_rect.bottom().max(body_top + 64.0_f32);
        let col1_rect = Rect::from_min_max(pos2(col1_x0, body_top), pos2(col1_x1, body_bottom));
        let body_clip =
            Rect::from_min_max(pos2(stage_rect.left(), body_top), pos2(col1_x1, body_bottom));

        // Left Rail micro-header (`01 PERSONAS` + optional `All` filter reset pill)
        let allow_tooltips = tooltips_allowed(ui, view);
        let cy = rail_header.center().y;
        let mut right_edge = col1_x1;
        if delta_view.persona_filter.is_some() {
            if let Some(res) = paint_header_pill(
                ui,
                right_edge,
                cy,
                "All personas",
                TEAL,
                "Show visual deltas across all personas",
                "delta-rail-all-personas",
                allow_tooltips,
                p,
                dark,
            ) {
                if res.clicked {
                    delta_view.persona_filter = None;
                    delta_view.file_filter = None;
                    delta_view.playing = false;
                }
                right_edge = res.rect.left() - 6.0_f32;
            }
        }
        let hdr_max_w = (right_edge - col1_x0 - 4.0_f32).max(40.0_f32);
        let hdr_galley = WidgetText::from(
            RichText::new("01 PERSONAS")
                .font(FontId::monospace(10.0_f32))
                .color(p.muted)
                .extra_letter_spacing(1.2_f32),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), hdr_max_w, TextStyle::Small);
        ui.painter().with_clip_rect(rail_header).galley(
            pos2(col1_x0, cy - hdr_galley.size().y * 0.5_f32),
            hdr_galley,
            p.muted,
        );
        ui.painter().hline(
            col1_x0..=col1_x1,
            rail_header.bottom() + 2.0_f32,
            Stroke::new(
                0.75_f32,
                p.hairline.gamma_multiply(if dark { 0.7_f32 } else { 0.85_f32 }),
            ),
        );

        let has_focus = *focus != Focus::None;
        let active_lit = resolve_active_lit_cached(state, view, focus);
        let mut next_hovered: Option<Node> = None;
        let mut persona_order: Vec<(&str, Rect)> = Vec::with_capacity(scoped_personas.len());
        let mut persona_rects: BTreeMap<&str, Rect> = BTreeMap::new();

        ui.scope_builder(
            UiBuilder::new()
                .id_salt("stage-delta-left-rail")
                .max_rect(col1_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                paint_personas_column(
                    ui,
                    view,
                    stream,
                    ledger,
                    delta_service,
                    delta_view,
                    scoped_personas,
                    col1_rect,
                    &active_lit,
                    has_focus,
                    state.hovered.as_ref(),
                    time,
                    animating,
                    true,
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

        let rail_layout = LayoutMetrics {
            header: rail_header,
            body_clip,
            gutter_x0: stage_rect.left(),
            col1: col1_rect,
            col2: Rect::NOTHING,
            col3: Rect::NOTHING,
        };
        let conn_painter = ui.painter().with_clip_rect(body_clip);
        paint_peer_arcs(
            ui,
            &conn_painter,
            view,
            &rail_layout,
            &persona_order,
            &active_lit,
            time,
            animating,
            focus,
            actions,
            p,
            dark,
        );

        if next_hovered != state.hovered {
            state.hovered = next_hovered;
            ui.ctx().request_repaint();
        }

        // Clean architectural vertical divider separating Col 1 Rail and Expanded Visual Delta Stage
        ui.painter().vline(
            divider_x,
            stage_rect.top()..=stage_rect.bottom(),
            Stroke::new(
                1.0_f32,
                p.hairline.gamma_multiply(if dark { 0.85_f32 } else { 0.95_f32 }),
            ),
        );

        Rect::from_min_max(
            pos2(delta_x0, stage_rect.top()),
            pos2(stage_rect.right().max(delta_x0 + 240.0_f32), stage_rect.bottom()),
        )
    } else {
        stage_rect
    };

    // Right Expanded Delta Surface (occupies Col 2 + Col 3, or full width on < 760px)
    ui.scope_builder(
        UiBuilder::new()
            .id_salt("stage-visual-delta-surface")
            .max_rect(delta_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            paint_delta_surface(
                ui,
                view,
                state,
                ledger,
                delta_service,
                delta_view,
                scoped_personas,
                delta_rect,
                ui_now,
                keyboard_free,
                p,
                dark,
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn ensure_delta_surface_cache(
    state: &mut State,
    view: &View,
    ledger: &FileRevisionLedger,
    delta_view: &mut StageDeltaView,
    scoped_personas: &[&PersonaNow],
    p: theme::Palette,
    dark: bool,
) -> (Arc<Vec<DeltaFileChipInfo>>, Arc<Vec<usize>>) {
    if let Some(cache) = &state.delta_surface_cache {
        if cache.ledger_generation == ledger.generation
            && cache.records_generation == view.model.records_generation
            && cache.dark == dark
            && cache.scope_work.as_deref() == view.scope_work
            && cache.persona_filter.as_deref() == delta_view.persona_filter.as_deref()
            && cache.file_filter.as_deref() == delta_view.file_filter.as_deref()
        {
            return (
                Arc::clone(&cache.top_files),
                Arc::clone(&cache.filtered_rev_indices),
            );
        }
    }

    // 1. Collect chronological revision indices filtered by work scope and persona_filter
    let persona_indices: Vec<usize> = match (view.scope_work, delta_view.persona_filter.as_deref()) {
        (None, None) => (0..ledger.revisions.len()).collect(),
        (None, Some(pid)) => ledger.by_persona.get(pid).cloned().unwrap_or_default(),
        (Some(wid), Some(pid)) => {
            let persona_in_scope = scoped_personas.iter().any(|pr| pr.id == pid);
            ledger
                .by_persona
                .get(pid)
                .map(|idxs| {
                    idxs.iter()
                        .copied()
                        .filter(|&idx| {
                            ledger.revisions.get(idx).is_some_and(|rev| {
                                rev.work_id == wid || (rev.work_id.is_empty() && persona_in_scope)
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        (Some(wid), None) => {
            if ledger.by_work.get("").is_none_or(Vec::is_empty) {
                ledger.work_revision_indices(wid).to_vec()
            } else {
                let scoped_persona_ids: HashSet<&str> =
                    scoped_personas.iter().map(|pr| pr.id.as_str()).collect();
                ledger
                    .revisions
                    .iter()
                    .enumerate()
                    .filter(|(_, rev)| {
                        rev.work_id == wid
                            || (rev.work_id.is_empty()
                                && scoped_persona_ids.contains(rev.persona_id.as_str()))
                    })
                    .map(|(idx, _)| idx)
                    .collect()
            }
        }
    };

    // 2. Identify top 3 highest-signal file paths before applying file_filter
    let top_files = Arc::new(collect_top_delta_files_indices(
        ledger,
        &persona_indices,
        delta_view.file_filter.as_deref(),
        p,
    ));

    // 3. Apply optional file_filter (auto-clearing if stale)
    let filtered_indices = match delta_view.file_filter.as_deref() {
        Some(fpath) => {
            let matched: Vec<usize> = persona_indices
                .iter()
                .copied()
                .filter(|&idx| {
                    ledger
                        .revisions
                        .get(idx)
                        .is_some_and(|r| r.current.path == fpath)
                })
                .collect();
            if matched.is_empty() && !persona_indices.is_empty() {
                delta_view.file_filter = None;
                Arc::new(persona_indices)
            } else {
                Arc::new(matched)
            }
        }
        None => Arc::new(persona_indices),
    };

    state.delta_surface_cache = Some(DeltaSurfaceCache {
        ledger_generation: ledger.generation,
        records_generation: view.model.records_generation,
        dark,
        scope_work: view.scope_work.map(str::to_owned),
        persona_filter: delta_view.persona_filter.clone(),
        file_filter: delta_view.file_filter.clone(),
        top_files: Arc::clone(&top_files),
        filtered_rev_indices: Arc::clone(&filtered_indices),
    });

    (top_files, filtered_indices)
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_surface(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    scoped_personas: &[&PersonaNow],
    delta_rect: Rect,
    ui_now: f64,
    keyboard_free: bool,
    p: theme::Palette,
    dark: bool,
) {
    let surface_w = delta_rect.width().max(240.0_f32);
    ui.set_width(surface_w);
    ui.spacing_mut().item_spacing.y = 6.0_f32;

    // Drop stale persona filter if persona no longer exists and has no ledger entries (O(1))
    if delta_view.persona_filter.as_deref().is_some_and(|pid| {
        view.model.persona(pid).is_none() && ledger.persona_revision_count(pid) == 0
    }) {
        delta_view.persona_filter = None;
    }

    let (top_files, filtered_indices) =
        ensure_delta_surface_cache(state, view, ledger, delta_view, scoped_personas, p, dark);

    let total = filtered_indices.len();
    let mut selected_idx = if total == 0 {
        0
    } else if delta_view.follow_live && !delta_view.playing {
        total.saturating_sub(1)
    } else {
        delta_view
            .selected_rev_id
            .and_then(|id| {
                let &rev_idx = ledger.by_id.get(&id)?;
                filtered_indices
                    .binary_search(&rev_idx)
                    .ok()
                    .or_else(|| filtered_indices.iter().position(|&i| i == rev_idx))
            })
            .unwrap_or_else(|| total.saturating_sub(1))
    };

    // Keyboard stepping (`←` / `→`) when no text box or popup has focus
    if keyboard_free && total > 1 {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft))
            && selected_idx > 0
        {
            selected_idx = selected_idx.saturating_sub(1);
            if let Some(rev) = ledger.revisions.get(filtered_indices[selected_idx]) {
                delta_view.selected_rev_id = Some(rev.id);
            }
            delta_view.follow_live = false;
            delta_view.playing = false;
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
            && selected_idx.saturating_add(1) < total
        {
            selected_idx = selected_idx.saturating_add(1);
            if let Some(rev) = ledger.revisions.get(filtered_indices[selected_idx]) {
                delta_view.selected_rev_id = Some(rev.id);
            }
            delta_view.follow_live = false;
            delta_view.playing = false;
        }
    }

    // Auto-play stepping every 1.5s (strictly stops at final step -> 0.0 Hz idle)
    if total <= 1 {
        delta_view.playing = false;
    } else if delta_view.playing {
        if delta_view.last_step_at <= 0.0_f64 || ui_now < delta_view.last_step_at {
            delta_view.last_step_at = ui_now;
        }
        let elapsed = ui_now - delta_view.last_step_at;
        if elapsed >= DELTA_PLAY_INTERVAL_SECS {
            if selected_idx.saturating_add(1) < total {
                selected_idx = selected_idx.saturating_add(1);
                if let Some(rev) = ledger.revisions.get(filtered_indices[selected_idx]) {
                    delta_view.selected_rev_id = Some(rev.id);
                }
                delta_view.last_step_at = ui_now;
            } else {
                delta_view.playing = false;
            }
        }
        if delta_view.playing {
            let rem = (DELTA_PLAY_INTERVAL_SECS - (ui_now - delta_view.last_step_at))
                .clamp(0.05_f64, DELTA_PLAY_INTERVAL_SECS);
            ui.ctx().request_repaint_after(Duration::from_secs_f64(rem));
        }
    }

    if total > 0 {
        if let Some(rev) = ledger.revisions.get(filtered_indices[selected_idx]) {
            delta_view.selected_rev_id = Some(rev.id);
        }
    }

    // Zone 1: Micro-header (`24px`, height-bounded `egui::Sides`)
    paint_delta_micro_header(
        ui,
        view,
        ledger,
        delta_view,
        &top_files,
        &filtered_indices,
        &mut selected_idx,
        surface_w,
        ui_now,
        p,
        dark,
    );

    // Subtle calibration rule beneath the micro-header
    let rule_y = ui.cursor().min.y - 4.0_f32;
    ui.painter().hline(
        delta_rect.left()..=delta_rect.right(),
        rule_y,
        Stroke::new(
            0.75_f32,
            p.hairline.gamma_multiply(if dark { 0.7_f32 } else { 0.85_f32 }),
        ),
    );

    if total == 0 {
        let empty_h = (delta_rect.bottom() - ui.cursor().min.y).max(180.0_f32);
        paint_delta_empty_surface(ui, delta_view, surface_w, empty_h, p, dark);
        return;
    }

    // Zone 2: Chronological Visual Filmstrip (`98px` tall `ScrollArea::horizontal`)
    paint_delta_filmstrip(
        ui,
        view,
        state,
        ledger,
        delta_service,
        delta_view,
        &filtered_indices,
        &mut selected_idx,
        surface_w,
        p,
        dark,
    );

    // Prefetch adjacent revisions so ←/→ and playback stepping feel instantaneous
    if selected_idx > 0 {
        if let Some(prev_rev) = filtered_indices
            .get(selected_idx.saturating_sub(1))
            .and_then(|&idx| ledger.revisions.get(idx))
        {
            delta_service.request(prev_rev.delta_key(), Priority::Prefetch);
        }
    }
    if selected_idx.saturating_add(1) < total {
        if let Some(next_rev) = filtered_indices
            .get(selected_idx.saturating_add(1))
            .and_then(|&idx| ledger.revisions.get(idx))
        {
            delta_service.request(next_rev.delta_key(), Priority::Prefetch);
        }
    }

    // Zone 3: Full Interactive Visual Diff Canvas (fills all remaining height, ~460–540px+)
    let Some(selected_rev) = ledger
        .revisions
        .get(filtered_indices[selected_idx.min(total.saturating_sub(1))])
    else {
        return;
    };
    let delta = delta_service.get_or_request(selected_rev.delta_key(), Priority::Interactive);

    let remaining_h = (delta_rect.bottom() - ui.cursor().min.y).max(180.0_f32);
    let inner_margin = Margin::symmetric(10, 8);
    let inner_w =
        (surface_w - f32::from(inner_margin.left + inner_margin.right) - 2.0_f32).max(180.0_f32);
    let inner_h =
        (remaining_h - f32::from(inner_margin.top + inner_margin.bottom) - 2.0_f32).max(150.0_f32);

    let folio_resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .shadow(widgets::folio_shadow(dark))
        .inner_margin(inner_margin)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(inner_h);
            let prov_h = 20.0_f32;
            paint_delta_revision_source_strip(ui, view, selected_rev, inner_w, prov_h, p, dark);
            let rule_y = ui.cursor().min.y - 3.0_f32;
            ui.painter().hline(
                ui.cursor().left()..=ui.cursor().left() + inner_w,
                rule_y,
                Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.85_f32)),
            );
            let inspector_h = (inner_h - prov_h - 6.0_f32).max(120.0_f32);
            delta_ui::paint_delta_inspector(
                ui,
                selected_rev,
                delta.as_deref(),
                delta_service,
                &mut delta_view.inspector,
                inspector_h,
                false,
                p,
                dark,
            );
        });
    if dark {
        let fr = folio_resp.response.rect;
        ui.painter().line_segment(
            [
                pos2(fr.left() + 12.0_f32, fr.top() + 1.0_f32),
                pos2(fr.right() - 12.0_f32, fr.top() + 1.0_f32),
            ],
            Stroke::new(1.0_f32, p.specular),
        );
    }
}

fn revision_source_badge(
    source: &RevisionSource,
    p: theme::Palette,
) -> (&'static str, &'static str, Color32) {
    match source {
        RevisionSource::Workspace { .. } => ("WORKSPACE", "Shared", TEAL),
        RevisionSource::Asset { .. } => ("ASSET", "Asset", p.purple),
    }
}

fn format_revision_source_tooltip(source: &RevisionSource) -> String {
    match source {
        RevisionSource::Workspace {
            tool,
            path_rev,
            replacements,
        } => {
            let mut tip = String::from("Shared workspace file change");
            if !tool.is_empty() {
                tip.push_str(&format!("\nTool: {tool} · edit #{path_rev}"));
            } else {
                tip.push_str(&format!("\nWorkspace edit #{path_rev}"));
            }
            if let Some(n) = replacements.filter(|&n| n > 0) {
                let noun = if n == 1 { "replacement" } else { "replacements" };
                tip.push_str(&format!(" · {n} {noun}"));
            }
            tip
        }
        RevisionSource::Asset {
            asset_id,
            revision,
            tool,
        } => {
            let mut tip = format!("Published library asset\nAsset: {asset_id}@{revision}");
            if !tool.is_empty() {
                tip.push_str(&format!(" · {tool}"));
            }
            tip
        }
    }
}

fn paint_delta_inline_pill(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    muted_style: bool,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let fill = if muted_style {
        p.field
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let mut rt = RichText::new(label).monospace().size(9.0_f32).color(ink);
    if !muted_style {
        rt = rt.strong().extra_letter_spacing(0.4_f32);
    }
    let galley = WidgetText::from(rt)
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(sz.x + 10.0_f32, (sz.y + 3.0_f32).clamp(15.0_f32, 18.0_f32)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(
            0.75_f32,
            ink.gamma_multiply(if muted_style { 0.28_f32 } else { 0.42_f32 }),
        ),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_revision_source_strip(
    ui: &mut Ui,
    view: &View,
    rev: &FileRevision,
    width: f32,
    height: f32,
    p: theme::Palette,
    dark: bool,
) {
    let who = if rev.persona_id.is_empty() {
        "Workspace"
    } else {
        view.model.label(&rev.persona_id)
    };
    let person_col = if rev.persona_id.is_empty() {
        TEAL
    } else {
        view.color(&rev.persona_id)
    };
    let person_ink = p.ink_on(person_col, p.panel);
    let rev_badge = rev.rev_badge();
    let (source_label, _, source_tone) = revision_source_badge(&rev.source, p);
    let tool_name = match &rev.source {
        RevisionSource::Workspace { tool, .. } | RevisionSource::Asset { tool, .. } => {
            tool.as_str()
        }
    };
    let time_txt = clock(rev.created);
    let who_cap = if width < 360.0_f32 { 14 } else { 24 };

    ui.allocate_ui_with_layout(
        vec2(width, height),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(width);
            egui::Sides::new()
                .height(height)
                .spacing(8.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        let (dot_r, _) =
                            ui.allocate_exact_size(vec2(7.0_f32, height), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_r.center(), 3.0_f32, person_ink);
                        ui.add(
                            egui::Label::new(
                                RichText::new(clip(who, who_cap))
                                    .size(11.0_f32)
                                    .strong()
                                    .color(person_ink),
                            )
                            .truncate()
                            .selectable(false),
                        );
                        let _ = paint_delta_inline_pill(ui, &rev_badge, p.muted, true, p, dark);
                        let src_resp =
                            paint_delta_inline_pill(ui, source_label, source_tone, false, p, dark);
                        if src_resp.hovered() && tooltips_allowed(ui, view) {
                            src_resp.on_hover_text(format_revision_source_tooltip(&rev.source));
                        }
                    },
                    |ui| {
                        // Right-to-left: rightmost widget first
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        ui.add(
                            egui::Label::new(
                                RichText::new(&time_txt)
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            )
                            .extend()
                            .selectable(false),
                        );
                        if !tool_name.is_empty() && width >= 420.0_f32 {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("·")
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                )
                                .extend()
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tool_name)
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                )
                                .extend()
                                .selectable(false),
                            );
                        }
                    },
                );
        },
    );
}

#[derive(Clone)]
struct DeltaFileChipInfo {
    full_path: String,
    short_name: String,
    count: usize,
    tone: Color32,
}

fn delta_file_chip_rank(rev: &FileRevision) -> u8 {
    let name_lc = rev.short_name().to_ascii_lowercase();
    if name_lc.starts_with('.') || name_lc.starts_with('~') {
        return 8;
    }
    let ext = rev.ext();
    match ext.as_str() {
        "kicad_pcb" => 0,
        "kicad_sch" => 1,
        "drc" | "erc" | "rpt" => 2,
        "json" if name_lc.contains("drc") || name_lc.contains("erc") => 2,
        "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => 3,
        "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cc" | "go"
        | "sh" | "bash" => 4,
        "json" | "jsonl" | "csv" | "tsv" | "yaml" | "yml" | "toml" | "xml" => 5,
        "kicad_mod" | "kicad_sym" | "kicad_pro" | "spice" | "cir" | "net" => 6,
        "md" | "markdown" | "txt" | "ipynb" | "pdf" => 7,
        _ => {
            let media = rev.current.media.to_ascii_lowercase();
            if media.contains("svg") || media.starts_with("image/") {
                3
            } else if media.contains("json") {
                5
            } else if media.starts_with("text/") {
                7
            } else {
                8
            }
        }
    }
}

fn collect_top_delta_files_indices(
    ledger: &FileRevisionLedger,
    rev_indices: &[usize],
    active_filter: Option<&str>,
    p: theme::Palette,
) -> Vec<DeltaFileChipInfo> {
    let mut stats: BTreeMap<&str, (usize, i64, &FileRevision)> = BTreeMap::new();
    for &idx in rev_indices {
        let Some(rev) = ledger.revisions.get(idx) else {
            continue;
        };
        stats
            .entry(rev.current.path.as_str())
            .and_modify(|(cnt, max_ord, latest)| {
                *cnt = cnt.saturating_add(1);
                if rev.sort_order >= *max_ord {
                    *max_ord = rev.sort_order;
                    *latest = rev;
                }
            })
            .or_insert((1, rev.sort_order, rev));
    }
    let mut ranked: Vec<(&str, usize, u8, i64, &FileRevision)> = stats
        .into_iter()
        .map(|(path, (cnt, ord, rev))| (path, cnt, delta_file_chip_rank(rev), ord, rev))
        .collect();
    ranked.sort_by(|a, b| {
        (b.1 > 1)
            .cmp(&(a.1 > 1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| a.0.cmp(b.0))
    });

    let mut chosen: Vec<(&str, usize, &FileRevision)> = Vec::with_capacity(MAX_DELTA_FILE_CHIPS);
    let mut seen_ranks = [false; 5];
    for &(path, cnt, rank, _, rev) in &ranked {
        if chosen.len() >= MAX_DELTA_FILE_CHIPS {
            break;
        }
        if cnt > 1 && (rank as usize) < seen_ranks.len() && !seen_ranks[rank as usize] {
            seen_ranks[rank as usize] = true;
            chosen.push((path, cnt, rev));
        }
    }
    for &(path, cnt, _, _, rev) in &ranked {
        if chosen.len() >= MAX_DELTA_FILE_CHIPS {
            break;
        }
        if !chosen.iter().any(|(p_existing, _, _)| *p_existing == path) {
            chosen.push((path, cnt, rev));
        }
    }

    if let Some(active) = active_filter {
        if !chosen.iter().any(|(path, _, _)| *path == active) {
            if let Some(&(path, cnt, _, _, rev)) =
                ranked.iter().find(|(path, _, _, _, _)| *path == active)
            {
                if chosen.len() >= MAX_DELTA_FILE_CHIPS {
                    chosen.pop();
                }
                chosen.push((path, cnt, rev));
            }
        }
    }

    chosen
        .into_iter()
        .map(|(path, count, rev)| DeltaFileChipInfo {
            full_path: path.to_owned(),
            short_name: rev.short_name().to_owned(),
            count,
            tone: revision_format_tone(rev, p),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_micro_header(
    ui: &mut Ui,
    view: &View,
    ledger: &FileRevisionLedger,
    delta_view: &mut StageDeltaView,
    top_files: &[DeltaFileChipInfo],
    filtered_indices: &[usize],
    selected_idx: &mut usize,
    surface_w: f32,
    ui_now: f64,
    p: theme::Palette,
    dark: bool,
) {
    let total = filtered_indices.len();
    let compact_controls = surface_w < 540.0_f32;
    let compact_title =
        surface_w < 780.0_f32 || (top_files.len() > 1 && surface_w < 1080.0_f32);
    let allow_tooltips = tooltips_allowed(ui, view);

    let (scope_full, scope_short): (String, String) = match delta_view.persona_filter.as_deref() {
        Some(pid) => {
            let lbl = view.model.label(pid).to_owned();
            (lbl.clone(), lbl)
        }
        None => ("All personas".to_owned(), "All".to_owned()),
    };

    let has_persona_filter = delta_view.persona_filter.is_some();
    let cur_file_filter = delta_view.file_filter.clone();
    let mut clear_persona_filter = false;
    let mut next_file_filter: Option<Option<String>> = None;

    egui::Sides::new()
        .height(DELTA_HEADER_H)
        .spacing(8.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let left_avail = ui.available_width().max(64.0_f32);
                let clear_reserve = if has_persona_filter { 26.0_f32 } else { 0.0_f32 };
                let title_budget_solo = (left_avail - clear_reserve).max(64.0_f32);
                let chip_reserve = if top_files.len() > 1 && left_avail >= 360.0_f32 {
                    124.0_f32
                } else {
                    0.0_f32
                };
                // Give persona/all scope labels generous width so "Solis" and "All personas"
                // never truncate awkwardly to "Soli..." / "All ...".
                let title_target_w = if chip_reserve > 0.0_f32 {
                    (title_budget_solo - chip_reserve)
                        .max(236.0_f32)
                        .min(title_budget_solo)
                } else {
                    title_budget_solo
                };
                let shape_title = |ui: &Ui, text: &str| {
                    WidgetText::from(
                        RichText::new(text)
                            .font(FontId::monospace(10.0_f32))
                            .strong()
                            .extra_letter_spacing(0.8_f32)
                            .color(p.muted),
                    )
                    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
                };

                let mut candidates: Vec<String> = Vec::with_capacity(6);
                if !compact_title {
                    candidates.push(format!("02–03 VISUAL DELTA STAGE · {scope_full} ({total})"));
                }
                candidates.push(format!("02–03 VISUAL DELTA · {scope_full} ({total})"));
                if scope_full != scope_short {
                    candidates.push(format!("02–03 VISUAL DELTA · {scope_short} ({total})"));
                }
                candidates.push(format!("02–03 DELTA · {scope_full} ({total})"));
                if scope_full != scope_short {
                    candidates.push(format!("02–03 DELTA · {scope_short} ({total})"));
                }
                candidates.push(format!("Δ {scope_short} ({total})"));

                let title_galley = candidates
                    .iter()
                    .find_map(|cand| {
                        let g = shape_title(ui, cand);
                        (g.size().x <= title_target_w).then_some(g)
                    })
                    .or_else(|| {
                        candidates.iter().find_map(|cand| {
                            let g = shape_title(ui, cand);
                            (g.size().x <= title_budget_solo).then_some(g)
                        })
                    })
                    .unwrap_or_else(|| {
                        let fallback = candidates.last().map(String::as_str).unwrap_or("");
                        WidgetText::from(
                            RichText::new(fallback)
                                .font(FontId::monospace(10.0_f32))
                                .strong()
                                .extra_letter_spacing(0.8_f32)
                                .color(p.muted),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            title_budget_solo,
                            TextStyle::Small,
                        )
                    });
                let tsz = title_galley.size();
                let (tr, _) =
                    ui.allocate_exact_size(vec2(tsz.x, DELTA_HEADER_H), Sense::hover());
                ui.painter().galley(
                    pos2(tr.left(), tr.center().y - tsz.y * 0.5_f32),
                    title_galley,
                    p.muted,
                );

                if has_persona_filter && ui.available_width() >= 22.0_f32 {
                    if paint_delta_chip_btn(
                        ui,
                        "×",
                        "Clear persona filter and show all personas",
                        p.accent,
                        true,
                        true,
                        allow_tooltips,
                        p,
                        dark,
                    ) {
                        clear_persona_filter = true;
                    }
                }

                // Compact file-path filter chips (All + up to 3 high-signal files) when room permits
                if top_files.len() > 1 && ui.available_width() >= 90.0_f32 {
                    let all_sel = cur_file_filter.is_none();
                    if paint_delta_chip_btn(
                        ui,
                        "All",
                        "Show changes across all files",
                        TEAL,
                        all_sel,
                        true,
                        allow_tooltips,
                        p,
                        dark,
                    ) {
                        next_file_filter = Some(None);
                    }
                    for f in top_files {
                        let is_sel =
                            cur_file_filter.as_deref() == Some(f.full_path.as_str());
                        let label = clip(&f.short_name, 18);
                        let (galley, est_w) = shape_delta_chip(ui, &label);
                        if est_w > ui.available_width() {
                            if !is_sel {
                                continue;
                            }
                            if est_w > ui.available_width() + 8.0_f32 {
                                break;
                            }
                        }
                        let tip = format!(
                            "{} ({} revision{})",
                            f.full_path,
                            f.count,
                            if f.count == 1 { "" } else { "s" }
                        );
                        if paint_delta_chip_btn_galley(
                            ui,
                            galley,
                            &tip,
                            f.tone,
                            is_sel,
                            true,
                            allow_tooltips,
                            p,
                            dark,
                        ) {
                            if is_sel {
                                next_file_filter = Some(None);
                            } else {
                                next_file_filter = Some(Some(f.full_path.clone()));
                            }
                        }
                    }
                }
            },
            |ui| {
                // `egui::Sides` right closure lays out right-to-left: add rightmost widgets FIRST.
                ui.spacing_mut().item_spacing.x = 4.0_f32;

                // Rightmost: `[↙ Stage graph]` button
                let back_label = if compact_controls {
                    "↙ Graph"
                } else {
                    "↙ Stage graph"
                };
                if paint_delta_chip_btn(
                    ui,
                    back_label,
                    "Return to 3-column Stage graph (Esc)",
                    p.accent,
                    true,
                    true,
                    allow_tooltips,
                    p,
                    dark,
                ) {
                    delta_view.collapse();
                }

                // `[Live ●]` toggle
                let live_label = if delta_view.follow_live {
                    "Live ●"
                } else {
                    "Live ○"
                };
                if paint_delta_chip_btn(
                    ui,
                    live_label,
                    if delta_view.follow_live {
                        "Following newest file changes live (click to lock step)"
                    } else {
                        "Jump to newest change and follow live updates"
                    },
                    TEAL,
                    delta_view.follow_live,
                    true,
                    allow_tooltips,
                    p,
                    dark,
                ) {
                    delta_view.follow_live = !delta_view.follow_live;
                    if delta_view.follow_live {
                        delta_view.playing = false;
                        if total > 0 {
                            *selected_idx = total.saturating_sub(1);
                            if let Some(rev) = ledger.revisions.get(filtered_indices[*selected_idx]) {
                                delta_view.selected_rev_id = Some(rev.id);
                            }
                        }
                    }
                }

                // `[▶ Play]` / `[|| Pause]`
                let play_label = if delta_view.playing {
                    if compact_controls { "||" } else { "|| Pause" }
                } else if compact_controls {
                    "▶"
                } else {
                    "▶ Play"
                };
                if paint_delta_chip_btn(
                    ui,
                    play_label,
                    if delta_view.playing {
                        "Pause visual diff playback"
                    } else {
                        "Auto-advance chronological diffs every 1.5s"
                    },
                    p.amber,
                    delta_view.playing,
                    total > 1,
                    allow_tooltips,
                    p,
                    dark,
                ) {
                    if delta_view.playing {
                        delta_view.playing = false;
                    } else if total > 1 {
                        delta_view.playing = true;
                        delta_view.follow_live = false;
                        delta_view.last_step_at = ui_now;
                        if selected_idx.saturating_add(1) >= total {
                            *selected_idx = 0;
                            if let Some(rev) = ledger.revisions.get(filtered_indices[0]) {
                                delta_view.selected_rev_id = Some(rev.id);
                            }
                        }
                    }
                }

                // `[▶]` step next
                let can_next = total > 0 && selected_idx.saturating_add(1) < total;
                if paint_delta_chip_btn(
                    ui,
                    "▶",
                    "Next revision (→)",
                    p.muted,
                    false,
                    can_next,
                    allow_tooltips,
                    p,
                    dark,
                ) && can_next
                {
                    *selected_idx = selected_idx.saturating_add(1);
                    if let Some(rev) = ledger.revisions.get(filtered_indices[*selected_idx]) {
                        delta_view.selected_rev_id = Some(rev.id);
                    }
                    delta_view.follow_live = false;
                    delta_view.playing = false;
                }

                // `Step K/N` readout
                let step_txt = if total == 0 {
                    "Step 0/0".to_owned()
                } else {
                    format!("Step {}/{total}", selected_idx.saturating_add(1))
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(step_txt)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    )
                    .extend()
                    .selectable(false),
                );

                // `[◀]` step prev
                let can_prev = total > 0 && *selected_idx > 0;
                if paint_delta_chip_btn(
                    ui,
                    "◀",
                    "Previous revision (←)",
                    p.muted,
                    false,
                    can_prev,
                    allow_tooltips,
                    p,
                    dark,
                ) && can_prev
                {
                    *selected_idx = selected_idx.saturating_sub(1);
                    if let Some(rev) = ledger.revisions.get(filtered_indices[*selected_idx]) {
                        delta_view.selected_rev_id = Some(rev.id);
                    }
                    delta_view.follow_live = false;
                    delta_view.playing = false;
                }
            },
        );

    if clear_persona_filter {
        delta_view.persona_filter = None;
        delta_view.file_filter = None;
        delta_view.playing = false;
    } else if let Some(new_filter) = next_file_filter {
        delta_view.file_filter = new_filter;
        delta_view.playing = false;
    }
}

fn shape_delta_chip(ui: &Ui, label: &str) -> (Arc<egui::Galley>, f32) {
    let galley = WidgetText::from(RichText::new(label).monospace().size(9.8_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let w = galley.size().x.ceil() + 12.0_f32;
    (galley, w)
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_chip_btn(
    ui: &mut Ui,
    label: &str,
    tip: &str,
    tone: Color32,
    active: bool,
    enabled: bool,
    allow_tooltips: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let (galley, _) = shape_delta_chip(ui, label);
    paint_delta_chip_btn_galley(ui, galley, tip, tone, active, enabled, allow_tooltips, p, dark)
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_chip_btn_galley(
    ui: &mut Ui,
    galley: Arc<egui::Galley>,
    tip: &str,
    tone: Color32,
    active: bool,
    enabled: bool,
    allow_tooltips: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let sz = galley.size();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(sz.x + 11.0_f32, (sz.y + 5.0_f32).clamp(19.0_f32, DELTA_HEADER_H)),
        sense,
    );
    let hovered = enabled && resp.hovered();
    let fill = if !enabled {
        p.field.gamma_multiply(0.55_f32)
    } else if active {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else if hovered {
        p.hover
    } else {
        p.field
    };
    let ink = if !enabled {
        p.muted.gamma_multiply(0.45_f32)
    } else if active {
        p.ink_on(tone, fill)
    } else if tone == p.muted {
        if hovered { p.text } else { p.muted }
    } else {
        p.ink_on(tone, fill)
    };
    let stroke_col = if !enabled {
        p.hairline
    } else if active {
        ink.gamma_multiply(0.72_f32)
    } else if hovered {
        p.border.lerp_to_gamma(ink, 0.45_f32)
    } else {
        p.border
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(7), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(if active { 1.0_f32 } else { 0.75_f32 }, stroke_col),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
    let resp = if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    stage_hover_text(resp, allow_tooltips, tip).clicked() && enabled
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_filmstrip(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    filtered_indices: &[usize],
    selected_idx: &mut usize,
    surface_w: f32,
    p: theme::Palette,
    dark: bool,
) {
    let total = filtered_indices.len();
    let frame_margin = Margin::symmetric(6, 4);
    let inner_w =
        (surface_w - f32::from(frame_margin.left + frame_margin.right) - 2.0_f32).max(160.0_f32);
    let scroll_h =
        (DELTA_FILMSTRIP_H - f32::from(frame_margin.top + frame_margin.bottom) - 2.0_f32)
            .max(DELTA_STEP_H);

    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(frame_margin)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(scroll_h);
            ui.set_max_height(scroll_h);

            let stride = DELTA_STEP_W + DELTA_STEP_GAP;
            let total_w = if total == 0 {
                1.0_f32
            } else {
                (total as f32) * DELTA_STEP_W
                    + (total.saturating_sub(1) as f32) * DELTA_STEP_GAP
            };

            egui::ScrollArea::horizontal()
                .id_salt((
                    "stage-delta-filmstrip",
                    delta_view.persona_filter.as_deref(),
                    delta_view.file_filter.as_deref(),
                ))
                .max_height(scroll_h)
                .min_scrolled_height(scroll_h)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    let (content_rect, _) =
                        ui.allocate_exact_size(vec2(total_w, DELTA_STEP_H), Sense::hover());

                    // Auto-scroll to active card ONLY on initial open or selection change (0.0 Hz idle)
                    let active_rev_id = filtered_indices
                        .get(*selected_idx)
                        .and_then(|&idx| ledger.revisions.get(idx))
                        .map(|r| r.id);
                    let selection_changed = !state.last_filmstrip_expanded
                        || state.last_filmstrip_rev_id != active_rev_id;
                    if selection_changed {
                        state.last_filmstrip_expanded = true;
                        state.last_filmstrip_rev_id = active_rev_id;
                        if total > 0 {
                            let sel_x = content_rect.left() + (*selected_idx as f32) * stride;
                            let sel_rect = Rect::from_min_size(
                                pos2(sel_x, content_rect.top()),
                                vec2(DELTA_STEP_W, DELTA_STEP_H),
                            );
                            let align = if delta_view.follow_live {
                                Some(Align::Max)
                            } else {
                                None
                            };
                            ui.scroll_to_rect(sel_rect.expand2(vec2(12.0_f32, 0.0_f32)), align);
                        }
                    }

                    let vis_start = ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                        .saturating_sub(1)
                        .min(total);
                    let vis_end = (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                        .saturating_add(2))
                    .max(vis_start)
                    .min(total);

                    for i in vis_start..vis_end {
                        let Some(rev) = ledger.revisions.get(filtered_indices[i]) else {
                            continue;
                        };
                        let card_x = content_rect.left() + (i as f32) * stride;
                        let card_rect = Rect::from_min_size(
                            pos2(card_x, content_rect.top()),
                            vec2(DELTA_STEP_W, DELTA_STEP_H),
                        );
                        let is_selected = i == *selected_idx;
                        let person_col = if rev.persona_id.is_empty() {
                            TEAL
                        } else {
                            view.color(&rev.persona_id)
                        };
                        let hovered = ui.rect_contains_pointer(card_rect);
                        let card_fill = if is_selected {
                            p.panel.lerp_to_gamma(
                                person_col,
                                if dark { 0.16_f32 } else { 0.09_f32 },
                            )
                        } else if hovered {
                            p.panel.lerp_to_gamma(p.hover, if dark { 0.50_f32 } else { 0.55_f32 })
                        } else {
                            p.panel
                        };
                        let card_border = if is_selected {
                            p.ink_on(person_col, card_fill)
                        } else if hovered {
                            p.border.lerp_to_gamma(p.ink_on(person_col, card_fill), 0.5_f32)
                        } else {
                            p.border
                        };

                        let painter = ui.painter().with_clip_rect(card_rect.intersect(ui.clip_rect()));
                        painter.rect_filled(card_rect, CornerRadius::same(7), card_fill);
                        painter.rect_stroke(
                            card_rect,
                            CornerRadius::same(7),
                            Stroke::new(if is_selected { 1.45_f32 } else { 0.85_f32 }, card_border),
                            StrokeKind::Inside,
                        );

                        // Row 1 (top 15px): `#k · rev_badge` | time
                        let row1_y = card_rect.top() + 4.0_f32;
                        let time_txt = clock(rev.created);
                        let time_g = WidgetText::from(
                            RichText::new(&time_txt)
                                .monospace()
                                .size(8.8_f32)
                                .color(p.muted),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let time_w = time_g.size().x;
                        let left_max = (DELTA_STEP_W - 12.0_f32 - time_w - 4.0_f32).max(28.0_f32);
                        let step_hdr = format!("#{} · {}", i.saturating_add(1), rev.rev_badge());
                        let step_col = if is_selected {
                            p.ink_on(person_col, card_fill)
                        } else {
                            p.muted
                        };
                        let hdr_g = WidgetText::from(
                            RichText::new(&step_hdr)
                                .monospace()
                                .size(9.0_f32)
                                .strong()
                                .color(step_col),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            left_max,
                            TextStyle::Small,
                        );
                        painter.galley(pos2(card_rect.left() + 6.0_f32, row1_y), hdr_g, step_col);
                        painter.galley(
                            pos2(card_rect.right() - 6.0_f32 - time_w, row1_y + 0.5_f32),
                            time_g,
                            p.muted,
                        );

                        // Row 2 (middle 120×44px): mini visual delta thumbnail
                        let thumb_rect = Rect::from_min_size(
                            pos2(card_rect.left() + 6.0_f32, card_rect.top() + 20.0_f32),
                            vec2(120.0_f32, 44.0_f32),
                        );
                        let delta =
                            delta_service.get_or_request(rev.delta_key(), Priority::Visible);
                        delta_ui::paint_delta_mini_thumb(
                            ui,
                            thumb_rect,
                            rev,
                            delta.as_deref(),
                            delta_service,
                            person_col,
                            p,
                            dark,
                        );

                        // Row 3 (bottom 15px): persona dot + truncated filename + Shared/Asset source pill
                        let row3_cy = card_rect.bottom() - 9.5_f32;
                        let (_, src_short, src_tone) = revision_source_badge(&rev.source, p);
                        let src_fill = widgets::dual_wash(p, dark, src_tone);
                        let src_ink = p.ink_on(src_tone, src_fill);
                        let src_g = WidgetText::from(
                            RichText::new(src_short)
                                .monospace()
                                .size(8.0_f32)
                                .strong()
                                .color(src_ink),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let src_sz = src_g.size();
                        let src_w = src_sz.x + 7.0_f32;
                        let src_h = (src_sz.y + 2.5_f32).clamp(12.0_f32, 14.0_f32);
                        let src_rect = Rect::from_min_size(
                            pos2(card_rect.right() - 6.0_f32 - src_w, row3_cy - src_h * 0.5_f32),
                            vec2(src_w, src_h),
                        );
                        painter.rect_filled(src_rect, CornerRadius::same(3), src_fill);
                        painter.rect_stroke(
                            src_rect,
                            CornerRadius::same(3),
                            Stroke::new(0.65_f32, src_ink.gamma_multiply(0.38_f32)),
                            StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(
                                src_rect.center().x - src_sz.x * 0.5_f32,
                                src_rect.center().y - src_sz.y * 0.5_f32,
                            ),
                            src_g,
                            src_ink,
                        );

                        let dot_col = p.ink_on(person_col, card_fill);
                        painter.circle_filled(
                            pos2(card_rect.left() + 8.5_f32, row3_cy),
                            2.3_f32,
                            dot_col,
                        );
                        let name_x = card_rect.left() + 14.0_f32;
                        let name_max_w = (src_rect.left() - 4.0_f32 - name_x).max(24.0_f32);
                        let name_rt = if is_selected {
                            RichText::new(rev.short_name())
                                .size(10.0_f32)
                                .strong()
                                .color(p.text)
                        } else {
                            RichText::new(rev.short_name()).size(10.0_f32).color(p.text)
                        };
                        let name_g = WidgetText::from(name_rt).into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            name_max_w,
                            TextStyle::Small,
                        );
                        painter.galley(
                            pos2(name_x, row3_cy - name_g.size().y * 0.5_f32),
                            name_g,
                            p.text,
                        );

                        // Subtle connecting chevron between consecutive step cards
                        if i.saturating_add(1) < total {
                            let cx = card_rect.right() + DELTA_STEP_GAP * 0.5_f32;
                            let cy = card_rect.center().y;
                            let chev_col = if is_selected || i.saturating_add(1) == *selected_idx {
                                p.ink(TEAL).gamma_multiply(0.85_f32)
                            } else {
                                p.muted.gamma_multiply(0.42_f32)
                            };
                            let chev_st = Stroke::new(1.2_f32, chev_col);
                            let cp = ui.painter();
                            cp.line_segment(
                                [pos2(cx - 2.2_f32, cy - 4.0_f32), pos2(cx + 2.2_f32, cy)],
                                chev_st,
                            );
                            cp.line_segment(
                                [pos2(cx + 2.2_f32, cy), pos2(cx - 2.2_f32, cy + 4.0_f32)],
                                chev_st,
                            );
                        }

                        // Clickable step interaction
                        let who = if rev.persona_id.is_empty() {
                            "Workspace"
                        } else {
                            view.model.label(&rev.persona_id)
                        };
                        let source_desc = match &rev.source {
                            RevisionSource::Workspace { .. } => "Workspace",
                            RevisionSource::Asset { .. } => "Asset",
                        };
                        let headline = revision_headline(rev, delta.as_deref());
                        let tip = format!(
                            "#{} {} ({} · {source_desc})\nBy {who} · {time_txt}\n{headline}",
                            i.saturating_add(1),
                            rev.current.path,
                            rev.rev_badge(),
                        );
                        let resp = stage_hover_text(
                            ui.interact(
                                card_rect,
                                ui.id().with(("delta-filmstrip-step", rev.id)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand),
                            tooltips_allowed(ui, view),
                            tip,
                        );
                        if resp.clicked() {
                            *selected_idx = i;
                            delta_view.selected_rev_id = Some(rev.id);
                            delta_view.follow_live = false;
                            delta_view.playing = false;
                            state.last_filmstrip_rev_id = Some(rev.id);
                        }
                    }
                });
        });
}

fn paint_delta_empty_surface(
    ui: &mut Ui,
    delta_view: &mut StageDeltaView,
    surface_w: f32,
    avail_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let has_filter = delta_view.persona_filter.is_some() || delta_view.file_filter.is_some();
    let inner_w = (surface_w - 32.0_f32).max(160.0_f32);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .shadow(widgets::folio_shadow(dark))
        .inner_margin(Margin::symmetric(16, 20))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height((avail_h - 42.0_f32).max(120.0_f32));
            ui.add_space(((avail_h - 140.0_f32) * 0.35_f32).clamp(8.0_f32, 96.0_f32));
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("VISUAL DELTA STAGE")
                        .monospace()
                        .size(10.0_f32)
                        .extra_letter_spacing(1.2_f32)
                        .color(p.muted),
                );
                ui.add_space(4.0_f32);
                ui.label(
                    RichText::new(if has_filter {
                        "No file revisions match this filter"
                    } else {
                        "No file revisions yet"
                    })
                    .size(16.0_f32)
                    .strong()
                    .color(p.text),
                );
                ui.add_space(4.0_f32);
                ui.label(
                    RichText::new(
                        "As personas write or edit workspace files and assets, live visual before→after diffs appear here.",
                    )
                    .size(12.0_f32)
                    .color(p.muted),
                );
                ui.add_space(12.0_f32);
                let btn_pad_x = ui.spacing().button_padding.x * 2.0_f32 + 2.0_f32;
                let btn_gap = 8.0_f32;
                let back_w = (WidgetText::from("↙ Stage graph")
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
                let reset_w = if has_filter {
                    (WidgetText::from(RichText::new("Show all changes").strong())
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Button,
                        )
                        .size()
                        .x
                        + btn_pad_x)
                        .ceil()
                } else {
                    0.0_f32
                };
                let row_w = if has_filter {
                    reset_w + btn_gap + back_w
                } else {
                    back_w
                };
                let row_h = ui.spacing().interact_size.y;
                ui.allocate_ui_with_layout(
                    vec2(row_w.min(inner_w), row_h),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = btn_gap;
                        if has_filter
                            && ui
                                .add_sized([reset_w, row_h], theme::primary("Show all changes"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                        {
                            delta_view.persona_filter = None;
                            delta_view.file_filter = None;
                        }
                        if ui
                            .add_sized(
                                [back_w, row_h],
                                egui::Button::new("↙ Stage graph")
                                    .wrap_mode(TextWrapMode::Extend),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            delta_view.collapse();
                        }
                    },
                );
            });
        });
}
