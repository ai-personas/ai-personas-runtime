//! Bottom activity log / raw timeline: keyed on `timeline_generation` so 80ms
//! stream ticks never rescan historical events. Renders kind filter pills, an
//! interactive persona-colored scrubber with a live pulsing teal beacon, pinned
//! top "Live now" rows for actively working personas, and virtualized event rows
//! with `HH:MM:SS` timestamps for recent activity.
use super::{
    clock,
    model::{clip, Entry, EntryKind, Node, PersonaNow, StageModel},
    stream, Actions, Focus, View,
};
use crate::desktop::theme;
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText,
    Sense, Shape, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
const PURPLE: Color32 = Color32::from_rgb(172, 150, 221);
const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const INDIGO: Color32 = Color32::from_rgb(0x63, 0x66, 0xF1);
const ROW_HEIGHT: f32 = 21.0_f32;
const ROW_SPACING: f32 = 1.0_f32;
const MAX_ROWS: usize = 2000;
const MAX_BUCKETS: usize = 96;
const SPARKLINE_BARS: usize = 8;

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
    truncated: bool,
    rows: Vec<usize>,
    t_min: i64,
    t_max: i64,
    buckets: Vec<Bucket>,
}

struct CollapsedKey {
    timeline_generation: u64,
    timeline_len: usize,
    scope_work: Option<String>,
}

impl CollapsedKey {
    fn matches(
        &self,
        timeline_generation: u64,
        timeline_len: usize,
        scope_work: Option<&str>,
    ) -> bool {
        self.timeline_generation == timeline_generation
            && self.timeline_len == timeline_len
            && self.scope_work.as_deref() == scope_work
    }
}

struct CollapsedCache {
    key: CollapsedKey,
    scoped_total: usize,
    truncated: bool,
    latest_idx: Option<usize>,
    sparkline: Vec<Bucket>,
}

#[derive(Default)]
pub(crate) struct State {
    /// Collapsed to a 32px live ticker bar (defaults to expanded so the scrubber is visible).
    pub collapsed: bool,
    /// Active event-kind filter pill.
    filter: KindFilter,
    /// Only rows touching the focused node.
    pub follow_focus: bool,
    /// Last non-event focus node so clicking/scrubbing an event row keeps the filter anchored.
    pinned_focus: Option<Node>,
    /// Include appraisal and bootstrap bookkeeping.
    pub quiet: bool,
    /// Event sequence selected from the visual scrubber, consumed to scroll into view.
    scrub_seq: Option<i64>,
    /// Cached expanded rows and scrubber buckets.
    cache: Option<ExpandedCache>,
    /// Cached collapsed total, 8-bar sparkline, and latest event index.
    collapsed_cache: Option<CollapsedCache>,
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
                    cache.buckets = build_buckets(
                        &model.timeline,
                        &cache.rows,
                        bucket_count,
                        cache.t_min,
                        cache.t_max,
                    );
                }
                return;
            }
        }

        let mut scoped_total = 0usize;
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
                t_min = t_min.min(e.created);
                t_max = t_max.max(e.created);
                rows.push(idx);
            }
        }
        if rows.is_empty() {
            t_min = 0;
            t_max = 0;
        }
        let buckets = build_buckets(&model.timeline, &rows, bucket_count, t_min, t_max);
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
            truncated,
            rows,
            t_min,
            t_max,
            buckets,
        });
    }

    fn ensure_collapsed_cache(&mut self, model: &StageModel, scope_work: Option<&str>) {
        if self.collapsed_cache.as_ref().is_some_and(|c| {
            c.key
                .matches(model.timeline_generation, model.timeline.len(), scope_work)
        }) {
            return;
        }
        self.collapsed_cache = Some(build_collapsed_cache(model, scope_work));
    }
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

fn find_row_pos(timeline: &[Arc<Entry>], rows: &[usize], seq: i64) -> Option<usize> {
    rows.binary_search_by(|&idx| {
        timeline
            .get(idx)
            .map_or(std::cmp::Ordering::Greater, |e| seq.cmp(&e.seq))
    })
    .ok()
}

