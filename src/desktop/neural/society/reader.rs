use super::*;
use rusqlite::OptionalExtension;
use std::{path::Path, sync::OnceLock};

const ROWS: usize = 8;

impl RecordKind {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All contributions",
            Self::Addressed => "Addressed",
            Self::Shared => "Shared",
            Self::Individual => "Individual work",
        }
    }

    fn indices<'a>(self, h: &'a History, end: usize) -> Option<&'a [usize]> {
        let lane = match self {
            Self::All => return None,
            Self::Addressed => 0,
            Self::Shared => 1,
            Self::Individual => 2,
        };
        Some(through(&h.time.channels[lane], end))
    }
}

impl View {
    pub(super) fn shows_route(&self, h: &History, from: usize, to: usize) -> bool {
        let direct =
            self.scope.from.is_none_or(|n| n == from) && self.scope.to.is_none_or(|n| n == to);
        if !h.is_pair(self.scope) {
            return direct;
        }
        let reverse = self.scope.from == Some(to) && self.scope.to == Some(from);
        match self.direction {
            Direction::Both => direct || reverse,
            Direction::Forward => direct,
            Direction::Reverse => reverse,
        }
    }

    fn selected_records<'a>(&self, h: &'a History, end: usize) -> Option<&'a [usize]> {
        match (self.scope.from, self.scope.to) {
            (None, None) => self.kind.indices(h, end),
            (Some(a), Some(b)) if h.is_pair(self.scope) => match self.direction {
                Direction::Both => Some(h.time.between(a, b, end)),
                Direction::Forward => h.time.matches(self.scope, end),
                Direction::Reverse => h.time.matches(
                    Scope {
                        from: Some(b),
                        to: Some(a),
                    },
                    end,
                ),
            },
            _ => h.time.matches(self.scope, end),
        }
    }

    fn reader_heading(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        action: &mut Option<Action>,
    ) {
        let shared_is_broadcast = self
            .scope
            .to
            .is_some_and(|node| is_broadcast_node(&h.nodes[node]))
            && self.selected_records(h, end).is_some_and(|indices| {
                indices
                    .iter()
                    .any(|&idx| is_room_broadcast(&app.events[h.time.entries[idx].event]))
            });
        let recipient_name = |node: usize| -> &str {
            if is_broadcast_node(&h.nodes[node]) {
                if shared_is_broadcast {
                    "Room broadcast (all peers)"
                } else {
                    "Shared activity"
                }
            } else {
                h.name(node)
            }
        };
        match (self.scope.from, self.scope.to) {
            (Some(a), Some(b)) if h.is_pair(self.scope) => {
                ui.label(design::display(
                    format!("{} & {}", h.name(a), h.name(b)),
                    22.0_f32,
                ));
            }
            (Some(a), Some(b)) => {
                let p = theme::palette(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::display(h.name(a), 22.0_f32));
                    ui.label(RichText::new("→").size(18.0_f32).color(p.muted));
                    ui.label(design::display(recipient_name(b), 22.0_f32));
                });
            }
            (Some(a), None) => {
                ui.label(design::display(format!("From {}", h.name(a)), 22.0_f32));
            }
            (None, Some(b)) => {
                ui.label(design::display(
                    format!("To {}", recipient_name(b)),
                    22.0_f32,
                ));
            }
            _ => {
                let heading = if self.activity.is_some() {
                    "Activity record"
                } else {
                    "Society chronicle"
                };
                ui.label(design::display(heading, 22.0_f32));
            }
        }
        if self.scope != Scope::default() || self.activity.is_some() {
            ui.horizontal_wrapped(|ui| {
                if self.scope != Scope::default() && ui.small_button("Clear selection").clicked() {
                    self.select(Scope::default());
                }
                if let Some(work) = &self.activity {
                    if ui
                        .small_button("Open activity")
                        .on_hover_text(work_title(app, work))
                        .clicked()
                    {
                        *action = Some(Action::Activity(work.clone()));
                    }
                }
                for (i, node) in [self.scope.from, self.scope.to].into_iter().enumerate() {
                    if i == 1 && node == self.scope.from {
                        continue;
                    }
                    if let Some(Identity::Persona(id)) = node.map(|n| &h.nodes[n]) {
                        if app
                            .records("personas")
                            .iter()
                            .any(|r| r["body"]["id"] == id.as_str())
                        {
                            let label = app.label(id);
                            if ui
                                .small_button(format!("{label}’s profile"))
                                .clicked()
                            {
                                *action = Some(Action::Profile(id.clone()));
                            }
                            if ui
                                .small_button("Character Lab →")
                                .on_hover_text(format!("Inspect {label} in Character Lab"))
                                .clicked()
                            {
                                *action = Some(Action::Character(id.clone()));
                            }
                        }
                    }
                }
            });
        }
        if self.held.is_none() && self.scope.to.is_none() {
            if let Some(Identity::Persona(id)) = self.scope.from.map(|n| &h.nodes[n]) {
                let work = current_work(app, id, self.activity.as_deref());
                if let Some((first, more)) = work.split_first() {
                    participation(ui, app, first, action);
                    if !more.is_empty() {
                        egui::CollapsingHeader::new(format!("More participation ({})", more.len()))
                            .id_salt(("other-activities", id, &self.activity))
                            .show(ui, |ui| {
                                for line in more {
                                    participation(ui, app, line, action);
                                }
                            });
                    }
                }
            }
        }
    }
    fn record_controls(&mut self, ui: &mut Ui, h: &History, end: usize) {
        let p = theme::palette(ui);
        let previous = self.kind;
        ui.horizontal_wrapped(|ui| {
            if self.scope == Scope::default() {
                egui::ComboBox::from_id_salt("society-record-kind")
                    .selected_text(self.kind.label())
                    .show_ui(ui, |ui| {
                        for kind in [
                            RecordKind::All,
                            RecordKind::Addressed,
                            RecordKind::Shared,
                            RecordKind::Individual,
                        ] {
                            let total = kind.indices(h, end).map_or(end, <[usize]>::len);
                            ui.selectable_value(
                                &mut self.kind,
                                kind,
                                format!("{} · {total}", kind.label()),
                            );
                        }
                    });
            }
            if previous != self.kind {
                self.restart_reader();
            }
            let count = self.selected_records(h, end).map_or(end, <[usize]>::len);
            let last_page = count.saturating_sub(1) / ROWS;
            self.record_page = self.record_page.min(last_page);
            let start = self.record_page * ROWS;
            if count > ROWS {
                ui.label(
                    RichText::new(format!(
                        "{}–{} of {count}",
                        start + 1,
                        (start + ROWS).min(count)
                    ))
                    .size(12.0_f32)
                    .color(p.muted),
                );
                let page = self.record_page;
                if ui
                    .add_enabled(page > 0, egui::Button::new("Newer").small())
                    .clicked()
                {
                    self.record_page -= 1;
                }
                if ui
                    .add_enabled(page < last_page, egui::Button::new("Older").small())
                    .clicked()
                {
                    self.record_page += 1;
                    if self.held.is_none() {
                        self.held = Some(h.time.entries[end - 1].event);
                    }
                }
                if page != self.record_page {
                    self.reset_record_scroll = true;
                    self.expanded = None;
                }
            } else {
                ui.small(counted(count as u64, "contribution", "contributions"));
            }
        });
    }

    fn direction_picker(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        a: usize,
        b: usize,
        end: usize,
    ) {
        let p = theme::palette(ui);
        let both = h.time.between(a, b, end).len();
        let from_a = h.time.matches(self.scope, end).unwrap_or_default().len();
        let gap = 4.0_f32;
        let all_width = 58.0_f32;
        let person_width = (ui.available_width() - all_width - 2.0_f32 * gap) * 0.5_f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (direction, sender, count) in [
                (Direction::Both, None, both),
                (Direction::Forward, Some(a), from_a),
                (Direction::Reverse, Some(b), both - from_a),
            ] {
                let name = sender.map_or("Both", |n| h.name(n));
                let description = sender.map_or_else(
                    || {
                        format!(
                            "{} in both directions",
                            counted(both as u64, "contribution", "contributions")
                        )
                    },
                    |n| {
                        format!(
                            "{} → {} · {}",
                            h.name(n),
                            h.name(if n == a { b } else { a }),
                            counted(count as u64, "contribution", "contributions")
                        )
                    },
                );
                let detail = if sender.is_some() {
                    format!("{count} sent")
                } else {
                    format!("{count} total")
                };
                let width = if sender.is_some() {
                    person_width.max(24.0_f32)
                } else {
                    all_width
                };
                let (r, response) = ui.allocate_exact_size(
                    egui::vec2(width, 41.0_f32),
                    egui::Sense::click(),
                );
                let selected = direction == self.direction;
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        ui.is_enabled(),
                        selected,
                        &description,
                    )
                });
                let ink = sender.map_or(p.accent, |n| h.nodes[n].color(ui));
                let fill = if selected {
                    p.field.lerp_to_gamma(ink, 0.15_f32)
                } else if response.hovered() {
                    p.hover
                } else {
                    p.field
                };
                let edge = if response.has_focus() || selected {
                    ink
                } else {
                    p.border
                };
                ui.painter().rect(
                    r,
                    5,
                    fill,
                    Stroke::new(1.0_f32, edge),
                    egui::StrokeKind::Inside,
                );
                let mut x = r.left() + 7.0_f32;
                if let Some(n) = sender.filter(|_| width >= 96.0_f32) {
                    map::mark(
                        ui,
                        app,
                        egui::Rect::from_center_size(
                            egui::pos2(x + 12.0_f32, r.center().y),
                            egui::Vec2::splat(24.0_f32),
                        ),
                        h,
                        n,
                        self.activity.as_deref(),
                    );
                    x += 30.0_f32;
                }
                let room = r.right() - x - 3.0_f32;
                map::text_line(
                    ui,
                    egui::pos2(x, r.center().y - 16.0_f32),
                    room,
                    RichText::new(name).strong().size(14.0_f32),
                    p.text,
                );
                map::text_line(
                    ui,
                    egui::pos2(x, r.center().y + 1.0_f32),
                    room,
                    RichText::new(detail).size(12.0_f32),
                    p.muted,
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(description)
                    .clicked()
                    && !selected
                {
                    self.direction = direction;
                    self.restart_reader();
                }
            }
        });
    }

    fn bilateral_inspector_plate(
        &self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        a: usize,
        b: usize,
        end: usize,
        action: &mut Option<Action>,
    ) {
        let summary = map::bilateral_summary(app, h, a, b, end);
        if summary.total == 0 {
            return;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let col_a = h.nodes[a].color(ui);
        let is_bcast = matches!(h.nodes[b], Identity::Shared)
            || matches!(&h.nodes[b], Identity::Persona(id) if id == "*");
        let col_b = if is_bcast {
            p.ink(PURPLE)
        } else {
            h.nodes[b].color(ui)
        };
        let name_a = h.name(a);
        let name_b = if is_bcast {
            "Shared room"
        } else if matches!(h.nodes[b], Identity::Inbox) {
            "Human desk"
        } else {
            h.name(b)
        };

        let frame_resp = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(0.9_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(9, 7))
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                ui.set_width(inner_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(design::caption("Bilateral exchange inspector", p.muted));
                    theme::badge(
                        ui,
                        &counted(summary.total as u64, "exchange", "exchanges"),
                        col_a,
                    );
                    if summary.messages > 0 {
                        theme::badge(
                            ui,
                            &counted(summary.messages as u64, "msg", "msgs"),
                            p.ink(TEAL),
                        );
                    }
                    if summary.broadcasts > 0 {
                        theme::badge(
                            ui,
                            &counted(summary.broadcasts as u64, "broadcast", "broadcasts"),
                            p.ink(PURPLE),
                        );
                    }
                    if summary.deliveries_or_reviews > 0 {
                        theme::badge(
                            ui,
                            &counted(summary.deliveries_or_reviews as u64, "folio", "folios"),
                            p.ink(theme::ACCENT),
                        );
                    }
                });
                ui.add_space(4.0_f32);
                map::paint_direction_split_bar(
                    ui,
                    inner_w,
                    name_a,
                    name_b,
                    summary.a_to_b,
                    summary.b_to_a,
                    col_a,
                    col_b,
                );
                if !summary.latest.is_empty() {
                    ui.add_space(4.0_f32);
                    for subj in summary.latest.iter().take(2) {
                        let s_col = h.nodes[subj.from_node].color(ui);
                        let arrow_to = if subj.to_node == b { name_b } else { name_a };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            ui.label(
                                RichText::new(format!("#{}", subj.seq))
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(p.muted),
                            );
                            ui.label(
                                RichText::new(format!("{} → {arrow_to}", h.name(subj.from_node)))
                                    .size(10.5_f32)
                                    .strong()
                                    .color(s_col),
                            );
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&subj.excerpt)
                                            .size(10.5_f32)
                                            .color(p.muted),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "#{} · {} · {}\nClick to open in Activity",
                                    subj.seq, subj.kind_label, subj.excerpt
                                ))
                                .clicked()
                            {
                                *action = Some(Action::Event(subj.event_idx));
                            }
                        });
                    }
                }
            })
            .response;
        design::specimen_card_chrome(ui.painter(), frame_resp.rect, 7.0_f32, Some(col_a), p, dark);
        ui.add_space(5.0_f32);
    }

    pub(super) fn reader(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        split: bool,
        action: &mut Option<Action>,
    ) {
        surface(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.reader_heading(ui, app, h, end, action);
            if let (Some(a), Some(b)) = (self.scope.from, self.scope.to) {
                self.bilateral_inspector_plate(ui, app, h, a, b, end, action);
                if h.is_pair(self.scope) {
                    self.direction_picker(ui, app, h, a, b, end);
                }
            }
            self.record_controls(ui, h, end);
            if split {
                let height = (ui.clip_rect().bottom() - ui.next_widget_position().y - 26.0_f32)
                    .max(220.0_f32);
                let mut area = egui::ScrollArea::vertical()
                    .id_salt("society-reader-events")
                    .max_height(height)
                    .auto_shrink([false, false]);
                if std::mem::take(&mut self.reset_record_scroll) {
                    area = area.vertical_scroll_offset(0.0_f32);
                }
                area.show(ui, |ui| {
                    self.entries(ui, app, h, end, action);
                    ui.add_space(10.0_f32);
                });
                ui.add_space(4.0_f32);
            } else {
                self.entries(ui, app, h, end, action);
            }
        });
    }

    fn entries(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        action: &mut Option<Action>,
    ) {
        let p = theme::palette(ui);
        let mut focus = None;
        let indices = self.selected_records(h, end);
        let count = indices.map_or(end, <[usize]>::len);
        if count == 0 {
            ui.add_space(8.0_f32);
            ui.label(if self.held.is_some() {
                "No contributions for this selection by this point in history."
            } else if self.scope != Scope::default() || self.kind != RecordKind::All {
                "No contributions match this selection."
            } else {
                "Messages, shared posts and individual work appear here as people contribute."
            });
            return;
        }
        let mut day = "";
        for offset in (self.record_page * ROWS..count).take(ROWS) {
            let pos = count - 1 - offset;
            let mark = h.time.entries[indices.map_or(pos, |rows| rows[pos])];
            let event = &app.events[mark.event];
            let stamp = s(event, "created_utc");
            let date = stamp.get(..10).unwrap_or(stamp);
            ui.separator();
            if date != day {
                ui.label(design::caption(&format!("{date} · UTC"), p.muted));
                day = date;
            }
            ui.push_id(("society-contribution", mark.event), |ui| {
                let sender_ink = h.nodes[mark.from].color(ui);
                let sender_name = h.name(mark.from);
                let dark = ui.visuals().dark_mode;
                let entry_frame = egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 2,
                        top: 3,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(28.0_f32),
                                egui::Sense::hover(),
                            );
                            map::mark(ui, app, r, h, mark.from, self.activity.as_deref());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    design::display(sender_name, 17.5_f32).color(sender_ink),
                                );
                                if is_room_broadcast(event) {
                                    ui.weak("→");
                                    room_broadcast_pill(ui);
                                } else if let Some(to) = mark.to {
                                    ui.weak("→");
                                    let recipient_ink = match &h.nodes[to] {
                                        Identity::Persona(_) => {
                                            h.nodes[to].color(ui).lerp_to_gamma(p.text, 0.35_f32)
                                        }
                                        _ => p.text,
                                    };
                                    ui.label(
                                        RichText::new(h.name(to)).strong().color(recipient_ink),
                                    );
                                }
                            });
                        });
                        let time = time_label(event["created"].as_i64().unwrap_or(0));
                        ui.small(format!(
                            "{} · {}",
                            record_label(app, event),
                            time.trim_end_matches(" UTC")
                        ));
                        if matches!(h.nodes[mark.from], Identity::Persona(_)) {
                            if let Some(stance) = load_sender_stance(ui, app, event) {
                                ui.add_space(2.0_f32);
                                render_sender_stance(ui, &stance, sender_ink, mark.event);
                                ui.add_space(2.0_f32);
                            }
                        }
                        let text = event_detail(event);
                        let limit = if ui.available_width() < 480.0_f32 {
                            150
                        } else {
                            240
                        };
                        let long =
                            text.chars().nth(limit).is_some() || text.lines().nth(1).is_some();
                        let expanded = self.expanded == Some(mark.event);
                        if !text.is_empty() {
                            if expanded {
                                document::message_markdown(ui, text);
                            } else {
                                ui.label(reading_preview(text, limit));
                            }
                            if let Some(r) = app.message_editions(ui, text) {
                                *action = Some(if r.starts_with("delivery:") {
                                    Action::Package(r)
                                } else {
                                    Action::File(r)
                                });
                            }
                        }
                        if self.activity.is_none() {
                            let work = s(event, "work");
                            let title = work_title(app, work);
                            if ui
                                .scope(|ui| {
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    ui.link(
                                        RichText::new(format!(
                                            "Activity · {}",
                                            short_text(title, 100)
                                        ))
                                        .size(12.0_f32)
                                        .color(p.muted),
                                    )
                                })
                                .inner
                                .on_hover_text(format!("Show this activity\n{title}"))
                                .clicked()
                            {
                                focus = Some(work.to_owned());
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .small_button(format!("Open #{}", event["event"]))
                                .on_hover_text("Open the exact event in the activity timeline")
                                .clicked()
                            {
                                *action = Some(Action::Event(mark.event));
                            }
                            if long
                                && ui
                                    .small_button(if expanded { "Collapse" } else { "Read full" })
                                    .clicked()
                            {
                                self.expanded = (!expanded).then_some(mark.event);
                            }
                            let body = &event["body"];
                            if let Some(parent) = body["reply_to"]
                                .as_str()
                                .and_then(|r| home_navigation::event_position(&app.events, r))
                                .filter(|i| *i < mark.event)
                            {
                                if ui
                                    .small_button(format!(
                                        "In reply to #{}",
                                        app.events[parent]["event"]
                                    ))
                                    .clicked()
                                {
                                    *action = Some(Action::Event(parent));
                                }
                            }
                            if let Some(package) = body["delivery"]
                                .as_str()
                                .or(body["reference"].as_str())
                                .filter(|r| r.starts_with("delivery:"))
                            {
                                if ui.small_button("Open package").clicked() {
                                    *action = Some(Action::Package(package.into()));
                                }
                            }
                        });
                        referenced_files(ui, app, event, action);
                    });
                let rect = entry_frame.response.rect;
                let rail_top = rect.top() + 3.0_f32;
                let rail_bottom = (rect.bottom() - 3.0_f32).max(rail_top + 6.0_f32);
                let rail_rect = egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 1.5_f32, rail_top),
                    egui::pos2(rect.left() + 4.0_f32, rail_bottom),
                );
                ui.painter().rect_filled(
                    rail_rect.expand2(egui::vec2(1.5_f32, 1.0_f32)),
                    3,
                    sender_ink.gamma_multiply(if dark { 0.16_f32 } else { 0.11_f32 }),
                );
                ui.painter().rect_filled(
                    rail_rect,
                    2,
                    sender_ink.gamma_multiply(if dark { 0.88_f32 } else { 0.82_f32 }),
                );
            });
        }
        if let Some(work) = focus {
            self.focus_activity(Some(work));
        }
    }
}

