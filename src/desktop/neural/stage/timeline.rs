//! Bottom activity log / raw timeline: keyed on `timeline_generation` so 80ms
//! stream ticks never rescan historical events. Renders borderless underline
//! kind tabs, an interactive persona-colored scrubber with a live pulsing teal
//! beacon, and virtualized instrument-tape event rows with `HH:MM:SS` timestamps.
use super::{
    clock,
    model::{clip, Entry, EntryKind, Node, PersonaNow, StageModel, Timeline},
    stream, Actions, Focus, View,
};
use crate::desktop::{
    design, document,
    fmt::{clock_hms, format_count},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText,
    Sense, Shape, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::collections::BTreeSet;

const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
const PURPLE: Color32 = Color32::from_rgb(172, 150, 221);
const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const INDIGO: Color32 = Color32::from_rgb(0x63, 0x66, 0xF1);
const ROW_HEIGHT: f32 = 22.0_f32;
const ROW_SPACING: f32 = 1.0_f32;
const MAX_ROWS: usize = 2000;
const MAX_BUCKETS: usize = 96;
const TIMESTAMP_COL_WIDTH: f32 = 52.0_f32;
const EVENT_TAG_WIDTH: f32 = 44.0_f32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KindFilter {
    #[default]
    All,
    Dialogue,
    Deliveries,
    Tools,
    Outcomes,
    Agreements,
}

impl KindFilter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Dialogue,
        Self::Deliveries,
        Self::Tools,
        Self::Outcomes,
        Self::Agreements,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dialogue => "Dialogue",
            Self::Deliveries => "Deliveries",
            Self::Tools => "Tools",
            Self::Outcomes => "Outcomes",
            Self::Agreements => "Agreements",
        }
    }

    fn tone(self, p: theme::Palette) -> Color32 {
        match self {
            Self::All => p.accent,
            Self::Dialogue => p.accent,
            Self::Deliveries => TEAL,
            Self::Tools => PURPLE,
            Self::Outcomes => theme::GREEN,
            Self::Agreements => INDIGO,
        }
    }

    fn matches(self, group: EntryKind) -> bool {
        match self {
            Self::All => true,
            Self::Dialogue => matches!(group, EntryKind::Dialogue),
            Self::Deliveries => matches!(group, EntryKind::Delivery),
            Self::Tools => matches!(group, EntryKind::Tool),
            Self::Outcomes => matches!(group, EntryKind::Outcome),
            Self::Agreements => matches!(group, EntryKind::Agreement),
        }
    }
}

#[derive(PartialEq, Eq)]
struct CacheKey {
    timeline_generation: u64,
    timeline_len: usize,
    scope_work: Option<String>,
    filter: KindFilter,
    quiet: bool,
    follow_focus: bool,
    focus_node: Option<Node>,
    bucket_count: usize,
}

impl CacheKey {
    #[allow(clippy::too_many_arguments)]
    fn matches_rows(
        &self,
        timeline_generation: u64,
        timeline_len: usize,
        scope_work: Option<&str>,
        filter: KindFilter,
        quiet: bool,
        follow_focus: bool,
        focus_node: Option<&Node>,
    ) -> bool {
        self.timeline_generation == timeline_generation
            && self.timeline_len == timeline_len
            && self.scope_work.as_deref() == scope_work
            && self.filter == filter
            && self.quiet == quiet
            && self.follow_focus == follow_focus
            && self.focus_node.as_ref() == focus_node
    }
}

struct ExpandedCache {
    key: CacheKey,
    scoped_total: usize,
    error_count: usize,
    truncated: bool,
    rows: Vec<usize>,
    row_bucket: Vec<u16>,
    t_min: i64,
    t_max: i64,
    buckets: Vec<Bucket>,
}

#[derive(Default)]
pub(crate) struct State {
    /// Active event-kind filter tab.
    filter: KindFilter,
    /// Only rows touching the focused node.
    pub follow_focus: bool,
    /// Last non-event focus node so clicking/scrubbing an event row keeps the filter anchored.
    pinned_focus: Option<Node>,
    /// Include appraisal and bootstrap bookkeeping.
    pub quiet: bool,
    /// Event sequence selected from the visual scrubber, consumed to scroll into view.
    scrub_seq: Option<i64>,
    /// Visible row range `(start, end)` from the most recent virtualized table render.
    visible_row_range: Option<(usize, usize)>,
    /// Cached expanded rows and scrubber buckets.
    cache: Option<ExpandedCache>,
}

impl State {
    fn ensure_expanded_cache(
        &mut self,
        model: &StageModel,
        scope_work: Option<&str>,
        focus: &Focus,
        bucket_count: usize,
    ) {
        let fallback_focus = if self.follow_focus && self.pinned_focus.is_none() {
            focus.node(model)
        } else {
            None
        };
        let focus_node = if self.follow_focus {
            self.pinned_focus.as_ref().or(fallback_focus.as_ref())
        } else {
            None
        };
        let timeline_generation = model.timeline_generation;
        let timeline_len = model.timeline.len();
        if let Some(cache) = self.cache.as_mut() {
            if cache.key.matches_rows(
                timeline_generation,
                timeline_len,
                scope_work,
                self.filter,
                self.quiet,
                self.follow_focus,
                focus_node,
            ) {
                if cache.key.bucket_count != bucket_count {
                    cache.key.bucket_count = bucket_count;
                    let (buckets, row_bucket) =
                        build_adaptive_buckets(&model.timeline, &cache.rows, bucket_count);
                    cache.buckets = buckets;
                    cache.row_bucket = row_bucket;
                }
                return;
            }
        }

        let mut scoped_total = 0usize;
        let mut error_count = 0usize;
        let mut truncated = false;
        let mut rows: Vec<usize> = Vec::with_capacity(model.timeline.len().min(MAX_ROWS));
        let mut t_min = i64::MAX;
        let mut t_max = i64::MIN;
        for (idx, e) in model.timeline.iter().enumerate().rev() {
            if !scope_work.is_none_or(|w| e.work == w) {
                continue;
            }
            if !self.quiet && e.is_quiet() {
                continue;
            }
            if rows.len() == MAX_ROWS {
                truncated = true;
                break;
            }
            scoped_total += 1;
            if self.filter.matches(e.kind_group)
                && (!self.follow_focus || focus_node.is_none_or(|n| e.touches(n)))
            {
                if is_error_entry(e) {
                    error_count += 1;
                }
                t_min = t_min.min(e.created);
                t_max = t_max.max(e.created);
                rows.push(idx);
            }
        }
        if rows.is_empty() {
            t_min = 0;
            t_max = 0;
        }
        let (buckets, row_bucket) = build_adaptive_buckets(&model.timeline, &rows, bucket_count);
        let key_focus_node = focus_node.cloned();
        self.cache = Some(ExpandedCache {
            key: CacheKey {
                timeline_generation,
                timeline_len,
                scope_work: scope_work.map(str::to_owned),
                filter: self.filter,
                quiet: self.quiet,
                follow_focus: self.follow_focus,
                focus_node: key_focus_node,
                bucket_count,
            },
            scoped_total,
            error_count,
            truncated,
            rows,
            row_bucket,
            t_min,
            t_max,
            buckets,
        });
    }
}

fn is_error_entry(e: &Entry) -> bool {
    matches!(
        e.kind.as_str(),
        "decision_rejected" | "provider_failure" | "runner_failure"
    ) || (e.kind == "delivery_check" && e.summary.starts_with("Check failed"))
}