fn fmt_count(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    let head = bytes.len() % 3;
    if head > 0 {
        out.push_str(&s[..head]);
    }
    for chunk in bytes[head..].chunks_exact(3) {
        if !out.is_empty() {
            out.push(',');
        }
        for &b in chunk {
            out.push(b as char);
        }
    }
    out
}

fn clock_hms(ts: i64) -> String {
    let day_secs = ts.rem_euclid(86400);
    let h = day_secs / 3600;
    let m = (day_secs % 3600) / 60;
    let s = day_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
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
#[allow(dead_code)]
pub(crate) fn show_embedded(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::Palette::new(dark);
    show_expanded_body(ui, view, state, focus, actions, p, dark, false);
}

/// Paint the timeline as the standalone bottom-most panel (legacy compatibility).
#[allow(dead_code)]
pub(crate) fn show(
    ctx: &egui::Context,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);
    let any_live = view.model.personas.iter().any(|pr| pr.state.is_live());
    let collapsed = state.collapsed || (view.model.timeline.is_empty() && !any_live);
    let panel_id = if collapsed {
        "stage-timeline-collapsed"
    } else {
        "stage-timeline"
    };
    let panel = egui::TopBottomPanel::bottom(panel_id)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(p.panel)
                .inner_margin(egui::Margin::symmetric(14, if collapsed { 4 } else { 6 })),
        );
    let panel = if collapsed {
        panel.resizable(false).exact_height(32.0_f32)
    } else {
        panel
            .resizable(true)
            .default_height(154.0_f32)
            .height_range(100.0_f32..=360.0_f32)
    };
    let bar = panel.show(ctx, |ui| {
        if collapsed {
            if !matches!(*focus, Focus::Event(_)) {
                state.pinned_focus = focus.node(view.model);
            }
            collapsed_bar(ui, view, state, focus, p, dark);
            return;
        }
        show_expanded_body(ui, view, state, focus, actions, p, dark, true);
    });
    let r = bar.response.rect;
    ctx.layer_painter(bar.response.layer_id).line_segment(
        [
            Pos2::new(r.left(), r.top() + 0.5_f32),
            Pos2::new(r.right(), r.top() + 0.5_f32),
        ],
        Stroke::new(1.0_f32, p.border),
    );
}