fn referenced_files(ui: &mut Ui, app: &App, event: &Value, action: &mut Option<Action>) {
    let body = &event["body"];
    let mut seen = BTreeSet::new();
    let files: Vec<_> = event["tool_outcome"]["file_reference"]
        .as_str()
        .into_iter()
        .chain(body["asset"].as_str())
        .chain(
            body["references"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .filter(|r| r.starts_with("asset:") && seen.insert(*r))
        .collect();
    let mut link = |ui: &mut Ui, reference: &str| {
        let key = egui::Id::new((
            "society-file-title",
            &app.root,
            reference,
            app.home_index.latest_asset_receipt,
        ));
        let name = ui.ctx().data_mut(|cache| {
            cache
                .get_temp_mut_or_insert_with(key, || {
                    app.snapshot
                        .assets
                        .iter()
                        .find(|a| s(a, "reference") == reference)
                        .and_then(|a| a["body"]["path"].as_str())
                        .filter(|name| !name.is_empty())
                        .unwrap_or("Referenced file")
                        .to_owned()
                })
                .clone()
        });
        let label = reference
            .rsplit_once('@')
            .map_or_else(|| name.clone(), |(_, n)| format!("{name} · v{n}"));
        ui.horizontal(|ui| {
            theme::glyph(ui, Icon::Files, theme::palette(ui).accent);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            if ui
                .link(RichText::new(label).size(13.0_f32))
                .on_hover_text(format!("Open {name}\n{reference}"))
                .clicked()
            {
                *action = Some(Action::File(reference.into()));
            }
        });
    };
    match files.as_slice() {
        [] => {}
        [only] => link(ui, only),
        many => {
            egui::CollapsingHeader::new(format!("Referenced files ({})", many.len())).show(
                ui,
                |ui| {
                    for reference in many {
                        link(ui, reference);
                    }
                },
            );
        }
    }
}

fn reading_preview(text: &str, limit: usize) -> String {
    // Keep the line breaks the Markdown parser uses for lists, tables and paragraphs.
    let end = text
        .char_indices()
        .nth(limit * 5)
        .map_or(text.len(), |(i, _)| i);
    let sample = &text[..end];
    let prose = sample
        .split_once("\n\n")
        .and_then(|(intro, body)| {
            let block = body.trim_start();
            (!intro.trim().is_empty() && (block.starts_with('|') || block.starts_with("```")))
                .then_some(intro)
        })
        .unwrap_or(sample);
    document::excerpt(prose, limit)
}

fn participation(ui: &mut Ui, app: &App, line: &WorkLine, action: &mut Option<Action>) {
    ui.strong(&line.state);
    let title = work_title(app, &line.work);
    if ui
        .link(short_text(title, 100))
        .on_hover_text(title)
        .clicked()
    {
        *action = Some(Action::Activity(line.work.clone()));
    }
    if !line.note.is_empty() {
        ui.label(&line.note);
    }
}

fn is_broadcast_node(identity: &Identity) -> bool {
    matches!(identity, Identity::Shared)
        || matches!(identity, Identity::Persona(id) if id == "*")
}

fn is_room_broadcast(event: &Value) -> bool {
    matches!(
        s(event, "kind"),
        "message" | "user_message" | "requester_message"
    ) && (s(event, "target") == "*"
        || (s(event, "target").is_empty() && s(&event["body"], "to") == "*"))
}

fn room_broadcast_pill(ui: &mut Ui) {
    let tint = theme::palette(ui).ink(PURPLE);
    egui::Frame::new()
        .fill(tint.gamma_multiply(0.12_f32))
        .stroke(Stroke::new(0.8_f32, tint.gamma_multiply(0.36_f32)))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.label(
                RichText::new("Room broadcast (all peers)")
                    .size(12.0_f32)
                    .strong()
                    .color(tint),
            );
        })
        .response
        .on_hover_text("Broadcast to all invited and active peers in this activity");
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SenderStance {
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

impl SenderStance {
    fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let collect_strings = |key: &str| -> Vec<String> {
            obj.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let leading_drives = collect_strings("leading_drives");
        let restrained_axes = collect_strings("restrained_axes");
        let discretionary_effect = obj
            .get("discretionary_effect")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        if leading_drives.is_empty()
            && restrained_axes.is_empty()
            && discretionary_effect.is_empty()
        {
            return None;
        }
        Some(Self {
            leading_drives,
            restrained_axes,
            discretionary_effect,
        })
    }
}

type StanceSlot = Arc<OnceLock<Option<Arc<SenderStance>>>>;

fn load_sender_stance(ui: &Ui, app: &App, event: &Value) -> Option<Arc<SenderStance>> {
    if let Some(stance) = event
        .get("character_stance")
        .or_else(|| event["body"].get("character_stance"))
        .and_then(SenderStance::from_value)
    {
        return Some(Arc::new(stance));
    }
    let invocation = event["invocation"].as_str().filter(|id| !id.is_empty())?;
    let decision = app
        .character_decisions
        .iter()
        .find(|d| d["invocation"] == invocation);
    if let Some(stance) = decision
        .and_then(|d| d.get("character_stance"))
        .and_then(SenderStance::from_value)
    {
        return Some(Arc::new(stance));
    }
    let digest = decision
        .and_then(|d| d["response"].as_str())
        .and_then(|r| r.strip_prefix("object:"))
        .map(str::to_owned);
    let key = egui::Id::new((
        "society-sender-stance",
        &app.root,
        invocation,
        digest.as_deref().unwrap_or(""),
    ));
    let slot: StanceSlot = ui.ctx().data_mut(|cache| {
        cache
            .get_temp_mut_or_insert_with(key, || {
                let slot = StanceSlot::default();
                let writer = Arc::clone(&slot);
                let root = app.root.clone();
                let invocation = invocation.to_owned();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let stance =
                        read_stance_from_store(&root, &invocation, digest.as_deref()).map(Arc::new);
                    let _ = writer.set(stance);
                    ctx.request_repaint();
                });
                slot
            })
            .clone()
    });
    slot.get().and_then(|opt| opt.as_ref().map(Arc::clone))
}

