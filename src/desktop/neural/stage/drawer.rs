//! Right Focus drawer: everyday collaboration without leaving the Stage.
//! Inspects whatever is focused — holistic workspace pulse, live persona mind
//! & direct message channel, work & outcomes hub, outcome detail, delivery
//! review & direct artifact launcher, full event reader, or inline human
//! request responder — while deep tools stay one quiet click away.
use super::{
    canvas::StageDeltaView,
    chip, clock,
    model::{
        clip, outcome_is_withdrawn, AgreementSummary, DeliveryArtifact, DeliveryNode, Entry,
        EntryKind, NeedKind, Node, NowState, OutcomeNode, PersonaNow, StageModel, WorkNode,
    },
    state_color,
    stream::{self, StreamMonitorState},
    Action, Actions, Focus, Tool, View,
};
use super::super::data;
use super::super::widgets::{
    dual_border, dual_wash, paint_dashed_circle, palette_is_dark, radar_zero_dashes,
    RADAR_ZERO_RATIO,
};
use crate::desktop::{
    delta::{
        service::{DeltaService, Priority},
        ui::{paint_delta_inspector, paint_delta_mini_thumb, DeltaInspectorState},
        DeltaResult, FileRevision, FileRevisionLedger, RevisionSource,
    },
    design,
    flow::{
        CommandRunSummary, FlowDetail, FlowRelay, FlowRelayKind, NextTurnReaction,
        PersonaFlowSummary, RelayTarget, TurnResponseSummary,
    },
    theme,
};
use eframe::egui::{self, pos2, vec2, Color32, FontId, Pos2, RichText, Sense, Stroke, Ui};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{mpsc, Arc},
};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
const WORK_LIST_PAGE_SIZE: usize = 12;
const WORK_DELIVERY_SEARCH_CAP: usize = 40;
const QUICK_PEEK_CACHE_CAP: usize = 16;
const QUICK_PEEK_MAX_BYTES: usize = 12_288;
const QUICK_PEEK_MAX_LINES: usize = 18;
const QUICK_PEEK_MAX_CHARS: usize = 1100;

struct TimelineCache {
    timeline_generation: u64,
    timeline_len: usize,
    focus: Focus,
    limit: usize,
    indices: Vec<usize>,
}

struct DeliverySearchCache {
    model_generation: u64,
    work_id: String,
    query: String,
    matches: Vec<String>,
}

enum QuickPeekBody {
    Markdown(String),
    Json(String),
    Text(String),
    Binary { summary: String },
    Error(String),
}

struct QuickPeekLoaded {
    body: QuickPeekBody,
    truncated: bool,
    total_bytes: Option<u64>,
}

struct QuickPeekEntry {
    loaded: Option<QuickPeekLoaded>,
    rx: Option<mpsc::Receiver<QuickPeekLoaded>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DrawerOutputStreamTab {
    #[default]
    All,
    Stdout,
    Stderr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DrawerPassFilter {
    #[default]
    All,
    Sent,
    Recv,
    SelfLoop,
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
    show_all_outcomes_persona: String,
    show_all_deliveries_persona: String,
    peek_ref: Option<String>,
    peek_cache: BTreeMap<String, QuickPeekEntry>,
    timeline_cache: Option<TimelineCache>,
    delivery_search_cache: Option<DeliverySearchCache>,
    pub(crate) delta_inspector: DeltaInspectorState,
    last_delta_scroll_rev: Option<u64>,
    cmd_index_by_persona: BTreeMap<String, usize>,
    cmd_stream_tab: DrawerOutputStreamTab,
    cmd_expanded: bool,
    response_expanded_persona: Option<String>,
    pass_filter: DrawerPassFilter,
    show_all_passes_persona: Option<String>,
}

impl State {
    fn cached_timeline(
        &mut self,
        timeline_generation: u64,
        timeline_len: usize,
        key_focus: &Focus,
        limit: usize,
        compute: impl FnOnce() -> Vec<usize>,
    ) -> &[usize] {
        let hit = self.timeline_cache.as_ref().is_some_and(|c| {
            c.timeline_generation == timeline_generation
                && c.timeline_len == timeline_len
                && c.focus == *key_focus
                && c.limit == limit
        });
        if !hit {
            self.timeline_cache = Some(TimelineCache {
                timeline_generation,
                timeline_len,
                focus: key_focus.clone(),
                limit,
                indices: compute(),
            });
        }
        self.timeline_cache
            .as_ref()
            .map_or(&[], |c| c.indices.as_slice())
    }

    fn cached_delivery_search(&mut self, model: &StageModel, w: &WorkNode) -> &[String] {
        let trimmed = self.delivery_search.trim();
        let hit = self.delivery_search_cache.as_ref().is_some_and(|c| {
            c.model_generation == model.generation
                && c.work_id == w.id
                && c.query == trimmed
        });
        if !hit {
            let query_lower = trimmed.to_ascii_lowercase();
            let is_ascii = query_lower.is_ascii();
            let unicode_lower = if is_ascii {
                None
            } else {
                Some(trimmed.to_lowercase())
            };
            let matches_text = |haystack: &str| -> bool {
                if is_ascii {
                    contains_ascii_ci(haystack, &query_lower)
                } else if let Some(ref uq) = unicode_lower {
                    haystack.to_lowercase().contains(uq.as_str())
                } else {
                    true
                }
            };
            let matches: Vec<String> = w
                .deliveries
                .iter()
                .filter(|r| {
                    model.delivery(r).is_some_and(|d| {
                        matches_text(&d.title)
                            || matches_text(&d.scope)
                            || matches_text(model.label(&d.owner))
                            || d.artifacts
                                .iter()
                                .any(|a| matches_text(&a.name) || matches_text(&a.path))
                    })
                })
                .cloned()
                .collect();
            self.delivery_search_cache = Some(DeliverySearchCache {
                model_generation: model.generation,
                work_id: w.id.clone(),
                query: trimmed.to_owned(),
                matches,
            });
        }
        self.delivery_search_cache
            .as_ref()
            .map_or(&[], |c| c.matches.as_slice())
    }
}

fn contains_ascii_ci(haystack: &str, needle_ascii_lower: &str) -> bool {
    if needle_ascii_lower.is_empty() {
        return true;
    }
    let hb = haystack.as_bytes();
    let nb = needle_ascii_lower.as_bytes();
    if nb.len() > hb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| {
        w.iter()
            .zip(nb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

/// Paint the drawer contents (the caller owns the side panel).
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
                        Focus::None => overview(
                            ui,
                            view,
                            state,
                            stream,
                            ledger,
                            delta_service,
                            delta_view,
                            focus,
                            actions,
                        ),
                        Focus::Persona(id) => persona(
                            ui,
                            view,
                            state,
                            stream,
                            ledger,
                            delta_service,
                            delta_view,
                            &id,
                            focus,
                            actions,
                        ),
                        Focus::Work(id) => work(ui, view, state, &id, focus, actions),
                        Focus::Outcome(r) => outcome(ui, view, state, ledger, &r, focus, actions),
                        Focus::Delivery(r) => delivery(
                            ui,
                            view,
                            state,
                            ledger,
                            delta_service,
                            delta_view,
                            &r,
                            focus,
                            actions,
                        ),
                        Focus::Event(seq) => event(ui, view, state, seq, focus, actions),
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

fn utf8_tail_ellipsis(text: &str, max_chars: usize, keep_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max_chars {
        return trimmed.to_owned();
    }
    let mut rev = trimmed.char_indices().rev();
    let mut keep_start: Option<usize> = None;
    let mut exceeded = false;
    for seen in 1..=max_chars.saturating_add(1) {
        let Some((byte_idx, _)) = rev.next() else {
            break;
        };
        if seen == keep_chars {
            keep_start = Some(byte_idx);
        }
        if seen > max_chars {
            exceeded = true;
            break;
        }
    }
    if exceeded {
        if let Some(start) = keep_start {
            return format!("…{}", trimmed[start..].trim_start());
        }
    }
    trimmed.to_owned()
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
    actions: &mut Actions,
    show_clear: bool,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let row_w = ui.available_width().max(80.0_f32);
    ui.allocate_ui_with_layout(
        vec2(row_w, 22.0_f32),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.set_width(row_w);
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            let border_col = if dark { p.hairline } else { p.border };
            let collapse_btn = egui::Button::new(RichText::new("›").size(13.5_f32).color(p.muted))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(0.8_f32, border_col))
                .corner_radius(5)
                .min_size(vec2(20.0_f32, 20.0_f32));
            if ui
                .add(collapse_btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Collapse focus drawer for more Stage space")
                .clicked()
            {
                actions.push(Action::ToggleDrawer);
            }
            if show_clear {
                let btn = egui::Button::new(RichText::new("×").size(13.5_f32).color(p.muted))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(0.8_f32, border_col))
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
            }
            ui.add_space(4.0_f32);

            let left_w = ui.available_width().max(0.0_f32);
            ui.allocate_ui_with_layout(
                vec2(left_w, 22.0_f32),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(left_w);
                    ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                    ui.spacing_mut().item_spacing.x = 6.0_f32;

                    let eye_col = eyebrow_tone.map_or(p.muted, |c| p.ink(c));
                    let eye_g = egui::WidgetText::from(
                        RichText::new(eyebrow.to_uppercase())
                            .monospace()
                            .size(10.0_f32)
                            .color(eye_col)
                            .extra_letter_spacing(1.2_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        left_w.max(1.0_f32),
                        egui::FontSelection::Default,
                    );
                    let eye_sz = eye_g.size();
                    let (eye_r, eye_resp) = ui.allocate_exact_size(
                        vec2(eye_sz.x.min(left_w).ceil().max(1.0_f32), 20.0_f32),
                        Sense::hover(),
                    );
                    ui.painter().galley(
                        pos2(eye_r.left(), eye_r.center().y - eye_sz.y * 0.5_f32),
                        eye_g,
                        eye_col,
                    );

                    if let Some(crumb) = breadcrumb.map(str::trim).filter(|s| !s.is_empty()) {
                        let rem_w = ui.available_width().max(0.0_f32);
                        let fill = p.header;
                        let ink = p.ink_on(p.muted, fill);
                        let mut painted_crumb = false;

                        if let Some(short_ts) = crumb.strip_suffix(" UTC") {
                            let candidate = if rem_w >= 90.0_f32 {
                                Some(crumb)
                            } else if rem_w >= 48.0_f32 {
                                Some(short_ts.trim())
                            } else {
                                None
                            };
                            if let Some(ts_txt) = candidate.filter(|s| !s.is_empty()) {
                                let g = egui::WidgetText::from(
                                    RichText::new(ts_txt).size(11.0_f32).strong().color(ink),
                                )
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Extend),
                                    f32::INFINITY,
                                    egui::FontSelection::Default,
                                );
                                let gsz = g.size();
                                let pill_w = (gsz.x + 14.0_f32).ceil();
                                let pill_h = (gsz.y + 4.0_f32).ceil();
                                if pill_w <= rem_w + 0.5_f32 {
                                    let (pr, presp) = ui.allocate_exact_size(
                                        vec2(pill_w, pill_h),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect(
                                        pr,
                                        6,
                                        fill,
                                        Stroke::new(0.8_f32, p.border),
                                        egui::StrokeKind::Inside,
                                    );
                                    ui.painter().galley(
                                        pos2(
                                            pr.left() + 7.0_f32,
                                            pr.center().y - gsz.y * 0.5_f32,
                                        ),
                                        g,
                                        ink,
                                    );
                                    if ts_txt != crumb {
                                        presp.on_hover_text(crumb);
                                    }
                                    painted_crumb = true;
                                }
                            }
                        } else if rem_w >= 64.0_f32 {
                            let max_text_w = (rem_w - 14.0_f32).max(16.0_f32);
                            let g = egui::WidgetText::from(
                                RichText::new(crumb).size(11.0_f32).strong().color(ink),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                max_text_w,
                                egui::FontSelection::Default,
                            );
                            let gsz = g.size();
                            let pill_w = (gsz.x.min(max_text_w) + 14.0_f32)
                                .ceil()
                                .min(rem_w);
                            let pill_h = (gsz.y + 4.0_f32).ceil();
                            let (pr, presp) =
                                ui.allocate_exact_size(vec2(pill_w, pill_h), Sense::hover());
                            ui.painter().rect(
                                pr,
                                6,
                                fill,
                                Stroke::new(0.8_f32, p.border),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().galley(
                                pos2(
                                    pr.left() + 7.0_f32,
                                    pr.center().y - gsz.y * 0.5_f32,
                                ),
                                g,
                                ink,
                            );
                            presp.on_hover_text(crumb);
                            painted_crumb = true;
                        }

                        if !painted_crumb {
                            eye_resp.on_hover_text(crumb);
                        }
                    }
                },
            );
        },
    );
    if !title.is_empty() {
        ui.add_space(2.0_f32);
        ui.add(egui::Label::new(design::safe_display(title, 22.0_f32, p.text)).wrap());
    }
    ui.add_space(6.0_f32);
}

fn section(ui: &mut Ui, label: &str) {
    section_with_meta(ui, label, None);
}

fn section_with_meta(ui: &mut Ui, label: &str, meta: Option<&str>) {
    let p = theme::palette(ui);
    ui.add_space(12.0_f32);
    if let Some(m) = meta.filter(|s| !s.is_empty()) {
        egui::Sides::new().shrink_left().spacing(6.0_f32).show(
            ui,
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(label.to_uppercase())
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted)
                            .extra_letter_spacing(1.1_f32),
                    )
                    .truncate(),
                );
            },
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(m).monospace().size(10.0_f32).color(p.muted))
                        .wrap_mode(egui::TextWrapMode::Extend),
                );
            },
        );
    } else {
        ui.add(
            egui::Label::new(
                RichText::new(label.to_uppercase())
                    .monospace()
                    .size(10.0_f32)
                    .color(p.muted)
                    .extra_letter_spacing(1.1_f32),
            )
            .truncate(),
        );
    }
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
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        })
        .response;
    design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, tone, p, dark);
}

fn drawer_markdown(ui: &mut Ui, text: &str) {
    ui.scope(|ui| {
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(13.0_f32));
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Monospace, FontId::monospace(11.5_f32));
        theme::message_body(ui, text);
    });
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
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
    // Reserve background slot BEFORE painting card contents so hover tint never washes out text.
    let bg_slot = ui.painter().add(egui::Shape::Noop);
    let inner = egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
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
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if selected {
        p.selection
    } else if hovered {
        let hover_tint = tone.unwrap_or(p.accent);
        p.canvas
            .lerp_to_gamma(hover_tint, if dark { 0.10_f32 } else { 0.065_f32 })
    } else {
        match tone {
            Some(c) => p.canvas.lerp_to_gamma(c, if dark { 0.04_f32 } else { 0.025_f32 }),
            None => p.canvas,
        }
    };
    let stroke = if selected {
        Stroke::new(1.25_f32, tone.map_or(p.accent, |c| p.ink(c)))
    } else if hovered {
        let hover_border = tone
            .map(|c| dual_border(p, dark, c))
            .unwrap_or_else(|| p.border.lerp_to_gamma(p.muted, 0.55_f32));
        Stroke::new(1.0_f32, hover_border)
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    let corner = egui::CornerRadius::same(8);
    ui.painter().set(
        bg_slot,
        egui::Shape::Vec(vec![
            egui::epaint::RectShape::filled(rect, corner, fill).into(),
            egui::epaint::RectShape::stroke(rect, corner, stroke, egui::StrokeKind::Inside).into(),
        ]),
    );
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

fn delta_pill_button(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let (fill, border, ink) = if !enabled {
        (
            Color32::TRANSPARENT,
            if dark {
                p.hairline
            } else {
                p.border.gamma_multiply(0.7_f32)
            },
            p.muted.gamma_multiply(0.55_f32),
        )
    } else if active {
        let f = dual_wash(p, dark, tone);
        (f, dual_border(p, dark, tone), p.ink_on(tone, f))
    } else {
        let f = p
            .panel
            .lerp_to_gamma(tone, if dark { 0.08_f32 } else { 0.05_f32 });
        let b = if dark {
            p.border
        } else {
            p.border.lerp_to_gamma(tone, 0.25_f32)
        };
        (f, b, p.ink_on(tone, f))
    };
    let btn = egui::Button::new(RichText::new(label).size(10.5_f32).strong().color(ink))
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, border))
        .corner_radius(5)
        .min_size(vec2(0.0_f32, 20.0_f32))
        .wrap_mode(egui::TextWrapMode::Extend);
    let resp = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(5.5_f32, 2.0_f32);
            ui.spacing_mut().interact_size = vec2(0.0_f32, 20.0_f32);
            ui.add_enabled(enabled, btn)
        })
        .inner;
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn revision_source_tag(rev: &FileRevision, p: theme::Palette) -> (&'static str, Color32) {
    match &rev.source {
        RevisionSource::Workspace { .. } => ("Shared", p.amber),
        RevisionSource::Asset { .. } => ("Asset", TEAL),
    }
}

fn revision_source_description(rev: &FileRevision) -> &'static str {
    match &rev.source {
        RevisionSource::Workspace { .. } => "Shared workspace edit",
        RevisionSource::Asset { .. } => "Retained asset",
    }
}