#[allow(clippy::too_many_arguments)]
fn show_expanded_body(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    _actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
    show_collapse_toggle: bool,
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
    let any_live = !live_personas.is_empty();
    let active_filter = state.filter;
    let active_follow_focus = state.follow_focus;
    let active_quiet = state.quiet;

    // Header bar: filter pills + right-aligned toggles (height-bounded Sides when wide, wrapped when compact).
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
            Some(total) => format!("latest {} of {}", fmt_count(rows_len), fmt_count(total)),
            None => format!("latest {}+", fmt_count(rows_len)),
        }
    } else if rows_len == scoped_total {
        format!(
            "{} {}",
            fmt_count(rows_len),
            if rows_len == 1 { "event" } else { "events" }
        )
    } else {
        format!("{} / {}", fmt_count(rows_len), fmt_count(scoped_total))
    };

    let mut collapse_clicked = false;
    let mut next_filter: Option<KindFilter> = None;
    let mut toggle_focus = false;
    let mut toggle_quiet = false;

    let hdr_w = ui.available_width();
    if hdr_w < 840.0_f32 {
        let ultra_compact = hdr_w < 580.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0_f32, 4.0_f32);
            ui.spacing_mut().button_padding = vec2(6.0_f32, 2.0_f32);
            if show_collapse_toggle && toggle_heading(ui, false, p).clicked() {
                collapse_clicked = true;
            }
            ui.label(
                RichText::new(&count_text)
                    .monospace()
                    .size(10.5_f32)
                    .color(p.muted),
            );
            for kind in KindFilter::ALL {
                let active = active_filter == kind;
                if pill_button(ui, kind.label(), active, kind.tone(p), p, dark).clicked()
                    && active_filter != kind
                {
                    next_filter = Some(kind);
                }
            }
            let focus_label = if ultra_compact { "Focus" } else { "Only focus" };
            let quiet_label = if ultra_compact { "Quiet" } else { "Bookkeeping" };
            ui.add_enabled_ui(has_focus, |ui| {
                let active = has_focus && active_follow_focus;
                if pill_button(ui, focus_label, active, p.accent, p, dark)
                    .on_hover_text("Filter timeline to events touching the current focus")
                    .clicked()
                {
                    toggle_focus = true;
                }
            });
            if pill_button(ui, quiet_label, active_quiet, p.muted, p, dark)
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
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.spacing_mut().button_padding = vec2(7.0_f32, 2.0_f32);
                    if show_collapse_toggle && toggle_heading(ui, false, p).clicked() {
                        collapse_clicked = true;
                    }
                    ui.label(
                        RichText::new(&count_text)
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                    );
                    ui.add_space(4.0_f32);
                    for kind in KindFilter::ALL {
                        let active = active_filter == kind;
                        if pill_button(ui, kind.label(), active, kind.tone(p), p, dark).clicked()
                            && active_filter != kind
                        {
                            next_filter = Some(kind);
                        }
                    }
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.spacing_mut().button_padding = vec2(7.0_f32, 2.0_f32);
                    if pill_button(ui, "Bookkeeping", active_quiet, p.muted, p, dark)
                        .on_hover_text("Show appraisal and bootstrap bookkeeping events")
                        .clicked()
                    {
                        toggle_quiet = true;
                    }
                    ui.add_enabled_ui(has_focus, |ui| {
                        let active = has_focus && active_follow_focus;
                        if pill_button(ui, "Only focus", active, p.accent, p, dark)
                            .on_hover_text("Filter timeline to events touching the current focus")
                            .clicked()
                        {
                            toggle_focus = true;
                        }
                    });
                },
            );
    }

    if collapse_clicked {
        state.collapsed = true;
    }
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
    if let Some(cache) = state.cache.as_ref() {
        ui.add_space(3.0_f32);
        scrubber(ui, view, cache, any_live, live_personas.len(), focus, &mut next_scrub_seq, p, dark);
        ui.add_space(4.0_f32);

        // Pinned top "Live now" rows for actively working personas.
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
            paint_pinned_live_rows(ui, view, &pinned_list, focus, p, dark);
            ui.add_space(3.0_f32);
        }

        if cache.rows.is_empty() {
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
                                    RichText::new("Reset")
                                        .size(11.5_f32)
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
            let now_unix = current_unix_secs();
            let latest_ts = cache.t_max;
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
    state.scrub_seq = next_scrub_seq;
    if reset_filters {
        state.filter = KindFilter::All;
        state.follow_focus = false;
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
            let elapsed = stream::format_elapsed(person.call_started_at);
            let detail = live_row_detail(person);
            let bytes_txt = (person.stream_bytes > 0).then(|| stream::format_bytes(person.stream_bytes));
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
                                    ui.painter().circle_filled(dot_r.center(), 2.3_f32, teal_ink);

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

                                    paint_dot(ui, person_col, 6.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&person.label)
                                                .size(12.0_f32)
                                                .strong()
                                                .color(person_col),
                                        )
                                        .extend()
                                        .selectable(false),
                                    );

                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&detail)
                                                .size(11.5_f32)
                                                .color(p.text),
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

            let resp = ui
                .interact(row_resp.rect, click_id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip);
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

        // Subtle separator between pinned live rows and historical event stream.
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

