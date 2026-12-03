use super::{
    super::{design, document, source_page, theme},
    classify_bits, format_bits, BitClass, Radix, Trace,
};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};
use std::collections::HashSet;

#[derive(Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Waveform,
    Assignments,
    Signals,
    Source,
}

#[derive(Default)]
pub(in super::super) struct View {
    tab: Tab,
    cursor: usize,
    reference: Option<usize>,
    cursor_tick: Option<u64>,
    ref_tick: Option<u64>,
    radix: Radix,
    search: String,
    pinned: Vec<usize>,
    selected_track: Option<usize>,
    collapsed_scopes: HashSet<String>,
    view_start: f64,
    view_end: f64,
    track_scroll: usize,
    tree_hidden: bool,
    initialized: bool,
    initialized_digest: String,
    page: usize,
}

fn short_value(v: &str, max_chars: usize) -> String {
    let chars: Vec<char> = v.chars().collect();
    if chars.len() > max_chars && max_chars >= 6 {
        let side = (max_chars - 1) / 2;
        let head: String = chars[..side].iter().collect();
        let tail: String = chars[chars.len() - side..].iter().collect();
        format!("{head}…{tail}")
    } else {
        v.into()
    }
}

fn bit_color(p: theme::Palette, bg: Color32, class: BitClass, bus_slot: usize) -> Color32 {
    match class {
        BitClass::Unrecorded => p.muted.gamma_multiply(0.65_f32),
        BitClass::Unknown => p.ink_on(Color32::from_rgb(232, 102, 96), bg),
        BitClass::HighZ => p.ink_on(Color32::from_rgb(232, 178, 72), bg),
        BitClass::Zero => p.ink_on(Color32::from_rgb(84, 176, 152), bg),
        BitClass::One => p.ink_on(Color32::from_rgb(56, 206, 156), bg),
        BitClass::Bus => {
            let hues = [
                Color32::from_rgb(92, 168, 232),
                Color32::from_rgb(154, 134, 224),
                Color32::from_rgb(76, 192, 184),
                Color32::from_rgb(224, 152, 92),
            ];
            p.ink_on(hues[bus_slot % hues.len()], bg)
        }
    }
}

fn nice_tick_step(span: f64, max_ticks: usize) -> f64 {
    let rough = (span / (max_ticks.max(1) as f64)).max(1.0);
    let mag = 10.0_f64.powf(rough.log10().floor());
    let norm = rough / mag;
    let step = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    (step * mag).max(1.0)
}

fn pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::monospace(11.5_f32), color);
    let size = galley.size() + egui::vec2(14.0_f32, 4.0_f32);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 5.0_f32, p.plinth);
        painter.rect_stroke(
            rect,
            5.0_f32,
            Stroke::new(0.75_f32, p.hairline),
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.left() + 7.0_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        );
        painter.galley(text_pos, galley, color);
    }
}

impl View {
    fn sync_trace(&mut self, trace: &Trace) {
        if self.initialized && self.initialized_digest == trace.digest {
            if !trace.records.is_empty() && self.cursor >= trace.records.len() {
                self.cursor = trace.records.len() - 1;
            }
            return;
        }
        self.initialized = true;
        self.initialized_digest = trace.digest.clone();
        self.cursor = 0;
        self.reference = None;
        self.cursor_tick = trace.records.first().map(|r| r.tick);
        self.ref_tick = None;
        self.search.clear();
        self.collapsed_scopes.clear();
        self.track_scroll = 0;
        self.pinned.clear();
        let mut seen = HashSet::new();
        for (i, d) in trace.declarations.iter().enumerate() {
            if !trace.signals[d.signal].records.is_empty() && seen.insert(d.signal) {
                self.pinned.push(i);
                if self.pinned.len() >= 8 {
                    break;
                }
            }
        }
        if self.pinned.is_empty() {
            for (i, d) in trace.declarations.iter().enumerate() {
                if seen.insert(d.signal) {
                    self.pinned.push(i);
                    if self.pinned.len() >= 8 {
                        break;
                    }
                }
            }
        }
        self.selected_track = self.pinned.first().copied();
        self.fit_timeline(trace);
    }

    fn fit_timeline(&mut self, trace: &Trace) {
        let t0 = trace.first_tick() as f64;
        let t1 = trace.last_tick as f64;
        let span = (t1 - t0).max(1.0);
        self.view_start = t0;
        self.view_end = t0 + span * 1.04;
    }

    fn ensure_tick_visible(&mut self, tick: u64, trace: &Trace) {
        let t = tick as f64;
        let span = (self.view_end - self.view_start).max(1.0);
        if t < self.view_start || t > self.view_end {
            let min_t = trace.first_tick() as f64;
            let max_t = (trace.last_tick as f64).max(min_t + 1.0);
            let mut start = t - span * 0.5;
            if start < min_t {
                start = min_t;
            }
            let mut end = start + span;
            if end > max_t + span * 0.05 {
                end = max_t + span * 0.05;
                start = (end - span).max(min_t);
            }
            self.view_start = start;
            self.view_end = end.max(start + 1.0);
        }
    }

    fn active_tick(&self, trace: &Trace) -> u64 {
        self.cursor_tick.unwrap_or_else(|| {
            trace
                .records
                .get(self.cursor)
                .map_or(trace.first_tick(), |r| r.tick)
        })
    }

    fn set_cursor_row(&mut self, trace: &Trace, row: usize) {
        if let Some(r) = trace.records.get(row) {
            self.cursor = row;
            self.cursor_tick = Some(r.tick);
        }
    }

    fn set_cursor_tick(&mut self, trace: &Trace, tick: u64) {
        self.cursor_tick = Some(tick);
        if let Some(row) = trace.record_at_tick(tick) {
            self.cursor = row;
        }
    }

    fn step_edge(&mut self, trace: &Trace, forward: bool) {
        let decl = self
            .selected_track
            .or_else(|| self.pinned.first().copied())
            .or_else(|| {
                trace
                    .records
                    .get(self.cursor)
                    .map(|r| trace.signals[r.signal].primary)
            });
        let Some(decl_idx) = decl else {
            return;
        };
        let sig_idx = trace.declarations[decl_idx].signal;
        let cur_tick = self.active_tick(trace);
        let next = if forward {
            trace.next_edge(sig_idx, cur_tick)
        } else {
            trace.prev_edge(sig_idx, cur_tick)
        };
        if let Some(row) = next {
            let t = trace.records[row].tick;
            self.set_cursor_row(trace, row);
            self.ensure_tick_visible(t, trace);
        }
    }

    pub(in super::super) fn show(&mut self, ui: &mut Ui, trace: &Trace, name: &str) {
        self.sync_trace(trace);
        if ui.available_height() < 320. {
            egui::ScrollArea::vertical()
                .id_salt("vcd-short")
                .show(ui, |ui| {
                    self.body(ui, trace, name);
                });
        } else {
            self.body(ui, trace, name);
        }
    }