fn micro_source_tag(ui: &mut Ui, label: &str, tone: Color32) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = dual_wash(p, dark, tone);
    let border = dual_border(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let rich = RichText::new(label)
        .monospace()
        .size(8.8_f32)
        .strong()
        .color(ink);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let size = vec2(
        (galley.size().x + 7.0_f32).ceil(),
        (galley.size().y + 2.0_f32).ceil(),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        3,
        fill,
        Stroke::new(0.7_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.left() + 3.5_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
}

fn delta_rev_headline(rev: &FileRevision, delta: Option<&DeltaResult>) -> String {
    if let Some(h) = delta
        .map(|d| d.headline.trim())
        .filter(|s| !s.is_empty())
    {
        return h.to_owned();
    }
    if let Some(desc) = non_empty(&rev.description) {
        return clip(desc, 110);
    }
    let badge = rev.rev_badge();
    match rev.byte_delta() {
        Some(bd) if bd > 0 => format!("{badge} · +{}", format_bytes(bd as u64)),
        Some(bd) if bd < 0 => format!("{badge} · -{}", format_bytes(bd.unsigned_abs())),
        _ => badge,
    }
}

fn find_revision_for_artifact<'a>(
    ledger: &'a FileRevisionLedger,
    artifact: &DeliveryArtifact,
) -> Option<&'a FileRevision> {
    let art_ref = artifact.reference.trim();
    if !art_ref.is_empty() {
        if let Some(rev) = ledger
            .revisions
            .iter()
            .rev()
            .find(|r| r.current.reference == art_ref)
        {
            return Some(rev);
        }
        if let Some(digest) = art_ref.strip_prefix("object:") {
            if !digest.is_empty() {
                let art_path = artifact.path.trim().trim_start_matches("./");
                if let Some(rev) = ledger.revisions.iter().rev().find(|r| {
                    r.current.blob_digest == digest
                        && (art_path.is_empty()
                            || r.current.path.trim().trim_start_matches("./") == art_path)
                }) {
                    return Some(rev);
                }
            }
        }
    }
    let art_path = artifact.path.trim();
    if !art_path.is_empty() {
        if let Some(rev) = ledger.path_revisions(art_path).last().copied() {
            return Some(rev);
        }
        let norm = art_path.trim_start_matches("./");
        if let Some(rev) = ledger
            .revisions
            .iter()
            .rev()
            .find(|r| r.current.path.trim().trim_start_matches("./") == norm)
        {
            return Some(rev);
        }
    }
    None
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

fn compact_work_pill(ui: &mut Ui, model: &StageModel, id: &str, focus: &mut Focus) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let title = model.work_title(id);
    let tone = p.accent;
    let fill = p
        .panel
        .lerp_to_gamma(tone, if dark { 0.10_f32 } else { 0.07_f32 });
    let ink = p.ink_on(tone, fill);
    let rich = RichText::new(title).size(11.5_f32).color(ink);
    let pad_x = 8.0_f32;
    let pad_y = 2.5_f32;
    let avail_w = ui.available_width().max(24.0_f32);
    let max_text_w = (avail_w - pad_x * 2.0_f32).max(16.0_f32);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::FontSelection::Default,
    );
    let size = vec2(
        (galley.size().x + pad_x * 2.0_f32).ceil().min(avail_w),
        (galley.size().y + pad_y * 2.0_f32).ceil().max(21.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(title);
    let hovered = resp.hovered() || resp.has_focus();
    let paint_fill = if hovered {
        p.panel
            .lerp_to_gamma(tone, if dark { 0.17_f32 } else { 0.12_f32 })
    } else {
        fill
    };
    let border_col = if hovered {
        dual_border(p, dark, tone)
    } else {
        ink.gamma_multiply(0.45_f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        9,
        paint_fill,
        Stroke::new(0.8_f32, border_col),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.left() + pad_x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if resp.clicked() {
        *focus = Focus::Work(id.to_owned());
    }
}

fn live_dock_action_label(stream: &StreamMonitorState) -> (&'static str, &'static str) {
    match stream.size {
        stream::DockSize::Ticker => (
            "Expand Live Dock ↗",
            "Expand the Always-Live Bottom Dock",
        ),
        stream::DockSize::Docked | stream::DockSize::Expanded => (
            "Focus Live Stream",
            "Focus live thoughts and neural cadence in the Always-Live Dock",
        ),
    }
}

fn persona_chip(ui: &mut Ui, view: &View, id: &str, focus: &mut Focus) {
    if chip(ui, view.model.label(id), view.color(id), false).clicked() {
        *focus = Focus::Persona(id.to_owned());
    }
}

fn humanize_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == "claimed_complete" {
        return "Complete".to_owned();
    }
    let clean = trimmed.replace('_', " ");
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
        "withdrawn" => p.muted,
        _ => p.muted,
    }
}

fn ownership_state_color(state: &str, p: theme::Palette) -> Color32 {
    match state {
        "owned" | "accepted" | "claimed" | "claimed_complete" | "committed" => theme::GREEN,
        "waiting_owner" | "pending" | "invited" | "proposed" => p.amber,
        "unowned" | "unclaimed" | "declined" | "disputed" => CORAL,
        "withdrawn" => p.muted,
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
    let withdrawn = outcome_is_withdrawn(o);
    let tone = if withdrawn {
        p.muted
    } else {
        outcome_state_color(&o.state, p)
    };
    let card_tone = (!withdrawn).then_some(tone);
    let selected = *focus == Focus::Outcome(reference.to_owned());
    let title = non_empty(&o.short_title)
        .map(str::to_owned)
        .unwrap_or_else(|| clip(&o.description, 64));
    let owner = non_empty(&o.owner);

    let resp = clickable_card(ui, ("drawer-outcome", reference), card_tone, selected, |ui| {
        if withdrawn {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                mono_badge(ui, "withdrawn", p.muted);
                if show_owner {
                    if let Some(ow) = owner {
                        ui.label(
                            RichText::new(model.label(ow))
                                .size(10.5_f32)
                                .color(p.muted),
                        );
                    }
                }
            });
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(RichText::new(&title).size(11.5_f32).color(p.muted)).wrap(),
            );
            return;
        }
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
                if own_state != "owned" && own_state != "accepted" && own_state != "withdrawn" {
                    let own_label = humanize_token(own_state);
                    let same_as_state = own_label.eq_ignore_ascii_case(&state_label)
                        || (state_label.eq_ignore_ascii_case("completed")
                            && own_label.eq_ignore_ascii_case("complete"));
                    if !own_label.is_empty() && !same_as_state {
                        let ost = ownership_state_color(own_state, p);
                        mono_badge(ui, &own_label, ost);
                    }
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
    model.timeline.binary_search_by_seq(entry.seq).ok()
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
    let indices = state.cached_timeline(
        model.timeline_generation,
        model.timeline.len(),
        &key_focus,
        limit,
        || {
            let indexed_seqs: Option<&[i64]> = match node {
                Node::Persona(id) => Some(
                    model
                        .recent_by_persona
                        .get(id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                ),
                Node::Work(id) => Some(
                    model
                        .recent_by_work
                        .get(id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                ),
                Node::Delivery(r) => Some(
                    model
                        .recent_by_delivery
                        .get(r)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                ),
                Node::Outcome(r) => Some(
                    model
                        .recent_by_outcome
                        .get(r)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                ),
                Node::User => None,
            };
            if let Some(seqs) = indexed_seqs {
                seqs.iter()
                    .filter_map(|&seq| model.entry(seq))
                    .filter(|e| !e.is_quiet())
                    .take(limit)
                    .filter_map(|e| timeline_entry_index(model, e))
                    .collect()
            } else {
                model
                    .timeline_for(node)
                    .filter(|e| !e.is_quiet())
                    .take(limit)
                    .filter_map(|e| timeline_entry_index(model, e))
                    .collect()
            }
        },
    );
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

/// Compact amber notice shown below an inline composer when the addressed
/// persona(s) are currently `Stopped`, paired with a direct `Wake / Resume…` action.
fn paint_stopped_recipient_notice(
    ui: &mut Ui,
    message: &str,
    button_tip: &str,
    enabled: bool,
    on_wake: impl FnOnce() -> Action,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = p
        .canvas
        .lerp_to_gamma(p.amber, if dark { 0.085_f32 } else { 0.055_f32 });
    let border = dual_border(p, dark, p.amber).gamma_multiply(0.75_f32);
    let ink = p.ink_on(p.amber, fill);
    ui.add_space(6.0_f32);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            ui.set_width(avail_w);
            let btn_galley = egui::WidgetText::from(
                RichText::new("Wake / Resume…").size(11.5_f32).strong(),
            )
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
                        .on_hover_text(button_tip)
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
                    .on_hover_text(button_tip)
                    .clicked()
                {
                    actions.push(on_wake());
                }
            }
        });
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
    let mut rt = RichText::new(&clipped).size(11.0_f32).color(ink);
    if selected {
        rt = rt.strong();
    }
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
        let hovered = resp.hovered();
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
        ui.painter().galley(
            pos2(text_x, rect.center().y - galley.size().y * 0.5_f32),
            galley,
            ink,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Shared inline team / room composer with persona-sigil recipient chips,
/// recipient-hue focus ring, keycap shortcut, and Cmd/Ctrl+Enter send.
fn room_composer(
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

    editorial_card(ui, Some(recipient_tone), |ui| {
        // Recipient pills: Everyone + work members with 14px Astrolabe micro-sigils
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
            ui.label(
                RichText::new("TO")
                    .monospace()
                    .size(9.5_f32)
                    .color(p.muted)
                    .extra_letter_spacing(0.8_f32),
            );
            let all_selected = state.msg_target == "*";
            if composer_recipient_chip(ui, view, None, "Everyone", p.accent, all_selected, p, dark)
                .clicked()
            {
                state.msg_target = "*".to_owned();
            }
            for m in &work_node.members {
                let sel = state.msg_target == *m;
                if composer_recipient_chip(
                    ui,
                    view,
                    Some(m.as_str()),
                    view.model.label(m),
                    view.color(m),
                    sel,
                    p,
                    dark,
                )
                .clicked()
                {
                    state.msg_target = m.clone();
                }
            }
        });
        ui.add_space(7.0_f32);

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

        let can_send = !view.busy && !state.msg_draft.trim().is_empty();
        let mut trigger_send = shortcut_pressed && can_send;

        // Unified rounded tactile composer shell with recipient-hue focus ring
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
                ui.add(
                    egui::TextEdit::multiline(&mut state.msg_draft)
                        .id(edit_id)
                        .frame(false)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text(hint),
                );
                ui.add_space(5.0_f32);
                let (div_r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 1.0_f32), Sense::hover());
                ui.painter().line_segment(
                    [pos2(div_r.left(), div_r.center().y), pos2(div_r.right(), div_r.center().y)],
                    Stroke::new(0.7_f32, p.hairline),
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
                        ui.add_enabled_ui(can_send, |ui| {
                            if theme::primary_btn(ui, "Send").clicked() {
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
            let target = state.msg_target.clone();
            actions.push(Action::SendMessage {
                work: work_node.id.clone(),
                persona: target,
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
                    "Review waiting or stopped personas and request fresh decisions",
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
            let tip = format!("Review stop and request a fresh decision from {recipient_label}");
            let target = state.msg_target.clone();
            paint_stopped_recipient_notice(
                ui,
                &message,
                &tip,
                !view.busy,
                || Action::ResumePersonaIn {
                    work: work_node.id.clone(),
                    persona: target,
                },
                actions,
            );
        }
    });
}

fn paint_agreement_consensus_bar(
    ui: &mut Ui,
    ag: &AgreementSummary,
    tip: &str,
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

    resp.on_hover_text(tip);
}

fn paint_team_agreements_section(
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
        ui.label(
            RichText::new("TEAM AGREEMENTS")
                .monospace()
                .size(10.0_f32)
                .color(p.muted)
                .extra_letter_spacing(1.2_f32),
        );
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
            let unsigned = denom.saturating_sub(signed);
            let ratio_denom = if ag.participants > 0 {
                ag.participants
            } else {
                denom
            };
            let has_consensus = ag.has_consensus();
            let title = non_empty(&ag.title)
                .map(|t| clip(t, 64))
                .unwrap_or_else(|| clip(&ag.reference, 40));

            let mut tip = String::new();
            if let Some(full_title) = non_empty(&ag.title) {
                tip.push_str(full_title);
            } else {
                tip.push_str(&ag.reference);
            }
            if multi_work && !w.title.trim().is_empty() {
                tip.push_str(&format!("\nWork: {}", w.title.trim()));
            }
            if let Some(author) = non_empty(&ag.author) {
                tip.push_str(&format!("\nBy {}", view.model.label(author)));
            }
            if let Some(scope) = non_empty(&ag.scope) {
                tip.push_str(&format!(" · {}", humanize_token(scope)));
            }
            tip.push_str(&format!(
                "\n{} endorsed · {} dissented · {} withdrew · {} unsigned (of {} seats)",
                ag.endorsed, ag.dissented, ag.withdrew, unsigned, denom
            ));
            if !ag.current_brief {
                tip.push_str("\nRecorded under an earlier brief edition");
            }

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
                egui::Label::new(RichText::new(&title).size(12.0_f32).strong().color(p.text))
                    .wrap(),
            )
            .on_hover_text(&tip);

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
                    RichText::new(format!("{}/{ratio_denom}", ag.endorsed))
                        .monospace()
                        .size(10.5_f32)
                        .strong()
                        .color(ratio_col),
                )
                .on_hover_text(&tip);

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
            paint_agreement_consensus_bar(ui, ag, &tip, p, dark);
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

                    let mut tip = String::new();
                    if let Some(full_title) = non_empty(&ag.title) {
                        tip.push_str(full_title);
                    } else {
                        tip.push_str(&ag.reference);
                    }
                    if multi_work && !w.title.trim().is_empty() {
                        tip.push_str(&format!("\nWork: {}", w.title.trim()));
                    }
                    if let Some(author) = non_empty(&ag.author) {
                        tip.push_str(&format!("\nBy {}", view.model.label(author)));
                    }
                    if let Some(scope) = non_empty(&ag.scope) {
                        tip.push_str(&format!(" · {}", humanize_token(scope)));
                    }
                    if ag.withdrew > 0 {
                        tip.push_str(&format!("\nWithdrawn · {} withdrew", ag.withdrew));
                    } else {
                        tip.push_str("\nWithdrawn");
                    }
                    if !ag.current_brief {
                        tip.push_str("\nRecorded under an earlier brief edition");
                    }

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
                    .on_hover_text(&tip);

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
                            .on_hover_text(&tip);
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

// ---------------------------------------------------------------------------
// 1. Focus::None — Holistic Ensemble Overview
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn overview(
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
    let model = view.model;
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let ui_now = ui.ctx().input(|i| i.time);
    let time = if stream.is_animating(model, ui_now) {
        ui_now
    } else {
        0.0_f64
    };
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
        Some(wid) => model
            .outcomes
            .iter()
            .filter(|o| o.work == wid && !outcome_is_withdrawn(o))
            .count(),
        None => model
            .outcomes
            .iter()
            .filter(|o| !outcome_is_withdrawn(o))
            .count(),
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
    let scoped_waiting = scoped_personas
        .iter()
        .filter(|person| person.state == NowState::Waiting)
        .count();
    let scoped_stopped = scoped_personas
        .iter()
        .filter(|person| person.state == NowState::Stopped)
        .count();
    let scoped_waiting_or_stopped = scoped_waiting + scoped_stopped;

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
        actions,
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
        .all(|person| person.state == NowState::Waiting)
    {
        "all waiting".to_owned()
    } else if scoped_waiting > 0 && scoped_stopped > 0 {
        format!("{scoped_waiting} waiting · {scoped_stopped} stopped")
    } else if scoped_waiting > 0 {
        format!("{scoped_waiting} waiting")
    } else if scoped_stopped > 0 {
        format!("{scoped_stopped} stopped")
    } else {
        "quiet".to_owned()
    };
    section_with_meta(ui, "Happening right now", Some(&now_meta));

    if !active_people.is_empty() {
        for person in &active_people {
            let tone = state_color(person.state, p);
            let hue = view.color(&person.id);
            let trace = stream.trace(&person.id);
            let resp = clickable_card(
                ui,
                ("overview-active", &person.id),
                Some(tone),
                false,
                |ui| {
                    ui.horizontal(|ui| {
                        let (sigil_rect, _) =
                            ui.allocate_exact_size(vec2(26.0_f32, 26.0_f32), Sense::hover());
                        view.paint_sigil(ui, sigil_rect, &person.id);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width().max(80.0_f32));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                                ui.label(
                                    RichText::new(&person.label)
                                        .size(13.0_f32)
                                        .strong()
                                        .color(p.ink(hue)),
                                );
                                status_pill(
                                    ui,
                                    person.state.label(),
                                    tone,
                                    person.state.is_live(),
                                );
                                if let Some(elapsed) = person
                                    .state
                                    .is_live()
                                    .then(|| stream::format_elapsed(person.call_started_at))
                                    .flatten()
                                {
                                    ui.label(
                                        RichText::new(elapsed)
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.ink(hue)),
                                    );
                                }
                                if let Some(tp) = stream::throughput_summary(person, trace) {
                                    mono_badge(ui, &tp, TEAL);
                                }
                                if let Some(tool) = person.tool.as_deref().and_then(non_empty) {
                                    mono_badge(ui, tool, TEAL);
                                }
                            });
                        });
                    });

                    if person.state.is_live() {
                        ui.add_space(5.0_f32);
                        stream::paint_phase_stepper(ui, person, hue, time, p, dark);
                        ui.add_space(4.0_f32);
                        let wave_w = ui.available_width().max(96.0_f32);
                        stream::paint_cadence_wave(
                            ui,
                            trace,
                            person,
                            hue,
                            time,
                            wave_w,
                            18.0_f32,
                            p,
                            dark,
                        );
                    }

                    if let Some(live_text) = person
                        .live_draft
                        .as_deref()
                        .filter(|t| person.state.is_live() && !t.trim().is_empty())
                    {
                        ui.add_space(5.0_f32);
                        let well_fill = if dark { p.plinth } else { p.field };
                        let caret_col = stream::phosphor_caret_color(hue, time, p);
                        egui::Frame::new()
                            .fill(well_fill)
                            .stroke(Stroke::new(0.75_f32, p.border_for(hue).gamma_multiply(0.65_f32)))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let tail_chars = utf8_tail_ellipsis(live_text, 220, 210);
                                let mut job = egui::text::LayoutJob::default();
                                job.append(
                                    &tail_chars,
                                    0.0_f32,
                                    egui::TextFormat {
                                        font_id: FontId::proportional(11.8_f32),
                                        color: p.text,
                                        ..Default::default()
                                    },
                                );
                                job.append(
                                    " ▍",
                                    0.0_f32,
                                    egui::TextFormat {
                                        font_id: FontId::monospace(11.8_f32),
                                        color: caret_col,
                                        ..Default::default()
                                    },
                                );
                                ui.add(egui::Label::new(job).wrap().selectable(false));
                            });
                    } else if !person.doing.trim().is_empty() {
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&person.doing)
                                    .size(12.0_f32)
                                    .color(p.text),
                            )
                            .wrap()
                            .selectable(false),
                        );
                    }
                },
            );
            if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
            }
            ui.add_space(4.0_f32);
        }
        ui.add_space(2.0_f32);
        let (dock_label, dock_tip) = live_dock_action_label(stream);
        if compact_action_button(ui, dock_label, TEAL, true)
            .on_hover_text(dock_tip)
            .clicked()
        {
            actions.push(Action::OpenMindStream);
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
                    .pause_reason
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| person.waiting_on.as_deref().filter(|s| !s.trim().is_empty()))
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
            let (dock_label, dock_tip) = live_dock_action_label(stream);
            if scoped_waiting_or_stopped > 0 {
                let wake_label = if scoped_stopped > 0 {
                    "Wake / Resume team"
                } else {
                    "Wake waiting team"
                };
                ui.add_space(6.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0_f32, 4.0_f32);
                    if compact_action_button(ui, wake_label, TEAL, !view.busy).clicked() {
                        actions.push(Action::ResumeAll);
                    }
                    if secondary_link(ui, dock_label).on_hover_text(dock_tip).clicked() {
                        actions.push(Action::OpenMindStream);
                    }
                });
            } else {
                ui.add_space(4.0_f32);
                if secondary_link(ui, dock_label).on_hover_text(dock_tip).clicked() {
                    actions.push(Action::OpenMindStream);
                }
            }
        });
    }

    // Latest Visual Changes (newest 2–3 visual deltas across workspace)
    paint_overview_latest_deltas(ui, view, ledger, delta_service, delta_view, p, dark);

    // Latest Team Dialogue (3 newest EntryKind::Dialogue in scope — O(1) indexed lookup)
    let dialogue_seqs: &[i64] = match view.scope_work {
        Some(wid) => model
            .recent_dialogue_by_work
            .get(wid)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        None => model.recent_dialogue.as_slice(),
    };
    let dialogue: Vec<&Entry> = dialogue_seqs
        .iter()
        .filter_map(|&seq| model.entry(seq))
        .filter(|e| !e.is_quiet())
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

    // Team Agreements (active scoped work or open works with active agreements)
    let agreement_works: Vec<&WorkNode> = if view.scope_work.is_some() {
        scoped_works
            .iter()
            .copied()
            .filter(|w| !w.agreements.is_empty())
            .collect()
    } else {
        open_works
            .iter()
            .copied()
            .filter(|w| !w.agreements.is_empty())
            .collect()
    };
    if !agreement_works.is_empty() {
        paint_team_agreements_section(ui, view, &agreement_works, 5, actions);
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

fn paint_overview_latest_deltas(
    ui: &mut Ui,
    view: &View,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    p: theme::Palette,
    dark: bool,
) {
    let total_deltas = match view.scope_work {
        Some(wid) => ledger.work_revision_count(wid),
        None => ledger.revisions.len(),
    };
    if total_deltas == 0 {
        return;
    }
    let latest_deltas: Vec<&FileRevision> = match view.scope_work {
        Some(wid) => ledger
            .latest_indices_for_work(wid, 3)
            .iter()
            .rev()
            .filter_map(|&idx| ledger.revisions.get(idx))
            .collect(),
        None => ledger.latest_revisions(3),
    };
    if latest_deltas.is_empty() {
        return;
    }
    section_with_meta(
        ui,
        "Latest visual changes",
        Some(&format!("{total_deltas} total")),
    );

    for rev in latest_deltas {
        let predicted = egui::Rect::from_min_size(
            ui.cursor().min,
            vec2(ui.available_width().max(120.0_f32), 62.0_f32),
        );
        let delta = if ui.is_rect_visible(predicted) {
            delta_service.get_or_request(rev.delta_key(), Priority::Visible)
        } else {
            delta_service.get(&rev.delta_key())
        };
        let author_hue = view.color(&rev.persona_id);
        let author_name = view.model.label(&rev.persona_id);
        let rev_badge = rev.rev_badge();
        let (source_tag, source_tone) = revision_source_tag(rev, p);
        let headline = delta_rev_headline(rev, delta.as_deref());
        let is_selected = delta_view.expanded && delta_view.selected_rev_id == Some(rev.id);

        let resp = clickable_card(ui, ("overview-delta", rev.id), None, is_selected, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let (thumb_rect, _) =
                    ui.allocate_exact_size(vec2(66.0_f32, 44.0_f32), Sense::hover());
                paint_delta_mini_thumb(
                    ui,
                    thumb_rect,
                    rev,
                    delta.as_deref(),
                    delta_service,
                    author_hue,
                    p,
                    dark,
                );
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width().max(80.0_f32));
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    let row_w = ui.available_width().max(80.0_f32);
                    ui.allocate_ui_with_layout(
                        vec2(row_w, 15.0_f32),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.set_width(row_w);
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            if rev.created > 0 {
                                let ts_txt = clock(rev.created);
                                let ts_g = egui::WidgetText::from(
                                    RichText::new(ts_txt)
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                )
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Extend),
                                    f32::INFINITY,
                                    egui::FontSelection::Default,
                                );
                                let ts_sz = ts_g.size();
                                let ts_w = ts_sz.x.ceil().max(38.0_f32);
                                let (ts_r, _) =
                                    ui.allocate_exact_size(vec2(ts_w, 15.0_f32), Sense::hover());
                                ui.painter().galley(
                                    pos2(
                                        ts_r.right() - ts_sz.x,
                                        ts_r.center().y - ts_sz.y * 0.5_f32,
                                    ),
                                    ts_g,
                                    p.muted,
                                );
                                ui.add_space(6.0_f32);
                            }

                            let left_w = ui.available_width().max(0.0_f32);
                            ui.allocate_ui_with_layout(
                                vec2(left_w, 15.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                                    ui.spacing_mut().item_spacing.x = 4.0_f32;

                                    let dot_col = p.ink(author_hue);
                                    let rev_txt = format!("· {rev_badge}");
                                    let rev_g = egui::WidgetText::from(
                                        RichText::new(&rev_txt)
                                            .monospace()
                                            .size(9.5_f32)
                                            .color(p.muted),
                                    )
                                    .into_galley(
                                        ui,
                                        Some(egui::TextWrapMode::Extend),
                                        f32::INFINITY,
                                        egui::FontSelection::Default,
                                    );
                                    let rev_w = rev_g.size().x.ceil();

                                    let tag_g_measure = egui::WidgetText::from(
                                        RichText::new(source_tag)
                                            .monospace()
                                            .size(8.8_f32)
                                            .strong(),
                                    )
                                    .into_galley(
                                        ui,
                                        Some(egui::TextWrapMode::Extend),
                                        f32::INFINITY,
                                        egui::FontSelection::Default,
                                    );
                                    let tag_w = (tag_g_measure.size().x + 7.0_f32).ceil();

                                    let dot_slot = 7.0_f32 + 4.0_f32;
                                    let full_tail = rev_w + 4.0_f32 + tag_w + 4.0_f32;
                                    let show_rev = left_w - dot_slot - full_tail >= 28.0_f32;
                                    let tail_w =
                                        (if show_rev { rev_w + 4.0_f32 } else { 0.0_f32 })
                                            + tag_w
                                            + 4.0_f32;
                                    let author_max_w = (left_w - dot_slot - tail_w).max(0.0_f32);

                                    let (dot_r, _) = ui.allocate_exact_size(
                                        vec2(7.0_f32, 7.0_f32),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot_r.center(),
                                        3.2_f32,
                                        dot_col.gamma_multiply(0.24_f32),
                                    );
                                    ui.painter().circle_filled(dot_r.center(), 2.0_f32, dot_col);

                                    if author_max_w >= 16.0_f32 {
                                        let auth_g = egui::WidgetText::from(
                                            RichText::new(author_name)
                                                .size(11.0_f32)
                                                .strong()
                                                .color(dot_col),
                                        )
                                        .into_galley(
                                            ui,
                                            Some(egui::TextWrapMode::Truncate),
                                            author_max_w,
                                            egui::FontSelection::Default,
                                        );
                                        let auth_sz = auth_g.size();
                                        let auth_w =
                                            auth_sz.x.min(author_max_w).ceil().max(1.0_f32);
                                        let (ar, _) = ui.allocate_exact_size(
                                            vec2(auth_w, 15.0_f32),
                                            Sense::hover(),
                                        );
                                        ui.painter().galley(
                                            pos2(ar.left(), ar.center().y - auth_sz.y * 0.5_f32),
                                            auth_g,
                                            dot_col,
                                        );
                                    }

                                    if show_rev {
                                        let rev_sz = rev_g.size();
                                        let (rr, _) = ui.allocate_exact_size(
                                            vec2(rev_w, 15.0_f32),
                                            Sense::hover(),
                                        );
                                        ui.painter().galley(
                                            pos2(rr.left(), rr.center().y - rev_sz.y * 0.5_f32),
                                            rev_g,
                                            p.muted,
                                        );
                                    }

                                    if ui.available_width() + 0.5_f32 >= tag_w {
                                        micro_source_tag(ui, source_tag, source_tone);
                                    }
                                },
                            );
                        },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(rev.short_name())
                                .size(12.0_f32)
                                .strong()
                                .color(p.text),
                        )
                        .truncate()
                        .selectable(false),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&headline).size(11.0_f32).color(p.muted),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });
            });
        });

        let tip = format!(
            "{} ({rev_badge} · {})\nBy {author_name}\n{headline}\nClick to inspect on Stage Canvas",
            rev.current.path,
            revision_source_description(rev)
        );
        if resp.on_hover_text(tip).clicked() {
            delta_view.open_revision(rev.id, Some(rev.persona_id.clone()), true);
        }
        ui.add_space(4.0_f32);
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
            let withdrawn_outcomes = w.outcomes.len().saturating_sub(w.outcomes_active);
            let outcomes_noun = if w.outcomes_active == 1 {
                "outcome"
            } else {
                "outcomes"
            };
            let withdrawn_suffix = if withdrawn_outcomes > 0 {
                format!(" · {withdrawn_outcomes} withdrawn")
            } else {
                String::new()
            };
            ui.label(
                RichText::new(format!(
                    "{} · {}/{} {outcomes_noun}{withdrawn_suffix} · {}",
                    count_label(w.members.len(), "persona", "personas"),
                    w.outcomes_complete,
                    w.outcomes_active,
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
                    &format!("✓ {} checked", w.deliveries_verified),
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
    let is_paused = |scope: &str| {
        model
            .need(scope)
            .is_some_and(|n| n.kind == NeedKind::Paused)
    };
    let persona_scope = format!("persona:{}", person.id);
    if is_paused(&persona_scope) {
        return persona_scope;
    }
    if let Some(w) = person.work.as_deref() {
        let work_scope = format!("work:{w}");
        if is_paused(&work_scope) {
            return work_scope;
        }
    }
    for w in &person.works {
        let work_scope = format!("work:{w}");
        if is_paused(&work_scope) {
            return work_scope;
        }
    }
    if is_paused("global") {
        return "global".to_owned();
    }
    if is_paused("admission") {
        return "admission".to_owned();
    }
    persona_scope
}

#[allow(clippy::too_many_arguments)]
fn persona(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    stream: &StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    id: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(person) = model.persona(id) else {
        heading(ui, "Persona", None, None, id, focus, actions, true);
        ui.weak("Persona not found in this workspace.");
        return;
    };
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let hue = view.color(id);
    let tone = state_color(person.state, p);
    let trace = stream.trace(id);
    let ui_now = ui.ctx().input(|i| i.time);
    let time = if stream.is_animating(model, ui_now) {
        ui_now
    } else {
        0.0_f64
    };

    // Top eyebrow + breadcrumb + clear button
    let work_crumb = person.work.as_deref().map(|wid| model.work_title(wid));
    heading(ui, "Persona", Some(hue), work_crumb, "", focus, actions, true);

    // Hero: 54px Astrolabe sigil + Name + Epoch + Model + Status Pill + Pause/Resume/Wake
    ui.horizontal(|ui| {
        let (sigil_rect, _) = ui.allocate_exact_size(vec2(54.0_f32, 54.0_f32), Sense::hover());
        view.paint_sigil(ui, sigil_rect, id);
        ui.add_space(4.0_f32);
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 2.0_f32);
                ui.label(design::safe_display(&person.label, 22.0_f32, p.text));
                mono_badge(ui, &format!("E{}", person.epoch), p.amber);
            });
            let route = person.provider_route.trim();
            let model_id = person.model.trim();
            if !route.is_empty() || !model_id.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0_f32, 2.0_f32);
                    if !route.is_empty() {
                        let (route_label, route_tone) = match route {
                            "Local LLM" => ("Local LLM", theme::GREEN),
                            "Google Colab CLI" | "Google Colab" => ("Google Colab", p.blue),
                            other => (other, TEAL),
                        };
                        mono_badge(ui, route_label, route_tone);
                    }
                    if !model_id.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(model_id)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                });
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
    let shown_pause_reason = if person.state == NowState::Paused {
        person
            .pause_reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
    } else {
        None
    };
    if let Some(reason) = shown_pause_reason {
        ui.add_space(6.0_f32);
        let pause_fill = dual_wash(p, dark, CORAL);
        let pause_border = dual_border(p, dark, CORAL);
        let pause_ink = p.ink_on(CORAL, pause_fill);
        egui::Frame::new()
            .fill(pause_fill)
            .stroke(Stroke::new(0.8_f32, pause_border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new("PAUSED REASON")
                            .monospace()
                            .size(9.0_f32)
                            .strong()
                            .extra_letter_spacing(0.8_f32)
                            .color(pause_ink.gamma_multiply(0.85_f32)),
                    )
                    .selectable(false),
                );
                ui.add_space(2.0_f32);
                ui.add(
                    egui::Label::new(RichText::new(reason).size(11.8_f32).color(pause_ink)).wrap(),
                );
            });
    }
    if person.consecutive_rejections > 0 {
        ui.add_space(6.0_f32);
        let rej_fill = dual_wash(p, dark, CORAL);
        let rej_border = dual_border(p, dark, CORAL);
        let rej_ink = p.ink_on(CORAL, rej_fill);
        let count_line = if person.consecutive_rejections == 1 {
            "1 consecutive rejected decision".to_owned()
        } else {
            format!(
                "{} consecutive rejected decisions",
                person.consecutive_rejections
            )
        };
        egui::Frame::new()
            .fill(rej_fill)
            .stroke(Stroke::new(0.85_f32, rej_border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(if person.consecutive_rejections == 1 {
                            "REJECTED DECISION"
                        } else {
                            "REJECTED DECISIONS"
                        })
                        .monospace()
                        .size(9.0_f32)
                        .strong()
                        .extra_letter_spacing(0.8_f32)
                        .color(rej_ink.gamma_multiply(0.88_f32)),
                    )
                    .selectable(false),
                );
                ui.add_space(2.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(count_line)
                            .size(12.0_f32)
                            .strong()
                            .color(rej_ink),
                    )
                    .wrap(),
                );
                if let Some(reason) = person
                    .last_rejection_reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                {
                    ui.add_space(3.0_f32);
                    ui.add(
                        egui::Label::new(RichText::new(reason).size(11.5_f32).color(p.text))
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(seq) = person.last_rejection_seq {
                    ui.add_space(5.0_f32);
                    if compact_action_button(ui, "Inspect rejection", CORAL, true)
                        .on_hover_text(format!("Inspect rejected response at event #{seq}"))
                        .clicked()
                    {
                        actions.push(Action::OpenRejection(seq));
                    }
                }
            });
    }

    // Doing Right Now card
    let doing_meta = if person.state.is_live() {
        stream::format_elapsed(person.call_started_at).or_else(|| {
            person
                .last_created
                .filter(|&ts| ts > 0)
                .map(|ts| format!("{} UTC", clock(ts)))
        })
    } else {
        person
            .last_created
            .filter(|&ts| ts > 0)
            .map(|ts| format!("{} UTC", clock(ts)))
    };
    section_with_meta(ui, "Doing right now", doing_meta.as_deref());
    editorial_card(ui, Some(tone), |ui| {
        let doing_text = if shown_pause_reason
            .is_some_and(|r| r.eq_ignore_ascii_case(person.doing.trim()))
        {
            "Paused — resume scheduling above to continue."
        } else if !person.doing.trim().is_empty() {
            person.doing.as_str()
        } else if let Some(wait) = person.waiting_on.as_deref().filter(|s| !s.trim().is_empty()) {
            wait
        } else {
            "Idle"
        };

        let active_tool = person.tool.as_deref().and_then(non_empty);
        let phase_detail = person.active_phase_detail.as_deref().and_then(non_empty);
        let tool_target = person.tool_target.as_deref().and_then(non_empty);
        let live_draft = person
            .state
            .is_live()
            .then(|| person.live_draft.as_deref())
            .flatten()
            .filter(|t| !t.trim().is_empty());

        if person.state.is_live() {
            // 4-Stage Mind Phase Stepper
            stream::paint_phase_stepper(ui, person, hue, time, p, dark);
            ui.add_space(4.0_f32);

            // Live phase detail & active tool target readout
            if phase_detail.is_some() || tool_target.is_some() {
                let phase_tone = if person.tool_queued {
                    p.amber
                } else if person.state == NowState::Acting {
                    TEAL
                } else {
                    hue
                };
                if let Some(detail) = phase_detail {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        let (dot_r, _) =
                            ui.allocate_exact_size(vec2(7.0_f32, 7.0_f32), Sense::hover());
                        let dot_col = p.ink(phase_tone);
                        ui.painter().circle_filled(
                            dot_r.center(),
                            3.4_f32,
                            dot_col.gamma_multiply(0.24_f32),
                        );
                        ui.painter().circle_filled(dot_r.center(), 2.0_f32, dot_col);
                        ui.add(
                            egui::Label::new(
                                RichText::new(detail)
                                    .size(12.0_f32)
                                    .strong()
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                }
                if let Some(target) = tool_target {
                    ui.add_space(2.0_f32);
                    egui::Frame::new()
                        .fill(p.plinth)
                        .stroke(Stroke::new(0.75_f32, p.hairline))
                        .corner_radius(5)
                        .inner_margin(egui::Margin::symmetric(7, 3))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                let tag = if person.tool_queued { "QUEUED" } else { "TARGET" };
                                ui.label(
                                    RichText::new(tag)
                                        .monospace()
                                        .size(9.0_f32)
                                        .strong()
                                        .color(p.ink(phase_tone)),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(target)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(p.muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(target);
                            });
                        });
                }
                ui.add_space(4.0_f32);
            }

            // Live elapsed timer + stream_bytes / throughput readout
            let elapsed = stream::format_elapsed(person.call_started_at);
            let tp = stream::throughput_summary(person, trace);
            if elapsed.is_some() || tp.is_some() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                    if let Some(el) = elapsed {
                        mono_badge(ui, &format!("elapsed {el}"), hue);
                    }
                    if let Some(summary) = tp {
                        mono_badge(ui, &summary, TEAL);
                    }
                });
                ui.add_space(4.0_f32);
            }

            // 28-bar Real-Time Neural Cadence Waveform
            let wave_w = ui.available_width().max(110.0_f32);
            stream::paint_cadence_wave(ui, trace, person, hue, time, wave_w, 22.0_f32, p, dark);
            ui.add_space(6.0_f32);
        }

        if let Some(full_draft) = live_draft {
            stream::paint_streaming_draft_well(
                ui,
                ("drawer-persona-live-draft", id),
                full_draft,
                person.draft_truncated,
                hue,
                time,
                0.0_f32,
                172.0_f32,
                p,
                dark,
            );
        } else {
            let redundant_doing = person.state.is_live()
                && phase_detail.is_some_and(|d| d.eq_ignore_ascii_case(doing_text.trim()));
            if !redundant_doing {
                ui.add(
                    egui::Label::new(RichText::new(doing_text).size(13.0_f32).color(p.text)).wrap(),
                );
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
        }

        if active_tool.is_some() || !person.recent_tools.is_empty() {
            ui.add_space(5.0_f32);
            stream::paint_tool_trail(ui, active_tool, &person.recent_tools, TEAL, p, dark);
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
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 21.0_f32;
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Working on").size(11.0_f32).color(p.muted));
                    compact_work_pill(ui, model, work_id, focus);
                });
            });
        }
        ui.add_space(5.0_f32);
        let (dock_label, dock_tip) = live_dock_action_label(stream);
        if compact_action_button(ui, dock_label, hue, true)
            .on_hover_text(dock_tip)
            .clicked()
        {
            actions.push(Action::OpenMindStream);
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
            if person.state == NowState::Stopped {
                let message = format!(
                    "{} is stopped · messages alone won't wake a stopped persona",
                    person.label
                );
                let tip = format!(
                    "Review stop and request a fresh decision from {}",
                    person.label
                );
                paint_stopped_recipient_notice(
                    ui,
                    &message,
                    &tip,
                    !view.busy,
                    || Action::ResumePersonaIn {
                        work: work_id.to_owned(),
                        persona: id.to_owned(),
                    },
                    actions,
                );
            }
        });
    }

    // In-Place Last Response & Command Output (previous/last turn + interactive terminal + ↻ Next turn)
    paint_persona_last_response_and_output(ui, view, person, hue, state, actions, p, dark);

    // In-Place Visual Delta Sequence (chronological filmstrip + interactive before/after diff)
    paint_persona_visual_deltas(
        ui,
        person,
        hue,
        state,
        ledger,
        delta_service,
        delta_view,
        actions,
        p,
        dark,
    );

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
        let truncate_outcomes =
            person.outcomes.len() > 8 && state.show_all_outcomes_persona != id;
        let visible_outcomes = if truncate_outcomes {
            &person.outcomes[..8]
        } else {
            person.outcomes.as_slice()
        };
        for r in visible_outcomes {
            outcome_row(ui, view, r, focus, false, false);
        }
        if truncate_outcomes {
            let label = format!("Show all {} outcomes", person.outcomes.len());
            if subtle_expand_button(ui, &label).clicked() {
                state.show_all_outcomes_persona = id.to_owned();
            }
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
        let truncate_deliveries =
            person.deliveries.len() > 8 && state.show_all_deliveries_persona != id;
        let visible_deliveries = if truncate_deliveries {
            &person.deliveries[..8]
        } else {
            person.deliveries.as_slice()
        };
        for r in visible_deliveries {
            delivery_card(ui, view, r, focus);
        }
        if truncate_deliveries {
            let label = format!("Show all {} deliveries", person.deliveries.len());
            if subtle_expand_button(ui, &label).clicked() {
                state.show_all_deliveries_persona = id.to_owned();
            }
        }
    }

    // Passed With Peers (directional peer relay ledger + live relay cards)
    paint_persona_passed_with_peers(ui, view, person, hue, state, focus, actions, p, dark);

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