fn collapsed_bar(
    ui: &mut egui::Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    if view.model.timeline.is_empty() {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            ui.label(
                RichText::new("▸ ACTIVITY")
                    .monospace()
                    .size(10.5_f32)
                    .strong()
                    .color(p.muted)
                    .extra_letter_spacing(0.8_f32),
            );
            ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
            ui.label(
                RichText::new("No activity yet")
                    .size(11.5_f32)
                    .color(p.muted),
            );
        });
        return;
    }
    state.ensure_collapsed_cache(view.model, view.scope_work);
    let mut expand = false;
    if let Some(cache) = state.collapsed_cache.as_ref() {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0_f32;
            if toggle_heading(ui, true, p).clicked() {
                expand = true;
            }
            let count_label = if cache.truncated {
                format!("{}+ events", fmt_count(cache.scoped_total))
            } else {
                format!(
                    "{} {}",
                    fmt_count(cache.scoped_total),
                    if cache.scoped_total == 1 {
                        "event"
                    } else {
                        "events"
                    }
                )
            };
            ui.label(RichText::new(count_label).monospace().size(10.5_f32).color(p.muted));
            if mini_sparkline(ui, view, &cache.sparkline, cache.scoped_total, cache.truncated, p) {
                expand = true;
            }

            // Subtle vertical divider between sparkline and latest event ticker.
            let (sep_rect, _) =
                ui.allocate_exact_size(egui::vec2(1.0_f32, 14.0_f32), egui::Sense::hover());
            ui.painter().line_segment(
                [
                    Pos2::new(sep_rect.center().x, sep_rect.top()),
                    Pos2::new(sep_rect.center().x, sep_rect.bottom()),
                ],
                Stroke::new(1.0_f32, p.hairline),
            );

            if let Some(latest) = cache
                .latest_idx
                .and_then(|idx| view.model.timeline.get(idx))
            {
                ticker_latest(ui, view, latest, focus, p, dark);
            } else {
                ui.label(
                    RichText::new("No activity yet")
                        .size(11.5_f32)
                        .color(p.muted),
                );
            }
        });
    }
    if expand {
        state.collapsed = false;
    }
}

fn toggle_heading(ui: &mut egui::Ui, collapsed: bool, p: theme::Palette) -> egui::Response {
    let arrow = if collapsed { "▸" } else { "▾" };
    let text = RichText::new(format!("{arrow} ACTIVITY"))
        .monospace()
        .size(10.5_f32)
        .strong()
        .color(p.muted)
        .extra_letter_spacing(0.8_f32);
    ui.add(egui::Button::new(text).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if collapsed {
            "Expand activity timeline"
        } else {
            "Collapse activity timeline"
        })
}

fn pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let fill = if active {
        p.panel.lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.14_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let ink = if active {
        p.ink_on(tone, fill)
    } else {
        p.muted
    };
    let stroke = if active {
        Stroke::new(1.0_f32, ink.gamma_multiply(0.65_f32))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };
    let mut text = RichText::new(label).size(11.0_f32).color(ink);
    if active {
        text = text.strong();
    }
    let button = egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .min_size(egui::vec2(0.0_f32, 19.0_f32))
        .wrap_mode(egui::TextWrapMode::Extend);
    ui.add(button).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn mini_sparkline(
    ui: &mut egui::Ui,
    view: &View,
    buckets: &[Bucket],
    total_events: usize,
    truncated: bool,
    p: theme::Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(36.0_f32, 18.0_f32), egui::Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(4), p.hover);
    }
    let inner = rect.shrink2(egui::vec2(2.0_f32, 2.0_f32));
    painter.line_segment(
        [
            Pos2::new(inner.left(), inner.bottom() - 0.5_f32),
            Pos2::new(inner.right(), inner.bottom() - 0.5_f32),
        ],
        Stroke::new(0.75_f32, p.hairline),
    );
    if !buckets.is_empty() && total_events > 0 {
        let bars = buckets.len();
        let max_count = buckets.iter().map(|b| b.count).max().unwrap_or(1).max(1);
        let slot_w = inner.width() / bars as f32;
        let bar_w = (slot_w - 1.0_f32).max(2.0_f32);
        for (i, b) in buckets.iter().enumerate() {
            if b.count == 0 {
                continue;
            }
            let frac = b.count as f32 / max_count as f32;
            let h = 2.0_f32 + (inner.height() - 3.0_f32) * frac;
            let x0 = inner.left() + i as f32 * slot_w + (slot_w - bar_w) * 0.5_f32;
            let bar_rect = Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - 1.0_f32 - h),
                Pos2::new(x0 + bar_w, inner.bottom() - 1.0_f32),
            );
            let raw = b
                .dominant_actor
                .as_deref()
                .map_or(p.accent, |actor| actor_color(view, actor, p));
            let col = p.ink_on(raw, if hovered { p.hover } else { p.panel });
            painter.rect_filled(bar_rect, CornerRadius::same(1), col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if truncated {
            format!(
                "Latest {}+ events · click to expand activity timeline",
                fmt_count(total_events)
            )
        } else {
            format!(
                "{} {} · click to expand activity timeline",
                fmt_count(total_events),
                if total_events == 1 { "event" } else { "events" }
            )
        })
        .clicked()
}