/// Fast `(event_count, error_count)` readout for the Live Dock header when on the `Raw Log` tab.
pub(crate) fn raw_log_header_stats(view: &View, state: &State) -> (usize, usize) {
    let model = view.model;
    if let Some(cache) = state.cache.as_ref() {
        if cache.key.timeline_generation == model.timeline_generation
            && cache.key.timeline_len == model.timeline.len()
            && cache.key.scope_work.as_deref() == view.scope_work
            && cache.key.filter == state.filter
            && cache.key.quiet == state.quiet
            && cache.key.follow_focus == state.follow_focus
        {
            return (cache.rows.len(), cache.error_count);
        }
    }
    let mut events = 0usize;
    let mut errors = 0usize;
    for e in model.timeline.iter().rev() {
        if !view.scope_work.is_none_or(|w| e.work == w) {
            continue;
        }
        if !state.quiet && e.is_quiet() {
            continue;
        }
        if events == MAX_ROWS {
            break;
        }
        if state.filter.matches(e.kind_group) {
            events += 1;
            if is_error_entry(e) {
                errors += 1;
            }
        }
    }
    (events, errors)
}

fn has_focus_node(focus: &Focus, model: &StageModel) -> bool {
    match focus {
        Focus::None => false,
        Focus::Persona(_) | Focus::Work(_) | Focus::Outcome(_) | Focus::Delivery(_) => true,
        Focus::Event(seq) => model.entry(*seq).is_some(),
        Focus::Request(r) => model.need(r).and_then(|n| n.work.as_deref()).is_some(),
    }
}

fn scrubber_bucket_count(available_width: f32) -> usize {
    let width = if available_width.is_finite() {
        available_width.max(64.0_f32)
    } else {
        64.0_f32
    };
    let inner_width = (width - 8.0_f32).max(0.0_f32);
    ((inner_width / 5.0_f32).floor() as usize).clamp(16, MAX_BUCKETS)
}

fn find_row_pos(timeline: &Timeline, rows: &[usize], seq: i64) -> Option<usize> {
    rows.binary_search_by(|&idx| {
        timeline
            .get(idx)
            .map_or(std::cmp::Ordering::Greater, |e| seq.cmp(&e.seq))
    })
    .ok()
}

fn format_event_time(created: i64, now_unix: i64, latest_ts: i64) -> String {
    let recent_wall = now_unix > 0 && now_unix.saturating_sub(created) <= 86_400;
    let recent_session = latest_ts > 0 && latest_ts.saturating_sub(created) <= 3_600;
    if recent_wall || recent_session {
        clock_hms(created)
    } else {
        clock(created)
    }
}

fn live_scoped_personas<'a>(view: &View<'a>) -> Vec<&'a PersonaNow> {
    let model = view.model;
    let mut live: Vec<&PersonaNow> = match view.scope_work {
        Some(wid) => {
            let member_ids: BTreeSet<&str> = model
                .work(wid)
                .map(|w| w.members.iter().map(String::as_str).collect())
                .unwrap_or_default();
            model
                .personas
                .iter()
                .filter(|pr| {
                    pr.state.is_live()
                        && (pr.work.as_deref() == Some(wid)
                            || pr.works.iter().any(|w| w == wid)
                            || member_ids.contains(pr.id.as_str()))
                })
                .collect()
        }
        None => model.personas.iter().filter(|pr| pr.state.is_live()).collect(),
    };
    live.sort_by(|a, b| {
        a.live_draft
            .is_none()
            .cmp(&b.live_draft.is_none())
            .then_with(|| a.state.cmp(&b.state))
            .then_with(|| a.label.cmp(&b.label))
    });
    live
}

/// Paint the timeline embedded inside the Always-Live Bottom Dock (`Raw Log` tab).
pub(crate) fn show_embedded(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::Palette::new(dark);
    show_expanded_body(ui, view, state, focus, actions, p, dark);
}