fn format_elapsed_ms(ms: Option<u64>) -> Option<String> {
    let ms = ms?;
    if ms == 0 {
        Some("<1s".to_owned())
    } else if ms < 1_000 {
        Some(format!("{ms}ms"))
    } else if ms < 60_000 {
        if ms % 1_000 == 0 {
            Some(format!("{}s", ms / 1_000))
        } else {
            Some(format!("{:.1}s", ms as f64 / 1_000.0_f64))
        }
    } else {
        let mins = ms / 60_000;
        let secs = (ms % 60_000) / 1_000;
        Some(format!("{mins}m {secs:02}s"))
    }
}

fn short_path_leaf(path: &str) -> &str {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
}

fn mini_mono_pill(ui: &mut Ui, text: &str, tone: Color32, max_h: f32) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = dual_wash(p, dark, tone);
    let border = dual_border(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let rich = RichText::new(text).monospace().size(9.5_f32).strong().color(ink);
    let max_w = (ui.max_rect().width() - 10.0_f32).max(28.0_f32);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_w,
        egui::FontSelection::Default,
    );
    let size = vec2(
        (galley.size().x + 9.0_f32).ceil(),
        (galley.size().y + 3.0_f32).ceil().min(max_h),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        4,
        fill,
        Stroke::new(0.75_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(rect.left() + 4.5_f32, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        ink,
    );
    resp
}

fn micro_toggle_pill(
    ui: &mut Ui,
    label: &str,
    active: bool,
    tone: Color32,
    tint_inactive: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let (fill, border, ink) = if active {
        let f = dual_wash(p, dark, tone);
        (f, dual_border(p, dark, tone), p.ink_on(tone, f))
    } else if tint_inactive {
        let f = p
            .panel
            .lerp_to_gamma(tone, if dark { 0.10_f32 } else { 0.06_f32 });
        (f, dual_border(p, dark, tone).gamma_multiply(0.7_f32), p.ink_on(tone, f))
    } else {
        let f = if dark { p.canvas } else { p.panel };
        (f, if dark { p.hairline } else { p.border }, p.muted)
    };
    let mut rt = RichText::new(label).monospace().size(9.5_f32).color(ink);
    if active || tint_inactive {
        rt = rt.strong();
    }
    let btn = egui::Button::new(rt)
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, border))
        .corner_radius(4)
        .min_size(vec2(0.0_f32, 18.0_f32))
        .wrap_mode(egui::TextWrapMode::Extend);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(5.0_f32, 1.5_f32);
        ui.spacing_mut().interact_size = vec2(0.0_f32, 18.0_f32);
        ui.add(btn)
    })
    .inner
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn relay_target_badge(target: &RelayTarget, view: &View, p: theme::Palette) -> (String, Color32) {
    match target {
        RelayTarget::Peer(pid) => (
            format!("→ {}", clip(view.model.label(pid), 16)),
            view.color(pid),
        ),
        RelayTarget::SelfLoop { streak, .. } => {
            if *streak > 1 {
                (format!("↻ Self ×{streak}"), p.amber)
            } else {
                ("↻ Self".to_owned(), p.amber)
            }
        }
        RelayTarget::User => ("→ You".to_owned(), p.blue),
        RelayTarget::Team(scope) => {
            let trimmed = scope.trim();
            if trimmed.is_empty() || trimmed == "*" || trimmed.starts_with("work-") {
                ("→ Team".to_owned(), TEAL)
            } else {
                (format!("→ Team ({})", clip(trimmed, 12)), TEAL)
            }
        }
        RelayTarget::Operator(name) => {
            let clean = name.strip_prefix("operator:").unwrap_or(name).trim();
            if clean.is_empty() || clean.eq_ignore_ascii_case("user") {
                ("→ You".to_owned(), p.blue)
            } else {
                (format!("→ {}", clip(clean, 14)), p.blue)
            }
        }
        RelayTarget::Runtime => ("→ Runtime".to_owned(), p.muted),
    }
}