fn entry_hover_tip(view: &View, e: &Entry) -> String {
    let who = view.model.label(&e.actor);
    let target = if !e.target.is_empty() && e.target != e.actor && e.target != "*" {
        format!(" → {}", view.model.label(&e.target))
    } else {
        String::new()
    };
    let body = if !e.summary.is_empty() {
        e.summary.as_str()
    } else {
        e.full_text.as_str()
    };
    format!("#{} · {} UTC · {who}{target}\n{body}", e.seq, clock_hms(e.created))
}

fn ticker_latest(
    ui: &mut egui::Ui,
    view: &View,
    e: &Entry,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let selected = *focus == Focus::Event(e.seq);
    let bg_slot = ui.painter().add(Shape::Noop);
    let resp = ui
        .scope(|ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.add_space(4.0_f32);
                let row_bg = if selected { p.selection } else { p.panel };
                ui.label(
                    RichText::new(clock(e.created))
                        .monospace()
                        .size(10.5_f32)
                        .color(p.muted),
                );
                ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
                let raw_actor = actor_color(view, &e.actor, p);
                let ink_actor = p.ink_on(raw_actor, row_bg);
                paint_dot(ui, ink_actor, 6.0_f32);
                ui.label(
                    RichText::new(view.model.label(&e.actor))
                        .size(12.0_f32)
                        .strong()
                        .color(ink_actor),
                );
                ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
                ui.add(
                    egui::Label::new(
                        RichText::new(&e.summary)
                            .size(12.0_f32)
                            .color(if selected {
                                p.text
                            } else if dark {
                                p.text.lerp_to_gamma(p.muted, 0.45_f32)
                            } else {
                                p.muted
                            }),
                    )
                    .truncate(),
                );
                ui.add_space(4.0_f32);
            })
            .response
        })
        .inner
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(entry_hover_tip(view, e));

    if selected || resp.hovered() {
        let fill = if selected { p.selection } else { p.hover };
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(4), fill),
        );
    }
    if resp.clicked() {
        *focus = Focus::Event(e.seq);
    }
}

struct Bucket {
    count: usize,
    latest_idx: Option<usize>,
    dominant_actor: Option<String>,
}

fn pick_dominant_actor(actors: &[(&str, usize)]) -> Option<String> {
    actors
        .iter()
        .max_by_key(|(actor, count)| {
            (
                *count,
                usize::from(!matches!(*actor, "" | "User" | "user" | "*")),
            )
        })
        .map(|(actor, _)| (*actor).to_owned())
}