fn show_expanded_body(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    _actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let model = view.model;
    if !matches!(*focus, Focus::Event(_)) {
        state.pinned_focus = focus.node(model);
    }
    let has_focus = state.pinned_focus.is_some() || has_focus_node(focus, model);
    let bucket_count = scrubber_bucket_count(ui.available_width());
    state.ensure_expanded_cache(model, view.scope_work, focus, bucket_count);
    let (rows_len, scoped_total, truncated) = match state.cache.as_ref() {
        Some(c) => (c.rows.len(), c.scoped_total, c.truncated),
        None => (0, 0, false),
    };

    let live_personas = live_scoped_personas(view);
    let live_count = live_personas.len();
    let any_live = live_count > 0;
    let active_filter = state.filter;
    let active_follow_focus = state.follow_focus;
    let active_quiet = state.quiet;

    // Header bar: borderless underline kind tabs + compact right-aligned toggle pair.
    let mut filter_changed = false;
    let known_unfiltered_total = if active_quiet
        && active_filter == KindFilter::All
        && !active_follow_focus
    {
        match view.scope_work {
            None => Some(model.timeline.len()).filter(|&n| n > rows_len),
            Some(wid) => model.work(wid).map(|w| w.events).filter(|&n| n > rows_len),
        }
    } else {
        None
    };
    let count_text = if truncated {
        match known_unfiltered_total {
            Some(total) => format!(
                "latest {} of {}",
                format_count(rows_len as u64),
                format_count(total as u64)
            ),
            None => format!("latest {}+", format_count(rows_len as u64)),
        }
    } else if rows_len == scoped_total {
        format!(
            "{} {}",
            format_count(rows_len as u64),
            if rows_len == 1 { "event" } else { "events" }
        )
    } else {
        format!(
            "{} / {}",
            format_count(rows_len as u64),
            format_count(scoped_total as u64)
        )
    };

    let mut next_filter: Option<KindFilter> = None;
    let mut toggle_focus = false;
    let mut toggle_quiet = false;

    let hdr_w = ui.available_width();
    if hdr_w < 840.0_f32 {
        let ultra_compact = hdr_w < 580.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
            ui.label(
                RichText::new(&count_text)
                    .monospace()
                    .size(10.5_f32)
                    .color(p.muted),
            );
            ui.add_space(4.0_f32);
            for kind in KindFilter::ALL {
                let active = active_filter == kind;
                if underline_tab_btn(ui, kind.label(), active, kind.tone(p), p).clicked()
                    && active_filter != kind
                {
                    next_filter = Some(kind);
                }
            }
            ui.add_space(4.0_f32);
            let focus_label = if ultra_compact { "Focus" } else { "Only focus" };
            let quiet_label = if ultra_compact { "Quiet" } else { "Bookkeeping" };
            ui.add_enabled_ui(has_focus, |ui| {
                let active = has_focus && active_follow_focus;
                if inline_toggle_btn(ui, focus_label, active, p.accent, p)
                    .on_hover_text("Filter timeline to events touching the current focus")
                    .clicked()
                {
                    toggle_focus = true;
                }
            });
            if inline_toggle_btn(ui, quiet_label, active_quiet, p.muted, p)
                .on_hover_text("Show appraisal and bootstrap bookkeeping events")
                .clicked()
            {
                toggle_quiet = true;
            }
        });
    } else {
        egui::Sides::new()
            .height(22.0_f32)
            .spacing(8.0_f32)
            .shrink_left()
            .show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    ui.label(
                        RichText::new(&count_text)
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                    );
                    ui.add_space(6.0_f32);
                    for kind in KindFilter::ALL {
                        let active = active_filter == kind;
                        if underline_tab_btn(ui, kind.label(), active, kind.tone(p), p).clicked()
                            && active_filter != kind
                        {
                            next_filter = Some(kind);
                        }
                    }
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if inline_toggle_btn(ui, "Bookkeeping", active_quiet, p.muted, p)
                        .on_hover_text("Show appraisal and bootstrap bookkeeping events")
                        .clicked()
                    {
                        toggle_quiet = true;
                    }
                    ui.add_enabled_ui(has_focus, |ui| {
                        let active = has_focus && active_follow_focus;
                        if inline_toggle_btn(ui, "Only focus", active, p.accent, p)
                            .on_hover_text("Filter timeline to events touching the current focus")
                            .clicked()
                        {
                            toggle_focus = true;
                        }
                    });
                },
            );
    }

    // Quiet 1px hairline grounding the borderless underline filter tabs.
    let (rule_r, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(16.0_f32), 1.0_f32), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rule_r.left(), rule_r.center().y),
            pos2(rule_r.right(), rule_r.center().y),
        ],
        Stroke::new(0.75_f32, p.hairline),
    );

    if let Some(kind) = next_filter {
        state.filter = kind;
        filter_changed = true;
    }
    if toggle_focus {
        state.follow_focus = !state.follow_focus;
        filter_changed = true;
    }
    if toggle_quiet {
        state.quiet = !state.quiet;
        filter_changed = true;
    }

    let post_bucket_count = scrubber_bucket_count(ui.available_width());
    if filter_changed || post_bucket_count != bucket_count {
        state.ensure_expanded_cache(model, view.scope_work, focus, post_bucket_count);
    }

    let mut reset_filters = false;
    let mut next_scrub_seq = state.scrub_seq.take();
    let mut next_visible_range: Option<(usize, usize)> = state.visible_row_range;
    let now_unix = stream::frame_unix_secs(ui.ctx());
    if let Some(cache) = state.cache.as_ref() {
        ui.add_space(4.0_f32);
        scrubber(
            ui,
            view,
            cache,
            state.visible_row_range,
            any_live,
            live_count,
            focus,
            &mut next_scrub_seq,
            p,
            dark,
        );
        ui.add_space(4.0_f32);

        // Compact pinned "Live now" rows above historical events whenever a persona is live.
        if any_live {
            let pinned_list: Vec<&PersonaNow> = if state.follow_focus {
                let focus_node = state.pinned_focus.as_ref();
                let narrowed: Vec<&PersonaNow> = live_personas
                    .iter()
                    .copied()
                    .filter(|pr| match focus_node {
                        Some(Node::Persona(id)) => pr.id == *id,
                        Some(Node::Work(w)) => pr.work.as_deref() == Some(w.as_str()),
                        _ => true,
                    })
                    .collect();
                if narrowed.is_empty() {
                    live_personas.clone()
                } else {
                    narrowed
                }
            } else {
                live_personas.clone()
            };
            paint_pinned_live_rows(ui, view, &pinned_list, now_unix, focus, p, dark);
            ui.add_space(3.0_f32);
        }

        if cache.rows.is_empty() {
            next_visible_range = None;
            if !any_live {
                ui.horizontal(|ui| {
                    let empty_copy = if model.timeline.is_empty() {
                        "No activity recorded yet."
                    } else if !state.quiet
                        && state.filter == KindFilter::All
                        && !state.follow_focus
                    {
                        "Only bookkeeping events recorded — toggle Bookkeeping to view."
                    } else {
                        "No events match the active filter."
                    };
                    ui.label(RichText::new(empty_copy).size(12.0_f32).color(p.muted));
                    if !model.timeline.is_empty()
                        && (state.filter != KindFilter::All || state.follow_focus)
                    {
                        let reset = ui
                            .add(
                                egui::Button::new(
                                    design::medium("Reset", 11.5_f32)
                                        .color(p.ink_on(p.accent, p.panel)),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if reset.clicked() {
                            reset_filters = true;
                        }
                    }
                });
            }
        } else {
            let scroll_target = next_scrub_seq
                .take()
                .and_then(|seq| find_row_pos(&model.timeline, &cache.rows, seq))
                .map(|idx| (idx.saturating_sub(1) as f32) * (ROW_HEIGHT + ROW_SPACING));
            let show_work = model.works.len() > 1;
            let latest_ts = cache.t_max;
            let time_col_w = ui
                .painter()
                .layout_no_wrap(
                    "00:00:00".to_owned(),
                    FontId::monospace(10.0_f32),
                    p.muted,
                )
                .size()
                .x
                .ceil()
                .max(TIMESTAMP_COL_WIDTH);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = ROW_SPACING;
                ui.style_mut().interaction.selectable_labels = false;
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("stage-timeline-rows")
                    .auto_shrink([false, false]);
                if let Some(offset) = scroll_target {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                scroll.show_rows(ui, ROW_HEIGHT, cache.rows.len(), |ui, range| {
                    next_visible_range = Some((range.start, range.end));
                    for idx in range {
                        if let Some(entry) = cache
                            .rows
                            .get(idx)
                            .and_then(|&timeline_idx| model.timeline.get(timeline_idx))
                        {
                            row(
                                ui,
                                view,
                                entry,
                                idx,
                                show_work,
                                now_unix,
                                latest_ts,
                                time_col_w,
                                focus,
                                p,
                                dark,
                            );
                        }
                    }
                });
            });
        }
    }
    state.visible_row_range = next_visible_range;
    state.scrub_seq = next_scrub_seq;
    if reset_filters {
        state.filter = KindFilter::All;
        state.follow_focus = false;
    }
}