fn relay_kind_badge(kind: FlowRelayKind, problem: bool, p: theme::Palette) -> (&'static str, Color32) {
    match kind {
        FlowRelayKind::Handoff => ("HANDOFF", p.blue),
        FlowRelayKind::Message => ("MSG", TEAL),
        FlowRelayKind::FileHandoff => ("FILE", p.amber),
        FlowRelayKind::Command => ("CMD", if problem { CORAL } else { theme::GREEN }),
        FlowRelayKind::Review => ("REVIEW", if problem { CORAL } else { theme::GREEN }),
        FlowRelayKind::Delivery => ("DELIV", p.purple),
        FlowRelayKind::Agreement => (
            "AGREE",
            if problem {
                CORAL
            } else {
                Color32::from_rgb(142, 152, 232)
            },
        ),
    }
}

fn paint_next_turn_callout(ui: &mut Ui, rx: &NextTurnReaction, p: theme::Palette, dark: bool) {
    let strip_fill = dual_wash(p, dark, p.amber);
    let strip_border = dual_border(p, dark, p.amber);
    let amber_ink = p.ink_on(p.amber, strip_fill);

    let turn_prefix = if rx.turn_no > 0 {
        format!("↻ Consumed in Turn #{}", rx.turn_no)
    } else {
        "↻ Consumed in next turn".to_owned()
    };
    let status_part = non_empty(&rx.work_status)
        .map(|st| {
            let label = stream::humanize_work_status(st);
            if label.contains('_') {
                format!(" · [{}]", label.replace('_', " "))
            } else {
                format!(" · [{label}]")
            }
        })
        .unwrap_or_default();
    let reason = non_empty(&rx.work_reason)
        .or_else(|| non_empty(&rx.continuation_detail))
        .unwrap_or("");

    let mut job = egui::text::LayoutJob::default();
    let header_txt = if reason.is_empty() {
        format!("{turn_prefix}{status_part}")
    } else {
        format!("{turn_prefix}{status_part}: ")
    };
    job.append(
        &header_txt,
        0.0_f32,
        egui::TextFormat {
            font_id: FontId::monospace(10.0_f32),
            color: amber_ink,
            ..Default::default()
        },
    );
    if !reason.is_empty() {
        job.append(
            reason,
            0.0_f32,
            egui::TextFormat {
                font_id: FontId::proportional(11.0_f32),
                color: p.text,
                ..Default::default()
            },
        );
    }

    let frame_resp = egui::Frame::new()
        .fill(strip_fill)
        .stroke(Stroke::new(0.8_f32, strip_border))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(job).wrap().selectable(true));
        })
        .response;

    if !rx.next_tools.is_empty() || rx.accepted_at > 0 {
        let mut tip_parts = Vec::new();
        if rx.accepted_at > 0 {
            tip_parts.push(format!("Accepted at {} UTC", clock(rx.accepted_at)));
        }
        if !rx.next_tools.is_empty() {
            tip_parts.push(format!("Next tools: {}", rx.next_tools.join(" › ")));
        }
        if !tip_parts.is_empty() {
            frame_resp.on_hover_text(tip_parts.join("\n"));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_command_terminal_card(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    id_scope: &str,
    cmd: &CommandRunSummary,
    stepper: Option<(usize, usize)>,
    flow_button_label: &str,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) -> Option<usize> {
    let term_fill = if dark { p.plinth } else { p.field };
    let stripe_tone = if cmd.is_live {
        TEAL
    } else if cmd.problem || !cmd.success {
        CORAL
    } else {
        theme::GREEN
    };
    let status_badge = if cmd.is_live {
        "RUN".to_owned()
    } else if cmd.timed_out {
        "TIMEOUT".to_owned()
    } else if cmd.cancelled {
        "CANCEL".to_owned()
    } else if let Some(code) = cmd.exit_code {
        if code == 0 && !cmd.problem {
            "✓ 0".to_owned()
        } else {
            format!("✗ {code}")
        }
    } else if cmd.problem || !cmd.success {
        "✗ ERR".to_owned()
    } else {
        "✓ OK".to_owned()
    };

    let prog = non_empty(&cmd.program)
        .or_else(|| non_empty(&cmd.tool))
        .or_else(|| non_empty(&cmd.command_line))
        .unwrap_or("command");
    let cmd_line = cmd.command_line.trim();
    let elapsed_txt = format_elapsed_ms(cmd.elapsed_ms).or_else(|| {
        (cmd.created > 0).then(|| clock(cmd.created))
    });

    // Lazy full stream hydration (zero blank flash — falls back to preview immediately)
    let detail_key = cmd.detail_key();
    let has_stream_objects = cmd.stdout_object.is_some()
        || cmd.stderr_object.is_some()
        || !cmd.receipt_digest.is_empty();
    let wants_hydration = has_stream_objects
        && (state.cmd_expanded
            || (!cmd.stdout_complete && cmd.stdout_object.is_some())
            || (!cmd.stderr_complete && cmd.stderr_object.is_some()));
    let cached_detail = view.flow_details.peek(&detail_key);
    let detail_loading = view.flow_details.is_loading(&detail_key);
    if wants_hydration && cached_detail.is_none() && !detail_loading {
        actions.push(Action::RequestFlowDetail(detail_key.clone()));
    }

    let (
        hydrated_cmd_line,
        stdout_text,
        stdout_bytes,
        stdout_truncated,
        stderr_text,
        stderr_bytes,
        stderr_truncated,
    ) = match cached_detail.map(Arc::as_ref) {
        Some(FlowDetail::CommandStreams {
            full_command_line,
            stdout_text,
            stdout_total_bytes,
            stdout_truncated,
            stderr_text,
            stderr_total_bytes,
            stderr_truncated,
            ..
        }) => (
            non_empty(full_command_line).unwrap_or(cmd_line),
            if stdout_text.is_empty() && !cmd.stdout_preview.is_empty() {
                cmd.stdout_preview.as_str()
            } else {
                stdout_text.as_str()
            },
            (*stdout_total_bytes).max(cmd.stdout_bytes),
            *stdout_truncated,
            if stderr_text.is_empty() && !cmd.stderr_preview.is_empty() {
                cmd.stderr_preview.as_str()
            } else {
                stderr_text.as_str()
            },
            (*stderr_total_bytes).max(cmd.stderr_bytes),
            *stderr_truncated,
        ),
        _ => (
            cmd_line,
            cmd.stdout_preview.as_str(),
            cmd.stdout_bytes,
            !cmd.stdout_complete,
            cmd.stderr_preview.as_str(),
            cmd.stderr_bytes,
            !cmd.stderr_complete,
        ),
    };

    let mut next_step_idx: Option<usize> = None;

    let frame = egui::Frame::new()
        .fill(term_fill)
        .stroke(Stroke::new(0.9_f32, p.border))
        .corner_radius(7)
        .inner_margin(egui::Margin {
            left: 11,
            right: 9,
            top: 7,
            bottom: 7,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0_f32;

            // Header: `$ <program>` left; `[✓ 0]` + elapsed right
            egui::Sides::new()
                .height(18.0_f32)
                .spacing(6.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        let tip_cmd = non_empty(hydrated_cmd_line).unwrap_or(prog);
                        let cmd_tip = if let Some(cwd) = non_empty(&cmd.working_directory) {
                            format!("$ {tip_cmd}\ncwd: {cwd}")
                        } else if let Some(mode) = non_empty(&cmd.directory_mode) {
                            format!("$ {tip_cmd}\ncwd: {mode}")
                        } else {
                            format!("$ {tip_cmd}")
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("$ {prog}"))
                                    .monospace()
                                    .size(10.5_f32)
                                    .strong()
                                    .color(p.text),
                            )
                            .truncate(),
                        )
                        .on_hover_text(cmd_tip);
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        // Right-to-left order: elapsed rightmost, status badge to its left
                        if let Some(el) = elapsed_txt.as_deref() {
                            ui.label(
                                RichText::new(el)
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                        mini_mono_pill(ui, &status_badge, stripe_tone, 16.0_f32);
                    },
                );

            // Args / full command line (when distinct from program name)
            if !hydrated_cmd_line.is_empty() && hydrated_cmd_line != prog {
                ui.add(
                    egui::Label::new(
                        RichText::new(hydrated_cmd_line)
                            .monospace()
                            .size(9.8_f32)
                            .color(p.muted),
                    )
                    .truncate(),
                )
                .on_hover_text(hydrated_cmd_line);
            }

            // Stream toggle bar (`All · stdout (X B) · stderr (Y B)` | `Copy` `Expand`)
            let avail_w = ui.available_width();
            let compact_tabs = avail_w < 310.0_f32;
            let stdout_lbl = if compact_tabs {
                format!("out {}", format_bytes(stdout_bytes))
            } else {
                format!("stdout ({})", format_bytes(stdout_bytes))
            };
            let stderr_lbl = if compact_tabs {
                format!("err {}", format_bytes(stderr_bytes))
            } else {
                format!("stderr ({})", format_bytes(stderr_bytes))
            };
            let mut copy_clicked = false;
            let mut toggle_expand = false;
            let cmd_expanded = state.cmd_expanded;

            egui::Sides::new()
                .height(20.0_f32)
                .spacing(4.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if micro_toggle_pill(
                            ui,
                            "All",
                            state.cmd_stream_tab == DrawerOutputStreamTab::All,
                            p.blue,
                            false,
                        )
                        .on_hover_text("Show combined stdout and stderr")
                        .clicked()
                        {
                            state.cmd_stream_tab = DrawerOutputStreamTab::All;
                        }
                        if micro_toggle_pill(
                            ui,
                            &stdout_lbl,
                            state.cmd_stream_tab == DrawerOutputStreamTab::Stdout,
                            TEAL,
                            false,
                        )
                        .on_hover_text(format!("stdout ({})", format_bytes(stdout_bytes)))
                        .clicked()
                        {
                            state.cmd_stream_tab = DrawerOutputStreamTab::Stdout;
                        }
                        let has_err = stderr_bytes > 0 || !stderr_text.trim().is_empty();
                        if micro_toggle_pill(
                            ui,
                            &stderr_lbl,
                            state.cmd_stream_tab == DrawerOutputStreamTab::Stderr,
                            if has_err { CORAL } else { p.muted },
                            has_err,
                        )
                        .on_hover_text(format!("stderr ({})", format_bytes(stderr_bytes)))
                        .clicked()
                        {
                            state.cmd_stream_tab = DrawerOutputStreamTab::Stderr;
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        // Right-to-left order: Expand/Compact rightmost, Copy to its left
                        let exp_lbl = if cmd_expanded { "Compact" } else { "Expand" };
                        if micro_toggle_pill(ui, exp_lbl, cmd_expanded, p.blue, false)
                            .on_hover_text(if cmd_expanded {
                                "Collapse terminal output well"
                            } else {
                                "Expand terminal output and load full stream"
                            })
                            .clicked()
                        {
                            toggle_expand = true;
                        }
                        if micro_toggle_pill(ui, "Copy", false, p.muted, false)
                            .on_hover_text("Copy visible command output to clipboard")
                            .clicked()
                        {
                            copy_clicked = true;
                        }
                    },
                );

            if toggle_expand {
                state.cmd_expanded = !state.cmd_expanded;
            }
            if copy_clicked {
                let payload = match state.cmd_stream_tab {
                    DrawerOutputStreamTab::Stdout => stdout_text.to_owned(),
                    DrawerOutputStreamTab::Stderr => stderr_text.to_owned(),
                    DrawerOutputStreamTab::All => {
                        let mut parts = Vec::new();
                        if !hydrated_cmd_line.is_empty() {
                            parts.push(format!("$ {hydrated_cmd_line}"));
                        }
                        if let Some(err) = cmd.error.as_deref().and_then(non_empty) {
                            parts.push(format!("error: {err}"));
                        }
                        if !stdout_text.trim().is_empty() {
                            parts.push(stdout_text.trim_end().to_owned());
                        }
                        if !stderr_text.trim().is_empty() {
                            parts.push(format!("[stderr]\n{}", stderr_text.trim_end()));
                        }
                        parts.join("\n")
                    }
                };
                ui.ctx().copy_text(payload);
            }

            // Scrollable selectable monospace output well
            let well_fill = if dark {
                Color32::from_rgb(17, 19, 22)
            } else {
                p.canvas
            };
            let mono_line_h = ui
                .ctx()
                .fonts_mut(|f| f.row_height(&FontId::monospace(10.5_f32)))
                .max(11.0_f32);
            let well_margin_v = 11.0_f32; // Frame inner_margin: top 5 + bottom 6
            let mut below_well_h = 4.0_f32 + 20.0_f32; // spacing + footer row
            if !cmd.outputs.is_empty() {
                below_well_h += 16.0_f32 + 4.0_f32; // compact output chips + spacing
            }
            if cmd.next_turn.is_some() {
                below_well_h += 30.0_f32 + 4.0_f32; // next-turn callout + spacing
            }
            let well_max_h = if state.cmd_expanded {
                240.0_f32
            } else {
                let min_lines_h = (mono_line_h * 4.0_f32).ceil() + 1.0_f32;
                let fit_h =
                    (ui.available_height() + 12.0_f32 - well_margin_v - below_well_h).floor();
                if fit_h >= 116.0_f32 {
                    116.0_f32
                } else if fit_h >= min_lines_h {
                    let whole_lines = ((fit_h - 1.0_f32) / mono_line_h).floor().max(4.0_f32);
                    (whole_lines * mono_line_h).ceil() + 1.0_f32
                } else if fit_h >= 24.0_f32 {
                    min_lines_h
                } else {
                    96.0_f32
                }
            };
            let show_stdout = matches!(
                state.cmd_stream_tab,
                DrawerOutputStreamTab::All | DrawerOutputStreamTab::Stdout
            ) && !stdout_text.trim().is_empty();
            let show_stderr = matches!(
                state.cmd_stream_tab,
                DrawerOutputStreamTab::All | DrawerOutputStreamTab::Stderr
            ) && !stderr_text.trim().is_empty();
            let err_line = cmd.error.as_deref().and_then(non_empty);

            egui::Frame::new()
                .fill(well_fill)
                .stroke(Stroke::new(0.75_f32, p.hairline))
                .corner_radius(5)
                .inner_margin(egui::Margin {
                    left: 7,
                    right: 7,
                    top: 5,
                    bottom: 6,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.visuals_mut().clip_rect_margin = 0.0_f32;
                    egui::ScrollArea::vertical()
                        .id_salt((
                            "drawer-cmd-well",
                            id_scope,
                            cmd.id,
                            state.cmd_stream_tab as u8,
                        ))
                        .max_height(well_max_h)
                        .min_scrolled_height(well_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 0,
                                    right: 0,
                                    top: 0,
                                    bottom: 2,
                                })
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let err_ink = p.ink_on(CORAL, well_fill);
                                    let mut painted_any = false;

                                    if let Some(err) = err_line {
                                        painted_any = true;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("error: {err}"))
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .strong()
                                                    .color(err_ink),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }

                                    if show_stdout {
                                        if painted_any {
                                            ui.add_space(4.0_f32);
                                        }
                                        painted_any = true;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(stdout_text.trim_end())
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(p.text),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }

                                    if show_stderr {
                                        if painted_any {
                                            ui.add_space(4.0_f32);
                                        }
                                        painted_any = true;
                                        let bar_resp = ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                                            ui.add_space(7.0_f32);
                                            ui.vertical(|ui| {
                                                ui.set_width(ui.available_width().max(60.0_f32));
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(stderr_text.trim_end())
                                                            .monospace()
                                                            .size(10.5_f32)
                                                            .color(err_ink),
                                                    )
                                                    .wrap()
                                                    .selectable(true),
                                                );
                                            });
                                        });
                                        let br = bar_resp.response.rect;
                                        ui.painter().line_segment(
                                            [
                                                pos2(br.left() + 1.5_f32, br.top() + 1.0_f32),
                                                pos2(br.left() + 1.5_f32, br.bottom() - 1.0_f32),
                                            ],
                                            Stroke::new(2.0_f32, err_ink),
                                        );
                                    }

                                    if !painted_any {
                                        let placeholder = if cmd.is_live {
                                            "Command running — awaiting output…"
                                        } else if detail_loading {
                                            "Loading command output…"
                                        } else {
                                            match state.cmd_stream_tab {
                                                DrawerOutputStreamTab::All => {
                                                    "No stdout or stderr captured."
                                                }
                                                DrawerOutputStreamTab::Stdout => {
                                                    "No stdout output."
                                                }
                                                DrawerOutputStreamTab::Stderr => {
                                                    "No stderr output."
                                                }
                                            }
                                        };
                                        ui.label(
                                            RichText::new(placeholder)
                                                .monospace()
                                                .size(10.2_f32)
                                                .color(p.muted),
                                        );
                                    } else if detail_loading {
                                        ui.add_space(3.0_f32);
                                        ui.label(
                                            RichText::new("… loading full stream")
                                                .monospace()
                                                .size(9.5_f32)
                                                .color(p.muted),
                                        );
                                    } else {
                                        let trunc_note = match state.cmd_stream_tab {
                                            DrawerOutputStreamTab::Stdout if stdout_truncated => {
                                                Some(format!(
                                                    "… stdout truncated ({})",
                                                    format_bytes(stdout_bytes)
                                                ))
                                            }
                                            DrawerOutputStreamTab::Stderr if stderr_truncated => {
                                                Some(format!(
                                                    "… stderr truncated ({})",
                                                    format_bytes(stderr_bytes)
                                                ))
                                            }
                                            DrawerOutputStreamTab::All
                                                if stdout_truncated || stderr_truncated =>
                                            {
                                                Some("… output preview truncated".to_owned())
                                            }
                                            _ => None,
                                        };
                                        if let Some(note) = trunc_note {
                                            ui.add_space(3.0_f32);
                                            ui.label(
                                                RichText::new(note)
                                                    .monospace()
                                                    .size(9.5_f32)
                                                    .color(p.muted),
                                            );
                                        }
                                    }
                                });
                        });
                });

            // Output file chips (up to 4 basenames)
            if !cmd.outputs.is_empty() {
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 16.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
                        for path in cmd.outputs.iter().take(4) {
                            let leaf = short_path_leaf(path);
                            mini_mono_pill(ui, &clip(leaf, 24), p.amber, 16.0_f32)
                                .on_hover_text(path.as_str());
                        }
                        if cmd.outputs.len() > 4 {
                            let extra = cmd.outputs.len().saturating_sub(4);
                            ui.label(
                                RichText::new(format!("+{extra} more"))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                    });
                });
            }

            // ↻ Next Turn callout strip
            if let Some(rx) = cmd.next_turn.as_ref() {
                paint_next_turn_callout(ui, rx, p, dark);
            }

            // Footer: `◀ 1/K ▶` stepper on left; `Flow ↗` + `Bench ↗` on right
            egui::Sides::new()
                .height(20.0_f32)
                .spacing(4.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if let Some((idx, total)) = stepper.filter(|&(_, k)| k > 1) {
                            let can_newer = idx > 0;
                            let can_older = idx.saturating_add(1) < total;
                            if delta_pill_button(ui, "◀", p.muted, false, can_newer)
                                .on_hover_text("Newer command")
                                .clicked()
                            {
                                next_step_idx = Some(idx.saturating_sub(1));
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{}/{total}", idx.saturating_add(1)))
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(p.text),
                                )
                                .extend(),
                            );
                            if delta_pill_button(ui, "▶", p.muted, false, can_older)
                                .on_hover_text("Older command")
                                .clicked()
                            {
                                next_step_idx = Some(idx.saturating_add(1));
                            }
                        } else if cmd.created > 0 {
                            ui.label(
                                RichText::new(format!("{} UTC", clock(cmd.created)))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        // Right-to-left order: Bench rightmost, Flow to its left
                        if !cmd.receipt_handle.trim().is_empty()
                            && delta_pill_button(ui, "Bench ↗", p.muted, false, true)
                                .on_hover_text("Open command receipt in Command Bench")
                                .clicked()
                        {
                            actions.push(Action::OpenCommandReceipt(cmd.receipt_handle.clone()));
                        }
                        if delta_pill_button(ui, flow_button_label, p.blue, true, true)
                            .on_hover_text("Inspect this command in Flow & Outputs")
                            .clicked()
                        {
                            actions.push(Action::InspectFlowRelay {
                                relay_id: cmd.id,
                                expand: true,
                            });
                        }
                    },
                );
        });

    // Crisp 3px left semantic stripe inside recessed terminal frame
    let rect = frame.response.rect;
    let stripe_rect = egui::Rect::from_min_max(
        pos2(rect.left() + 1.0_f32, rect.top() + 3.0_f32),
        pos2(rect.left() + 4.0_f32, rect.bottom() - 3.0_f32),
    );
    ui.painter().rect_filled(
        stripe_rect,
        egui::CornerRadius::same(2),
        p.ink_on(stripe_tone, term_fill),
    );

    next_step_idx
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_last_response_and_output(
    ui: &mut Ui,
    view: &View,
    person: &PersonaNow,
    hue: Color32,
    state: &mut State,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let flow_persona: Option<&PersonaFlowSummary> = view.flow.persona(&person.id);
    let last_response: Option<&TurnResponseSummary> =
        flow_persona.and_then(|fp| fp.last_response.as_deref());

    let mut commands: Vec<&CommandRunSummary> = Vec::new();
    if let Some(fp) = flow_persona {
        if let Some(live) = fp.live_command.as_deref() {
            commands.push(live);
        }
        for cmd in &fp.recent_commands {
            if !commands.iter().any(|existing| existing.id == cmd.id) {
                commands.push(cmd.as_ref());
            }
        }
        if commands.is_empty() {
            if let Some(last) = fp.last_command.as_deref() {
                commands.push(last);
            }
        }
    }

    if last_response.is_none() && commands.is_empty() {
        return;
    }

    // Section Header (`Sides::new().height(22.0).shrink_left()`)
    ui.add_space(12.0_f32);
    egui::Sides::new()
        .height(22.0_f32)
        .spacing(6.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("LAST RESPONSE & OUTPUT")
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted)
                            .extra_letter_spacing(1.2_f32),
                    )
                    .truncate(),
                );
            },
            |ui| {
                if delta_pill_button(ui, "Flow ↗", p.blue, true, true)
                    .on_hover_text("Open Flow & Outputs in the Bottom Dock")
                    .clicked()
                {
                    actions.push(Action::OpenDockMode(stream::DockMode::FlowAndOutputs));
                }
            },
        );
    ui.add_space(4.0_f32);

    // Card 1 — Last / Previous Response
    if let Some(resp) = last_response {
        let is_expanded = state.response_expanded_persona.as_deref() == Some(person.id.as_str());
        let resp_detail = if is_expanded && !resp.response_digest.is_empty() {
            let dk = resp.detail_key();
            let cached = view.flow_details.peek(&dk);
            if cached.is_none() && !view.flow_details.is_loading(&dk) {
                actions.push(Action::RequestFlowDetail(dk));
            }
            cached
        } else {
            None
        };

        let (primary_text, cont_detail, working_note, stance_effect) =
            match resp_detail.map(Arc::as_ref) {
                Some(FlowDetail::TurnResponse {
                    headline,
                    work_reason,
                    continuation_detail,
                    stance_effect,
                    working_note,
                    ..
                }) => {
                    let body = resp
                        .reply
                        .as_deref()
                        .and_then(non_empty)
                        .filter(|r| r.len() > headline.len())
                        .or_else(|| non_empty(headline))
                        .or_else(|| non_empty(work_reason))
                        .unwrap_or(resp.headline.as_str());
                    (
                        body,
                        non_empty(continuation_detail)
                            .or_else(|| non_empty(&resp.continuation_detail)),
                        working_note
                            .as_deref()
                            .and_then(non_empty)
                            .or_else(|| resp.working_note.as_deref().and_then(non_empty)),
                        stance_effect
                            .as_deref()
                            .and_then(non_empty)
                            .or_else(|| resp.stance_effect.as_deref().and_then(non_empty)),
                    )
                }
                _ => {
                    let body = resp
                        .reply
                        .as_deref()
                        .and_then(non_empty)
                        .or_else(|| non_empty(&resp.headline))
                        .or_else(|| non_empty(&resp.work_reason))
                        .unwrap_or("");
                    (
                        body,
                        non_empty(&resp.continuation_detail),
                        resp.working_note.as_deref().and_then(non_empty),
                        resp.stance_effect.as_deref().and_then(non_empty),
                    )
                }
            };

        let distinct_cont = cont_detail.filter(|cd| *cd != primary_text && !primary_text.contains(*cd));
        let has_expandable = is_expanded
            || primary_text.len() > 160
            || working_note.is_some()
            || stance_effect.is_some();
        let resp_ts = if resp.updated > 0 {
            resp.updated
        } else {
            resp.created
        };
        let label_eyebrow = if person.state.is_live() {
            "PREVIOUS RESPONSE"
        } else {
            "LAST RESPONSE"
        };
        let mut toggle_resp_expand = false;

        editorial_card(ui, Some(hue), |ui| {
            ui.spacing_mut().item_spacing.y = 5.0_f32;
            egui::Sides::new()
                .height(18.0_f32)
                .spacing(6.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        ui.add(
                            egui::Label::new(
                                RichText::new(label_eyebrow)
                                    .monospace()
                                    .size(9.5_f32)
                                    .strong()
                                    .color(p.ink(hue)),
                            )
                            .truncate(),
                        );
                        if let Some(target) =
                            flow_persona.and_then(|fp| fp.last_passed_to.as_ref())
                        {
                            let (pill_lbl, pill_tone) = relay_target_badge(target, view, p);
                            let pill_resp = mini_mono_pill(ui, &pill_lbl, pill_tone, 16.0_f32);
                            let tip = flow_persona
                                .and_then(|fp| fp.last_passed_snippet.as_deref())
                                .and_then(non_empty)
                                .unwrap_or("Latest baton pass");
                            if let Some(rid) = flow_persona.and_then(|fp| fp.last_passed_relay_id)
                            {
                                let click_resp = ui
                                    .interact(
                                        pill_resp.rect,
                                        ui.make_persistent_id(("resp-pass-pill", &person.id, rid)),
                                        Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(format!("{tip}\nClick to inspect in Flow"));
                                if click_resp.clicked() {
                                    actions.push(Action::InspectFlowRelay {
                                        relay_id: rid,
                                        expand: false,
                                    });
                                }
                            } else {
                                pill_resp.on_hover_text(tip);
                            }
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.spacing_mut().interact_size = vec2(0.0_f32, 18.0_f32);
                        // Right-to-left order: Expand/Compact rightmost, HH:MM UTC to its left
                        if has_expandable {
                            let link_lbl = if is_expanded { "Compact" } else { "Expand" };
                            let btn = egui::Button::new(
                                RichText::new(link_lbl)
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.ink(p.blue)),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(vec2(0.0_f32, 16.0_f32))
                            .frame(false);
                            if ui
                                .add(btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                toggle_resp_expand = true;
                            }
                        }
                        if resp_ts > 0 {
                            ui.label(
                                RichText::new(format!("{} UTC", clock(resp_ts)))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                    },
                );

            let body_max_h = if is_expanded { 240.0_f32 } else { 112.0_f32 };
            egui::ScrollArea::vertical()
                .id_salt(("drawer-last-resp", &person.id, resp.id))
                .max_height(body_max_h)
                .min_scrolled_height(if is_expanded {
                    body_max_h
                } else {
                    body_max_h.min(64.0_f32)
                })
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 0,
                            right: 0,
                            top: 0,
                            bottom: 2,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 4.0_f32;
                            if !primary_text.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(primary_text).size(11.5_f32).color(p.text),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            }
                            if let Some(cd) = distinct_cont {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(cd).size(11.0_f32).color(p.muted),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            }
                            if is_expanded {
                                if let Some(wn) = working_note {
                                    hairline_divider(ui);
                                    ui.label(
                                        RichText::new("WORKING NOTE")
                                            .monospace()
                                            .size(9.0_f32)
                                            .color(p.muted),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(wn).size(11.0_f32).color(p.muted),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                                if let Some(se) = stance_effect {
                                    hairline_divider(ui);
                                    ui.label(
                                        RichText::new("STANCE EFFECT")
                                            .monospace()
                                            .size(9.0_f32)
                                            .color(p.muted),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(se)
                                                .size(11.0_f32)
                                                .italics()
                                                .color(p.muted),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                            }
                        });
                });
        });

        if toggle_resp_expand {
            if is_expanded {
                state.response_expanded_persona = None;
            } else {
                state.response_expanded_persona = Some(person.id.clone());
            }
        }
    }

    // Card 2 — Last Command Output (Real Terminal + Stepper + ↻ Next Turn)
    if !commands.is_empty() {
        if last_response.is_some() {
            ui.add_space(2.0_f32);
        }
        let total_cmds = commands.len();
        let cmd_idx = state
            .cmd_index_by_persona
            .get(&person.id)
            .copied()
            .unwrap_or(0)
            .min(total_cmds.saturating_sub(1));
        let cmd = commands[cmd_idx];
        if let Some(new_idx) = paint_command_terminal_card(
            ui,
            view,
            state,
            &person.id,
            cmd,
            Some((cmd_idx, total_cmds)),
            "Flow ↗",
            actions,
            p,
            dark,
        ) {
            state.cmd_index_by_persona.insert(person.id.clone(), new_idx);
        }
    }
}

struct DirectionalPeerRow {
    id: String,
    sent: u32,
    recv: u32,
    fallback_total: u32,
    snippet: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_passed_with_peers(
    ui: &mut Ui,
    view: &View,
    person: &PersonaNow,
    hue: Color32,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    _dark: bool,
) {
    let model = view.model;
    let flow_persona = view.flow.persona(&person.id);
    let persona_relays = view.flow.persona_relay_indices(&person.id);
    if person.peers.is_empty() && persona_relays.is_empty() {
        return;
    }

    // Merge directional counts from StageModel peers and FlowLedger sent/recv maps
    let mut peer_map: BTreeMap<String, DirectionalPeerRow> = BTreeMap::new();
    for peer in &person.peers {
        let snippet = peer
            .last_outbound
            .as_deref()
            .and_then(non_empty)
            .or_else(|| peer.last_snippet.as_deref().and_then(non_empty))
            .map(str::to_owned);
        peer_map.insert(
            peer.peer.clone(),
            DirectionalPeerRow {
                id: peer.peer.clone(),
                sent: peer.sent_count,
                recv: peer.recv_count,
                fallback_total: peer.count,
                snippet,
            },
        );
    }
    if let Some(fp) = flow_persona {
        for (pid, &cnt) in &fp.sent_by_peer {
            if pid == &person.id {
                continue;
            }
            let entry = peer_map
                .entry(pid.clone())
                .or_insert_with(|| DirectionalPeerRow {
                    id: pid.clone(),
                    sent: 0,
                    recv: 0,
                    fallback_total: 0,
                    snippet: None,
                });
            entry.sent = entry.sent.max(cnt);
        }
        for (pid, &cnt) in &fp.recv_by_peer {
            if pid == &person.id {
                continue;
            }
            let entry = peer_map
                .entry(pid.clone())
                .or_insert_with(|| DirectionalPeerRow {
                    id: pid.clone(),
                    sent: 0,
                    recv: 0,
                    fallback_total: 0,
                    snippet: None,
                });
            entry.recv = entry.recv.max(cnt);
        }
    }
    let mut peers: Vec<DirectionalPeerRow> = peer_map.into_values().collect();
    peers.sort_by(|a, b| {
        let ta = a.sent.saturating_add(a.recv).max(a.fallback_total);
        let tb = b.sent.saturating_add(b.recv).max(b.fallback_total);
        tb.cmp(&ta).then_with(|| a.id.cmp(&b.id))
    });

    // Partition relays in one O(K) pass
    let mut total_relays = 0usize;
    let mut sent_relays = 0usize;
    let mut recv_relays = 0usize;
    let mut self_relays = 0usize;
    for &idx in persona_relays {
        let Some(relay) = view.flow.relays.get(idx) else {
            continue;
        };
        total_relays = total_relays.saturating_add(1);
        if relay.is_self_loop {
            self_relays = self_relays.saturating_add(1);
        } else if relay.from_actor == person.id {
            sent_relays = sent_relays.saturating_add(1);
        } else {
            recv_relays = recv_relays.saturating_add(1);
        }
    }
    let self_streak = flow_persona.map_or(0, |fp| fp.self_iteration_streak);

    let mut summary_parts = Vec::new();
    summary_parts.push(count_label(peers.len(), "peer", "peers"));
    summary_parts.push(count_label(total_relays, "relay", "relays"));
    if self_relays > 0 {
        summary_parts.push(format!("↻ {self_relays} self"));
    }
    let summary_text = summary_parts.join(" · ");

    let mut compact_parts = Vec::new();
    compact_parts.push(count_label(peers.len(), "peer", "peers"));
    compact_parts.push(count_label(total_relays, "relay", "relays"));
    if self_relays > 0 {
        compact_parts.push(format!("↻{self_relays}"));
    }
    let compact_summary = compact_parts.join(" · ");

    // Measure header widths explicitly so the self-relay badge (`↻N` / `↻ N self`)
    // never collapses to `↻...` against the right-side `Relay ↗` button.
    ui.add_space(12.0_f32);
    let avail_w = ui.available_width();
    let relay_btn_w = egui::WidgetText::from(RichText::new("Relay ↗").size(10.5_f32).strong())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size()
        .x
        .ceil()
        + 16.0_f32;
    let left_budget = (avail_w - relay_btn_w - 8.0_f32).max(0.0_f32);

    let full_hdr = format!("PASSED WITH PEERS · {summary_text}");
    let compact_hdr = format!("PASSED WITH PEERS · {compact_summary}");
    let full_w = egui::WidgetText::from(
        RichText::new(&full_hdr)
            .monospace()
            .size(10.0_f32)
            .extra_letter_spacing(0.6_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    )
    .size()
    .x;
    let compact_w = egui::WidgetText::from(
        RichText::new(&compact_hdr)
            .monospace()
            .size(10.0_f32)
            .extra_letter_spacing(0.4_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    )
    .size()
    .x;

    let (hdr_text, hdr_spacing, show_second_line) = if full_w <= left_budget {
        (full_hdr, 0.6_f32, false)
    } else if compact_w <= left_budget {
        (compact_hdr, 0.4_f32, false)
    } else {
        ("PASSED WITH PEERS".to_owned(), 1.2_f32, true)
    };

    egui::Sides::new()
        .height(22.0_f32)
        .spacing(6.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.add(
                    egui::Label::new(
                        RichText::new(hdr_text)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted)
                            .extra_letter_spacing(hdr_spacing),
                    )
                    .truncate(),
                );
            },
            |ui| {
                if delta_pill_button(ui, "Relay ↗", p.blue, true, true)
                    .on_hover_text("Open Flow & Outputs relay timeline in Bottom Dock")
                    .clicked()
                {
                    actions.push(Action::OpenDockMode(stream::DockMode::FlowAndOutputs));
                }
            },
        );
    if show_second_line {
        ui.add(
            egui::Label::new(
                RichText::new(&summary_text)
                    .monospace()
                    .size(9.5_f32)
                    .color(p.muted),
            )
            .wrap(),
        );
    }
    ui.add_space(4.0_f32);

    // Directional peer chip strip + amber `↻ Self ×N` chip when streak >= 2
    if !peers.is_empty() || self_streak >= 2 {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 5.0_f32);
            for dp in &peers {
                let peer_label = model.label(&dp.id);
                let chip_text = if dp.sent > 0 || dp.recv > 0 {
                    format!("{peer_label}  →{} ←{}", dp.sent, dp.recv)
                } else {
                    format!("{peer_label} ×{}", dp.fallback_total)
                };
                let resp = chip(ui, &chip_text, view.color(&dp.id), false);
                let mut tip = format!("{peer_label}: sent {}, received {}", dp.sent, dp.recv);
                if let Some(snip) = dp.snippet.as_deref() {
                    tip.push('\n');
                    tip.push_str(snip);
                }
                tip.push_str("\nClick to focus");
                if resp.on_hover_text(tip).clicked() {
                    *focus = Focus::Persona(dp.id.clone());
                }
            }
            if self_streak >= 2 {
                let self_selected = state.pass_filter == DrawerPassFilter::SelfLoop;
                let resp = chip(ui, &format!("↻ Self ×{self_streak}"), p.amber, self_selected)
                    .on_hover_text(format!(
                        "Self-iteration streak: {self_streak}\nClick to filter ↻ Self relays"
                    ));
                if resp.clicked() {
                    state.pass_filter = if self_selected {
                        DrawerPassFilter::All
                    } else {
                        DrawerPassFilter::SelfLoop
                    };
                }
            }
        });
        ui.add_space(5.0_f32);
    }

    if total_relays == 0 {
        return;
    }

    // Filter micro-row (`All | Sent → | Recv ← | ↻ Self`)
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 18.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
            let all_lbl = format!("All ({total_relays})");
            let sent_lbl = if sent_relays > 0 {
                format!("Sent → ({sent_relays})")
            } else {
                "Sent →".to_owned()
            };
            let recv_lbl = if recv_relays > 0 {
                format!("Recv ← ({recv_relays})")
            } else {
                "Recv ←".to_owned()
            };
            let self_lbl = if self_relays > 0 {
                format!("↻ Self ({self_relays})")
            } else {
                "↻ Self".to_owned()
            };
            if micro_toggle_pill(
                ui,
                &all_lbl,
                state.pass_filter == DrawerPassFilter::All,
                p.blue,
                false,
            )
            .clicked()
            {
                state.pass_filter = DrawerPassFilter::All;
            }
            if micro_toggle_pill(
                ui,
                &sent_lbl,
                state.pass_filter == DrawerPassFilter::Sent,
                hue,
                false,
            )
            .clicked()
            {
                state.pass_filter = DrawerPassFilter::Sent;
            }
            if micro_toggle_pill(
                ui,
                &recv_lbl,
                state.pass_filter == DrawerPassFilter::Recv,
                TEAL,
                false,
            )
            .clicked()
            {
                state.pass_filter = DrawerPassFilter::Recv;
            }
            if micro_toggle_pill(
                ui,
                &self_lbl,
                state.pass_filter == DrawerPassFilter::SelfLoop,
                p.amber,
                false,
            )
            .clicked()
            {
                state.pass_filter = DrawerPassFilter::SelfLoop;
            }
        });
    });
    ui.add_space(5.0_f32);

    // Newest-first filtered relays (5 visible by default, inline "Show all N" toggle)
    let filtered: Vec<&FlowRelay> = persona_relays
        .iter()
        .rev()
        .filter_map(|&idx| view.flow.relays.get(idx))
        .filter(|relay| match state.pass_filter {
            DrawerPassFilter::All => true,
            DrawerPassFilter::Sent => !relay.is_self_loop && relay.from_actor == person.id,
            DrawerPassFilter::Recv => !relay.is_self_loop && relay.from_actor != person.id,
            DrawerPassFilter::SelfLoop => relay.is_self_loop,
        })
        .collect();

    if filtered.is_empty() {
        ui.label(
            RichText::new("No relays match this filter.")
                .size(11.5_f32)
                .color(p.muted),
        );
        return;
    }

    let show_all = state.show_all_passes_persona.as_deref() == Some(person.id.as_str());
    let visible_len = if show_all {
        filtered.len()
    } else {
        filtered.len().min(5)
    };

    for &relay in filtered.iter().take(visible_len) {
        let (dir_lbl, dir_tone) = if relay.is_self_loop {
            ("↻ Self".to_owned(), p.amber)
        } else if relay.from_actor == person.id {
            relay_target_badge(&relay.to, view, p)
        } else if relay.from_is_operator || relay.from_actor.eq_ignore_ascii_case("user") {
            ("← You".to_owned(), p.blue)
        } else {
            (
                format!("← {}", clip(model.label(&relay.from_actor), 16)),
                view.color(&relay.from_actor),
            )
        };
        let (kind_lbl, kind_tone) = relay_kind_badge(relay.kind, relay.problem, p);
        let card_tone = if relay.problem {
            Some(CORAL)
        } else {
            Some(dir_tone)
        };

        let head = non_empty(&relay.headline)
            .or_else(|| non_empty(&relay.body_preview))
            .unwrap_or("");
        let preview = non_empty(&relay.body_preview)
            .filter(|bp| *bp != head && !head.contains(*bp));

        let resp = clickable_card(
            ui,
            ("drawer-pass-relay", person.id.as_str(), relay.id),
            card_tone,
            false,
            |ui| {
                ui.spacing_mut().item_spacing.y = 3.0_f32;
                egui::Sides::new()
                    .height(16.0_f32)
                    .spacing(4.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            mini_mono_pill(ui, &dir_lbl, dir_tone, 15.0_f32);
                            mini_mono_pill(ui, kind_lbl, kind_tone, 15.0_f32);
                        },
                        |ui| {
                            if relay.created > 0 {
                                ui.label(
                                    RichText::new(clock(relay.created))
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                );
                            }
                        },
                    );

                if !head.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(clip(head, 128)).size(11.5_f32).color(p.text),
                        )
                        .wrap()
                        .selectable(false),
                    );
                }
                if let Some(bp) = preview {
                    ui.add(
                        egui::Label::new(
                            RichText::new(clip(bp, 110)).size(10.5_f32).color(p.muted),
                        )
                        .wrap()
                        .selectable(false),
                    );
                }
                if let Some(first_file) = relay.file_paths.first() {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.y = 16.0_f32;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            let leaf = short_path_leaf(first_file);
                            mini_mono_pill(ui, &clip(leaf, 28), p.amber, 15.0_f32);
                            if relay.file_paths.len() > 1 {
                                let extra = relay.file_paths.len().saturating_sub(1);
                                ui.label(
                                    RichText::new(format!("+{extra}"))
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                    });
                }
            },
        );
        let tip = if relay.file_paths.is_empty() {
            format!("{dir_lbl} · {kind_lbl}\n{head}\nClick to inspect in Flow & Outputs")
        } else {
            format!(
                "{dir_lbl} · {kind_lbl}\n{head}\nFiles: {}\nClick to inspect in Flow & Outputs",
                relay.file_paths.join(", ")
            )
        };
        if resp.on_hover_text(tip).clicked() {
            actions.push(Action::InspectFlowRelay {
                relay_id: relay.id,
                expand: false,
            });
        }
        ui.add_space(4.0_f32);
    }

    if filtered.len() > 5 {
        let toggle_lbl = if show_all {
            "Show newest 5".to_owned()
        } else {
            format!("Show all {}", filtered.len())
        };
        if subtle_expand_button(ui, &toggle_lbl).clicked() {
            if show_all {
                state.show_all_passes_persona = None;
            } else {
                state.show_all_passes_persona = Some(person.id.clone());
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_visual_deltas(
    ui: &mut Ui,
    person: &PersonaNow,
    hue: Color32,
    state: &mut State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let Some(rev_indices) = ledger.by_persona.get(&person.id).filter(|v| !v.is_empty()) else {
        return;
    };
    let rev_at = |i: usize| -> Option<&FileRevision> {
        rev_indices.get(i).and_then(|&ri| ledger.revisions.get(ri))
    };

    let total_revs = rev_indices.len();
    let newest_idx = total_revs.saturating_sub(1);
    let selected_idx = if delta_view.follow_live {
        newest_idx
    } else {
        delta_view
            .selected_rev_id
            .and_then(|sel_id| {
                rev_indices
                    .iter()
                    .rposition(|&ri| ledger.revisions.get(ri).is_some_and(|r| r.id == sel_id))
            })
            .unwrap_or(newest_idx)
    };
    let Some(selected_rev) = rev_at(selected_idx) else {
        return;
    };
    let step_num = selected_idx.saturating_add(1);

    let expanded_for_persona = delta_view.expanded
        && (delta_view.persona_filter.as_deref() == Some(person.id.as_str())
            || delta_view.selected_rev_id.is_some_and(|sid| {
                ledger
                    .revision_by_id(sid)
                    .is_some_and(|r| r.persona_id == person.id)
            }));

    // Section header (height-bounded Sides)
    ui.add_space(12.0_f32);
    let narrow_hdr = ui.available_width() < 275.0_f32;
    egui::Sides::new()
        .height(22.0_f32)
        .spacing(6.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                if person.state.is_live() {
                    let (dot_r, _) =
                        ui.allocate_exact_size(vec2(8.0_f32, 8.0_f32), Sense::hover());
                    let dot_ink = p.ink(TEAL);
                    ui.painter().circle_filled(
                        dot_r.center(),
                        3.8_f32,
                        dot_ink.gamma_multiply(0.24_f32),
                    );
                    ui.painter().circle_filled(dot_r.center(), 2.2_f32, dot_ink);
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("VISUAL DELTAS · {total_revs}"))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted)
                            .extra_letter_spacing(1.2_f32),
                    )
                    .truncate(),
                );
                let (sel_src_tag, sel_src_tone) = revision_source_tag(selected_rev, p);
                micro_source_tag(ui, sel_src_tag, sel_src_tone);
            },
            |ui| {
                let expand_lbl = if narrow_hdr {
                    "Stage ↗"
                } else {
                    "Expand on Stage ↗"
                };
                if !expanded_for_persona
                    && delta_pill_button(ui, expand_lbl, TEAL, false, true)
                        .on_hover_text("Expand this visual diff sequence onto the Stage Canvas")
                        .clicked()
                {
                    delta_view.open_revision(selected_rev.id, Some(person.id.clone()), true);
                }
            },
        );
    ui.add_space(4.0_f32);

    if expanded_for_persona {
        // Sleek 34px banner while Stage Canvas owns the expanded diff viewport
        let banner_fill = dual_wash(p, dark, TEAL);
        let banner_border = dual_border(p, dark, TEAL);
        let banner_ink = p.ink_on(TEAL, banner_fill);
        egui::Frame::new()
            .fill(banner_fill)
            .stroke(Stroke::new(0.9_f32, banner_border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Sides::new()
                    .height(22.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "Inspecting step {step_num}/{total_revs} on Stage Canvas"
                                    ))
                                    .size(11.5_f32)
                                    .strong()
                                    .color(banner_ink),
                                )
                                .truncate(),
                            );
                        },
                        |ui| {
                            if delta_pill_button(ui, "↙ Collapse", TEAL, true, true)
                                .on_hover_text("Return visual diff inspector into Focus Drawer")
                                .clicked()
                            {
                                delta_view.collapse();
                            }
                        },
                    );
            });
        return;
    }

    // 1. Virtualized Chronological Filmstrip (94px tall, oldest -> newest, 104x84px frames, 94x48px thumbs)
    let should_scroll_to_active = state.last_delta_scroll_rev != Some(selected_rev.id);
    if should_scroll_to_active {
        state.last_delta_scroll_rev = Some(selected_rev.id);
    }

    // Prioritize the active revision and its visible filmstrip neighbors before scrolling
    // so the newest frames render crisply without waiting behind early off-target frames.
    let target_lo = selected_idx.saturating_sub(3);
    let target_hi = selected_idx.saturating_add(2).min(newest_idx);
    delta_service.request(selected_rev.delta_key(), Priority::Interactive);
    for idx in (target_lo..=target_hi).rev() {
        if idx != selected_idx {
            if let Some(rev) = rev_at(idx) {
                delta_service.request(rev.delta_key(), Priority::Visible);
            }
        }
    }

    const CARD_W: f32 = 104.0_f32;
    const CARD_H: f32 = 84.0_f32;
    const CARD_GAP: f32 = 6.0_f32;
    let stride = CARD_W + CARD_GAP;
    let total_w = (total_revs as f32) * CARD_W + (total_revs.saturating_sub(1) as f32) * CARD_GAP;

    egui::ScrollArea::horizontal()
        .id_salt(("drawer-delta-strip", person.id.as_str()))
        .max_height(94.0_f32)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, viewport| {
            let (content_rect, _) =
                ui.allocate_exact_size(vec2(total_w.max(1.0_f32), CARD_H), Sense::hover());

            if should_scroll_to_active {
                let sel_x = content_rect.left() + (selected_idx as f32) * stride;
                let sel_rect = egui::Rect::from_min_size(
                    pos2(sel_x, content_rect.top()),
                    vec2(CARD_W, CARD_H),
                );
                let align = if selected_idx == newest_idx {
                    egui::Align::Max
                } else {
                    egui::Align::Center
                };
                ui.scroll_to_rect(sel_rect.expand2(vec2(8.0_f32, 0.0_f32)), Some(align));
            }

            let vis_start = ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                .saturating_sub(1)
                .min(total_revs);
            let vis_end = (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                .saturating_add(2))
            .max(vis_start)
            .min(total_revs);

            for idx in vis_start..vis_end {
                let Some(rev) = rev_at(idx) else {
                    continue;
                };
                let is_selected = idx == selected_idx;
                let step = idx.saturating_add(1);
                let card_rect = egui::Rect::from_min_size(
                    pos2(
                        content_rect.left() + (idx as f32) * stride,
                        content_rect.top(),
                    ),
                    vec2(CARD_W, CARD_H),
                );
                let resp = ui
                    .interact(
                        card_rect,
                        ui.make_persistent_id(("drawer-delta-card", person.id.as_str(), rev.id)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);

                if ui.is_rect_visible(card_rect) {
                    let in_target_window = idx >= target_lo && idx <= target_hi;
                    let thumb_delta = if should_scroll_to_active && !in_target_window {
                        delta_service.get(&rev.delta_key())
                    } else {
                        delta_service.get_or_request(
                            rev.delta_key(),
                            if is_selected {
                                Priority::Interactive
                            } else {
                                Priority::Visible
                            },
                        )
                    };
                    let hovered = resp.hovered() || resp.has_focus();
                    let card_fill = if is_selected {
                        p.panel
                            .lerp_to_gamma(hue, if dark { 0.16_f32 } else { 0.09_f32 })
                    } else if hovered {
                        p.panel
                            .lerp_to_gamma(p.hover, if dark { 0.45_f32 } else { 0.55_f32 })
                    } else {
                        p.canvas
                    };
                    let card_border = if is_selected {
                        Stroke::new(1.35_f32, p.ink_on(hue, card_fill))
                    } else if hovered {
                        Stroke::new(0.95_f32, dual_border(p, dark, hue))
                    } else {
                        Stroke::new(0.8_f32, p.border)
                    };
                    let painter = ui.painter().with_clip_rect(card_rect);
                    painter.rect(
                        card_rect,
                        egui::CornerRadius::same(6),
                        card_fill,
                        card_border,
                        egui::StrokeKind::Inside,
                    );

                    let inner_left = card_rect.left() + 5.0_f32;
                    let inner_w = 94.0_f32;

                    // Top step #k · rev_badge + compact source tag ("Shared" / "Asset")
                    let (src_tag, src_tone) = revision_source_tag(rev, p);
                    let src_fill = dual_wash(p, dark, src_tone);
                    let src_border = dual_border(p, dark, src_tone);
                    let src_ink = p.ink_on(src_tone, src_fill);
                    let src_galley = egui::WidgetText::from(
                        RichText::new(src_tag)
                            .monospace()
                            .size(8.0_f32)
                            .strong()
                            .color(src_ink),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        inner_w,
                        egui::FontSelection::Default,
                    );
                    let src_w = (src_galley.size().x + 6.0_f32).ceil();
                    let src_h = (src_galley.size().y + 2.0_f32).ceil();
                    let src_rect = egui::Rect::from_min_size(
                        pos2(inner_left + inner_w - src_w, card_rect.top() + 3.0_f32),
                        vec2(src_w, src_h),
                    );
                    painter.rect(
                        src_rect,
                        egui::CornerRadius::same(3),
                        src_fill,
                        Stroke::new(0.65_f32, src_border),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(
                        pos2(
                            src_rect.left() + 3.0_f32,
                            src_rect.center().y - src_galley.size().y * 0.5_f32,
                        ),
                        src_galley,
                        src_ink,
                    );

                    let top_text = format!("#{step} · {}", rev.rev_badge());
                    let top_col = if is_selected {
                        p.ink_on(hue, card_fill)
                    } else {
                        p.muted
                    };
                    let top_max_w = (inner_w - src_w - 3.0_f32).max(20.0_f32);
                    let top_galley = egui::WidgetText::from(
                        RichText::new(top_text)
                            .monospace()
                            .size(8.8_f32)
                            .strong()
                            .color(top_col),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        top_max_w,
                        egui::FontSelection::Default,
                    );
                    painter.galley(
                        pos2(
                            inner_left,
                            src_rect.center().y - top_galley.size().y * 0.5_f32,
                        ),
                        top_galley,
                        top_col,
                    );

                    // Middle 94x48px visual delta mini-thumb
                    let thumb_rect = egui::Rect::from_min_size(
                        pos2(inner_left, card_rect.top() + 17.5_f32),
                        vec2(inner_w, 48.0_f32),
                    );
                    paint_delta_mini_thumb(
                        ui,
                        thumb_rect,
                        rev,
                        thumb_delta.as_deref(),
                        delta_service,
                        hue,
                        p,
                        dark,
                    );

                    // Bottom truncated filename
                    let name_col = if is_selected { p.text } else { p.muted };
                    let name_galley = egui::WidgetText::from(
                        RichText::new(rev.short_name())
                            .size(9.5_f32)
                            .color(name_col),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        inner_w,
                        egui::FontSelection::Default,
                    );
                    painter.galley(
                        pos2(
                            inner_left,
                            card_rect.bottom() - name_galley.size().y - 3.5_f32,
                        ),
                        name_galley,
                        name_col,
                    );

                    let tip_headline = delta_rev_headline(rev, thumb_delta.as_deref());
                    let tip = format!(
                        "Step #{step}/{total_revs} · {} · {}\n{}\n{tip_headline}",
                        rev.rev_badge(),
                        revision_source_description(rev),
                        rev.current.path
                    );
                    if resp.on_hover_text(tip).clicked() {
                        delta_view.selected_rev_id = Some(rev.id);
                        delta_view.follow_live = false;
                        delta_view.playing = false;
                    }
                } else if resp.clicked() {
                    delta_view.selected_rev_id = Some(rev.id);
                    delta_view.follow_live = false;
                    delta_view.playing = false;
                }
            }
        });

    // 2. In-Place Before/After Visual Diff Card
    ui.add_space(6.0_f32);
    let selected_delta =
        delta_service.get_or_request(selected_rev.delta_key(), Priority::Interactive);
    if let Some(prev_idx) = selected_idx.checked_sub(1) {
        if let Some(prev_rev) = rev_at(prev_idx) {
            delta_service.request(prev_rev.delta_key(), Priority::Prefetch);
        }
    }
    if let Some(next_rev) = rev_at(selected_idx.saturating_add(1)) {
        delta_service.request(next_rev.delta_key(), Priority::Prefetch);
    }

    editorial_card(ui, None, |ui| {
        paint_delta_inspector(
            ui,
            selected_rev,
            selected_delta.as_deref(),
            delta_service,
            &mut state.delta_inspector,
            224.0_f32,
            true,
            p,
            dark,
        );
        ui.add_space(4.0_f32);
        hairline_divider(ui);
        ui.add_space(2.0_f32);

        let avail_footer_w = ui.available_width();
        let narrow_footer = avail_footer_w < 300.0_f32;
        let tight_footer = avail_footer_w < 262.0_f32;
        let footer_gap = if tight_footer { 3.0_f32 } else { 4.0_f32 };
        let can_prev = selected_idx > 0;
        let can_next = selected_idx.saturating_add(1) < total_revs;
        let has_open_ref = !selected_rev.current.reference.trim().is_empty();
        let open_label = if narrow_footer { "Open ↗" } else { "Open file ↗" };
        let follow_live = delta_view.follow_live;
        let mut step_to_rev: Option<u64> = None;
        let mut toggle_live = false;
        let mut expand_on_stage = false;

        egui::Sides::new()
            .height(22.0_f32)
            .spacing(footer_gap)
            .shrink_left()
            .show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.x = footer_gap;
                    if delta_pill_button(ui, "◀", p.muted, false, can_prev)
                        .on_hover_text("Previous revision")
                        .clicked()
                    {
                        if let Some(prev_idx) = selected_idx.checked_sub(1) {
                            if let Some(prev_rev) = rev_at(prev_idx) {
                                step_to_rev = Some(prev_rev.id);
                            }
                        }
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{step_num}/{total_revs}"))
                                .monospace()
                                .size(10.5_f32)
                                .color(p.text),
                        )
                        .extend(),
                    );
                    if delta_pill_button(ui, "▶", p.muted, false, can_next)
                        .on_hover_text("Next revision")
                        .clicked()
                    {
                        if let Some(next_rev) = rev_at(selected_idx.saturating_add(1)) {
                            step_to_rev = Some(next_rev.id);
                        }
                    }
                    let live_label = if follow_live { "Live ●" } else { "Live" };
                    if delta_pill_button(ui, live_label, TEAL, follow_live, true)
                        .on_hover_text(if follow_live {
                            "Following newest revision automatically"
                        } else {
                            "Jump to newest revision and follow live updates"
                        })
                        .clicked()
                    {
                        toggle_live = true;
                    }
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = footer_gap;
                    // Right-to-left order: Open file rightmost, Stage to its left.
                    if delta_pill_button(ui, open_label, p.muted, false, has_open_ref)
                        .on_hover_text("Open file in full viewer")
                        .clicked()
                    {
                        actions.push(Action::OpenResource(
                            selected_rev.current.reference.clone(),
                        ));
                    }
                    if delta_pill_button(ui, "Stage ↗", TEAL, false, true)
                        .on_hover_text("Expand visual delta sequence on Stage Canvas")
                        .clicked()
                    {
                        expand_on_stage = true;
                    }
                },
            );

        if let Some(target_id) = step_to_rev {
            delta_view.selected_rev_id = Some(target_id);
            delta_view.follow_live = false;
            delta_view.playing = false;
        }
        if toggle_live {
            delta_view.follow_live = !delta_view.follow_live;
            if delta_view.follow_live {
                delta_view.playing = false;
                if let Some(last) = rev_at(newest_idx) {
                    delta_view.selected_rev_id = Some(last.id);
                }
            }
        }
        if expand_on_stage {
            delta_view.open_revision(selected_rev.id, Some(person.id.clone()), true);
        }
    });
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
    let dark = palette_is_dark(p);
    let quote_col = p
        .text
        .lerp_to_gamma(p.muted, if dark { 0.18_f32 } else { 0.14_f32 });
    let inner = ui.horizontal(|ui| {
        ui.add_space(10.0_f32);
        ui.add(
            egui::Label::new(
                design::safe_display(format!("“{}”", quote.trim()), 14.5_f32, quote_col).italics(),
            )
            .wrap(),
        );
    });
    let r = inner.response.rect;
    let spine = egui::Rect::from_min_max(
        pos2(r.left() + 1.5_f32, r.top() + 2.0_f32),
        pos2(r.left() + 4.0_f32, r.bottom() - 2.0_f32),
    );
    ui.painter().rect_filled(
        spine,
        egui::CornerRadius::same(2),
        p.ink(hue).gamma_multiply(0.68_f32),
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
        heading(ui, "Work", None, None, id, focus, actions, true);
        ui.weak("Work not found.");
        return;
    };
    let p = theme::palette(ui);

    // Clear per-work search & pagination expansion when switching to a different work
    if state.delivery_search_work != id {
        state.delivery_search_work = id.to_owned();
        state.delivery_search.clear();
        state.delivery_search_cache = None;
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
        actions,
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
                    &format!("✓ {} checked", w.deliveries_verified),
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
                    drawer_markdown(ui, &w.need);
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

    // Team Agreements
    if !w.agreements.is_empty() {
        paint_team_agreements_section(ui, view, &[w], 8, actions);
    }

    // Outcomes ({complete}/{active})
    let withdrawn_outcomes = w.outcomes.len().saturating_sub(w.outcomes_active);
    let outcomes_meta =
        (withdrawn_outcomes > 0).then(|| format!("{withdrawn_outcomes} withdrawn"));
    section_with_meta(
        ui,
        &format!("Outcomes ({}/{})", w.outcomes_complete, w.outcomes_active),
        outcomes_meta.as_deref(),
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
        let filtered_deliveries = state.cached_delivery_search(model, w);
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
                filtered_deliveries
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

#[derive(Default)]
struct OutcomeArtifactSignals<'a> {
    exact_refs: BTreeSet<&'a str>,
    asset_stems: BTreeSet<&'a str>,
    norm_paths: BTreeSet<&'a str>,
    linked_deliveries: BTreeSet<&'a str>,
}

impl<'a> OutcomeArtifactSignals<'a> {
    fn record_ref(&mut self, fref: &'a str) {
        if let Some(clean) = non_empty(fref) {
            self.exact_refs.insert(clean);
            if let Some(stem) = asset_ref_stem(clean) {
                self.asset_stems.insert(stem);
            }
        }
    }

    fn record_path(&mut self, fpath: &'a str) {
        if let Some(clean) = norm_artifact_path(fpath) {
            self.norm_paths.insert(clean);
        }
    }

    fn record_rev(&mut self, rev: &'a FileRevision) {
        self.record_ref(&rev.current.reference);
        self.record_path(&rev.current.path);
        for dref in &rev.delivery_refs {
            if let Some(dr) = non_empty(dref) {
                self.linked_deliveries.insert(dr);
            }
        }
    }
}

fn asset_ref_stem(reference: &str) -> Option<&str> {
    let trimmed = reference.trim();
    if !trimmed.starts_with("asset:") {
        return None;
    }
    Some(trimmed.rsplit_once('@').map_or(trimmed, |(stem, _)| stem))
}

fn norm_artifact_path(path: &str) -> Option<&str> {
    let trimmed = path.trim().trim_start_matches("./").trim_start_matches('/');
    (!trimmed.is_empty()).then_some(trimmed)
}

fn outcome_link_matches(link: &Node, o: &OutcomeNode) -> bool {
    match link {
        Node::Outcome(lr) => {
            lr == &o.reference
                || (!o.id.is_empty()
                    && lr
                        .strip_prefix("outcome:")
                        .and_then(|rest| rest.strip_prefix(o.id.as_str()))
                        .is_some_and(|rest| rest.starts_with('@') || rest.is_empty()))
        }
        _ => false,
    }
}

fn collect_outcome_artifact_signals<'a>(
    model: &'a StageModel,
    ledger: &'a FileRevisionLedger,
    o: &OutcomeNode,
    owner: &str,
) -> OutcomeArtifactSignals<'a> {
    let mut signals = OutcomeArtifactSignals::default();

    for key in [o.reference.as_str(), o.id.as_str()] {
        if key.is_empty() {
            continue;
        }
        if let Some(seqs) = model.recent_by_outcome.get(key) {
            for &seq in seqs {
                if let Some(entry) = model.entry(seq) {
                    for link in &entry.links {
                        if let Node::Delivery(dref) = link {
                            if let Some(dr) = non_empty(dref) {
                                signals.linked_deliveries.insert(dr);
                            }
                        }
                    }
                    if let Some(fref) = entry.file_reference.as_deref() {
                        signals.record_ref(fref);
                    }
                    if let Some(fpath) = entry.file_path.as_deref() {
                        signals.record_path(fpath);
                    }
                }
            }
        }
    }

    for &idx in ledger.work_revision_indices(&o.work) {
        if let Some(rev) = ledger.revisions.get(idx) {
            if rev.persona_id == owner || rev.content_author == owner {
                signals.record_rev(rev);
            }
        }
    }
    if let Some(idxs) = ledger.by_persona.get(owner) {
        for &idx in idxs {
            if let Some(rev) = ledger.revisions.get(idx) {
                if rev.work_id.is_empty() {
                    signals.record_rev(rev);
                }
            }
        }
    }
    if let Some(seqs) = model.recent_by_persona.get(owner) {
        for &seq in seqs {
            if let Some(entry) = model.entry(seq) {
                if entry.work == o.work && entry.actor == owner {
                    if let Some(fref) = entry.file_reference.as_deref() {
                        signals.record_ref(fref);
                    }
                    if let Some(fpath) = entry.file_path.as_deref() {
                        signals.record_path(fpath);
                    }
                }
            }
        }
    }

    signals
}