fn read_stance_from_store(
    root: &Path,
    invocation: &str,
    digest: Option<&str>,
) -> Option<SenderStance> {
    let db = data::open(root).ok()?;
    let resolved_digest = match digest {
        Some(d) => d.to_owned(),
        None => db
            .query_row(
                "SELECT response FROM invocations WHERE id=?1 AND response IS NOT NULL",
                [invocation],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()?,
    };
    let response: Value = ai_personas::neural::store::object(&db, &resolved_digest).ok()?;
    response
        .get("character_stance")
        .and_then(SenderStance::from_value)
}

fn stance_axis_label(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .trim_start_matches(['↑', '↓'])
        .trim()
        .replace('_', " ");
    cleaned
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = String::with_capacity(word.len());
                    for c in first.to_uppercase() {
                        out.push(c);
                    }
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn render_sender_stance(
    ui: &mut Ui,
    stance: &SenderStance,
    sender_ink: Color32,
    event_idx: usize,
) {
    let p = theme::palette(ui);
    let drive_color = p.ink(TEAL);
    let restrain_color = p.ink(theme::ACCENT);

    let leading: Vec<String> = stance
        .leading_drives
        .iter()
        .map(|drive| stance_axis_label(drive))
        .filter(|label| !label.is_empty())
        .collect();
    let restrained: Vec<String> = stance
        .restrained_axes
        .iter()
        .map(|axis| stance_axis_label(axis))
        .filter(|label| !label.is_empty())
        .collect();

    let mut job = egui::text::LayoutJob::default();
    let font = FontId::proportional(12.0_f32);
    let label_fmt = egui::TextFormat {
        font_id: font.clone(),
        color: if leading.is_empty() && restrained.is_empty() {
            p.text
        } else {
            p.muted
        },
        ..Default::default()
    };
    let sep_fmt = egui::TextFormat {
        font_id: font.clone(),
        color: p.muted,
        ..Default::default()
    };
    let drive_fmt = egui::TextFormat {
        font_id: font.clone(),
        color: drive_color,
        ..Default::default()
    };
    let restrain_fmt = egui::TextFormat {
        font_id: font.clone(),
        color: restrain_color,
        ..Default::default()
    };

    job.append("Sender stance", 0.0_f32, label_fmt);
    let shown_leading = leading.len().min(2);
    let restrain_limit = if leading.is_empty() { 2 } else { 1 };
    let shown_restrained = restrained.len().min(restrain_limit);
    if !leading.is_empty() || !restrained.is_empty() {
        for drive in leading.iter().take(shown_leading) {
            job.append(" · ", 0.0_f32, sep_fmt.clone());
            job.append(
                &format!("↑ {}", short_text(drive, 22)),
                0.0_f32,
                drive_fmt.clone(),
            );
        }
        if leading.len() > shown_leading {
            job.append(
                &format!(" +{}", leading.len() - shown_leading),
                0.0_f32,
                sep_fmt.clone(),
            );
        }
        for axis in restrained.iter().take(shown_restrained) {
            job.append(" · ", 0.0_f32, sep_fmt.clone());
            job.append(
                &format!("↓ {}", short_text(axis, 22)),
                0.0_f32,
                restrain_fmt.clone(),
            );
        }
        if restrained.len() > shown_restrained {
            job.append(
                &format!(" +{}", restrained.len() - shown_restrained),
                0.0_f32,
                sep_fmt.clone(),
            );
        }
    } else if !stance.discretionary_effect.is_empty() {
        job.append(" · ", 0.0_f32, sep_fmt);
        job.append(
            &short_text(&stance.discretionary_effect, 44),
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: p.text,
                italics: true,
                ..Default::default()
            },
        );
    }

    let frame = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.75_f32, p.border))
        .corner_radius(5)
        .inner_margin(egui::Margin {
            left: 10,
            right: 8,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            let inner_width = ui.available_width().max(1.0_f32);
            ui.set_width(inner_width);
            ui.set_max_width(inner_width);
            let wrap = (inner_width
                - ui.spacing().indent
                - ui.spacing().item_spacing.x
                - 2.0_f32 * ui.spacing().button_padding.x)
                .max(1.0_f32);
            let header_text = egui::WidgetText::from(job).into_galley(
                ui,
                Some(egui::TextWrapMode::Wrap),
                wrap,
                egui::TextStyle::Button,
            );
            let collapsing = egui::CollapsingHeader::new(header_text)
                .id_salt(("society-sender-stance-open", event_idx))
                .default_open(false)
                .show(ui, |ui| {
                    ui.add_space(2.0_f32);
                    if !leading.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Leading drives")
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                            for drive in &leading {
                                stance_chip(ui, "↑", drive, drive_color);
                            }
                        });
                    }
                    if !restrained.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Restrained axes")
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                            for axis in &restrained {
                                stance_chip(ui, "↓", axis, restrain_color);
                            }
                        });
                    }
                    if !stance.discretionary_effect.is_empty() {
                        ui.add_space(2.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&stance.discretionary_effect)
                                    .size(12.5_f32)
                                    .italics()
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    }
                });
            if !stance.discretionary_effect.is_empty() {
                collapsing
                    .header_response
                    .on_hover_text(&stance.discretionary_effect);
            } else if leading.len() > shown_leading || restrained.len() > shown_restrained {
                let mut summary = Vec::new();
                if !leading.is_empty() {
                    summary.push(format!(
                        "Leading: {}",
                        leading
                            .iter()
                            .map(|d| format!("↑ {d}"))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ));
                }
                if !restrained.is_empty() {
                    summary.push(format!(
                        "Restrained: {}",
                        restrained
                            .iter()
                            .map(|a| format!("↓ {a}"))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ));
                }
                collapsing.header_response.on_hover_text(summary.join("\n"));
            }
        });

    let rect = frame.response.rect.shrink(1.0_f32);
    ui.painter().line_segment(
        [
            rect.left_top() + egui::vec2(1.5_f32, 4.0_f32),
            rect.left_bottom() + egui::vec2(1.5_f32, -4.0_f32),
        ],
        Stroke::new(2.0_f32, sender_ink.gamma_multiply(0.70_f32)),
    );
}

fn stance_chip(ui: &mut Ui, glyph: &str, text: &str, color: Color32) {
    let cleaned = stance_axis_label(text);
    if cleaned.is_empty() {
        return;
    }
    let label = format!("{glyph} {cleaned}");
    let pad = egui::vec2(6.0_f32, 1.5_f32);
    let max_text_w = (ui.max_rect().width() - pad.x * 2.0_f32).max(40.0_f32);
    let mut galley = egui::WidgetText::from(RichText::new(&label).size(11.5_f32).color(color))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
    let clipped = galley.size().x > max_text_w;
    if clipped {
        galley = egui::WidgetText::from(RichText::new(&label).size(11.5_f32).color(color))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                max_text_w,
                egui::TextStyle::Small,
            );
    }
    let size = galley.size() + pad * 2.0_f32;
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        color.gamma_multiply(0.10_f32),
        Stroke::new(0.75_f32, color.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        color,
    );
    if clipped {
        resp.on_hover_text(label);
    }
}