fn underline_tab_btn(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
) -> egui::Response {
    let active_ink = p.ink_on(tone, p.panel);
    let text = if active {
        design::semibold(label, 11.5_f32)
    } else {
        design::medium(label, 11.5_f32)
    };
    let galley = WidgetText::from(text).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let gsz = galley.size();
    let w = (gsz.x + 12.0_f32).ceil();
    let h = 21.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();

    if hovered && !active {
        painter.rect_filled(
            rect.shrink2(vec2(0.0_f32, 1.0_f32)),
            CornerRadius::same(4),
            p.hover.gamma_multiply(0.55_f32),
        );
    }

    let text_col = if active {
        active_ink
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    painter.galley(
        pos2(
            rect.center().x - gsz.x * 0.5_f32,
            rect.center().y - gsz.y * 0.5_f32 - 0.5_f32,
        ),
        galley,
        text_col,
    );

    if active {
        painter.line_segment(
            [
                pos2(rect.left() + 4.0_f32, rect.bottom() - 1.0_f32),
                pos2(rect.right() - 4.0_f32, rect.bottom() - 1.0_f32),
            ],
            Stroke::new(2.0_f32, active_ink),
        );
    }

    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn inline_toggle_btn(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
) -> egui::Response {
    let active_fill = p.wash(tone);
    let active_ink = p.ink_on(tone, active_fill);
    let label_rt = if active {
        design::semibold(label, 11.0_f32)
    } else {
        design::medium(label, 11.0_f32)
    };
    let galley = WidgetText::from(label_rt).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let gsz = galley.size();
    let dot_space = 11.0_f32;
    let w = (gsz.x + dot_space + 10.0_f32).ceil();
    let h = 20.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();

    if active {
        painter.rect_filled(rect, CornerRadius::same(4), active_fill);
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(4), p.hover.gamma_multiply(0.55_f32));
    }

    let dot_c = pos2(rect.left() + 7.5_f32, rect.center().y);
    if active {
        painter.circle_filled(dot_c, 2.6_f32, active_ink);
    } else {
        let ring_col = if hovered { p.text } else { p.muted };
        painter.circle_stroke(dot_c, 2.4_f32, Stroke::new(1.0_f32, ring_col));
    }

    let text_col = if active {
        active_ink
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    painter.galley(
        pos2(rect.left() + 14.0_f32, rect.center().y - gsz.y * 0.5_f32),
        galley,
        text_col,
    );

    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn entry_hover_tip(view: &View, e: &Entry) -> String {
    let who = view.model.label(&e.actor);
    let target = if !e.target.is_empty() && e.target != e.actor && e.target != "*" {
        format!(" → {}", view.model.label(&e.target))
    } else {
        String::new()
    };
    let raw_body = if !e.summary.is_empty() {
        e.summary.as_str()
    } else {
        e.full_text.as_str()
    };
    let body = document::excerpt(raw_body, 280);
    format!("#{} · {} UTC · {who}{target}\n{body}", e.seq, clock_hms(e.created))
}

struct Bucket {
    count: usize,
    error_count: usize,
    latest_idx: Option<usize>,
    latest_error_idx: Option<usize>,
    dominant_actor: Option<String>,
    is_gap_break: bool,
    gap_secs: i64,
}

fn is_background_actor(actor: &str) -> bool {
    matches!(actor, "" | "User" | "user" | "*" | "runtime" | "system" | "System")
}

fn pick_dominant_actor(actors: &[(&str, usize)]) -> Option<String> {
    actors
        .iter()
        .max_by_key(|(actor, count)| (usize::from(!is_background_actor(actor)), *count))
        .map(|(actor, _)| (*actor).to_owned())
}

fn format_gap_duration(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 86_400 {
        let d = s / 86_400;
        let h = (s % 86_400) / 3_600;
        if h > 0 {
            format!("{d}d {h}h")
        } else {
            format!("{d}d")
        }
    } else if s >= 3_600 {
        let h = s / 3_600;
        let m = (s % 3_600) / 60;
        if m > 0 {
            format!("{h}h {m}m")
        } else {
            format!("{h}h")
        }
    } else {
        format!("{}m", (s / 60).max(1))
    }
}

/// Adaptive burst-compressed bucketing: detects distant idle gaps between active sessions
/// (≥ 10 min and ≥ 12% of total span), compresses each idle gap into a single subtle break
/// slot, and distributes the remaining buckets proportionally across active bursts so live
/// sessions fill the scrubber bar cleanly instead of bunching at one edge.
fn build_adaptive_buckets(
    timeline: &Timeline,
    rows_newest_first: &[usize],
    n_buckets: usize,
) -> (Vec<Bucket>, Vec<u16>) {
    let total = rows_newest_first.len();
    if total == 0 || n_buckets == 0 {
        return (Vec::new(), Vec::new());
    }

    // Chronological oldest → newest entries: `(row_idx_in_rows, timeline_idx, created, entry)`
    let mut chron: Vec<(usize, usize, i64, &Entry)> = Vec::with_capacity(total);
    for (row_idx, &timeline_idx) in rows_newest_first.iter().enumerate().rev() {
        if let Some(entry) = timeline.get(timeline_idx) {
            chron.push((row_idx, timeline_idx, entry.created, entry.as_ref()));
        }
    }
    if chron.is_empty() {
        return (Vec::new(), vec![0u16; total]);
    }

    let t_first = chron.first().map_or(0, |c| c.2);
    let t_last = chron.last().map_or(0, |c| c.2);
    let total_span = (t_last - t_first).max(0);

    // Detect session idle gaps worthy of compression.
    let mut break_candidates: Vec<(usize, i64)> = Vec::new();
    if total_span > 0 && chron.len() >= 2 && n_buckets >= 6 {
        let span_f = total_span as f64;
        for i in 1..chron.len() {
            let dt = (chron[i].2 - chron[i - 1].2).max(0);
            if dt >= 600 && (dt as f64) >= span_f * 0.12_f64 {
                break_candidates.push((i, dt));
            }
        }
    }
    let max_breaks = (n_buckets / 6).min(6);
    if break_candidates.len() > max_breaks {
        break_candidates.sort_by(|a, b| b.1.cmp(&a.1));
        break_candidates.truncate(max_breaks);
    }
    break_candidates.sort_by_key(|(idx, _)| *idx);

    // Build bursts: `(chron_start, chron_end, gap_after_secs)`
    let mut bursts: Vec<(usize, usize, i64)> = Vec::with_capacity(break_candidates.len() + 1);
    let mut seg_start = 0usize;
    for (split_idx, gap_secs) in break_candidates {
        if split_idx > seg_start {
            bursts.push((seg_start, split_idx, gap_secs));
            seg_start = split_idx;
        }
    }
    if seg_start < chron.len() {
        bursts.push((seg_start, chron.len(), 0));
    }

    let n_breaks = bursts.len().saturating_sub(1);
    let active_buckets = n_buckets.saturating_sub(n_breaks);
    if bursts.len() > active_buckets || active_buckets == 0 {
        bursts.clear();
        bursts.push((0, chron.len(), 0));
    }
    let n_breaks = bursts.len().saturating_sub(1);
    let active_buckets = n_buckets.saturating_sub(n_breaks).max(1);

    // Allocate integer bucket slots to each burst proportional to sqrt(count) + log(duration).
    let weights: Vec<f64> = bursts
        .iter()
        .map(|&(s, e, _)| {
            let cnt = (e - s).max(1) as f64;
            let dur = (chron[e - 1].2 - chron[s].2).max(0) as f64;
            cnt.sqrt() + (dur / 60.0_f64).ln_1p() * 0.65_f64 + 1.0_f64
        })
        .collect();
    let total_w: f64 = weights.iter().sum::<f64>().max(1.0_f64);
    let mut alloc: Vec<usize> = vec![1usize; bursts.len()];
    let extra = active_buckets.saturating_sub(bursts.len());
    if extra > 0 {
        let mut remainders: Vec<(usize, f64)> = Vec::with_capacity(bursts.len());
        let mut assigned = 0usize;
        for (i, &w) in weights.iter().enumerate() {
            let exact = (w / total_w) * extra as f64;
            let whole = exact.floor() as usize;
            alloc[i] += whole;
            assigned += whole;
            remainders.push((i, exact - whole as f64));
        }
        remainders.sort_by(|a, b| b.1.total_cmp(&a.1));
        for &(i, _) in remainders.iter().take(extra.saturating_sub(assigned)) {
            alloc[i] += 1;
        }
    }

    let actual_slots: usize = alloc.iter().sum::<usize>() + n_breaks;
    let mut counts = vec![0usize; actual_slots];
    let mut err_counts = vec![0usize; actual_slots];
    let mut latest: Vec<Option<usize>> = vec![None; actual_slots];
    let mut latest_err: Vec<Option<usize>> = vec![None; actual_slots];
    let mut actors: Vec<Vec<(&str, usize)>> = vec![Vec::new(); actual_slots];
    let mut gap_break_secs: Vec<Option<i64>> = vec![None; actual_slots];
    let mut row_bucket: Vec<u16> = vec![0u16; total];

    let mut slot_cursor = 0usize;
    for (bi, &(s, e, gap_after)) in bursts.iter().enumerate() {
        let b_slots = alloc[bi].max(1);
        let b_tmin = chron[s].2;
        let b_tmax = chron[e - 1].2;
        let b_span = (b_tmax as i128 - b_tmin as i128) as f64;
        let b_len = e - s;
        for (local_i, &(row_idx, timeline_idx, created, entry)) in chron[s..e].iter().enumerate() {
            let local_slot = if b_slots <= 1 {
                0
            } else if b_span > 0.0 {
                let frac = (((created as i128 - b_tmin as i128) as f64) / b_span).clamp(0.0, 1.0);
                ((frac * b_slots as f64).floor() as usize).min(b_slots - 1)
            } else if b_len > 1 {
                ((local_i * b_slots) / b_len).min(b_slots - 1)
            } else {
                b_slots / 2
            };
            let bucket_idx = (slot_cursor + local_slot).min(actual_slots.saturating_sub(1));
            counts[bucket_idx] += 1;
            latest[bucket_idx] = Some(timeline_idx);
            if is_error_entry(entry) {
                err_counts[bucket_idx] += 1;
                latest_err[bucket_idx] = Some(timeline_idx);
            }
            let actor = entry.actor.as_str();
            let bucket_actors = &mut actors[bucket_idx];
            if let Some((_, count)) = bucket_actors.iter_mut().find(|(a, _)| *a == actor) {
                *count += 1;
            } else {
                bucket_actors.push((actor, 1));
            }
            if row_idx < row_bucket.len() {
                row_bucket[row_idx] = bucket_idx as u16;
            }
        }
        slot_cursor += b_slots;
        if bi + 1 < bursts.len() && slot_cursor < actual_slots {
            gap_break_secs[slot_cursor] = Some(gap_after);
            slot_cursor += 1;
        }
    }

    let buckets = (0..actual_slots)
        .map(|i| {
            if let Some(gap) = gap_break_secs[i] {
                Bucket {
                    count: 0,
                    error_count: 0,
                    latest_idx: None,
                    latest_error_idx: None,
                    dominant_actor: None,
                    is_gap_break: true,
                    gap_secs: gap,
                }
            } else {
                Bucket {
                    count: counts[i],
                    error_count: err_counts[i],
                    latest_idx: latest[i],
                    latest_error_idx: latest_err[i],
                    dominant_actor: pick_dominant_actor(&actors[i]),
                    is_gap_break: false,
                    gap_secs: 0,
                }
            }
        })
        .collect();

    (buckets, row_bucket)
}

fn focused_bucket_index(
    timeline: &Timeline,
    cache: &ExpandedCache,
    focused_seq: Option<i64>,
) -> Option<usize> {
    let seq = focused_seq?;
    let pos = find_row_pos(timeline, &cache.rows, seq)?;
    cache.row_bucket.get(pos).map(|&b| usize::from(b))
}

fn nearest_non_empty(buckets: &[Bucket], idx: usize) -> Option<usize> {
    if buckets.get(idx).is_some_and(|b| b.count > 0) {
        return Some(idx);
    }
    for offset in 1..buckets.len() {
        if let Some(right) = idx.checked_add(offset) {
            if buckets.get(right).is_some_and(|b| b.count > 0) {
                return Some(right);
            }
        }
        if let Some(left) = idx.checked_sub(offset) {
            if buckets.get(left).is_some_and(|b| b.count > 0) {
                return Some(left);
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn scrubber(
    ui: &mut egui::Ui,
    view: &View,
    cache: &ExpandedCache,
    visible_row_range: Option<(usize, usize)>,
    any_live: bool,
    live_count: usize,
    focus: &mut Focus,
    scrub_seq: &mut Option<i64>,
    p: theme::Palette,
    dark: bool,
) {
    let width = ui.available_width().max(64.0_f32);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(width, 22.0_f32),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), p.plinth);
    let border_col = if any_live {
        p.hairline.lerp_to_gamma(p.ink_on(TEAL, p.plinth), 0.32_f32)
    } else {
        p.hairline
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(0.75_f32, border_col),
        StrokeKind::Inside,
    );

    let show_edge_times =
        !cache.rows.is_empty() && cache.t_min > 0 && cache.t_max > 0 && width >= 260.0_f32;
    let left_pad = if show_edge_times { 42.0_f32 } else { 4.0_f32 };
    let right_pad = if any_live && width >= 200.0_f32 {
        48.0_f32
    } else if any_live {
        16.0_f32
    } else if show_edge_times {
        42.0_f32
    } else {
        4.0_f32
    };
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + left_pad, rect.top() + 3.0_f32),
        Pos2::new(
            (rect.right() - right_pad).max(rect.left() + left_pad + 1.0_f32),
            rect.bottom() - 3.0_f32,
        ),
    );
    let time_col = p.muted;
    let time_font = FontId::monospace(9.5_f32);
    if show_edge_times {
        painter.text(
            Pos2::new(rect.left() + 5.0_f32, rect.center().y),
            egui::Align2::LEFT_CENTER,
            clock(cache.t_min),
            time_font.clone(),
            time_col,
        );
    }

    if any_live {
        let t = ui.input(|i| i.time);
        let breath = 0.45_f32 + 0.55_f32 * (((t * 3.6_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
        let teal_ink = p.ink_on(TEAL, p.plinth);
        let cy = rect.center().y;
        // Pulsing teal beacon at the right edge of the scrubber
        if width >= 200.0_f32 {
            let dot_c = pos2(rect.right() - 38.0_f32, cy);
            painter.circle_filled(dot_c, 4.6_f32, teal_ink.gamma_multiply(0.24_f32 * breath));
            painter.circle_filled(dot_c, 2.4_f32, teal_ink);
            painter.text(
                pos2(rect.right() - 6.0_f32, cy),
                egui::Align2::RIGHT_CENTER,
                "LIVE",
                FontId::monospace(9.0_f32),
                teal_ink,
            );
            // Glowing live edge hairline at the right boundary of the trough
            painter.line_segment(
                [
                    pos2(inner.right() + 2.0_f32, rect.top() + 3.0_f32),
                    pos2(inner.right() + 2.0_f32, rect.bottom() - 3.0_f32),
                ],
                Stroke::new(1.5_f32, teal_ink.gamma_multiply(0.45_f32 + 0.50_f32 * breath)),
            );
        } else {
            let dot_c = pos2(rect.right() - 8.0_f32, cy);
            painter.circle_filled(dot_c, 4.4_f32, teal_ink.gamma_multiply(0.24_f32 * breath));
            painter.circle_filled(dot_c, 2.3_f32, teal_ink);
        }
    } else if show_edge_times {
        painter.text(
            Pos2::new(rect.right() - 5.0_f32, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            clock(cache.t_max),
            time_font,
            time_col,
        );
    }

    if cache.rows.is_empty() || cache.buckets.is_empty() || inner.width() <= 4.0_f32 {
        painter.line_segment(
            [
                Pos2::new(inner.left(), inner.center().y),
                Pos2::new(inner.right(), inner.center().y),
            ],
            Stroke::new(0.75_f32, p.hairline),
        );
        if any_live {
            resp.on_hover_ui(move |ui| {
                ui.label(format!(
                    "{live_count} {} streaming live right now",
                    if live_count == 1 { "persona" } else { "personas" }
                ));
            });
        }
        return;
    }

    let buckets = &cache.buckets;
    let n_buckets = buckets.len();
    let focused_seq = match *focus {
        Focus::Event(seq) => Some(seq),
        _ => None,
    };
    let focused_bucket = focused_bucket_index(&view.model.timeline, cache, focused_seq);
    let max_count = buckets.iter().map(|b| b.count).max().unwrap_or(1).max(1);
    let slot_w = inner.width() / n_buckets as f32;
    let gap = if slot_w >= 4.5_f32 { 1.5_f32 } else { 0.75_f32 };
    let bar_w = (slot_w - gap).max(1.5_f32);

    let pointer_bucket = resp
        .hover_pos()
        .or_else(|| resp.interact_pointer_pos())
        .map(|pos| {
            let rel = ((pos.x - inner.left()) / inner.width().max(1.0_f32)).clamp(0.0_f32, 0.9999_f32);
            ((rel * n_buckets as f32).floor() as usize).min(n_buckets.saturating_sub(1))
        });
    let hovered_gap = pointer_bucket.filter(|&idx| buckets.get(idx).is_some_and(|b| b.is_gap_break));
    let hovered_target = pointer_bucket.and_then(|idx| nearest_non_empty(buckets, idx));

    // Visible-rows viewport bracket showing which chronological span is currently in view.
    if let Some((r_start, r_end)) = visible_row_range {
        let len = cache.row_bucket.len();
        if len > 0 && r_start < len {
            let end_clamped = r_end.min(len);
            if end_clamped > r_start && (r_start > 0 || end_clamped < len) {
                let mut b_min = usize::MAX;
                let mut b_max = 0usize;
                for &b in &cache.row_bucket[r_start..end_clamped] {
                    let bu = usize::from(b);
                    b_min = b_min.min(bu);
                    b_max = b_max.max(bu);
                }
                if b_min <= b_max && b_max < n_buckets {
                    let vx0 = inner.left() + b_min as f32 * slot_w;
                    let vx1 = (inner.left() + (b_max + 1) as f32 * slot_w)
                        .max(vx0 + 6.0_f32)
                        .min(inner.right());
                    let vp_rect = Rect::from_min_max(
                        Pos2::new(vx0, rect.top() + 1.0_f32),
                        Pos2::new(vx1, rect.bottom() - 1.0_f32),
                    );
                    let vp_fill = p
                        .text
                        .gamma_multiply(if dark { 0.085_f32 } else { 0.065_f32 });
                    let vp_stroke = p.muted.gamma_multiply(if dark { 0.55_f32 } else { 0.48_f32 });
                    painter.rect_filled(vp_rect, CornerRadius::same(2), vp_fill);
                    painter.rect_stroke(
                        vp_rect,
                        CornerRadius::same(2),
                        Stroke::new(0.85_f32, vp_stroke),
                        StrokeKind::Inside,
                    );
                }
            }
        }
    }

    // Faint bottom calibration line across the trough.
    painter.line_segment(
        [
            Pos2::new(inner.left(), inner.bottom() - 0.5_f32),
            Pos2::new(inner.right(), inner.bottom() - 0.5_f32),
        ],
        Stroke::new(0.5_f32, p.hairline),
    );

    let accent_tick = p.ink_on(p.accent, p.plinth);
    let coral_ink = p.ink_on(CORAL, p.plinth);
    for (i, b) in buckets.iter().enumerate() {
        let slot_left = inner.left() + i as f32 * slot_w;
        let slot_rect = Rect::from_min_max(
            Pos2::new(slot_left, rect.top() + 1.0_f32),
            Pos2::new(slot_left + slot_w, rect.bottom() - 1.0_f32),
        );
        let contains_focused = focused_bucket == Some(i);

        if b.is_gap_break {
            // Subtle idle-gap compression break (`//` diagonal pair)
            let cx = slot_rect.center().x;
            let break_col = if hovered_gap == Some(i) {
                p.text.gamma_multiply(0.75_f32)
            } else {
                p.muted.gamma_multiply(0.45_f32)
            };
            let slant = 1.6_f32;
            let top_y = inner.top() + 2.0_f32;
            let bot_y = inner.bottom() - 1.5_f32;
            painter.line_segment(
                [Pos2::new(cx - 1.2_f32 + slant, top_y), Pos2::new(cx - 1.2_f32 - slant, bot_y)],
                Stroke::new(0.9_f32, break_col),
            );
            painter.line_segment(
                [Pos2::new(cx + 1.6_f32 + slant, top_y), Pos2::new(cx + 1.6_f32 - slant, bot_y)],
                Stroke::new(0.9_f32, break_col),
            );
            continue;
        }

        if contains_focused {
            painter.rect_filled(
                slot_rect,
                CornerRadius::same(2),
                p.accent.gamma_multiply(if dark { 0.24_f32 } else { 0.18_f32 }),
            );
        } else if hovered_target == Some(i) && hovered_gap.is_none() {
            painter.rect_filled(
                slot_rect,
                CornerRadius::same(2),
                p.text.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 }),
            );
        }

        if b.count > 0 {
            let frac = (b.count as f32 / max_count as f32).powf(0.72_f32);
            let bar_h = 3.0_f32 + (inner.height() - 3.5_f32) * frac;
            let x0 = slot_left + (slot_w - bar_w) * 0.5_f32;
            let bar_rect = Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - bar_h),
                Pos2::new(x0 + bar_w, inner.bottom()),
            );
            let is_lit = contains_focused || (hovered_target == Some(i) && hovered_gap.is_none());
            let dim = if is_lit {
                1.0_f32
            } else if dark {
                0.82_f32
            } else {
                0.88_f32
            };

            if b.error_count >= b.count {
                painter.rect_filled(bar_rect, CornerRadius::same(1), coral_ink.gamma_multiply(dim));
            } else {
                let raw = b
                    .dominant_actor
                    .as_deref()
                    .map_or(p.accent, |actor| actor_color(view, actor, p));
                let base = p.ink_on(raw, p.plinth);
                painter.rect_filled(bar_rect, CornerRadius::same(1), base.gamma_multiply(dim));
                if b.error_count > 0 {
                    // Coral error/rejection band at the top of the bar — never hidden under gray runtime!
                    let err_frac = (b.error_count as f32 / b.count as f32).clamp(0.0_f32, 1.0_f32);
                    let err_h = (bar_h * err_frac).max(3.0_f32).min(bar_h);
                    let err_rect = Rect::from_min_max(
                        Pos2::new(x0, bar_rect.top()),
                        Pos2::new(x0 + bar_w, bar_rect.top() + err_h),
                    );
                    painter.rect_filled(err_rect, CornerRadius::same(1), coral_ink);
                }
            }

            if b.error_count > 0 {
                // Bright top-edge coral alert tick so errors are scannable at a glance.
                let cx = slot_rect.center().x;
                painter.line_segment(
                    [
                        Pos2::new(cx, rect.top() + 1.0_f32),
                        Pos2::new(cx, rect.top() + 3.5_f32),
                    ],
                    Stroke::new(bar_w.clamp(1.6_f32, 2.8_f32), coral_ink),
                );
            }
        }

        if contains_focused {
            let cx = slot_rect.center().x;
            painter.line_segment(
                [
                    Pos2::new(cx, rect.top() + 1.0_f32),
                    Pos2::new(cx, rect.top() + 4.5_f32),
                ],
                Stroke::new(2.0_f32, accent_tick),
            );
            painter.line_segment(
                [
                    Pos2::new(cx, rect.bottom() - 3.0_f32),
                    Pos2::new(cx, rect.bottom() - 1.0_f32),
                ],
                Stroke::new(2.0_f32, accent_tick),
            );
        }
    }

    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() || resp.dragged() {
        if let Some(target_idx) = hovered_target {
            if let Some(b) = buckets.get(target_idx) {
                let pick_idx = b.latest_error_idx.or(b.latest_idx);
                if let Some(latest) = pick_idx.and_then(|idx| view.model.timeline.get(idx)) {
                    *focus = Focus::Event(latest.seq);
                    *scrub_seq = Some(latest.seq);
                }
            }
        }
    }

    if let Some(gap_idx) = hovered_gap {
        if let Some(b) = buckets.get(gap_idx) {
            let gap_txt = format_gap_duration(b.gap_secs);
            resp.on_hover_ui(move |ui| {
                ui.label(format!("Idle gap · {gap_txt} compressed between sessions"));
            });
        }
    } else if let Some(b) = hovered_target.and_then(|target_idx| buckets.get(target_idx)) {
        if let Some(latest) = b.latest_idx.and_then(|idx| view.model.timeline.get(idx)) {
            let count = b.count;
            let err_count = b.error_count;
            resp.on_hover_ui(move |ui| {
                let count_word = if count == 1 { "event" } else { "events" };
                let who = view.model.label(&latest.actor);
                let sum = document::excerpt(&latest.summary, 68);
                let tone = actor_color(view, &latest.actor, p);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.label(
                        RichText::new(format!("{} UTC", clock_hms(latest.created)))
                            .monospace()
                            .size(11.0_f32)
                            .color(p.muted),
                    );
                    ui.label(
                        RichText::new(format!("· {} {count_word}", format_count(count as u64)))
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    if err_count > 0 {
                        let ew = if err_count == 1 { "error" } else { "errors" };
                        ui.label(
                            design::semibold(format!("· {err_count} {ew}"), 11.5_f32)
                                .color(p.ink(CORAL)),
                        );
                    }
                    ui.label(RichText::new("·").size(11.5_f32).color(p.muted));
                    ui.label(design::semibold(who, 11.5_f32).color(p.ink(tone)));
                    ui.label(
                        RichText::new(format!("— {sum}"))
                            .size(11.5_f32)
                            .color(p.text),
                    );
                });
            });
        }
    }
}

fn work_pill_tone(work_id: &str, p: theme::Palette) -> Color32 {
    let mut hash = 0x811c_9dc5_u32;
    for &b in work_id.as_bytes() {
        hash = (hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    let palette = [
        p.blue,
        TEAL,
        PURPLE,
        p.amber,
        theme::GREEN,
        INDIGO,
        Color32::from_rgb(219, 134, 158),
        p.accent,
    ];
    palette[(hash as usize) % palette.len()]
}

#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    view: &View,
    e: &Entry,
    row_idx: usize,
    show_work: bool,
    now_unix: i64,
    latest_ts: i64,
    time_col_w: f32,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let model = view.model;
    let selected = *focus == Focus::Event(e.seq);
    let zebra_bg = p
        .panel
        .lerp_to_gamma(p.header, if dark { 0.32_f32 } else { 0.28_f32 });
    let base_bg = if selected {
        p.selection
    } else if row_idx % 2 == 1 {
        zebra_bg
    } else {
        p.panel
    };

    let bg_slot = ui.painter().add(Shape::Noop);
    let resp = ui
        .horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ROW_HEIGHT);
            ui.spacing_mut().item_spacing.x = 5.0_f32;
            ui.add_space(3.0_f32);

            // HH:MM:SS mono clock for recent events (HH:MM for older historical rows),
            // right-aligned inside a compact fixed-width slot so every event tag aligns vertically.
            let time_str = format_event_time(e.created, now_unix, latest_ts);
            let time_col = if selected {
                p.ink_on(p.muted, base_bg)
            } else {
                p.muted
            };
            let time_g = WidgetText::from(
                RichText::new(&time_str)
                    .monospace()
                    .size(10.0_f32)
                    .color(time_col),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let tsz = time_g.size();
            let (tr, _) = ui.allocate_exact_size(vec2(time_col_w, ROW_HEIGHT), Sense::hover());
            let tx = (tr.right() - tsz.x).max(tr.left());
            ui.painter()
                .with_clip_rect(tr)
                .galley(pos2(tx, tr.center().y - tsz.y * 0.5_f32), time_g, time_col);

            // Compact borderless monospace event tag (content-fit >= 44px, zero duplicate dot).
            let (kind_label, kind_tone) = kind_tag(e, p);
            paint_event_tag(ui, kind_label, kind_tone, EVENT_TAG_WIDTH, base_bg, p);

            // Colored 5.5px actor dot + semibold Actor (+ optional → Target).
            let raw_actor = actor_color(view, &e.actor, p);
            let ink_actor = p.ink_on(raw_actor, base_bg);
            paint_dot(ui, ink_actor, 5.5_f32);
            ui.label(design::semibold(model.label(&e.actor), 12.0_f32).color(ink_actor));
            if !e.target.is_empty() && e.target != e.actor && e.target != "*" {
                ui.label(
                    design::medium(format!("→ {}", model.label(&e.target)), 11.5_f32)
                        .color(time_col),
                );
            }

            // Deterministic distinct hue per work pill ONLY when the workspace has more than one work.
            if show_work && !e.work.is_empty() {
                let work_label = clip(model.work_title(&e.work), 22);
                let work_tone = work_pill_tone(&e.work, p);
                mini_pill(ui, &work_label, work_tone, p, dark);
            }

            // Crisp Markdown-stripped truncated summary.
            let summary_color = if selected {
                p.text
            } else if is_error_entry(e) {
                p.ink_on(CORAL, base_bg)
            } else {
                p.text.lerp_to_gamma(p.muted, 0.25_f32)
            };
            let clean_summary = document::excerpt(&e.summary, 240);
            ui.add(
                egui::Label::new(
                    RichText::new(&clean_summary)
                        .size(12.0_f32)
                        .color(summary_color),
                )
                .truncate(),
            );
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(entry_hover_tip(view, e));
        });

    let hovered = resp.hovered();
    if selected {
        let accent_bar = Rect::from_min_max(
            Pos2::new(resp.rect.left(), resp.rect.top() + 2.0_f32),
            Pos2::new(resp.rect.left() + 2.5_f32, resp.rect.bottom() - 2.0_f32),
        );
        ui.painter().set(
            bg_slot,
            Shape::Vec(vec![
                egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(4), p.selection)
                    .into(),
                egui::epaint::RectShape::stroke(
                    resp.rect,
                    CornerRadius::same(4),
                    Stroke::new(0.75_f32, p.accent.gamma_multiply(0.55_f32)),
                    StrokeKind::Inside,
                )
                .into(),
                egui::epaint::RectShape::filled(
                    accent_bar,
                    CornerRadius::same(1),
                    p.ink_on(p.accent, p.selection),
                )
                .into(),
            ]),
        );
    } else if hovered {
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(4), p.hover),
        );
    } else if row_idx % 2 == 1 {
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(3), zebra_bg),
        );
    }

    if resp.clicked() {
        *focus = Focus::Event(e.seq);
    }
}