fn delivery_contains_outcome_artifact(
    d: &DeliveryNode,
    o: &OutcomeNode,
    signals: &OutcomeArtifactSignals<'_>,
    ledger: &FileRevisionLedger,
    model: &StageModel,
    owner: &str,
) -> bool {
    if signals.linked_deliveries.contains(d.reference.as_str()) {
        return true;
    }
    if let Some(seqs) = model.recent_by_delivery.get(&d.reference) {
        if seqs.iter().filter_map(|&seq| model.entry(seq)).any(|e| {
            e.links.iter().any(|l| outcome_link_matches(l, o))
                || (!o.reference.is_empty() && e.summary.contains(o.reference.as_str()))
        }) {
            return true;
        }
    }
    if let Some(idxs) = ledger.by_delivery_ref.get(&d.reference) {
        if idxs.iter().filter_map(|&idx| ledger.revisions.get(idx)).any(|rev| {
            (rev.work_id.is_empty() || rev.work_id == o.work)
                && (rev.persona_id == owner || rev.content_author == owner)
        }) {
            return true;
        }
    }
    for art in &d.artifacts {
        if let Some(aref) = non_empty(&art.reference) {
            if signals.exact_refs.contains(aref) {
                return true;
            }
            if let Some(stem) = asset_ref_stem(aref) {
                if signals.asset_stems.contains(stem) {
                    return true;
                }
                if !o.description.is_empty() && o.description.contains(stem) {
                    return true;
                }
            }
            if !o.description.is_empty() && o.description.contains(aref) {
                return true;
            }
            if let Some(&idx) = ledger.by_asset_handle.get(aref) {
                if ledger.revisions.get(idx).is_some_and(|rev| {
                    (rev.work_id.is_empty() || rev.work_id == o.work)
                        && (rev.persona_id == owner || rev.content_author == owner)
                }) {
                    return true;
                }
            }
        }
        if let Some(apath) = norm_artifact_path(&art.path) {
            if signals.norm_paths.contains(apath) {
                return true;
            }
            if apath.len() >= 5 && !o.description.is_empty() && o.description.contains(apath) {
                return true;
            }
        }
    }
    false
}