fn bucket_index(
    created: i64,
    chron_idx: usize,
    total: usize,
    t_min: i64,
    t_max: i64,
    n: usize,
) -> usize {
    if n <= 1 {
        return 0;
    }
    let span = (t_max as i128 - t_min as i128) as f64;
    if span > 0.0 {
        let frac = (((created as i128 - t_min as i128) as f64) / span).clamp(0.0, 1.0);
        ((frac * n as f64).floor() as usize).min(n.saturating_sub(1))
    } else if total >= n && total > 0 {
        (((chron_idx as u128 * n as u128) / total as u128) as usize).min(n.saturating_sub(1))
    } else {
        (n.saturating_sub(total).saturating_add(chron_idx)).min(n.saturating_sub(1))
    }
}

fn build_buckets(
    timeline: &[Arc<Entry>],
    rows_newest_first: &[usize],
    n_buckets: usize,
    t_min: i64,
    t_max: i64,
) -> Vec<Bucket> {
    if rows_newest_first.is_empty() || n_buckets == 0 {
        return Vec::new();
    }
    let n = n_buckets;
    let mut counts = vec![0usize; n];
    let mut latest: Vec<Option<usize>> = vec![None; n];
    let mut actors: Vec<Vec<(&str, usize)>> = vec![Vec::new(); n];
    let total = rows_newest_first.len();
    for (chron_idx, &timeline_idx) in rows_newest_first.iter().rev().enumerate() {
        let Some(entry) = timeline.get(timeline_idx) else {
            continue;
        };
        let bucket_idx = bucket_index(entry.created, chron_idx, total, t_min, t_max, n);
        counts[bucket_idx] += 1;
        latest[bucket_idx] = Some(timeline_idx);
        let actor = entry.actor.as_str();
        let bucket_actors = &mut actors[bucket_idx];
        if let Some((_, count)) = bucket_actors.iter_mut().find(|(a, _)| *a == actor) {
            *count += 1;
        } else {
            bucket_actors.push((actor, 1));
        }
    }
    (0..n)
        .map(|i| Bucket {
            count: counts[i],
            latest_idx: latest[i],
            dominant_actor: pick_dominant_actor(&actors[i]),
        })
        .collect()
}

fn build_collapsed_cache(model: &StageModel, scope_work: Option<&str>) -> CollapsedCache {
    let mut rows: Vec<usize> = Vec::with_capacity(model.timeline.len().min(MAX_ROWS));
    let mut truncated = false;
    let mut t_min = i64::MAX;
    let mut t_max = i64::MIN;
    for (idx, e) in model.timeline.iter().enumerate().rev() {
        if !scope_work.is_none_or(|w| e.work == w) || e.is_quiet() {
            continue;
        }
        if rows.len() == MAX_ROWS {
            truncated = true;
            break;
        }
        t_min = t_min.min(e.created);
        t_max = t_max.max(e.created);
        rows.push(idx);
    }
    let scoped_total = rows.len();
    let latest_idx = rows.first().copied();
    let sparkline = if rows.is_empty() {
        Vec::new()
    } else {
        build_buckets(&model.timeline, &rows, SPARKLINE_BARS, t_min, t_max)
    };
    CollapsedCache {
        key: CollapsedKey {
            timeline_generation: model.timeline_generation,
            timeline_len: model.timeline.len(),
            scope_work: scope_work.map(str::to_owned),
        },
        scoped_total,
        truncated,
        latest_idx,
        sparkline,
    }
}