    fn body(&mut self, ui: &mut Ui, trace: &Trace, name: &str) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);
        let total = trace.records.len();
        let clock = if trace.scale.is_some() {
            format!("1 tick = {}", trace.time(1))
        } else {
            "No timescale".into()
        };

        // Top studio control bar: Tabs | Radix | Summary pill | Copy timing
        let summary = format!("{} sig · {} edges · {clock}", trace.signals.len(), total);
        let mut copy_timing = false;
        let bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                let pill_w = ui
                    .painter()
                    .layout_no_wrap(summary.clone(), FontId::monospace(11.5_f32), p.muted)
                    .size()
                    .x
                    + 14.0_f32;
                let copy_w = if self.tab != Tab::Source {
                    ui.painter()
                        .layout_no_wrap(
                            "Copy timing".to_owned(),
                            egui::TextStyle::Button.resolve(ui.style()),
                            p.text,
                        )
                        .size()
                        .x
                        + ui.spacing().button_padding.x * 2.0_f32
                        + 12.0_f32
                } else {
                    0.0_f32
                };
                let right_needed = pill_w + copy_w + 16.0_f32;
                let mut wrap_right = false;

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.selectable_value(&mut self.tab, Tab::Waveform, "Waveform");
                    ui.selectable_value(&mut self.tab, Tab::Assignments, "Register");
                    ui.selectable_value(&mut self.tab, Tab::Signals, "Signals");
                    ui.selectable_value(&mut self.tab, Tab::Source, "Source");

                    if self.tab != Tab::Source {
                        ui.separator();
                        for r in [Radix::Bin, Radix::Hex, Radix::Dec] {
                            let active = self.radix == r;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(r.label())
                                            .monospace()
                                            .size(12.0_f32)
                                            .color(if active { p.accent } else { p.text }),
                                    )
                                    .small()
                                    .selected(active),
                                )
                                .on_hover_text("Display multi-bit values in this radix")
                                .clicked()
                            {
                                self.radix = r;
                            }
                        }
                    }

                    if ui.available_size_before_wrap().x >= right_needed {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.tab != Tab::Source
                                && ui
                                    .small_button("Copy timing")
                                    .on_hover_text(
                                        "Copy file name, SHA-256, timescale, cursor state, and Δt reference interval.",
                                    )
                                    .clicked()
                            {
                                copy_timing = true;
                            }
                            pill(ui, &summary, p.muted, p);
                        });
                    } else {
                        wrap_right = true;
                    }
                });

                if wrap_right {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        pill(ui, &summary, p.muted, p);
                        if self.tab != Tab::Source
                            && ui
                                .small_button("Copy timing")
                                .on_hover_text(
                                    "Copy file name, SHA-256, timescale, cursor state, and Δt reference interval.",
                                )
                                .clicked()
                        {
                            copy_timing = true;
                        }
                    });
                }
            });
        if copy_timing {
            let ct = self.active_tick(trace);
            ui.ctx().copy_text(trace.report_with_ticks(
                name,
                self.cursor,
                ct,
                self.reference,
                self.ref_tick,
                self.radix,
            ));
        }
        design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
        ui.add_space(6.0_f32);

        if self.tab == Tab::Source {
            if ui.small_button("Copy source").clicked() {
                ui.ctx().copy_text(trace.source.clone());
            }
            let text = if trace.source.len() > 64 * 1024 {
                source_page(ui, &trace.source, &mut self.page)
            } else {
                &trace.source
            };
            egui::ScrollArea::both()
                .id_salt(("vcd-source", self.page))
                .show(ui, |ui| document::code(ui, text, "vcd"));
            return;
        }

        if total == 0 {
            ui.label(
                "No values recorded. The declarations below do not establish an initial state.",
            );
            self.signals_table(ui, trace);
            return;
        }

        match self.tab {
            Tab::Waveform => self.waveform_view(ui, trace),
            Tab::Assignments => self.register_view(ui, trace, name),
            Tab::Signals => self.signals_view(ui, trace, name),
            Tab::Source => {}
        }
    }

    fn waveform_view(&mut self, ui: &mut Ui, trace: &Trace) {
        let p = theme::palette(ui);
        let cur_tick = self.active_tick(trace);
        let selected_label = self
            .selected_track
            .and_then(|d| trace.declarations.get(d))
            .map(|d| d.leaf.as_str())
            .unwrap_or("signal");

        // Keyboard left/right edge stepping when not typing in search.
        if !ui.ctx().wants_keyboard_input() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                self.step_edge(trace, false);
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
            {
                self.step_edge(trace, true);
            }
        }

        // Waveform controls & Δt measurement banner
        let min_t = trace.first_tick() as f64;
        let max_t = (trace.last_tick as f64).max(min_t + 1.0);
        let full_span = (max_t - min_t).max(1.0);

        ui.horizontal_wrapped(|ui| {
            let tree_lbl = if self.tree_hidden {
                "▸ Signals"
            } else {
                "▾ Signals"
            };
            if ui
                .small_button(tree_lbl)
                .on_hover_text("Toggle signal hierarchy browser")
                .clicked()
            {
                self.tree_hidden = !self.tree_hidden;
            }
            if ui
                .small_button("Fit")
                .on_hover_text("Fit entire trace timeline")
                .clicked()
            {
                self.fit_timeline(trace);
            }
            if ui.small_button("−").on_hover_text("Zoom out timeline").clicked() {
                let mid = (self.view_start + self.view_end) * 0.5;
                let next_span = ((self.view_end - self.view_start) * 1.5).min(full_span * 1.04);
                self.view_start = (mid - next_span * 0.5).max(min_t);
                self.view_end = (self.view_start + next_span).max(self.view_start + 1.0);
            }
            if ui.small_button("+").on_hover_text("Zoom in timeline").clicked() {
                let lo = self.view_start.max(0.0) as u64;
                let hi = self.view_end.ceil().max(self.view_start + 1.0) as u64;
                let mid = cur_tick.clamp(lo, hi.max(lo)) as f64;
                let next_span = ((self.view_end - self.view_start) / 1.5).max(1.0);
                self.view_start = (mid - next_span * 0.5).max(min_t);
                self.view_end = (self.view_start + next_span).max(self.view_start + 1.0);
            }

            ui.separator();

            let active_sig = self
                .selected_track
                .and_then(|d| trace.declarations.get(d))
                .map(|d| d.signal);
            let has_prev = active_sig.is_some_and(|s| trace.prev_edge(s, cur_tick).is_some());
            let has_next = active_sig.is_some_and(|s| trace.next_edge(s, cur_tick).is_some());

            if ui
                .add_enabled(has_prev, egui::Button::new("◀ Prev edge").small())
                .on_hover_text(format!("Jump to previous transition on {selected_label} (←)"))
                .clicked()
            {
                self.step_edge(trace, false);
            }
            if ui
                .add_enabled(has_next, egui::Button::new("Next edge ▶").small())
                .on_hover_text(format!("Jump to next transition on {selected_label} (→)"))
                .clicked()
            {
                self.step_edge(trace, true);
            }

            ui.separator();

            if ui
                .small_button("Set ref")
                .on_hover_text("Pin current cursor as reference marker (or Shift+click on canvas)")
                .clicked()
            {
                self.ref_tick = Some(cur_tick);
                self.reference = Some(self.cursor);
            }
            if self.ref_tick.is_some() && ui.small_button("Clear ref").clicked() {
                self.ref_tick = None;
                self.reference = None;
            }
        });

        // Δt measurement banner
        ui.add_space(4.0_f32);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                let sel_badge = self
                    .selected_track
                    .filter(|&i| i < trace.declarations.len())
                    .map(|sel_idx| {
                        let d = &trace.declarations[sel_idx];
                        let sig = &trace.signals[d.signal];
                        let raw = trace.state_at_tick(d.signal, cur_tick);
                        let fmt = format_bits(&raw, sig.width, self.radix);
                        let col = bit_color(p, p.panel, classify_bits(&raw, sig.width), sel_idx);
                        let text = format!("{} = {}", d.leaf, short_value(&fmt, 22));
                        let w = ui
                            .painter()
                            .layout_no_wrap(text.clone(), FontId::monospace(11.5_f32), col)
                            .size()
                            .x
                            + 14.0_f32;
                        (text, col, w)
                    });
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::caption("Cursor", p.muted));
                    ui.label(
                        RichText::new(trace.time(cur_tick.into()))
                            .monospace()
                            .strong()
                            .color(p.accent),
                    );
                    if let Some(rt) = self.ref_tick {
                        ui.separator();
                        let ref_col = p.ink_on(Color32::from_rgb(86, 178, 240), p.panel);
                        ui.label(design::caption("Ref", p.muted));
                        ui.label(
                            RichText::new(trace.time(rt.into()))
                                .monospace()
                                .color(ref_col),
                        );
                        ui.separator();
                        ui.label(design::caption("Δt", p.muted));
                        let dt_col = p.ink_on(p.amber, p.panel);
                        ui.label(
                            RichText::new(trace.time_delta(rt, cur_tick))
                                .monospace()
                                .strong()
                                .color(dt_col),
                        );
                    } else {
                        ui.separator();
                        ui.small(
                            RichText::new(
                                "Click: cursor · Shift+click: reference · Scroll: zoom · Drag: pan · Double-click: fit",
                            )
                            .color(p.muted),
                        );
                    }
                    if let Some((text, col, badge_w)) = sel_badge {
                        if ui.available_size_before_wrap().x >= badge_w + 12.0_f32 {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    pill(ui, &text, col, p);
                                },
                            );
                        } else {
                            pill(ui, &text, col, p);
                        }
                    }
                });
            });

        ui.add_space(6.0_f32);

        let avail = ui.available_size();
        let total_w = avail.x.max(200.0_f32);
        let show_tree = !self.tree_hidden && total_w >= 460.0_f32;
        let body_h = avail.y.clamp(240.0_f32, 1600.0_f32);
        let tree_w = if show_tree {
            220.0_f32.min((total_w * 0.34_f32).max(175.0_f32))
        } else {
            0.0_f32
        };

        ui.allocate_ui_with_layout(
            egui::vec2(total_w, body_h),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                if show_tree {
                    ui.allocate_ui_with_layout(
                        egui::vec2(tree_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                            egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(7)
                                .inner_margin(6)
                                .show(ui, |ui| {
                                    let inner_w = (tree_w - 14.0_f32).max(100.0_f32);
                                    let inner_h = (body_h - 14.0_f32).max(100.0_f32);
                                    ui.set_min_size(egui::vec2(inner_w, inner_h));
                                    ui.set_max_size(egui::vec2(inner_w, inner_h));
                                    self.signal_tree(ui, trace, cur_tick);
                                });
                        },
                    );
                }

                let canvas_w = ui.available_width().max(180.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(canvas_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        self.waveform_canvas(ui, trace, canvas_w, body_h);
                    },
                );
            },
        );
    }

    fn signal_tree(&mut self, ui: &mut Ui, trace: &Trace, cur_tick: u64) {
        let p = theme::palette(ui);
        ui.horizontal(|ui| {
            let clear_w = if self.search.is_empty() { 4.0_f32 } else { 28.0_f32 };
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Filter signals…")
                    .desired_width((ui.available_width() - clear_w).max(60.0_f32)),
            );
            if !self.search.is_empty()
                && ui.small_button("×").on_hover_text("Clear filter").clicked()
            {
                self.search.clear();
            }
        });

        let pinned_label = format!("{} pinned", self.pinned.len());
        let has_pinned = !self.pinned.is_empty();
        let (_, (clear_clicked, pin_all_clicked)) = egui::Sides::new()
            .height(22.0_f32)
            .spacing(4.0_f32)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    ui.small(RichText::new(&pinned_label).color(p.muted));
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    let clear = has_pinned && ui.small_button("Clear").clicked();
                    let pin_all = ui
                        .small_button("Pin all")
                        .on_hover_text("Pin up to 48 matching signals")
                        .clicked();
                    (clear, pin_all)
                },
            );
        if clear_clicked {
            self.pinned.clear();
            self.selected_track = None;
            self.track_scroll = 0;
        } else if pin_all_clicked {
            let q = self.search.trim().to_ascii_lowercase();
            for (i, d) in trace.declarations.iter().enumerate() {
                if self.pinned.len() >= 48 {
                    break;
                }
                let matches = q.is_empty()
                    || d.path.to_ascii_lowercase().contains(&q)
                    || trace.signals[d.signal].code.to_ascii_lowercase().contains(&q);
                if matches && !self.pinned.contains(&i) {
                    self.pinned.push(i);
                }
            }
            if self.selected_track.is_none() {
                self.selected_track = self.pinned.first().copied();
            }
        }
        ui.separator();

        // Group declarations by $scope preserving file declaration order.
        let query = self.search.trim().to_ascii_lowercase();
        let mut scope_order: Vec<&str> = Vec::new();
        let mut by_scope: std::collections::HashMap<&str, Vec<usize>> =
            std::collections::HashMap::new();
        for (i, d) in trace.declarations.iter().enumerate() {
            if !query.is_empty()
                && !d.path.to_ascii_lowercase().contains(&query)
                && !trace.signals[d.signal]
                    .code
                    .to_ascii_lowercase()
                    .contains(&query)
            {
                continue;
            }
            let key = d.scope.as_str();
            if !by_scope.contains_key(key) {
                scope_order.push(key);
            }
            by_scope.entry(key).or_default().push(i);
        }

        let pinned_set: HashSet<usize> = self.pinned.iter().copied().collect();
        let tree_scroll_h = ui.available_height().max(40.0_f32);
        egui::ScrollArea::vertical()
            .id_salt("vcd-scope-tree")
            .max_height(tree_scroll_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0_f32;
                if scope_order.is_empty() {
                    ui.weak("No matching signals.");
                    return;
                }
                for scope in scope_order {
                    let decls = &by_scope[scope];
                    let display_scope = if scope.is_empty() { "$root" } else { scope };
                    let collapsed = query.is_empty() && self.collapsed_scopes.contains(scope);
                    let count_str = format!("{}", decls.len());
                    let (toggle_clicked, pin_scope_clicked) = egui::Sides::new()
                        .height(20.0_f32)
                        .spacing(4.0_f32)
                        .shrink_left()
                        .truncate()
                        .show(
                            ui,
                            |ui| {
                                let arrow = if collapsed { "▸" } else { "▾" };
                                let btn = egui::Button::new(
                                    RichText::new(format!("{arrow} {display_scope}"))
                                        .size(12.0_f32)
                                        .strong()
                                        .color(p.text),
                                )
                                .frame(false)
                                .truncate();
                                ui.add(btn).on_hover_text(display_scope).clicked()
                            },
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                let clicked = ui
                                    .small_button("+")
                                    .on_hover_text("Pin all signals in this scope")
                                    .clicked();
                                ui.small(RichText::new(&count_str).color(p.muted));
                                clicked
                            },
                        );
                    if toggle_clicked {
                        if self.collapsed_scopes.contains(scope) {
                            self.collapsed_scopes.remove(scope);
                        } else {
                            self.collapsed_scopes.insert(scope.to_owned());
                        }
                    }
                    if pin_scope_clicked {
                        for &idx in decls {
                            if !self.pinned.contains(&idx) && self.pinned.len() < 64 {
                                self.pinned.push(idx);
                            }
                        }
                        if self.selected_track.is_none() {
                            self.selected_track = self.pinned.first().copied();
                        }
                    }

                    if collapsed {
                        continue;
                    }
                    let indent = if scope.is_empty() {
                        4.0_f32
                    } else {
                        ((scope.split('.').count().min(4)) as f32) * 6.0_f32
                    };
                    for &decl_idx in decls {
                        let d = &trace.declarations[decl_idx];
                        let sig = &trace.signals[d.signal];
                        let is_pinned = pinned_set.contains(&decl_idx);
                        let is_selected = self.selected_track == Some(decl_idx);
                        let raw = trace.state_at_tick(d.signal, cur_tick);
                        let formatted = format_bits(&raw, sig.width, self.radix);
                        let v_col = bit_color(p, p.panel, classify_bits(&raw, sig.width), decl_idx);
                        let label = if sig.width > 1 {
                            format!("{} [{}b]", d.leaf, sig.width)
                        } else {
                            d.leaf.clone()
                        };
                        let hover_tip = format!(
                            "{} · {} ({} bit{})\nValue: {} (bin: {raw})",
                            d.path,
                            d.kind,
                            sig.width,
                            if sig.width == 1 { "" } else { "s" },
                            formatted
                        );
                        let short_val = short_value(&formatted, 9);

                        let ((pin_clicked, row_clicked), _) = egui::Sides::new()
                            .height(20.0_f32)
                            .spacing(4.0_f32)
                            .shrink_left()
                            .truncate()
                            .show(
                                ui,
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                                    ui.add_space(indent);
                                    let pin_glyph = if is_pinned { "●" } else { "○" };
                                    let pin_col = if is_pinned { p.accent } else { p.muted };
                                    let pin_hit = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(pin_glyph)
                                                    .size(11.0_f32)
                                                    .color(pin_col),
                                            )
                                            .frame(false)
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                        )
                                        .on_hover_text(if is_pinned {
                                            "Unpin from waveform"
                                        } else {
                                            "Pin to waveform"
                                        })
                                        .clicked();
                                    let row_hit = ui
                                        .add(
                                            egui::Button::selectable(
                                                is_selected,
                                                RichText::new(&label).monospace().size(11.5_f32),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&hover_tip)
                                        .clicked();
                                    (pin_hit, row_hit)
                                },
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&short_val)
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(v_col),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend)
                                        .selectable(false),
                                    );
                                },
                            );
                        if pin_clicked {
                            if is_pinned {
                                self.pinned.retain(|&x| x != decl_idx);
                                if self.selected_track == Some(decl_idx) {
                                    self.selected_track = self.pinned.first().copied();
                                }
                            } else {
                                self.pinned.push(decl_idx);
                                self.selected_track = Some(decl_idx);
                            }
                        } else if row_clicked {
                            if !is_pinned {
                                self.pinned.push(decl_idx);
                            }
                            self.selected_track = Some(decl_idx);
                        }
                    }
                    ui.add_space(3.0_f32);
                }
            });
    }

    fn waveform_canvas(
        &mut self,
        ui: &mut Ui,
        trace: &Trace,
        width: f32,
        height: f32,
    ) {
        let p = theme::palette(ui);
        let (outer, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let bg = p.canvas;
        ui.painter().rect_filled(outer, 7.0_f32, bg);

        if self.pinned.is_empty() {
            ui.painter().text(
                outer.center(),
                egui::Align2::CENTER_CENTER,
                "Pin signals from the left tree to inspect digital waveforms.",
                FontId::proportional(theme::BODY_TEXT),
                p.muted,
            );
            ui.painter().rect_stroke(
                outer,
                7.0_f32,
                Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
            return;
        }

        let ruler_h = 30.0_f32;
        let label_w = (outer.width() * 0.28_f32).clamp(115.0_f32, 185.0_f32);
        let row_h = 36.0_f32;

        let ruler_rect = Rect::from_min_max(
            outer.min,
            egui::pos2(outer.max.x, (outer.min.y + ruler_h).min(outer.max.y)),
        );
        let tracks_rect = Rect::from_min_max(
            egui::pos2(outer.min.x, ruler_rect.max.y),
            outer.max,
        );
        let gutter_rect = Rect::from_min_max(
            tracks_rect.min,
            egui::pos2((tracks_rect.min.x + label_w).min(tracks_rect.max.x), tracks_rect.max.y),
        );
        let plot_rect = Rect::from_min_max(
            egui::pos2(gutter_rect.max.x, tracks_rect.min.y),
            tracks_rect.max,
        );
        let ruler_plot_rect = Rect::from_min_max(
            egui::pos2(gutter_rect.max.x, ruler_rect.min.y),
            egui::pos2(outer.max.x, ruler_rect.max.y),
        );

        let visible_rows = ((tracks_rect.height() / row_h).floor() as usize).max(1);
        let max_scroll = self.pinned.len().saturating_sub(visible_rows);
        if self.track_scroll > max_scroll {
            self.track_scroll = max_scroll;
        }

        // Interaction on left track gutter (vertical scroll + click to select / unpin).
        let gutter_resp = ui.interact(
            gutter_rect,
            ui.id().with("vcd-gutter"),
            egui::Sense::click(),
        );
        if gutter_resp.hovered() {
            let sy = ui.input(|i| i.smooth_scroll_delta.y);
            if sy.abs() > 2.0_f32 {
                if sy < 0.0_f32 {
                    self.track_scroll = (self.track_scroll + 1).min(max_scroll);
                } else {
                    self.track_scroll = self.track_scroll.saturating_sub(1);
                }
            }
        }

        // Interaction on right waveform plot (zoom/pan/click cursor/Shift+click ref/double-click fit).
        let plot_interaction_rect = Rect::from_min_max(ruler_plot_rect.min, plot_rect.max);
        let plot_resp = ui.interact(
            plot_interaction_rect,
            ui.id().with("vcd-plot"),
            egui::Sense::click_and_drag(),
        );

        let min_t = trace.first_tick() as f64;
        let max_t = (trace.last_tick as f64).max(min_t + 1.0);
        let full_span = (max_t - min_t).max(1.0);
        if !(self.view_end > self.view_start && self.view_start.is_finite() && self.view_end.is_finite())
        {
            self.fit_timeline(trace);
        }
        let span = (self.view_end - self.view_start).max(1.0);
        let plot_w = plot_rect.width().max(1.0_f32) as f64;

        if plot_resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta);
            if scroll.y.abs() > 0.01_f32 {
                let zoom = (-f64::from(scroll.y) * 0.003).exp();
                let next_span = (span * zoom).clamp(1.0, full_span * 1.08);
                let frac = plot_resp
                    .hover_pos()
                    .map(|pos| ((pos.x - plot_rect.left()) as f64 / plot_w).clamp(0.0, 1.0))
                    .unwrap_or(0.5);
                let anchor_t = self.view_start + frac * span;
                let mut next_start = anchor_t - frac * next_span;
                let max_start = (max_t + full_span * 0.04 - next_span).max(min_t);
                next_start = next_start.clamp(min_t, max_start);
                self.view_start = next_start;
                self.view_end = (next_start + next_span).max(next_start + 1.0);
            }
        }
        if plot_resp.dragged() {
            let delta = ui.input(|i| i.pointer.delta());
            if delta.x.abs() > 0.01_f32 {
                let dt = -(delta.x as f64 / plot_w) * span;
                let cur_span = (self.view_end - self.view_start).max(1.0);
                let max_start = (max_t + full_span * 0.04 - cur_span).max(min_t);
                let next_start = (self.view_start + dt).clamp(min_t, max_start);
                self.view_start = next_start;
                self.view_end = next_start + cur_span;
            }
        }
        if plot_resp.double_clicked() {
            self.fit_timeline(trace);
        }

        let view_start = self.view_start;
        let span = (self.view_end - view_start).max(1.0);
        let tick_to_x = |t: f64| -> f32 {
            plot_rect.left() + (((t - view_start) / span) * plot_w) as f32
        };
        let x_to_tick = |x: f32| -> u64 {
            let frac = ((x - plot_rect.left()) as f64 / plot_w).clamp(0.0, 1.0);
            let t = (view_start + frac * span).round();
            t.clamp(min_t, max_t) as u64
        };

        if plot_resp.clicked() {
            if let Some(pos) = plot_resp.interact_pointer_pos() {
                let clicked_tick = x_to_tick(pos.x);
                if ui.input(|i| i.modifiers.shift) {
                    self.ref_tick = Some(clicked_tick);
                    self.reference = trace.record_at_tick(clicked_tick);
                } else {
                    self.set_cursor_tick(trace, clicked_tick);
                }
                // Also select the clicked track row if inside tracks_rect.
                if pos.y >= tracks_rect.top() && pos.y <= tracks_rect.bottom() {
                    let rel = ((pos.y - tracks_rect.top()) / row_h) as usize;
                    if let Some(&decl_idx) = self.pinned.get(self.track_scroll + rel) {
                        self.selected_track = Some(decl_idx);
                    }
                }
            }
        }

        // Handle clicks inside left gutter (select track or click right-edge '×' to unpin).
        let mut unpin_target: Option<usize> = None;
        if gutter_resp.clicked() {
            if let Some(pos) = gutter_resp.interact_pointer_pos() {
                let rel = ((pos.y - tracks_rect.top()) / row_h) as usize;
                let list_idx = self.track_scroll + rel;
                if let Some(&decl_idx) = self.pinned.get(list_idx) {
                    if pos.x >= gutter_rect.right() - 20.0_f32 {
                        unpin_target = Some(decl_idx);
                    } else {
                        self.selected_track = Some(decl_idx);
                    }
                }
            }
        }

        // Paint ruler background & corner header.
        let painter = ui.painter().with_clip_rect(outer);
        painter.rect_filled(ruler_rect, 0.0_f32, p.header);
        painter.hline(outer.x_range(), ruler_rect.bottom(), Stroke::new(1.0_f32, p.border));
        painter.vline(gutter_rect.right(), outer.y_range(), Stroke::new(1.0_f32, p.border));
        painter.text(
            egui::pos2(ruler_rect.left() + 8.0_f32, ruler_rect.center().y),
            egui::Align2::LEFT_CENTER,
            "SIGNAL / VALUE",
            FontId::monospace(10.5_f32),
            p.muted,
        );

        // Compute nice time-axis ruler ticks.
        let max_ticks = ((plot_rect.width() / 92.0_f32).floor() as usize).clamp(2, 16);
        let step = nice_tick_step(span, max_ticks);
        let first_grid = (self.view_start / step).ceil() * step;
        let plot_clip = ui.painter().with_clip_rect(plot_interaction_rect);
        let grid_stroke = Stroke::new(1.0_f32, p.hairline.gamma_multiply(0.75_f32));
        let mut tick_val = first_grid;
        let mut guard = 0;
        while tick_val <= self.view_end && guard < 64 {
            let x = tick_to_x(tick_val);
            if x >= plot_rect.left() - 1.0_f32 && x <= plot_rect.right() + 1.0_f32 {
                plot_clip.line_segment(
                    [egui::pos2(x, ruler_rect.bottom() - 6.0_f32), egui::pos2(x, ruler_rect.bottom())],
                    Stroke::new(1.0_f32, p.muted),
                );
                plot_clip.line_segment(
                    [egui::pos2(x, tracks_rect.top()), egui::pos2(x, tracks_rect.bottom())],
                    grid_stroke,
                );
                let label = trace.time(tick_val.round() as i128);
                plot_clip.text(
                    egui::pos2(x + 3.0_f32, ruler_rect.bottom() - 8.5_f32),
                    egui::Align2::LEFT_CENTER,
                    label,
                    FontId::monospace(10.5_f32),
                    p.muted,
                );
            }
            tick_val += step;
            guard += 1;
        }

        // Paint Δt span highlight in ruler if reference cursor is set.
        let latest_tick = self.active_tick(trace);
        if let Some(rt) = self.ref_tick {
            let x_a = tick_to_x(rt as f64);
            let x_b = tick_to_x(latest_tick as f64);
            let lo = x_a.min(x_b).clamp(plot_rect.left(), plot_rect.right());
            let hi = x_a.max(x_b).clamp(plot_rect.left(), plot_rect.right());
            if hi > lo + 1.0_f32 {
                let band = Rect::from_min_max(
                    egui::pos2(lo, ruler_rect.top() + 2.0_f32),
                    egui::pos2(hi, ruler_rect.bottom() - 2.0_f32),
                );
                plot_clip.rect_filled(band, 2.0_f32, p.accent.gamma_multiply(0.16_f32));
                if hi - lo > 52.0_f32 {
                    plot_clip.text(
                        band.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Δt {}", trace.time_delta(rt, latest_tick)),
                        FontId::monospace(10.5_f32),
                        p.accent,
                    );
                }
            }
        }

        // Paint visible tracks.
        let end_idx = (self.track_scroll + visible_rows + 1).min(self.pinned.len());
        let gutter_clip = ui.painter().with_clip_rect(gutter_rect);
        let wave_clip = ui.painter().with_clip_rect(plot_rect);

        for (slot, &decl_idx) in self.pinned[self.track_scroll..end_idx].iter().enumerate() {
            let row_top = tracks_rect.top() + slot as f32 * row_h;
            let row_bot = (row_top + row_h).min(tracks_rect.bottom());
            if row_top >= tracks_rect.bottom() {
                break;
            }
            let d = &trace.declarations[decl_idx];
            let sig = &trace.signals[d.signal];
            let is_selected = self.selected_track == Some(decl_idx);
            let row_bg = if is_selected {
                p.selection.gamma_multiply(0.32_f32)
            } else if (self.track_scroll + slot) % 2 == 1 {
                p.field
            } else {
                p.panel
            };

            let full_row = Rect::from_min_max(
                egui::pos2(outer.left(), row_top),
                egui::pos2(outer.right(), row_bot),
            );
            painter.rect_filled(full_row, 0.0_f32, row_bg);
            painter.hline(
                outer.x_range(),
                row_bot,
                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.7_f32)),
            );

            // Gutter: track leaf name, width, live value at cursor, unpin button.
            if is_selected {
                gutter_clip.rect_filled(
                    Rect::from_min_max(
                        egui::pos2(gutter_rect.left(), row_top),
                        egui::pos2(gutter_rect.left() + 3.0_f32, row_bot),
                    ),
                    0.0_f32,
                    p.accent,
                );
            }
            let title = if sig.width > 1 {
                format!("{} [{}b]", d.leaf, sig.width)
            } else {
                d.leaf.clone()
            };
            let title_max = ((gutter_rect.width() - 28.0_f32) / 6.8_f32).max(6.0_f32) as usize;
            gutter_clip.text(
                egui::pos2(gutter_rect.left() + 8.0_f32, row_top + 11.0_f32),
                egui::Align2::LEFT_CENTER,
                short_value(&title, title_max),
                FontId::monospace(11.5_f32),
                if is_selected { p.accent } else { p.text },
            );

            let raw_at_cur = trace.state_at_tick(d.signal, latest_tick);
            let fmt_at_cur = format_bits(&raw_at_cur, sig.width, self.radix);
            let val_col = bit_color(p, row_bg, classify_bits(&raw_at_cur, sig.width), decl_idx);
            gutter_clip.text(
                egui::pos2(gutter_rect.left() + 8.0_f32, row_top + 25.0_f32),
                egui::Align2::LEFT_CENTER,
                short_value(&fmt_at_cur, title_max),
                FontId::monospace(10.5_f32),
                val_col,
            );
            gutter_clip.text(
                egui::pos2(gutter_rect.right() - 10.0_f32, row_top + row_h * 0.5_f32),
                egui::Align2::CENTER_CENTER,
                "×",
                FontId::proportional(12.0_f32),
                p.muted.gamma_multiply(0.75_f32),
            );

            // Waveform rendering for this signal across [view_start, view_end].
            let y_hi = row_top + 6.0_f32;
            let y_lo = row_top + row_h - 6.0_f32;
            let y_mid = (y_hi + y_lo) * 0.5_f32;
            let sig_rows = &sig.records;
            if sig_rows.is_empty() {
                wave_clip.line_segment(
                    [egui::pos2(plot_rect.left(), y_mid), egui::pos2(plot_rect.right(), y_mid)],
                    Stroke::new(1.0_f32, p.muted.gamma_multiply(0.35_f32)),
                );
                continue;
            }

            let start_pos = sig_rows
                .partition_point(|&r| (trace.records[r].tick as f64) <= self.view_start)
                .saturating_sub(1);
            let mut idx = start_pos;
            let mut prev_level_y: Option<f32> = None;

            while idx < sig_rows.len() {
                let rec_idx = sig_rows[idx];
                let t0 = trace.records[rec_idx].tick as f64;
                if t0 > self.view_end {
                    break;
                }
                // Coalesce ultra-dense transitions (< 1.5px apart) to keep frame rate silky.
                let x0_raw = tick_to_x(t0);
                let mut next_idx = idx + 1;
                let mut coalesced = false;
                while next_idx < sig_rows.len() {
                    let tn = trace.records[sig_rows[next_idx]].tick as f64;
                    let xn = tick_to_x(tn);
                    if xn - x0_raw < 1.5_f32 && tn <= self.view_end {
                        coalesced = true;
                        next_idx += 1;
                    } else {
                        break;
                    }
                }
                if coalesced {
                    let end_t = if next_idx < sig_rows.len() {
                        trace.records[sig_rows[next_idx]].tick as f64
                    } else {
                        self.view_end
                    };
                    let x0 = x0_raw.clamp(plot_rect.left(), plot_rect.right());
                    let x1 = tick_to_x(end_t).clamp(plot_rect.left(), plot_rect.right());
                    let band = Rect::from_min_max(
                        egui::pos2(x0, y_hi),
                        egui::pos2(x1.max(x0 + 1.5_f32), y_lo),
                    );
                    let dense_col = if sig.width == 1 {
                        bit_color(p, row_bg, BitClass::One, decl_idx)
                    } else {
                        bit_color(p, row_bg, BitClass::Bus, decl_idx)
                    };
                    wave_clip.rect_filled(band, 0.0_f32, dense_col.gamma_multiply(0.35_f32));
                    wave_clip.rect_stroke(
                        band,
                        0.0_f32,
                        Stroke::new(1.0_f32, dense_col.gamma_multiply(0.8_f32)),
                        egui::StrokeKind::Inside,
                    );
                    prev_level_y = None;
                    idx = next_idx;
                    continue;
                }

                let t1 = if idx + 1 < sig_rows.len() {
                    trace.records[sig_rows[idx + 1]].tick as f64
                } else {
                    max_t.max(self.view_end)
                };
                let x0 = x0_raw.clamp(plot_rect.left(), plot_rect.right());
                let x1 = tick_to_x(t1).clamp(plot_rect.left(), plot_rect.right());
                if x1 <= plot_rect.left() || x0 >= plot_rect.right() {
                    idx += 1;
                    continue;
                }

                let bits = trace.value(rec_idx);
                let class = classify_bits(&bits, sig.width);
                let col = bit_color(p, row_bg, class, decl_idx);

                if sig.width == 1 {
                    match class {
                        BitClass::Unknown => {
                            let seg = Rect::from_min_max(egui::pos2(x0, y_hi), egui::pos2(x1, y_lo));
                            wave_clip.rect_filled(seg, 0.0_f32, col.gamma_multiply(0.22_f32));
                            wave_clip.line_segment(
                                [egui::pos2(x0, y_hi), egui::pos2(x1, y_hi)],
                                Stroke::new(1.4_f32, col),
                            );
                            wave_clip.line_segment(
                                [egui::pos2(x0, y_lo), egui::pos2(x1, y_lo)],
                                Stroke::new(1.4_f32, col),
                            );
                            if x1 - x0 > 14.0_f32 {
                                wave_clip.text(
                                    seg.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "X",
                                    FontId::monospace(10.5_f32),
                                    col,
                                );
                            }
                            prev_level_y = None;
                        }
                        BitClass::HighZ => {
                            let seg = Rect::from_min_max(egui::pos2(x0, y_hi), egui::pos2(x1, y_lo));
                            wave_clip.rect_filled(seg, 0.0_f32, col.gamma_multiply(0.14_f32));
                            wave_clip.line_segment(
                                [egui::pos2(x0, y_mid), egui::pos2(x1, y_mid)],
                                Stroke::new(1.6_f32, col),
                            );
                            if x1 - x0 > 14.0_f32 {
                                wave_clip.text(
                                    egui::pos2((x0 + x1) * 0.5_f32, y_hi + 6.0_f32),
                                    egui::Align2::CENTER_CENTER,
                                    "Z",
                                    FontId::monospace(9.5_f32),
                                    col,
                                );
                            }
                            prev_level_y = Some(y_mid);
                        }
                        _ => {
                            let is_high = class == BitClass::One;
                            let y = if is_high { y_hi } else { y_lo };
                            if is_high && x1 > x0 {
                                wave_clip.rect_filled(
                                    Rect::from_min_max(egui::pos2(x0, y_hi), egui::pos2(x1, y_lo)),
                                    0.0_f32,
                                    col.gamma_multiply(0.10_f32),
                                );
                            }
                            if let Some(py) = prev_level_y {
                                if (py - y).abs() > 0.5_f32 && x0_raw >= plot_rect.left() {
                                    wave_clip.line_segment(
                                        [egui::pos2(x0, py), egui::pos2(x0, y)],
                                        Stroke::new(1.6_f32, col),
                                    );
                                }
                            }
                            wave_clip.line_segment(
                                [egui::pos2(x0, y), egui::pos2(x1, y)],
                                Stroke::new(1.7_f32, col),
                            );
                            prev_level_y = Some(y);
                        }
                    }
                } else {
                    // Multi-bit bus hexagonal lozenge
                    let seg_w = x1 - x0;
                    let fill_alpha = match class {
                        BitClass::Unknown => 0.24_f32,
                        BitClass::HighZ => 0.18_f32,
                        _ => 0.12_f32,
                    };
                    if seg_w >= 4.0_f32 {
                        let bevel = (seg_w * 0.22_f32).min(5.0_f32).max(1.5_f32);
                        let pts = vec![
                            egui::pos2(x0, y_mid),
                            egui::pos2(x0 + bevel, y_hi),
                            egui::pos2(x1 - bevel, y_hi),
                            egui::pos2(x1, y_mid),
                            egui::pos2(x1 - bevel, y_lo),
                            egui::pos2(x0 + bevel, y_lo),
                        ];
                        wave_clip.add(egui::Shape::convex_polygon(
                            pts,
                            col.gamma_multiply(fill_alpha),
                            Stroke::new(1.3_f32, col),
                        ));
                        let inner_w = seg_w - bevel * 2.0_f32 - 4.0_f32;
                        if inner_w > 18.0_f32 {
                            let label = format_bits(&bits, sig.width, self.radix);
                            let max_chars = ((inner_w / 6.8_f32).floor() as usize).max(2);
                            let shown = if label.len() > max_chars {
                                if max_chars >= 4 {
                                    format!("{}…", &label[..max_chars - 1])
                                } else {
                                    "…".into()
                                }
                            } else {
                                label
                            };
                            let text_clip = Rect::from_min_max(
                                egui::pos2(x0 + bevel + 2.0_f32, y_hi),
                                egui::pos2(x1 - bevel - 2.0_f32, y_lo),
                            );
                            wave_clip.with_clip_rect(text_clip).text(
                                egui::pos2((x0 + x1) * 0.5_f32, y_mid),
                                egui::Align2::CENTER_CENTER,
                                shown,
                                FontId::monospace(10.5_f32),
                                col,
                            );
                        }
                    } else if seg_w > 0.0_f32 {
                        wave_clip.rect_filled(
                            Rect::from_min_max(egui::pos2(x0, y_hi), egui::pos2(x1.max(x0 + 1.0_f32), y_lo)),
                            0.0_f32,
                            col.gamma_multiply(0.45_f32),
                        );
                    }
                }
                idx += 1;
            }
        }

        // Slim vertical track scrollbar indicator if there are more pinned tracks than fit.
        if self.pinned.len() > visible_rows {
            let track_bar_x = gutter_rect.right() - 2.5_f32;
            let ratio = visible_rows as f32 / self.pinned.len() as f32;
            let thumb_h = (tracks_rect.height() * ratio).max(18.0_f32);
            let frac = self.track_scroll as f32 / max_scroll.max(1) as f32;
            let thumb_y = tracks_rect.top() + frac * (tracks_rect.height() - thumb_h);
            painter.line_segment(
                [
                    egui::pos2(track_bar_x, thumb_y),
                    egui::pos2(track_bar_x, thumb_y + thumb_h),
                ],
                Stroke::new(3.0_f32, p.muted.gamma_multiply(0.5_f32)),
            );
        }

        // Hover crosshair & live tooltip.
        if let Some(hpos) = plot_resp.hover_pos() {
            if hpos.x >= plot_rect.left() && hpos.x <= plot_rect.right() {
                plot_clip.line_segment(
                    [egui::pos2(hpos.x, ruler_rect.top()), egui::pos2(hpos.x, plot_rect.bottom())],
                    Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45_f32)),
                );
                let htick = x_to_tick(hpos.x);
                let mut tip = format!("Time: {}", trace.time(htick.into()));
                if hpos.y >= tracks_rect.top() && hpos.y <= tracks_rect.bottom() {
                    let rel = ((hpos.y - tracks_rect.top()) / row_h) as usize;
                    if let Some(&decl_idx) = self.pinned.get(self.track_scroll + rel) {
                        let d = &trace.declarations[decl_idx];
                        let sig = &trace.signals[d.signal];
                        let raw = trace.state_at_tick(d.signal, htick);
                        let fmt = format_bits(&raw, sig.width, self.radix);
                        tip.push_str(&format!("\n{} = {fmt}", d.path));
                        if sig.width > 1 && self.radix != Radix::Bin {
                            tip.push_str(&format!("\nbin: {raw}"));
                        }
                    }
                }
                plot_resp.on_hover_text(tip);
            }
        }

        // Reference cursor (vertical line + 'R' flag).
        if let Some(rt) = self.ref_tick {
            let rx = tick_to_x(rt as f64);
            if rx >= plot_rect.left() && rx <= plot_rect.right() {
                let ref_col = p.ink_on(Color32::from_rgb(86, 178, 240), bg);
                plot_clip.line_segment(
                    [egui::pos2(rx, ruler_rect.top()), egui::pos2(rx, plot_rect.bottom())],
                    Stroke::new(1.4_f32, ref_col),
                );
                let flag_x = (rx - 7.0_f32).clamp(
                    plot_rect.left() + 1.0_f32,
                    (plot_rect.right() - 15.0_f32).max(plot_rect.left() + 1.0_f32),
                );
                let flag = Rect::from_min_size(
                    egui::pos2(flag_x, ruler_rect.top() + 1.0_f32),
                    egui::vec2(14.0_f32, 12.0_f32),
                );
                plot_clip.rect_filled(flag, 3.0_f32, ref_col);
                plot_clip.text(
                    flag.center(),
                    egui::Align2::CENTER_CENTER,
                    "R",
                    FontId::monospace(9.5_f32),
                    p.canvas,
                );
            }
        }

        // Primary cursor (vertical accent line + 'C' flag).
        let cx = tick_to_x(latest_tick as f64);
        if cx >= plot_rect.left() && cx <= plot_rect.right() {
            plot_clip.line_segment(
                [egui::pos2(cx, ruler_rect.top()), egui::pos2(cx, plot_rect.bottom())],
                Stroke::new(1.7_f32, p.accent),
            );
            let flag_x = (cx - 7.0_f32).clamp(
                plot_rect.left() + 1.0_f32,
                (plot_rect.right() - 15.0_f32).max(plot_rect.left() + 1.0_f32),
            );
            let flag = Rect::from_min_size(
                egui::pos2(flag_x, ruler_rect.top() + 1.0_f32),
                egui::vec2(14.0_f32, 12.0_f32),
            );
            plot_clip.rect_filled(flag, 3.0_f32, p.accent);
            plot_clip.text(
                flag.center(),
                egui::Align2::CENTER_CENTER,
                "C",
                FontId::monospace(9.5_f32),
                p.canvas,
            );
        }

        painter.rect_stroke(
            outer,
            7.0_f32,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );

        if let Some(target) = unpin_target {
            self.pinned.retain(|&x| x != target);
            if self.selected_track == Some(target) {
                self.selected_track = self.pinned.first().copied();
            }
        }
    }

    fn cursor_summary_card(&mut self, ui: &mut Ui, trace: &Trace, name: &str) {
        let p = theme::palette(ui);
        let total = trace.records.len();
        let initial = self.cursor;
        if !ui.ctx().wants_keyboard_input() && total > 0 {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                let next = self.cursor.saturating_sub(1);
                self.set_cursor_row(trace, next);
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                let next = (self.cursor + 1).min(total - 1);
                self.set_cursor_row(trace, next);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.cursor > 0, egui::Button::new("Previous").small())
                .clicked()
            {
                let next = self.cursor - 1;
                self.set_cursor_row(trace, next);
            }
            ui.label("Record");
            let mut n = self.cursor + 1;
            if ui
                .add(egui::DragValue::new(&mut n).range(1..=total))
                .changed()
            {
                self.set_cursor_row(trace, n - 1);
            }
            ui.weak(format!("of {total}"));
            if ui
                .add_enabled(self.cursor + 1 < total, egui::Button::new("Next").small())
                .clicked()
            {
                let next = self.cursor + 1;
                self.set_cursor_row(trace, next);
            }
            ui.separator();
            if ui
                .small_button("Set reference")
                .on_hover_text("Pin this record’s time, then select another record to compare.")
                .clicked()
            {
                self.reference = Some(self.cursor);
                self.ref_tick = Some(trace.records[self.cursor].tick);
            }
            if self.reference.is_some() && ui.small_button("Clear reference").clicked() {
                self.reference = None;
                self.ref_tick = None;
            }
            if ui.available_size_before_wrap().x >= 96.0_f32 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(RichText::new("↑/↓ navigate").color(p.muted));
                });
            } else {
                ui.small(RichText::new("↑/↓ navigate").color(p.muted));
            }
        });

        let r = &trace.records[self.cursor];
        let sig = &trace.signals[r.signal];
        let prev_raw = trace.state(r.signal, self.cursor);
        let next_raw = trace.value(self.cursor);
        let prev_fmt = format_bits(&prev_raw, sig.width, self.radix);
        let next_fmt = format_bits(&next_raw, sig.width, self.radix);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(10)
            .corner_radius(7)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let mut copy_card_timing = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::caption("Cursor", p.muted));
                    ui.label(design::display(&trace.time(r.tick.into()), 22.0_f32));
                    ui.label(RichText::new(format!("#{}", self.cursor + 1)).color(p.muted));
                    if ui.available_size_before_wrap().x >= 104.0_f32 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Copy timing")
                                .on_hover_text(
                                    "Copy file name, SHA-256, time basis, selected assignment and reference interval.",
                                )
                                .clicked()
                            {
                                copy_card_timing = true;
                            }
                        });
                    } else if ui
                        .small_button("Copy timing")
                        .on_hover_text(
                            "Copy file name, SHA-256, time basis, selected assignment and reference interval.",
                        )
                        .clicked()
                    {
                        copy_card_timing = true;
                    }
                });
                if copy_card_timing {
                    ui.ctx().copy_text(trace.report_with_ticks(
                        name,
                        self.cursor,
                        r.tick,
                        self.reference,
                        self.ref_tick,
                        self.radix,
                    ));
                }
                let transition = format!(
                    "{} [{}]  ·  {prev_fmt} → {next_fmt}",
                    trace.declarations[sig.primary].path, sig.code
                );
                let full_tip = format!(
                    "{}\nBinary: {prev_raw} → {next_raw}\nHex: {} → {}\nDec: {} → {}",
                    trace.declarations[sig.primary].path,
                    format_bits(&prev_raw, sig.width, Radix::Hex),
                    format_bits(&next_raw, sig.width, Radix::Hex),
                    format_bits(&prev_raw, sig.width, Radix::Dec),
                    format_bits(&next_raw, sig.width, Radix::Dec),
                );
                ui.add(egui::Label::new(RichText::new(&transition).monospace()).truncate())
                    .on_hover_text(full_tip);
                if let Some(a) = self.reference {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(design::caption("Cursor − reference", p.muted));
                        ui.colored_label(
                            p.accent,
                            RichText::new(trace.interval(a, self.cursor)).strong(),
                        );
                        let first = &trace.records[a];
                        let path = &trace.declarations[trace.signals[first.signal].primary].path;
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "from #{} at {} · {path}",
                                    a + 1,
                                    trace.time(first.tick.into())
                                ))
                                .weak(),
                            )
                            .truncate(),
                        )
                        .on_hover_text(trace.assignment(a));
                    });
                }
            });
        let _ = initial;
    }

    fn register_view(&mut self, ui: &mut Ui, trace: &Trace, name: &str) {
        let p = theme::palette(ui);
        let initial = self.cursor;
        self.cursor_summary_card(ui, trace, name);
        ui.add_space(6.0_f32);

        let total = trace.records.len();
        let row_h = 24.0_f32;
        let avail_w = ui.available_width().max(200.0_f32);
        let col_idx_w = 72.0_f32;
        let col_time_w = 112.0_f32;
        let col_val_w = (avail_w * 0.30_f32).clamp(110.0_f32, 240.0_f32);
        let col_sig_w = (avail_w - col_idx_w - col_time_w - col_val_w - 24.0_f32).max(80.0_f32);

        // Sticky columnar header
        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width((avail_w - 18.0_f32).max(1.0_f32));
                ui.horizontal(|ui| {
                    ui.add_sized([col_idx_w, 16.0_f32], egui::Label::new(design::caption("Record", p.muted)));
                    ui.add_sized([col_time_w, 16.0_f32], egui::Label::new(design::caption("Time", p.muted)));
                    ui.add_sized([col_sig_w, 16.0_f32], egui::Label::new(design::caption("Signal", p.muted)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(design::caption(
                            &format!("Value ({})", self.radix.label()),
                            p.muted,
                        ));
                    });
                });
            });

        let mut area = egui::ScrollArea::vertical()
            .id_salt("vcd-rows")
            .max_height(ui.available_height().clamp(160.0_f32, 1600.0_f32))
            .auto_shrink([false, false]);
        if self.cursor != initial {
            area = area.vertical_scroll_offset(
                self.cursor.saturating_sub(3) as f32 * row_h,
            );
        }
        area.show_rows(ui, row_h, total, |ui, rows| {
            for i in rows {
                let r = &trace.records[i];
                let sig = &trace.signals[r.signal];
                let is_cur = self.cursor == i;
                let is_ref = self.reference == Some(i);
                let bg = if is_cur {
                    p.selection
                } else if i % 2 == 1 {
                    p.field
                } else {
                    p.panel
                };
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2((ui.available_width() - 4.0_f32).max(1.0_f32), row_h),
                    egui::Sense::click(),
                );
                let fill = if resp.hovered() && !is_cur { p.hover } else { bg };
                let painter = ui.painter().with_clip_rect(rect);
                painter.rect_filled(rect, 0.0_f32, fill);
                if is_cur {
                    painter.rect_filled(
                        Rect::from_min_size(rect.min, egui::vec2(3.0_f32, row_h)),
                        0.0_f32,
                        p.accent,
                    );
                }
                let cy = rect.center().y;
                let x0 = rect.left() + 8.0_f32;
                let mark = if is_ref { "R " } else { "  " };
                painter.text(
                    Pos2::new(x0, cy),
                    egui::Align2::LEFT_CENTER,
                    format!("{mark}#{}", i + 1),
                    FontId::monospace(12.0_f32),
                    if is_ref { p.accent } else { p.muted },
                );
                painter.text(
                    Pos2::new(x0 + col_idx_w, cy),
                    egui::Align2::LEFT_CENTER,
                    trace.time(r.tick.into()),
                    FontId::monospace(12.0_f32),
                    p.text,
                );
                let path = &trace.declarations[sig.primary].path;
                let sig_clip = Rect::from_min_max(
                    Pos2::new(x0 + col_idx_w + col_time_w, rect.top()),
                    Pos2::new(rect.right() - col_val_w - 10.0_f32, rect.bottom()),
                );
                painter.with_clip_rect(sig_clip).text(
                    Pos2::new(sig_clip.left(), cy),
                    egui::Align2::LEFT_CENTER,
                    path,
                    FontId::monospace(12.0_f32),
                    p.text,
                );

                let raw = trace.value(i);
                let formatted = format_bits(&raw, sig.width, self.radix);
                let val_col = bit_color(p, fill, classify_bits(&raw, sig.width), sig.primary);
                painter.text(
                    Pos2::new(rect.right() - 10.0_f32, cy),
                    egui::Align2::RIGHT_CENTER,
                    short_value(&formatted, 26),
                    FontId::monospace(12.0_f32),
                    val_col,
                );

                let tip = format!(
                    "{}\nHex: {} · Dec: {} · Bin: {raw}",
                    trace.assignment(i),
                    format_bits(&raw, sig.width, Radix::Hex),
                    format_bits(&raw, sig.width, Radix::Dec),
                );
                if resp.on_hover_text(tip).clicked() {
                    self.set_cursor_row(trace, i);
                }
            }
        });
    }

    fn signals_view(&mut self, ui: &mut Ui, trace: &Trace, name: &str) {
        self.cursor_summary_card(ui, trace, name);
        ui.add_space(6.0_f32);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Filter signals by path or ID…")
                    .desired_width(240.0_f32),
            );
            if !self.search.is_empty() && ui.small_button("×").clicked() {
                self.search.clear();
            }
            ui.small(format!(
                "State after record #{} in file order.",
                self.cursor + 1
            ));
        });
        ui.add_space(4.0_f32);
        self.signals_table(ui, trace);
    }

    fn signals_table(&self, ui: &mut Ui, trace: &Trace) {
        let p = theme::palette(ui);
        let query = self.search.trim().to_ascii_lowercase();
        let filtered: Vec<usize> = trace
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                query.is_empty()
                    || d.path.to_ascii_lowercase().contains(&query)
                    || trace.signals[d.signal]
                        .code
                        .to_ascii_lowercase()
                        .contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        let avail_w = ui.available_width().max(200.0_f32);
        let col_type_w = 64.0_f32;
        let col_width_w = 54.0_f32;
        let col_id_w = 52.0_f32;
        let col_val_w = (avail_w * 0.30_f32).clamp(110.0_f32, 240.0_f32);
        let col_path_w =
            (avail_w - col_type_w - col_width_w - col_id_w - col_val_w - 24.0_f32).max(80.0_f32);

        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width((avail_w - 18.0_f32).max(1.0_f32));
                ui.horizontal(|ui| {
                    ui.add_sized([col_path_w, 16.0_f32], egui::Label::new(design::caption("Signal", p.muted)));
                    ui.add_sized([col_type_w, 16.0_f32], egui::Label::new(design::caption("Kind", p.muted)));
                    ui.add_sized([col_width_w, 16.0_f32], egui::Label::new(design::caption("Bits", p.muted)));
                    ui.add_sized([col_id_w, 16.0_f32], egui::Label::new(design::caption("ID", p.muted)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(design::caption(
                            &format!("Value ({})", self.radix.label()),
                            p.muted,
                        ));
                    });
                });
            });

        let row_h = 24.0_f32;
        egui::ScrollArea::vertical()
            .id_salt("vcd-signals")
            .max_height(ui.available_height().clamp(160.0_f32, 1600.0_f32))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, filtered.len(), |ui, rows| {
                for slot in rows {
                    let decl_idx = filtered[slot];
                    let d = &trace.declarations[decl_idx];
                    let sig = &trace.signals[d.signal];
                    let raw = trace.state(d.signal, self.cursor + 1);
                    let formatted = format_bits(&raw, sig.width, self.radix);
                    let bg = if slot % 2 == 1 { p.field } else { p.panel };
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2((ui.available_width() - 4.0_f32).max(1.0_f32), row_h),
                        egui::Sense::hover(),
                    );
                    let fill = if resp.hovered() { p.hover } else { bg };
                    let painter = ui.painter().with_clip_rect(rect);
                    painter.rect_filled(rect, 0.0_f32, fill);
                    let cy = rect.center().y;
                    let x0 = rect.left() + 8.0_f32;
                    let path_clip = Rect::from_min_max(
                        Pos2::new(x0, rect.top()),
                        Pos2::new(x0 + col_path_w - 6.0_f32, rect.bottom()),
                    );
                    painter.with_clip_rect(path_clip).text(
                        Pos2::new(x0, cy),
                        egui::Align2::LEFT_CENTER,
                        &d.path,
                        FontId::monospace(12.0_f32),
                        p.text,
                    );
                    painter.text(
                        Pos2::new(x0 + col_path_w, cy),
                        egui::Align2::LEFT_CENTER,
                        &d.kind,
                        FontId::monospace(11.5_f32),
                        p.muted,
                    );
                    painter.text(
                        Pos2::new(x0 + col_path_w + col_type_w, cy),
                        egui::Align2::LEFT_CENTER,
                        format!("{}", sig.width),
                        FontId::monospace(11.5_f32),
                        p.muted,
                    );
                    painter.text(
                        Pos2::new(x0 + col_path_w + col_type_w + col_width_w, cy),
                        egui::Align2::LEFT_CENTER,
                        format!("[{}]", sig.code),
                        FontId::monospace(11.5_f32),
                        p.muted,
                    );
                    let val_col = bit_color(p, fill, classify_bits(&raw, sig.width), decl_idx);
                    painter.text(
                        Pos2::new(rect.right() - 10.0_f32, cy),
                        egui::Align2::RIGHT_CENTER,
                        short_value(&formatted, 28),
                        FontId::monospace(12.0_f32),
                        val_col,
                    );

                    let details = format!(
                        "{} · {} {} · identifier {}\nHex: {}\nDec: {}\nBin: {raw}",
                        d.path,
                        sig.width,
                        if sig.width == 1 { "bit" } else { "bits" },
                        sig.code,
                        format_bits(&raw, sig.width, Radix::Hex),
                        format_bits(&raw, sig.width, Radix::Dec),
                    );
                    resp.on_hover_text(details);
                }
            });
    }
}