fn outcome(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    ledger: &FileRevisionLedger,
    reference: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(o) = model.outcome(reference) else {
        heading(ui, "Outcome", None, None, reference, focus, actions, true);
        ui.weak("This outcome is no longer present.");
        return;
    };
    let p = theme::palette(ui);
    let withdrawn = outcome_is_withdrawn(o);
    let tone = if withdrawn {
        p.muted
    } else {
        outcome_state_color(&o.state, p)
    };
    let title = non_empty(&o.short_title)
        .map(str::to_owned)
        .unwrap_or_else(|| clip(&o.description, 68));

    let state_label = if withdrawn {
        "Withdrawn".to_owned()
    } else {
        humanize_token(&o.state)
    };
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
        actions,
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
        if withdrawn {
            status_pill(ui, "withdrawn", p.muted, false);
        } else if let Some(own_state) = non_empty(&o.ownership_state) {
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
    editorial_card(ui, (!withdrawn).then_some(tone), |ui| {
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

    // Linked deliveries on this work: owned by this persona OR collective
    // multi-persona deliveries that include this outcome's / owner's artifacts.
    let artifact_signals = owner.map(|ow| collect_outcome_artifact_signals(model, ledger, o, ow));
    let linked_deliveries: Vec<&DeliveryNode> = model
        .deliveries
        .iter()
        .filter(|d| {
            d.work == o.work
                && match (owner, artifact_signals.as_ref()) {
                    (Some(ow), Some(signals)) => {
                        d.owner == ow
                            || delivery_contains_outcome_artifact(
                                d, o, signals, ledger, model, ow,
                            )
                    }
                    _ => true,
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

    // Filtered Timeline (O(1) indexed seq lookup via recent_by_outcome / recent_by_work)
    section(ui, "Timeline");
    let key_focus = Focus::Outcome(reference.to_owned());
    let indices = state.cached_timeline(
        model.timeline_generation,
        model.timeline.len(),
        &key_focus,
        25,
        || {
            let direct: Vec<usize> = model
                .recent_by_outcome
                .get(reference)
                .or_else(|| model.recent_by_outcome.get(&o.id))
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .filter_map(|&seq| model.entry(seq))
                .filter(|e| !e.is_quiet())
                .take(25)
                .filter_map(|e| timeline_entry_index(model, e))
                .collect();
            if !direct.is_empty() || o.work.is_empty() {
                direct
            } else {
                let from_work: Vec<usize> = model
                    .recent_by_work
                    .get(&o.work)
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|&seq| model.entry(seq))
                    .filter(|e| {
                        !e.is_quiet()
                            && (e.kind_group == EntryKind::Outcome
                                || owner.is_some_and(|ow| e.actor == ow))
                    })
                    .take(20)
                    .filter_map(|e| timeline_entry_index(model, e))
                    .collect();
                if !from_work.is_empty() {
                    from_work
                } else if let Some(ow) = owner {
                    model
                        .recent_by_persona
                        .get(ow)
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|&seq| model.entry(seq))
                        .filter(|e| !e.is_quiet() && e.work == o.work)
                        .take(20)
                        .filter_map(|e| timeline_entry_index(model, e))
                        .collect()
                } else {
                    from_work
                }
            }
        },
    );
    timeline_list(ui, view, indices, focus);
}

// ---------------------------------------------------------------------------
// 5. Focus::Delivery(ref) — Delivery Inspection & Direct Review
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn delivery(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    reference: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(d) = model.delivery(reference) else {
        heading(ui, "Delivery", None, None, reference, focus, actions, true);
        ui.weak("Delivery not found.");
        return;
    };
    let p = theme::palette(ui);

    // Reset transient inline return & quick-peek state when switching deliveries
    if state.return_delivery != reference {
        state.return_delivery = reference.to_owned();
        state.return_open = false;
        state.return_note.clear();
        state.peek_ref = None;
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
        actions,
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

    // Checks & Review Card
    section(ui, "Checks & review");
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

    let card_tone = if (d.checks_failed > 0 || d.peer_concern > 0) && d.accepted != Some(true) {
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

        // Peer review summary strip (visible inline without opening Delivery Desk)
        if d.peer_supported > 0 || d.peer_concern > 0 || d.peer_inconclusive > 0 {
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
                ui.label(
                    RichText::new("PEER REVIEWS")
                        .monospace()
                        .size(9.5_f32)
                        .color(p.muted)
                        .extra_letter_spacing(1.1_f32),
                );
                if d.peer_supported > 0 {
                    status_pill(
                        ui,
                        &format!("✓ {} supported", d.peer_supported),
                        theme::GREEN,
                        false,
                    );
                }
                if d.peer_concern > 0 {
                    status_pill(
                        ui,
                        &format!("! {}", count_label(d.peer_concern, "concern", "concerns")),
                        CORAL,
                        false,
                    );
                }
                if d.peer_inconclusive > 0 {
                    status_pill(
                        ui,
                        &format!("? {} inconclusive", d.peer_inconclusive),
                        p.amber,
                        false,
                    );
                }
            });
        }

        // Expandable individual checks_list
        if !d.checks_list.is_empty() {
            ui.add_space(6.0_f32);
            egui::CollapsingHeader::new(
                RichText::new(format!("Recorded checks ({})", d.checks_list.len()))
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
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if compact_action_button(ui, "Send return", CORAL, can_return).clicked() {
                    do_return = true;
                }
                if secondary_link(ui, "Cancel").clicked() {
                    state.return_open = false;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} to send",
                            ui.ctx().format_shortcut(&shortcut)
                        ))
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted),
                    );
                });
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

    // Files & Artifacts ({count}) with inline quick-peek preview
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
                let meta = artifact_meta_label(artifact);
                let expanded = state.peek_ref.as_deref() == Some(artifact.reference.as_str());

                match artifact_row(
                    ui,
                    &artifact.reference,
                    badge,
                    badge_col,
                    name,
                    meta.as_deref(),
                    hover_path,
                    expanded,
                ) {
                    ArtifactRowAction::OpenFull => {
                        actions.push(Action::OpenResource(artifact.reference.clone()));
                    }
                    ArtifactRowAction::TogglePeek => {
                        if expanded {
                            state.peek_ref = None;
                        } else {
                            state.peek_ref = Some(artifact.reference.clone());
                        }
                    }
                    ArtifactRowAction::None => {}
                }

                if state.peek_ref.as_deref() == Some(artifact.reference.as_str()) {
                    ui.add_space(4.0_f32);
                    paint_quick_peek_card(
                        ui,
                        view,
                        state,
                        ledger,
                        delta_service,
                        delta_view,
                        artifact,
                        actions,
                    );
                    ui.add_space(2.0_f32);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArtifactRowAction {
    None,
    TogglePeek,
    OpenFull,
}

fn artifact_meta_label(artifact: &DeliveryArtifact) -> Option<String> {
    match (artifact.revision, artifact.size) {
        (Some(v), Some(sz)) => Some(format!("v{v} · {}", format_bytes(sz))),
        (Some(v), None) => Some(format!("v{v}")),
        (None, Some(sz)) => Some(format_bytes(sz)),
        (None, None) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn artifact_row(
    ui: &mut Ui,
    reference: &str,
    badge: &str,
    badge_color: Color32,
    name: &str,
    meta: Option<&str>,
    hover_path: &str,
    expanded: bool,
) -> ArtifactRowAction {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let row_w = ui.available_width().max(80.0_f32);
    let row_h = 28.0_f32;
    let (rect, _) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());

    let open_size = 22.0_f32;
    let open_rect = egui::Rect::from_min_size(
        pos2(rect.right() - open_size - 2.0_f32, rect.center().y - open_size * 0.5_f32),
        vec2(open_size, open_size),
    );
    let toggle_rect = egui::Rect::from_min_max(
        rect.min,
        pos2((open_rect.left() - 3.0_f32).max(rect.left() + 12.0_f32), rect.bottom()),
    );

    let toggle_tip = if expanded {
        format!("{hover_path}\nClick to hide quick preview")
    } else {
        format!("{hover_path}\nClick to quick-peek preview")
    };
    let toggle_resp = ui
        .interact(
            toggle_rect,
            ui.make_persistent_id(("drawer-artifact-peek", reference)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(toggle_tip);
    let open_resp = ui
        .interact(
            open_rect,
            ui.make_persistent_id(("drawer-artifact-open", reference)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Open in full file viewer");

    let row_hovered = toggle_resp.hovered() || toggle_resp.has_focus();
    let open_hovered = open_resp.hovered() || open_resp.has_focus();
    let painter = ui.painter();

    if expanded {
        let tint = p.canvas.lerp_to_gamma(badge_color, if dark { 0.10_f32 } else { 0.06_f32 });
        painter.rect_filled(rect, 5, tint);
    } else if row_hovered {
        painter.rect_filled(rect, 5, p.hover);
    }

    // Subtle expand chevron
    painter.text(
        pos2(rect.left() + 7.0_f32, rect.center().y),
        egui::Align2::CENTER_CENTER,
        if expanded { "▾" } else { "▸" },
        FontId::monospace(9.5_f32),
        if expanded || row_hovered { p.text } else { p.muted },
    );

    // Auto-sized colored format badge pill (WCAG AA ink_on; handles GERBER/IPYNB cleanly)
    let fill = dual_wash(p, dark, badge_color);
    let ink = p.ink_on(badge_color, fill);
    let badge_galley = egui::WidgetText::from(
        RichText::new(badge).monospace().size(9.5_f32).strong().color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let badge_w = (badge_galley.size().x + 10.0_f32).max(40.0_f32);
    let badge_h = 18.0_f32;
    let badge_rect = egui::Rect::from_min_size(
        pos2(rect.left() + 14.0_f32, rect.center().y - badge_h * 0.5_f32),
        vec2(badge_w, badge_h),
    );
    painter.rect(
        badge_rect,
        4,
        fill,
        Stroke::new(0.75_f32, dual_border(p, dark, badge_color)),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            badge_rect.center().x - badge_galley.size().x * 0.5_f32,
            badge_rect.center().y - badge_galley.size().y * 0.5_f32,
        ),
        badge_galley,
        ink,
    );

    // Optional right-aligned muted vN · size metadata
    let name_x = badge_rect.right() + 7.0_f32;
    let avail_mid = (open_rect.left() - name_x - 6.0_f32).max(24.0_f32);
    let meta_galley = meta.and_then(|m| {
        let g = egui::WidgetText::from(
            RichText::new(m).monospace().size(10.0_f32).color(p.muted),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        );
        (avail_mid - g.size().x - 8.0_f32 >= 64.0_f32).then_some(g)
    });
    let meta_w = meta_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 8.0_f32);
    let max_name_w = (avail_mid - meta_w).max(24.0_f32);

    // Truncated file name
    let mut name_rt = RichText::new(name).size(12.5_f32).color(p.text);
    if expanded {
        name_rt = name_rt.strong();
    }
    let galley = egui::WidgetText::from(name_rt).into_galley(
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

    if let Some(mg) = meta_galley {
        painter.galley(
            pos2(open_rect.left() - 6.0_f32 - mg.size().x, rect.center().y - mg.size().y * 0.5_f32),
            mg,
            p.muted,
        );
    }

    // Dedicated direct-open `↗` icon button on right
    if open_hovered {
        painter.rect(
            open_rect,
            4,
            p.panel,
            Stroke::new(0.8_f32, p.border),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        open_rect.center(),
        egui::Align2::CENTER_CENTER,
        "↗",
        FontId::proportional(11.5_f32),
        if open_hovered { p.ink(TEAL) } else { p.muted },
    );

    if open_resp.clicked() {
        ArtifactRowAction::OpenFull
    } else if toggle_resp.clicked() {
        ArtifactRowAction::TogglePeek
    } else {
        ArtifactRowAction::None
    }
}

fn truncate_snippet(text: &str) -> (String, bool) {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut lines = 0usize;
    let mut truncated = false;
    for raw_line in text.lines() {
        if lines >= QUICK_PEEK_MAX_LINES {
            truncated = true;
            break;
        }
        if lines > 0 {
            out.push('\n');
            chars += 1;
        }
        let line_chars = raw_line.chars().count();
        if chars + line_chars > QUICK_PEEK_MAX_CHARS {
            let room = QUICK_PEEK_MAX_CHARS.saturating_sub(chars);
            let cut: String = raw_line.chars().take(room).collect();
            out.push_str(cut.trim_end());
            truncated = true;
            break;
        }
        out.push_str(raw_line);
        chars += line_chars;
        lines += 1;
    }
    (out, truncated)
}

fn decode_peek_text(bytes: &[u8]) -> Option<String> {
    if let Some((rest, le)) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .map(|s| (s, true))
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]).map(|s| (s, false)))
    {
        let even = rest.len() - (rest.len() % 2);
        let units: Vec<u16> = rest[..even]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if body
        .iter()
        .take(4096)
        .any(|b| matches!(b, 0..=7 | 14..=26 | 28..=31 | 127))
    {
        return None;
    }
    match std::str::from_utf8(body) {
        Ok(s) => Some(s.to_owned()),
        Err(_) => Some(String::from_utf8_lossy(body).into_owned()),
    }
}

fn is_non_text_peek_ext(ext: &str, media: &str) -> bool {
    matches!(
        ext,
        "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "tif"
            | "tiff"
            | "zip"
            | "tar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "7z"
            | "rar"
            | "whl"
            | "jar"
            | "epub"
            | "stl"
            | "3mf"
            | "glb"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "wav"
            | "mp3"
            | "ogg"
            | "flac"
            | "mp4"
            | "webm"
            | "mov"
            | "bin"
            | "wasm"
            | "kicad_sch"
            | "kicad_pcb"
            | "kicad_mod"
            | "kicad_sym"
    ) || media.starts_with("image/")
        || media.starts_with("audio/")
        || media.starts_with("video/")
        || media == "application/pdf"
        || media == "application/zip"
}

fn load_quick_peek(
    root: &Path,
    reference: &str,
    path: &str,
    media: &str,
    revision: Option<u64>,
    known_size: Option<u64>,
) -> QuickPeekLoaded {
    let load_raw = || -> Result<(Vec<u8>, String), String> {
        let db = data::open(root).map_err(|e| e.to_string())?;
        if let Some(digest) = reference.strip_prefix("object:") {
            let (bytes, _) = data::preview_bytes(&db, digest).map_err(|e| e.to_string())?;
            return Ok((bytes, media.to_owned()));
        }
        let record =
            ai_personas::neural::store::exact(&db, reference).map_err(|e| e.to_string())?;
        if record.reference.kind == "asset" {
            let digest = record.body["blob"]
                .as_str()
                .ok_or_else(|| "Artifact has no retained bytes.".to_owned())?;
            let (bytes, _) = data::preview_bytes(&db, digest).map_err(|e| e.to_string())?;
            return Ok((bytes, media.to_owned()));
        }
        let bytes = ai_personas::neural::store::bytes(&db, &record.reference.digest)
            .map_err(|e| e.to_string())?;
        Ok((bytes, "application/json".to_owned()))
    };

    let (bytes, resolved_media) = match load_raw() {
        Ok(pair) => pair,
        Err(err) => {
            return QuickPeekLoaded {
                body: QuickPeekBody::Error(err),
                truncated: false,
                total_bytes: known_size,
            };
        }
    };
    let total_bytes = Some(bytes.len() as u64).or(known_size);
    let capped_len = bytes.len().min(QUICK_PEEK_MAX_BYTES);
    let byte_capped = bytes.len() > capped_len;
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let is_json = ext == "json" || resolved_media.contains("json");
    let is_markdown = matches!(ext.as_str(), "md" | "markdown") || resolved_media.contains("markdown");
    let skip_text = is_non_text_peek_ext(&ext, &resolved_media);

    if !skip_text {
        if let Some(decoded) = decode_peek_text(&bytes[..capped_len]) {
            if is_json {
                let formatted = if !byte_capped {
                    serde_json::from_str::<serde_json::Value>(&decoded)
                        .ok()
                        .and_then(|v| serde_json::to_string_pretty(&v).ok())
                        .unwrap_or(decoded)
                } else {
                    decoded
                };
                let (snippet, line_cut) = truncate_snippet(&formatted);
                return QuickPeekLoaded {
                    body: QuickPeekBody::Json(snippet),
                    truncated: byte_capped || line_cut,
                    total_bytes,
                };
            }
            if is_markdown {
                let (snippet, line_cut) = truncate_snippet(&decoded);
                return QuickPeekLoaded {
                    body: QuickPeekBody::Markdown(snippet),
                    truncated: byte_capped || line_cut,
                    total_bytes,
                };
            }
            let (snippet, line_cut) = truncate_snippet(&decoded);
            return QuickPeekLoaded {
                body: QuickPeekBody::Text(snippet),
                truncated: byte_capped || line_cut,
                total_bytes,
            };
        }
    }

    let fmt = crate::desktop::renderers::probe_path(
        path,
        (!resolved_media.is_empty()).then_some(resolved_media.as_str()),
    );
    let mut parts = vec![format!("Format: {} ({})", fmt.display_name, fmt.tag)];
    if !resolved_media.is_empty() {
        parts.push(format!("Media: {resolved_media}"));
    }
    if let Some(sz) = total_bytes {
        parts.push(format!("Size: {}", format_bytes(sz)));
    }
    if let Some(rev) = revision {
        parts.push(format!("Revision: v{rev}"));
    }
    QuickPeekLoaded {
        body: QuickPeekBody::Binary {
            summary: parts.join("  ·  "),
        },
        truncated: false,
        total_bytes,
    }
}

fn ensure_quick_peek<'a>(
    ctx: &egui::Context,
    cache: &'a mut BTreeMap<String, QuickPeekEntry>,
    root: &Path,
    artifact: &DeliveryArtifact,
) -> &'a QuickPeekEntry {
    if !cache.contains_key(&artifact.reference) {
        if cache.len() >= QUICK_PEEK_CACHE_CAP {
            if let Some(evict_key) = cache
                .keys()
                .find(|k| k.as_str() != artifact.reference.as_str())
                .cloned()
            {
                cache.remove(&evict_key);
            }
        }
        let (tx, rx) = mpsc::channel();
        let root = root.to_path_buf();
        let reference = artifact.reference.clone();
        let path = artifact.path.clone();
        let media = artifact.media.clone();
        let revision = artifact.revision;
        let size = artifact.size;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let loaded = load_quick_peek(&root, &reference, &path, &media, revision, size);
            let _ = tx.send(loaded);
            ctx.request_repaint();
        });
        cache.insert(
            artifact.reference.clone(),
            QuickPeekEntry {
                loaded: None,
                rx: Some(rx),
            },
        );
    }
    let entry = cache
        .get_mut(&artifact.reference)
        .expect("quick-peek cache entry just inserted");
    if let Some(rx) = &entry.rx {
        match rx.try_recv() {
            Ok(loaded) => {
                entry.loaded = Some(loaded);
                entry.rx = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                entry.loaded = Some(QuickPeekLoaded {
                    body: QuickPeekBody::Error("Preview loader stopped.".to_owned()),
                    truncated: false,
                    total_bytes: artifact.size,
                });
                entry.rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    entry
}

#[allow(clippy::too_many_arguments)]
fn paint_quick_peek_card(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    delta_view: &mut StageDeltaView,
    artifact: &DeliveryArtifact,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let mut collapse = false;
    let matched_rev = find_revision_for_artifact(ledger, artifact);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.85_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Micro path + media line
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let path_str = non_empty(&artifact.path).unwrap_or(&artifact.reference);
                ui.add(
                    egui::Label::new(
                        RichText::new(path_str)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    )
                    .truncate(),
                )
                .on_hover_text(format!("{path_str}\n{}", artifact.reference));
            });
            ui.add_space(4.0_f32);

            if let Some(rev) = matched_rev {
                let delta =
                    delta_service.get_or_request(rev.delta_key(), Priority::Interactive);
                paint_delta_inspector(
                    ui,
                    rev,
                    delta.as_deref(),
                    delta_service,
                    &mut state.delta_inspector,
                    210.0_f32,
                    true,
                    p,
                    dark,
                );
            } else {
                let entry =
                    ensure_quick_peek(ui.ctx(), &mut state.peek_cache, view.root, artifact);
                match &entry.loaded {
                    None => {
                        ui.horizontal(|ui| {
                            design::inline_calm_spinner(ui, 13.0_f32, p.accent);
                            ui.label(
                                RichText::new("Loading quick preview…")
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                        });
                    }
                    Some(loaded) => {
                        match &loaded.body {
                            QuickPeekBody::Markdown(text) => {
                                egui::ScrollArea::vertical()
                                    .id_salt(("drawer-peek-md", &artifact.reference))
                                    .max_height(175.0_f32)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        drawer_markdown(ui, text);
                                    });
                            }
                            QuickPeekBody::Json(text) | QuickPeekBody::Text(text) => {
                                egui::ScrollArea::vertical()
                                    .id_salt(("drawer-peek-txt", &artifact.reference))
                                    .max_height(175.0_f32)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(text)
                                                    .monospace()
                                                    .size(11.0_f32)
                                                    .color(p.text),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    });
                            }
                            QuickPeekBody::Binary { summary } => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(summary)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0_f32);
                                ui.label(
                                    RichText::new(
                                        "Visual / binary asset — open full viewer to inspect.",
                                    )
                                    .size(11.5_f32)
                                    .color(p.muted),
                                );
                            }
                            QuickPeekBody::Error(err) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err).size(11.5_f32).color(p.muted),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                        if loaded.truncated {
                            ui.add_space(3.0_f32);
                            let sz_note = loaded
                                .total_bytes
                                .map(|sz| format!(" · {} total", format_bytes(sz)))
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(format!("Snippet truncated{sz_note}"))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                    }
                }
            }

            ui.add_space(6.0_f32);
            let narrow = ui.available_width() < 305.0_f32;
            egui::Sides::new()
                .height(22.0_f32)
                .spacing(4.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        if secondary_link(ui, "Hide preview").clicked() {
                            collapse = true;
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        let open_lbl = if matched_rev.is_some() && narrow {
                            "Open ↗"
                        } else if matched_rev.is_some() {
                            "Open viewer ↗"
                        } else {
                            "Open full viewer ↗"
                        };
                        if delta_pill_button(ui, open_lbl, p.muted, false, true)
                            .on_hover_text("Open in full file viewer")
                            .clicked()
                        {
                            actions.push(Action::OpenResource(artifact.reference.clone()));
                        }
                        if let Some(rev) = matched_rev {
                            let expand_lbl = if narrow {
                                "Stage ↗"
                            } else {
                                "Expand on Stage ↗"
                            };
                            if delta_pill_button(ui, expand_lbl, TEAL, false, true)
                                .on_hover_text("Expand visual diff on Stage Canvas")
                                .clicked()
                            {
                                delta_view.open_revision(
                                    rev.id,
                                    Some(rev.persona_id.clone()),
                                    true,
                                );
                            }
                        }
                    },
                );
        });
    if collapse {
        state.peek_ref = None;
    }
}