fn kind_tag(e: &Entry, p: theme::Palette) -> (&'static str, Color32) {
    match e.kind.as_str() {
        "decision_rejected" => return ("REJECTED", CORAL),
        "provider_failure" | "runner_failure" => return ("ERROR", CORAL),
        "delivery_check" => {
            let tone = if e.summary.starts_with("Check failed") {
                CORAL
            } else {
                theme::GREEN
            };
            return ("CHECK", tone);
        }
        _ => {}
    }
    match e.kind_group {
        EntryKind::Dialogue => ("MSG", p.accent),
        EntryKind::Delivery => ("DELIVERY", TEAL),
        EntryKind::Tool => ("TOOL", PURPLE),
        EntryKind::Outcome => ("OUTCOME", theme::GREEN),
        EntryKind::Agreement => ("AGREE", INDIGO),
        EntryKind::System => ("SYS", p.muted),
    }
}

fn live_row_detail(person: &PersonaNow) -> String {
    let target_leaf = person
        .tool_target
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            let trimmed = t.trim_end_matches(['/', '\\']);
            trimmed
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(t)
        });
    if let Some(detail) = person
        .active_phase_detail
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(tgt) = target_leaf {
            if !detail.contains(tgt) {
                return format!("{detail} · {}", clip(tgt, 36));
            }
        }
        return clip(detail, 88);
    }
    if let Some(tool) = person
        .tool
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let verb = if person.tool_queued { "Queued" } else { "Running" };
        return match target_leaf {
            Some(tgt) => format!("{verb} {} · {}", clip(tool, 24), clip(tgt, 36)),
            None => format!("{verb} {}", clip(tool, 32)),
        };
    }
    if let Some(draft) = person
        .live_draft
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("Streaming · {}", clip(draft, 72));
    }
    if !person.doing.trim().is_empty() {
        clip(person.doing.trim(), 84)
    } else {
        person.state.label().to_owned()
    }
}