fn focused_bucket_index(
    timeline: &[Arc<Entry>],
    rows: &[usize],
    t_min: i64,
    t_max: i64,
    n_buckets: usize,
    focused_seq: Option<i64>,
) -> Option<usize> {
    let seq = focused_seq?;
    let total = rows.len();
    if total == 0 || n_buckets == 0 {
        return None;
    }
    let pos = find_row_pos(timeline, rows, seq)?;
    let entry = rows.get(pos).and_then(|&idx| timeline.get(idx))?;
    let chron_idx = total.saturating_sub(1).saturating_sub(pos);
    Some(bucket_index(entry.created, chron_idx, total, t_min, t_max, n_buckets))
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
    let time_col = p.muted.gamma_multiply(0.85_f32);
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
                teal_ink.gamma_multiply(0.75_f32 + 0.25_f32 * breath),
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
            resp.on_hover_text(format!(
                "{live_count} {} streaming live right now",
                if live_count == 1 { "persona" } else { "personas" }
            ));
        }
        return;
    }

    let buckets = &cache.buckets;
    let n_buckets = buckets.len();
    let focused_seq = match *focus {
        Focus::Event(seq) => Some(seq),
        _ => None,
    };
    let focused_bucket = focused_bucket_index(
        &view.model.timeline,
        &cache.rows,
        cache.t_min,
        cache.t_max,
        n_buckets,
        focused_seq,
    );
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
    let hovered_target = pointer_bucket.and_then(|idx| nearest_non_empty(buckets, idx));

    // Faint bottom calibration line across the trough.
    painter.line_segment(
        [
            Pos2::new(inner.left(), inner.bottom() - 0.5_f32),
            Pos2::new(inner.right(), inner.bottom() - 0.5_f32),
        ],
        Stroke::new(0.5_f32, p.hairline),
    );

    let accent_tick = p.ink_on(p.accent, p.plinth);
    for (i, b) in buckets.iter().enumerate() {
        let slot_left = inner.left() + i as f32 * slot_w;
        let slot_rect = Rect::from_min_max(
            Pos2::new(slot_left, rect.top() + 1.0_f32),
            Pos2::new(slot_left + slot_w, rect.bottom() - 1.0_f32),
        );
        let contains_focused = focused_bucket == Some(i);

        if contains_focused {
            painter.rect_filled(
                slot_rect,
                CornerRadius::same(2),
                p.accent.gamma_multiply(if dark { 0.24_f32 } else { 0.18_f32 }),
            );
        } else if hovered_target == Some(i) {
            painter.rect_filled(
                slot_rect,
                CornerRadius::same(2),
                p.text.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 }),
            );
        }

        if b.count > 0 {
            let frac = b.count as f32 / max_count as f32;
            let bar_h = 3.0_f32 + (inner.height() - 3.5_f32) * frac;
            let x0 = slot_left + (slot_w - bar_w) * 0.5_f32;
            let bar_rect = Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - bar_h),
                Pos2::new(x0 + bar_w, inner.bottom()),
            );
            let raw = b
                .dominant_actor
                .as_deref()
                .map_or(p.accent, |actor| actor_color(view, actor, p));
            let base = p.ink_on(raw, p.plinth);
            let col = if contains_focused || hovered_target == Some(i) {
                base
            } else {
                base.gamma_multiply(if dark { 0.82_f32 } else { 0.88_f32 })
            };
            painter.rect_filled(bar_rect, CornerRadius::same(1), col);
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
        if let Some(latest) = hovered_target
            .and_then(|target_idx| buckets.get(target_idx))
            .and_then(|b| b.latest_idx)
            .and_then(|idx| view.model.timeline.get(idx))
        {
            *focus = Focus::Event(latest.seq);
            *scrub_seq = Some(latest.seq);
        }
    }

    if let Some(b) = hovered_target.and_then(|target_idx| buckets.get(target_idx)) {
        if let Some(latest) = b.latest_idx.and_then(|idx| view.model.timeline.get(idx)) {
            let count_word = if b.count == 1 { "event" } else { "events" };
            let who = view.model.label(&latest.actor);
            let sum = clip(&latest.summary, 68);
            let tone = actor_color(view, &latest.actor, p);
            resp.on_hover_ui(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.label(
                        RichText::new(format!("{} UTC", clock_hms(latest.created)))
                            .monospace()
                            .size(11.0_f32)
                            .color(p.muted),
                    );
                    ui.label(
                        RichText::new(format!("· {} {count_word} · latest:", fmt_count(b.count)))
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    ui.label(
                        RichText::new(who)
                            .size(11.5_f32)
                            .strong()
                            .color(p.ink(tone)),
                    );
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

#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    view: &View,
    e: &Entry,
    row_idx: usize,
    show_work: bool,
    now_unix: i64,
    latest_ts: i64,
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
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            ui.add_space(5.0_f32);

            // HH:MM:SS mono clock for recent events (HH:MM for older historical rows) in a fixed slot.
            let time_str = format_event_time(e.created, now_unix, latest_ts);
            let time_g = WidgetText::from(
                RichText::new(&time_str)
                    .monospace()
                    .size(10.0_f32)
                    .color(p.muted),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let tsz = time_g.size();
            let (tr, _) = ui.allocate_exact_size(vec2(54.0_f32, ROW_HEIGHT), Sense::hover());
            ui.painter()
                .galley(pos2(tr.left(), tr.center().y - tsz.y * 0.5_f32), time_g, p.muted);

            // Colored 6px actor dot + bold Actor (+ optional → Target).
            let raw_actor = actor_color(view, &e.actor, p);
            let ink_actor = p.ink_on(raw_actor, base_bg);
            paint_dot(ui, ink_actor, 6.0_f32);
            ui.label(
                RichText::new(model.label(&e.actor))
                    .size(12.0_f32)
                    .strong()
                    .color(ink_actor),
            );
            if !e.target.is_empty() && e.target != e.actor && e.target != "*" {
                ui.label(
                    RichText::new(format!("→ {}", model.label(&e.target)))
                        .size(11.5_f32)
                        .color(p.muted),
                );
            }

            // Tiny kind pill.
            let (kind_label, kind_tone) = kind_pill(e, p);
            mini_pill(ui, kind_label, kind_tone, p, dark);

            // Work badge ONLY when the workspace has more than one work.
            if show_work && !e.work.is_empty() {
                let work_label = clip(model.work_title(&e.work), 22);
                mini_pill(ui, &work_label, p.accent, p, dark);
            }

            // Crisp truncated summary.
            let summary_color = if selected {
                p.text
            } else if matches!(
                e.kind.as_str(),
                "decision_rejected" | "provider_failure" | "runner_failure"
            ) {
                p.ink_on(CORAL, base_bg)
            } else {
                p.text.lerp_to_gamma(p.muted, 0.35_f32)
            };
            ui.add(
                egui::Label::new(
                    RichText::new(&e.summary)
                        .size(12.0_f32)
                        .color(summary_color),
                )
                .truncate(),
            );
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(entry_hover_tip(view, e));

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

fn kind_pill(e: &Entry, p: theme::Palette) -> (&'static str, Color32) {
    match e.kind.as_str() {
        "decision_rejected" => return ("rejected", CORAL),
        "provider_failure" | "runner_failure" => return ("error", CORAL),
        "delivery_check" => {
            let tone = if e.summary.starts_with("Check failed") {
                CORAL
            } else {
                theme::GREEN
            };
            return ("check", tone);
        }
        _ => {}
    }
    match e.kind_group {
        EntryKind::Dialogue => ("msg", p.accent),
        EntryKind::Delivery => ("delivery", TEAL),
        EntryKind::Tool => ("tool", PURPLE),
        EntryKind::Outcome => ("outcome", theme::GREEN),
        EntryKind::Agreement => ("agree", INDIGO),
        EntryKind::System => ("sys", p.muted),
    }
}

fn mini_pill(ui: &mut egui::Ui, label: &str, tone: Color32, p: theme::Palette, dark: bool) {
    let fill = p
        .panel
        .lerp_to_gamma(tone, if dark { 0.16_f32 } else { 0.11_f32 });
    let ink = p.ink_on(tone, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.6_f32, ink.gamma_multiply(0.32_f32)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(label)
                        .monospace()
                        .size(9.5_f32)
                        .color(ink),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

fn paint_dot(ui: &mut egui::Ui, color: Color32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter * 0.5_f32, color);
}

fn actor_color(view: &View, actor: &str, p: theme::Palette) -> Color32 {
    if actor.is_empty() || matches!(actor, "User" | "user" | "*") {
        p.accent
    } else {
        view.color(actor)
    }
}