// ---------------------------------------------------------------------------
// 6. Focus::Event(seq) — Full Event / Message Reader
// ---------------------------------------------------------------------------

fn event(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    seq: i64,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(e) = model.entry(seq) else {
        heading(ui, "Event", None, None, &format!("#{seq}"), focus, actions, true);
        ui.weak("Event not found in timeline.");
        return;
    };
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let flow_relay = view.flow.relay_by_seq(seq);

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
        actions,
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

    if e.kind == "decision_rejected" {
        ui.add_space(6.0_f32);
        if compact_action_button(ui, "Inspect rejected response", CORAL, true)
            .on_hover_text(format!("Inspect the rejected model response for event #{}", e.seq))
            .clicked()
        {
            actions.push(Action::OpenRejection(e.seq));
        }
    }

    let body = non_empty(&e.full_text).unwrap_or(&e.summary);

    if let Some(relay) = flow_relay {
        if let Some(cmd) = relay.command.as_deref() {
            // Structured command terminal card (real stdout/stderr + ↻ Next turn + Flow/Bench links)
            ui.add_space(12.0_f32);
            egui::Sides::new()
                .height(22.0_f32)
                .spacing(6.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new("COMMAND EXECUTION")
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(p.muted)
                                    .extra_letter_spacing(1.2_f32),
                            )
                            .truncate(),
                        );
                    },
                    |ui| {
                        if delta_pill_button(ui, "Inspect in Flow ↗", p.blue, true, true)
                            .on_hover_text("Inspect this command run in Flow & Outputs")
                            .clicked()
                        {
                            actions.push(Action::InspectFlowRelay {
                                relay_id: relay.id,
                                expand: true,
                            });
                        }
                    },
                );
            ui.add_space(4.0_f32);
            let scope = format!("event-{seq}");
            let _ = paint_command_terminal_card(
                ui,
                view,
                state,
                &scope,
                cmd,
                None,
                "Inspect in Flow ↗",
                actions,
                p,
                dark,
            );

            if !body.trim().is_empty() && body.trim() != cmd.command_line.trim() {
                ui.add_space(8.0_f32);
                egui::CollapsingHeader::new(
                    RichText::new("Raw event record")
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted),
                )
                .id_salt(("event-raw-cmd", seq))
                .default_open(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(p.plinth)
                        .stroke(Stroke::new(0.85_f32, p.border))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(body)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        });
                });
            }
        } else {
            // Peer handoff / message / file handoff / delivery / review direction strip + Inspect in Flow ↗
            let from_label = if relay.from_is_operator || relay.from_actor.eq_ignore_ascii_case("user") {
                "You"
            } else {
                model.label(&relay.from_actor)
            };
            let (to_badge, to_tone) = relay_target_badge(&relay.to, view, p);
            let dir_text = format!("{} {to_badge}", clip(from_label, 14));
            let (kind_lbl, kind_tone) = relay_kind_badge(relay.kind, relay.problem, p);

            ui.add_space(10.0_f32);
            editorial_card(ui, Some(if relay.problem { CORAL } else { to_tone }), |ui| {
                ui.spacing_mut().item_spacing.y = 5.0_f32;
                egui::Sides::new()
                    .height(20.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            mini_mono_pill(ui, &dir_text, to_tone, 17.0_f32);
                            mini_mono_pill(ui, kind_lbl, kind_tone, 17.0_f32);
                            if let Some(verdict) = relay.verdict.as_deref().and_then(non_empty) {
                                let vt = if relay.problem { CORAL } else { theme::GREEN };
                                mini_mono_pill(ui, &clip(verdict, 18), vt, 17.0_f32);
                            }
                        },
                        |ui| {
                            if delta_pill_button(ui, "Inspect in Flow ↗", p.blue, true, true)
                                .on_hover_text("Inspect this relay in Flow & Outputs")
                                .clicked()
                            {
                                actions.push(Action::InspectFlowRelay {
                                    relay_id: relay.id,
                                    expand: false,
                                });
                            }
                        },
                    );
                if !relay.file_paths.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
                        for path in relay.file_paths.iter().take(6) {
                            let leaf = short_path_leaf(path);
                            mini_mono_pill(ui, &clip(leaf, 28), p.amber, 16.0_f32)
                                .on_hover_text(path.as_str());
                        }
                        if relay.file_paths.len() > 6 {
                            let extra = relay.file_paths.len().saturating_sub(6);
                            ui.label(
                                RichText::new(format!("+{extra} more"))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            );
                        }
                    });
                }
            });

            // Full untruncated message / event body
            let display_body = relay
                .full_body
                .as_deref()
                .and_then(non_empty)
                .filter(|fb| fb.len() > body.len())
                .unwrap_or(body);
            section(ui, "Full text");
            if e.kind_group == EntryKind::Tool {
                egui::Frame::new()
                    .fill(p.plinth)
                    .stroke(Stroke::new(0.85_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(11, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(display_body)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.text),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
            } else {
                editorial_card(ui, None, |ui| {
                    drawer_markdown(ui, display_body);
                });
            }
        }
    } else {
        // Full untruncated message / event body
        section(ui, "Full text");
        if e.kind_group == EntryKind::Tool {
            egui::Frame::new()
                .fill(p.plinth)
                .stroke(Stroke::new(0.85_f32, p.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(body)
                                .monospace()
                                .size(11.5_f32)
                                .color(p.text),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
        } else {
            let accent = (e.kind == "decision_rejected").then_some(CORAL);
            editorial_card(ui, accent, |ui| {
                drawer_markdown(ui, body);
            });
        }
    }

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
        } else if model.persona(&e.target).is_some() {
            let label = format!("Focus {}", model.label(&e.target));
            if compact_action_button(ui, &label, view.color(&e.target), true).clicked() {
                *focus = Focus::Persona(e.target.clone());
            }
        }
        if !e.work.is_empty() && secondary_link(ui, "Activity board ↗").clicked() {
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
        heading(
            ui,
            "Needs you · Request",
            Some(theme::palette(ui).amber),
            None,
            reference,
            focus,
            actions,
            true,
        );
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
        actions,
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
            drawer_markdown(ui, &n.detail);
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
            ui.label(
                RichText::new(format!("{} to send", ui.ctx().format_shortcut(&shortcut)))
                    .monospace()
                    .size(10.0_f32)
                    .color(p.muted),
            );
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