fn paint_pinned_live_rows(
    ui: &mut Ui,
    view: &View,
    live_personas: &[&PersonaNow],
    now_unix: i64,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let time = ui.input(|i| i.time);
    let breath = 0.45_f32 + 0.55_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
    let max_shown = live_personas.len().min(4);
    let mut clicked_persona: Option<String> = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0_f32;
        ui.style_mut().interaction.selectable_labels = false;
        for &person in live_personas.iter().take(max_shown) {
            let selected = *focus == Focus::Persona(person.id.clone());
            let base_bg = if selected {
                p.selection
            } else {
                p.panel
                    .lerp_to_gamma(TEAL, if dark { 0.085_f32 } else { 0.055_f32 })
            };
            let teal_ink = p.ink_on(TEAL, base_bg);
            let person_col = p.ink_on(view.color(&person.id), base_bg);
            let elapsed = stream::format_elapsed_at(person.call_started_at, now_unix);
            let detail = live_row_detail(person);
            let bytes_txt =
                (person.stream_bytes > 0).then(|| stream::format_bytes(person.stream_bytes));
            let row_w = ui.available_width().max(120.0_f32);

            let bg_slot = ui.painter().add(Shape::Noop);
            let row_resp = ui
                .allocate_ui_with_layout(
                    vec2(row_w, ROW_HEIGHT),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(row_w);
                        ui.set_min_height(ROW_HEIGHT);
                        ui.set_max_height(ROW_HEIGHT);
                        egui::Sides::new()
                            .height(ROW_HEIGHT)
                            .spacing(6.0_f32)
                            .shrink_left()
                            .show(
                                ui,
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    ui.add_space(6.0_f32);
                                    let (dot_r, _) = ui.allocate_exact_size(
                                        vec2(8.0_f32, 8.0_f32),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot_r.center(),
                                        4.0_f32,
                                        teal_ink.gamma_multiply(0.26_f32 * breath),
                                    );
                                    ui.painter()
                                        .circle_filled(dot_r.center(), 2.3_f32, teal_ink);

                                    mini_pill(ui, "LIVE", TEAL, p, dark);

                                    if let Some(ref el) = elapsed {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(el)
                                                    .monospace()
                                                    .size(10.0_f32)
                                                    .color(teal_ink),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                    }

                                    paint_dot(ui, person_col, 5.5_f32);
                                    ui.add(
                                        egui::Label::new(
                                            design::semibold(&person.label, 12.0_f32)
                                                .color(person_col),
                                        )
                                        .extend()
                                        .selectable(false),
                                    );

                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&detail).size(11.5_f32).color(p.text),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    );
                                },
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    ui.add_space(5.0_f32);
                                    if let Some(ref b_txt) = bytes_txt {
                                        mini_pill(ui, b_txt, TEAL, p, dark);
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(person.state.label())
                                                .monospace()
                                                .size(9.5_f32)
                                                .color(p.muted),
                                        )
                                        .extend()
                                        .selectable(false),
                                    );
                                },
                            );
                    },
                )
                .response;

            let click_id = ui.id().with(("timeline-live-row", &person.id));
            let resp = ui
                .interact(row_resp.rect, click_id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    let mut tip = format!("{} · {} (live now)", person.label, person.state.label());
                    if let Some(ref el) = elapsed {
                        tip.push_str(&format!(" · {el}"));
                    }
                    if !detail.is_empty() {
                        tip.push_str(&format!("\n{detail}"));
                    }
                    if let Some(tgt) = person
                        .tool_target
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        tip.push_str(&format!("\nTarget: {tgt}"));
                    }
                    if let Some(ref b_txt) = bytes_txt {
                        tip.push_str(&format!("\nStreamed: {b_txt}"));
                    }
                    ui.label(tip);
                });
            let fill = if selected {
                p.selection
            } else if resp.hovered() {
                p.hover
            } else {
                base_bg
            };
            let accent_bar = Rect::from_min_max(
                pos2(row_resp.rect.left(), row_resp.rect.top() + 2.0_f32),
                pos2(row_resp.rect.left() + 2.5_f32, row_resp.rect.bottom() - 2.0_f32),
            );
            ui.painter().set(
                bg_slot,
                Shape::Vec(vec![
                    egui::epaint::RectShape::filled(row_resp.rect, CornerRadius::same(4), fill)
                        .into(),
                    egui::epaint::RectShape::stroke(
                        row_resp.rect,
                        CornerRadius::same(4),
                        Stroke::new(0.75_f32, teal_ink.gamma_multiply(0.32_f32)),
                        StrokeKind::Inside,
                    )
                    .into(),
                    egui::epaint::RectShape::filled(
                        accent_bar,
                        CornerRadius::same(1),
                        teal_ink.gamma_multiply(breath),
                    )
                    .into(),
                ]),
            );
            if resp.clicked() {
                clicked_persona = Some(person.id.clone());
            }
        }

        if live_personas.len() > max_shown {
            let extra = live_personas.len().saturating_sub(max_shown);
            ui.label(
                RichText::new(format!("+{extra} more live"))
                    .monospace()
                    .size(9.5_f32)
                    .color(p.ink_on(TEAL, p.panel)),
            );
        }

        let (sep_r, _) =
            ui.allocate_exact_size(vec2(ui.available_width().max(16.0_f32), 2.0_f32), Sense::hover());
        ui.painter().line_segment(
            [
                pos2(sep_r.left(), sep_r.center().y),
                pos2(sep_r.right(), sep_r.center().y),
            ],
            Stroke::new(0.75_f32, p.hairline),
        );
    });

    if let Some(pid) = clicked_persona {
        *focus = Focus::Persona(pid);
    }
}

fn mini_pill(ui: &mut egui::Ui, label: &str, tone: Color32, p: theme::Palette, dark: bool) {
    let fill = p
        .panel
        .lerp_to_gamma(tone, if dark { 0.16_f32 } else { 0.11_f32 });
    let ink = p.ink_on(tone, fill);
    let galley = WidgetText::from(design::mono_bold(label, 9.5_f32).color(ink)).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let gsz = galley.size();
    let pad_x = 5.0_f32;
    let w = (gsz.x + pad_x * 2.0_f32).ceil();
    let h = (gsz.y + 3.0_f32).clamp(15.0_f32, ROW_HEIGHT - 4.0_f32);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        fill,
        Stroke::new(0.65_f32, ink.gamma_multiply(0.35_f32)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - gsz.x * 0.5_f32, rect.center().y - gsz.y * 0.5_f32),
        galley,
        ink,
    );
}

fn paint_event_tag(
    ui: &mut egui::Ui,
    label: &str,
    tone: Color32,
    min_slot_w: f32,
    base_bg: Color32,
    p: theme::Palette,
) {
    let ink = p.ink_on(tone, base_bg);
    let galley = WidgetText::from(design::mono_bold(label, 9.8_f32).color(ink)).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let gsz = galley.size();
    let slot_w = gsz.x.ceil().max(min_slot_w);
    let (rect, _) = ui.allocate_exact_size(vec2(slot_w, ROW_HEIGHT), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let cy = rect.center().y;
    painter.galley(pos2(rect.left(), cy - gsz.y * 0.5_f32), galley, ink);
}

fn paint_dot(ui: &mut egui::Ui, color: Color32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter * 0.5_f32, color);
}

fn actor_color(view: &View, actor: &str, p: theme::Palette) -> Color32 {
    if actor.is_empty() || matches!(actor, "User" | "user" | "*") {
        p.accent
    } else if matches!(actor, "runtime" | "system" | "System") {
        p.muted
    } else {
        view.color(actor)
    }
}
