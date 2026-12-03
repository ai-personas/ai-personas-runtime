use super::*;

mod event;
mod index;
use index::{Index, Kind, MatchReason};

const SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::K);
const FIND_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F);
const QUERY: &str = "workspace-find-query";
const OVERLAY: &str = "workspace-find";
const GERBER_COLOR: Color32 = Color32::from_rgb(94, 214, 178);
const EDA_COLOR: Color32 = Color32::from_rgb(238, 178, 88);

#[derive(Default)]
pub(super) struct Finder {
    pub(super) open: bool,
    focus_input: bool,
    previous_focus: Option<egui::Id>,
    query: String,
    kind: Option<Kind>,
    index: Index,
    hits: Vec<usize>,
    all_count: usize,
    kind_counts: [usize; 6],
    cursor: usize,
}

struct RowMeta<'a> {
    actor: &'a str,
    badge: &'a str,
    members: &'a [String],
    tokens: &'a [&'a str],
    match_reason: Option<MatchReason>,
}

fn text_edit_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

impl App {
    pub(super) fn find_hint(&self, ctx: &egui::Context) -> String {
        format!(
            "Find in workspace ({} / {})",
            ctx.format_shortcut(&SHORTCUT),
            ctx.format_shortcut(&FIND_SHORTCUT)
        )
    }

    pub(super) fn find_shortcut(&mut self, ctx: &egui::Context) {
        // egui keeps a modal's focus boundary until the end of its last frame.
        // Restore the prior editor when it can accept keyboard events again.
        if !self.workspace_find.open {
            if let Some(previous) = self.workspace_find.previous_focus {
                if ctx.memory(|m| {
                    m.top_modal_layer()
                        .is_some_and(|l| l.id == egui::Id::new(OVERLAY))
                }) {
                    ctx.request_repaint();
                } else {
                    ctx.memory_mut(|m| m.request_focus(previous));
                    self.workspace_find.previous_focus = None;
                }
            }
        }
        let open_k = ctx.input_mut(|input| input.consume_shortcut(&SHORTCUT));
        let open_f = !text_edit_focused(ctx)
            && ctx.input_mut(|input| input.consume_shortcut(&FIND_SHORTCUT));
        if open_k || open_f {
            self.open_workspace_find(ctx);
        }
    }

    pub(super) fn open_workspace_find(&mut self, ctx: &egui::Context) {
        let finder = &mut self.workspace_find;
        if !finder.open {
            finder.previous_focus = ctx.memory(|m| m.focused());
            finder.query.clear();
            finder.kind = None;
            finder.cursor = 0;
        }
        finder.open = true;
        finder.focus_input = true;
        ctx.memory_mut(|m| m.request_focus(egui::Id::new(QUERY)));
    }

    pub(super) fn find_activities(&mut self, ctx: &egui::Context) {
        self.open_workspace_find(ctx);
        self.workspace_find.kind = Some(Kind::Activity);
    }

    pub(super) fn workspace_find_window(&mut self, ctx: &egui::Context) {
        if !self.workspace_find.open {
            return;
        }
        let mut finder = std::mem::take(&mut self.workspace_find);
        let chosen = finder.show(ctx, self);
        self.workspace_find = finder;
        let Some((kind, reference, work)) = chosen else {
            return;
        };
        match kind {
            Kind::Person => {
                self.show_person(&reference);
                self.profile_view = people::ProfileView::Overview;
            }
            Kind::Activity => self.open_home_activity(&reference),
            Kind::Event => event::open(self, &reference, &work),
            Kind::TaskRole => self.open_task_board(&work),
            Kind::Delivery => self.open_home_delivery(&reference, &work),
            Kind::Request => {
                if let Some((id, _)) = reference
                    .strip_prefix("human_request:")
                    .and_then(|r| r.rsplit_once('@'))
                {
                    self.show_human_request(id);
                }
            }
            Kind::File => {
                if !work.is_empty() {
                    self.select_activity(&work);
                }
                self.open_resource(ctx, reference.clone());
                // A global result need not belong to the package visible behind Find.
                self.delivery_desk.set_return(&reference, None);
            }
        }
    }
}

impl Finder {
    fn show(&mut self, ctx: &egui::Context, app: &App) -> Option<(Kind, String, String)> {
        let field_id = egui::Id::new(QUERY);
        let opening = std::mem::take(&mut self.focus_input);
        let (up, down, page_up, page_down, enter) = if ctx.memory(|m| m.has_focus(field_id)) {
            ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::PageUp),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::PageDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                )
            })
        } else {
            (false, false, false, false, false)
        };
        let size = ctx.content_rect().size();
        let tight = size.x < 340.0_f32 || size.y < 310.0_f32;
        let margin = if tight { 6 } else { 14 };
        let row_height = if size.x < 270.0_f32 { 98.0_f32 } else { 56.0_f32 };
        let page_size = ((size.y - 270.0_f32) / row_height)
            .floor()
            .clamp(1.0_f32, 7.0_f32) as usize;
        let mut chosen = None;
        let id = egui::Id::new(OVERLAY);
        let dark = ctx.style().visuals.dark_mode;
        let p = theme::Palette::new(dark);
        let shortcut_label = ctx.format_shortcut(&SHORTCUT);
        let area = egui::Modal::default_area(id).anchor(
            egui::Align2::CENTER_TOP,
            egui::vec2(
                0.0_f32,
                if tight {
                    4.0_f32
                } else {
                    (size.y * 0.09_f32).clamp(8.0_f32, 84.0_f32)
                },
            ),
        );
        let frame = egui::Frame::popup(&ctx.style())
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(margin);
        let response = egui::Modal::new(id)
            .area(area)
            .frame(frame)
            .show(ctx, |ui| {
                let modal_w = (size.x - 2.0_f32 * f32::from(margin) - 16.0_f32)
                    .clamp(1.0_f32, 650.0_f32);
                ui.set_width(modal_w);
                ui.spacing_mut().item_spacing.y = if tight { 4.0_f32 } else { 7.0_f32 };

                // Precision Studio Palette Header
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    let (emblem_rect, _) = ui.allocate_exact_size(
                        egui::vec2(22.0_f32, 22.0_f32),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(emblem_rect, 5, p.plinth);
                    ui.painter().rect_stroke(
                        emblem_rect,
                        5,
                        Stroke::new(0.85_f32, p.accent.gamma_multiply(0.45_f32)),
                        egui::StrokeKind::Inside,
                    );
                    theme::paint_icon(
                        ui.painter(),
                        emblem_rect.shrink(4.5_f32),
                        Icon::Search,
                        p.accent,
                    );
                    if tight {
                        ui.label(RichText::new("Find").strong().size(15.0_f32).color(p.text));
                    } else {
                        ui.label(design::display("Find in workspace", 23.0_f32).color(p.text));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        let close_btn = egui::Button::new(
                            RichText::new("Esc")
                                .monospace()
                                .size(10.5_f32)
                                .color(p.muted),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75_f32, p.border))
                        .corner_radius(4)
                        .small();
                        if ui
                            .add(close_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Close search palette (Esc)")
                            .clicked()
                        {
                            ui.close();
                        }
                        if !tight {
                            paint_keycap(ui, &shortcut_label, p);
                        }
                    });
                });

                // Framed Precision Search Plate with inline Clear button
                let has_query = !self.query.is_empty();
                let mut cleared_query = false;
                let input_has_focus = ctx.memory(|m| m.has_focus(field_id));
                let mut field_response: Option<egui::Response> = None;
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(
                        if input_has_focus { 1.25_f32 } else { 0.85_f32 },
                        if input_has_focus { p.accent } else { p.border },
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(9, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            let (icon_r, _) = ui.allocate_exact_size(
                                egui::vec2(14.0_f32, 14.0_f32),
                                egui::Sense::hover(),
                            );
                            theme::paint_icon(
                                ui.painter(),
                                icon_r,
                                Icon::Search,
                                if input_has_focus { p.accent } else { p.muted },
                            );
                            let clear_reserve = if has_query { 24.0_f32 } else { 0.0_f32 };
                            let edit_w = (ui.available_width() - clear_reserve).max(40.0_f32);
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.query)
                                    .id(field_id)
                                    .frame(false)
                                    .hint_text("Name, filename, format, reference or #event number…")
                                    .desired_width(edit_w),
                            );
                            field_response = Some(resp);
                            if has_query
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×")
                                                .monospace()
                                                .size(13.0_f32)
                                                .color(p.muted),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Clear search query")
                                    .clicked()
                            {
                                cleared_query = true;
                            }
                        });
                    });
                let field = field_response.expect("search input rendered");
                if cleared_query {
                    self.query.clear();
                    field.request_focus();
                }
                if opening {
                    field.request_focus();
                }

                // Capture prior selected identity BEFORE refreshing `self.index.entries`
                // so live background updates preserve the highlighted row without shifting.
                let query_changed = opening || field.changed() || cleared_query;
                let refreshed = self.index.generation != Some(app.home_index.generation);
                let prev_selected = (!query_changed).then(|| self.selected_key()).flatten();
                if refreshed {
                    self.index.refresh(app);
                }
                if query_changed || refreshed {
                    let (all, counts) = self.index.kind_counts(&self.query);
                    self.all_count = all;
                    self.kind_counts = counts;
                }

                // Keep Close and the query reachable even when zoom leaves
                // less room than one result row. The body may scroll instead
                // of growing the modal beyond the client viewport.
                let body_height = (ctx.content_rect().bottom()
                    - ui.cursor().top()
                    - f32::from(margin)
                    - 8.0_f32)
                    .max(1.0_f32);
                let scroll = egui::ScrollArea::vertical()
                    .id_salt((OVERLAY, "results"))
                    .auto_shrink([false, true])
                    // A short previous query is not a cap on the next one's results.
                    .min_scrolled_height(body_height)
                    .max_height(body_height);
                let scroll = if opening || up || down || page_up || page_down || field.changed() || cleared_query {
                    scroll.vertical_scroll_offset(0.0_f32)
                } else {
                    scroll
                };

                scroll.show(ui, |ui| {
                    let changed_kind = self.kind_filters(ui);
                    if changed_kind {
                        field.request_focus();
                    }
                    if self.kind.is_none() {
                        if let Some(address) = event::Address::parse(&self.query) {
                            chosen = address.result(ui, app, enter);
                            return;
                        }
                    }
                    let changed = query_changed || changed_kind;
                    if changed || refreshed {
                        let keep = (!changed).then_some(prev_selected).flatten();
                        self.hits = self.index.search(&self.query, self.kind);
                        self.cursor = keep
                            .and_then(|(kind, reference)| {
                                self.hits.iter().position(|i| {
                                    let e = &self.index.entries[*i];
                                    e.kind == kind && e.reference == reference
                                })
                            })
                            .unwrap_or(0);
                    }
                    if up {
                        self.cursor = self.cursor.saturating_sub(1);
                    }
                    if down {
                        self.cursor = (self.cursor + 1).min(self.hits.len().saturating_sub(1));
                    }
                    if page_up {
                        self.cursor = self.cursor.saturating_sub(page_size);
                    }
                    if page_down {
                        self.cursor =
                            (self.cursor + page_size).min(self.hits.len().saturating_sub(1));
                    }

                    ui.add_space(2.0_f32);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        ui.cursor().top(),
                        Stroke::new(0.85_f32, p.hairline),
                    );
                    ui.add_space(5.0_f32);

                    if self.hits.is_empty() {
                        let mut reset_kind = false;
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(0.85_f32, p.hairline))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(14, 14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if app.snapshot.status.is_null() && app.error.is_none() {
                                        ui.spinner();
                                    } else {
                                        let (ic_r, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(24.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(ic_r, 6, p.plinth);
                                        ui.painter().rect_stroke(
                                            ic_r,
                                            6,
                                            Stroke::new(0.75_f32, p.border),
                                            egui::StrokeKind::Inside,
                                        );
                                        theme::paint_icon(
                                            ui.painter(),
                                            ic_r.shrink(5.5_f32),
                                            Icon::Search,
                                            p.muted,
                                        );
                                    }
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                                        ui.label(
                                            RichText::new(
                                                if app.snapshot.status.is_null()
                                                    && app.error.is_some()
                                                {
                                                    "Workspace data is unavailable"
                                                } else if app.snapshot.status.is_null() {
                                                    "Opening workspace…"
                                                } else if self.query.trim().is_empty() {
                                                    "No items in this category"
                                                } else {
                                                    "No matching items"
                                                },
                                            )
                                            .strong()
                                            .size(13.0_f32)
                                            .color(p.text),
                                        );
                                        ui.label(
                                            RichText::new(if self.kind.is_some()
                                                && self.all_count > 0
                                            {
                                                format!(
                                                    "{} available across all categories.",
                                                    counted(
                                                        self.all_count as u64,
                                                        "match is",
                                                        "matches are"
                                                    )
                                                )
                                            } else {
                                                "Tip: Type #123 to jump directly to a recorded timeline event.".to_owned()
                                            })
                                            .size(11.5_f32)
                                            .color(p.muted),
                                        );
                                    });
                                });
                                if self.kind.is_some() && self.all_count > 0 {
                                    ui.add_space(8.0_f32);
                                    if ui
                                        .small_button(format!(
                                            "Show all {} matches",
                                            self.all_count
                                        ))
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        reset_kind = true;
                                    }
                                }
                            });
                        if reset_kind {
                            self.kind = None;
                            self.hits = self.index.search(&self.query, None);
                            self.cursor = 0;
                            field.request_focus();
                        }
                        return;
                    }

                    let query_folded = self.query.trim().to_lowercase();
                    let query_tokens: Vec<&str> = query_folded.split_whitespace().collect();
                    let start = (self.cursor / page_size) * page_size;
                    let end = (start + page_size).min(self.hits.len());
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0_f32;
                        for position in start..end {
                            let entry_idx = self.hits[position];
                            let entry = &self.index.entries[entry_idx];
                            let active = position == self.cursor;
                            let match_reason = self.index.match_reason(entry_idx, &self.query);
                            let meta = RowMeta {
                                actor: &entry.actor,
                                badge: &entry.badge,
                                members: &entry.members,
                                tokens: &query_tokens,
                                match_reason,
                            };
                            if result_row(
                                ui,
                                app,
                                entry.kind,
                                &entry.reference,
                                &entry.title,
                                &entry.subtitle,
                                &meta,
                                active,
                            )
                            .clicked()
                                || (active && enter)
                            {
                                chosen = Some((
                                    entry.kind,
                                    entry.reference.clone(),
                                    entry.work.clone(),
                                ));
                            }
                        }
                    });

                    ui.add_space(5.0_f32);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        ui.cursor().top(),
                        Stroke::new(0.85_f32, p.hairline),
                    );
                    ui.add_space(5.0_f32);

                    // Footer: pagination / result count on left, precision keycap hints on right
                    let hit_count = self.hits.len();
                    let wide_footer = !tight && ui.available_width() >= 450.0_f32;
                    let draw_pagination = |ui: &mut Ui, cursor: &mut usize| {
                        if hit_count > page_size {
                            ui.label(
                                RichText::new(format!(
                                    "{}–{} of {hit_count}",
                                    start + 1,
                                    end,
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                            );
                            if ui
                                .add_enabled(
                                    start > 0,
                                    egui::Button::new(if tight { "Prev" } else { "Previous" })
                                        .small(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *cursor = start.saturating_sub(page_size);
                                field.request_focus();
                            }
                            if ui
                                .add_enabled(
                                    end < hit_count,
                                    egui::Button::new("Next").small(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *cursor = end;
                                field.request_focus();
                            }
                        } else {
                            ui.label(
                                RichText::new(counted(
                                    hit_count as u64,
                                    "result",
                                    "results",
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                            );
                        }
                    };
                    if wide_footer {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            draw_pagination(ui, &mut self.cursor);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    keycap_hint(ui, "Esc", "Close");
                                    keycap_hint(ui, "Enter", "Open");
                                    if hit_count > page_size {
                                        keycap_hint(ui, "PgUp/Dn", "Page");
                                    }
                                    keycap_hint(ui, "↑ ↓", "Select");
                                },
                            );
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            draw_pagination(ui, &mut self.cursor);
                        });
                        if !tight {
                            ui.add_space(2.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                keycap_hint(ui, "↑ ↓", "Select");
                                if hit_count > page_size {
                                    keycap_hint(ui, "PgUp/Dn", "Page");
                                }
                                keycap_hint(ui, "Enter", "Open");
                                keycap_hint(ui, "Esc", "Close");
                            });
                        }
                    }
                });
            });
        if chosen.is_some() || response.should_close() {
            self.open = false;
            ctx.memory_mut(|m| m.surrender_focus(field_id));
            if chosen.is_some() {
                self.previous_focus = None;
            }
            ctx.request_repaint();
        }
        chosen
    }

    fn selected_key(&self) -> Option<(Kind, String)> {
        let entry = self.index.entries.get(*self.hits.get(self.cursor)?)?;
        Some((entry.kind, entry.reference.clone()))
    }

    fn kind_filters(&mut self, ui: &mut Ui) -> bool {
        let previous = self.kind;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        if ui.available_width() < 360.0_f32 {
            let selected_label = match previous {
                None => format!("All ({})", self.all_count),
                Some(k) => {
                    let count = Kind::FILTERS
                        .iter()
                        .position(|&f| f == k)
                        .map_or(0, |idx| self.kind_counts[idx]);
                    format!("{} ({count})", k.filter())
                }
            };
            egui::ComboBox::from_id_salt("find-type")
                .selected_text(selected_label)
                .width(ui.available_width().min(190.0_f32))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.kind, None, format!("All ({})", self.all_count));
                    for (idx, &kind) in Kind::FILTERS.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.kind,
                            Some(kind),
                            format!("{} ({})", kind.filter(), self.kind_counts[idx]),
                        );
                    }
                });
        } else {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                ui.spacing_mut().button_padding = egui::vec2(7.0_f32, 3.0_f32);
                ui.horizontal_wrapped(|ui| {
                    // ALL category chip with live total count
                    let all_active = self.kind.is_none();
                    let mut all_job = egui::text::LayoutJob::default();
                    all_job.append(
                        "All",
                        0.0_f32,
                        egui::TextFormat::simple(
                            FontId::proportional(11.5_f32),
                            if all_active { p.text } else { p.muted },
                        ),
                    );
                    all_job.append(
                        &format!(" {}", self.all_count),
                        0.0_f32,
                        egui::TextFormat::simple(
                            FontId::monospace(10.0_f32),
                            if all_active { p.accent } else { p.muted },
                        ),
                    );
                    let all_fill = if all_active {
                        p.panel
                            .lerp_to_gamma(p.accent, if dark { 0.16_f32 } else { 0.12_f32 })
                    } else {
                        p.field
                    };
                    let all_stroke = Stroke::new(
                        if all_active { 1.2_f32 } else { 0.75_f32 },
                        if all_active { p.accent } else { p.border },
                    );
                    if ui
                        .add(
                            egui::Button::new(all_job)
                                .fill(all_fill)
                                .stroke(all_stroke)
                                .corner_radius(6)
                                .small(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "Show all {} across every category",
                            counted(self.all_count as u64, "match", "matches")
                        ))
                        .clicked()
                    {
                        self.kind = None;
                    }

                    // Category chips with live hit counts
                    for (idx, &kind) in Kind::FILTERS.iter().enumerate() {
                        let count = self.kind_counts[idx];
                        let active = self.kind == Some(kind);
                        let accent = kind.accent();
                        let ink = p.ink(accent);
                        let empty = count == 0 && !active;

                        let label_color = if active {
                            p.text
                        } else if empty {
                            p.muted
                        } else {
                            ink
                        };
                        let count_color = if active {
                            ink
                        } else {
                            p.muted
                        };

                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            kind.filter(),
                            0.0_f32,
                            egui::TextFormat::simple(FontId::proportional(11.5_f32), label_color),
                        );
                        job.append(
                            &format!(" {count}"),
                            0.0_f32,
                            egui::TextFormat::simple(FontId::monospace(10.0_f32), count_color),
                        );
                        let fill = if active {
                            p.panel
                                .lerp_to_gamma(accent, if dark { 0.18_f32 } else { 0.13_f32 })
                        } else {
                            p.field
                        };
                        let stroke = Stroke::new(
                            if active { 1.2_f32 } else { 0.75_f32 },
                            if active {
                                ink
                            } else if empty {
                                p.hairline
                            } else {
                                ink.gamma_multiply(0.35_f32)
                            },
                        );
                        let chip = egui::Button::new(job)
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(6)
                            .small();
                        if ui
                            .add(chip)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if active {
                                format!("Showing {} · Click to show all categories", kind.filter())
                            } else {
                                format!(
                                    "Filter to {} ({})",
                                    kind.filter(),
                                    counted(count as u64, "match", "matches")
                                )
                            })
                            .clicked()
                        {
                            self.kind = if active { None } else { Some(kind) };
                        }
                    }
                });
            });
        }
        self.kind != previous
    }
}

struct PillSpec {
    text: String,
    fg: Color32,
    bg: Color32,
    border: Color32,
}

fn result_row(
    ui: &mut Ui,
    app: &App,
    kind: Kind,
    reference: &str,
    heading: &str,
    detail: &str,
    meta: &RowMeta<'_>,
    selected: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let width = ui.available_width().max(40.0_f32);
    let narrow = width < 260.0_f32;
    let is_persona_row = kind == Kind::Person && app.is_persona(reference);
    let actor_is_persona = !meta.actor.is_empty() && app.is_persona(meta.actor);
    let file_format = (kind == Kind::File).then(|| file_format_badge(heading));
    let row_accent = file_format.as_ref().map_or_else(|| kind.accent(), |(_, col, _)| *col);
    let row_accent_ink = p.ink(row_accent);

    // Pre-compute right-aligned pills & optional mini Astrolabe sigils so title/subtitle never collide
    let mut pills: Vec<PillSpec> = Vec::new();
    let mut inline_sigils: Vec<&str> = Vec::new();
    if !narrow {
        if let Some(reason) = meta.match_reason {
            let reason_ink = p.ink(reason.accent());
            pills.push(PillSpec {
                text: reason.label().to_owned(),
                fg: reason_ink,
                bg: reason_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                border: reason_ink.gamma_multiply(0.42_f32),
            });
        }
        match kind {
            Kind::File => {
                if let Some((_, tag_col, tag_label)) = &file_format {
                    let ink = p.ink(*tag_col);
                    pills.push(PillSpec {
                        text: (*tag_label).to_owned(),
                        fg: ink,
                        bg: ink.gamma_multiply(if dark { 0.15_f32 } else { 0.10_f32 }),
                        border: ink.gamma_multiply(0.42_f32),
                    });
                }
                if let Some(rev) = reference
                    .rsplit_once('@')
                    .and_then(|(_, n)| n.parse::<u64>().ok())
                {
                    let (fg, bg, border) = if rev > 1 {
                        let amb = p.ink(p.amber);
                        (
                            amb,
                            amb.gamma_multiply(if dark { 0.15_f32 } else { 0.10_f32 }),
                            amb.gamma_multiply(0.45_f32),
                        )
                    } else {
                        (p.muted, p.field, p.hairline)
                    };
                    pills.push(PillSpec {
                        text: format!("v{rev}"),
                        fg,
                        bg,
                        border,
                    });
                }
                if !meta.badge.is_empty() {
                    pills.push(PillSpec {
                        text: meta.badge.to_owned(),
                        fg: p.muted,
                        bg: p.plinth,
                        border: p.hairline,
                    });
                }
                if actor_is_persona {
                    inline_sigils.push(meta.actor);
                }
            }
            Kind::Person => {
                if !meta.badge.is_empty() {
                    let amb = p.ink(p.amber);
                    pills.push(PillSpec {
                        text: meta.badge.to_owned(),
                        fg: amb,
                        bg: amb.gamma_multiply(if dark { 0.16_f32 } else { 0.11_f32 }),
                        border: amb.gamma_multiply(0.46_f32),
                    });
                }
                pills.push(PillSpec {
                    text: kind.short_badge().to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.38_f32),
                });
            }
            Kind::Activity => {
                for m in meta.members.iter().take(3) {
                    inline_sigils.push(m.as_str());
                }
                let label = if meta.badge.is_empty() {
                    kind.short_badge()
                } else {
                    meta.badge
                };
                pills.push(PillSpec {
                    text: label.to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.38_f32),
                });
            }
            Kind::Delivery => {
                if !meta.badge.is_empty() {
                    pills.push(PillSpec {
                        text: meta.badge.to_owned(),
                        fg: p.muted,
                        bg: p.field,
                        border: p.hairline,
                    });
                }
                pills.push(PillSpec {
                    text: kind.short_badge().to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.38_f32),
                });
            }
            Kind::Request => {
                let label = if meta.badge.is_empty() {
                    kind.short_badge()
                } else {
                    meta.badge
                };
                pills.push(PillSpec {
                    text: label.to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.15_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.42_f32),
                });
            }
            Kind::TaskRole => {
                pills.push(PillSpec {
                    text: kind.short_badge().to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.38_f32),
                });
            }
            Kind::Event => {
                if !meta.badge.is_empty() {
                    pills.push(PillSpec {
                        text: meta.badge.to_owned(),
                        fg: p.text,
                        bg: p.plinth,
                        border: p.border,
                    });
                }
                pills.push(PillSpec {
                    text: kind.short_badge().to_owned(),
                    fg: row_accent_ink,
                    bg: row_accent_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    border: row_accent_ink.gamma_multiply(0.38_f32),
                });
            }
        }
    }

    let measured_pills: Vec<(std::sync::Arc<egui::Galley>, Color32, Color32, Color32)> = pills
        .into_iter()
        .map(|spec| {
            let galley = ui
                .painter()
                .layout_no_wrap(spec.text, FontId::monospace(9.5_f32), spec.fg);
            (galley, spec.fg, spec.bg, spec.border)
        })
        .collect();

    let sigil_size = 18.0_f32;
    let sigil_gap = 3.0_f32;
    let sigils_w = if inline_sigils.is_empty() {
        0.0_f32
    } else {
        (inline_sigils.len() as f32) * (sigil_size + sigil_gap) + 3.0_f32
    };
    let pills_w: f32 = measured_pills
        .iter()
        .map(|(g, _, _, _)| g.size().x + 10.0_f32 + 4.0_f32)
        .sum();
    let right_reserve = if narrow {
        8.0_f32
    } else {
        (pills_w + sigils_w + 10.0_f32).min(width * 0.45_f32)
    };
    let left_inset = if narrow { 10.0_f32 } else { 46.0_f32 };
    let text_max_w = (width - left_inset - right_reserve).max(40.0_f32);

    let match_bg = p
        .accent
        .gamma_multiply(if dark { 0.25_f32 } else { 0.20_f32 });
    let match_fg = if dark {
        Color32::from_rgb(255, 249, 238)
    } else {
        p.text
    };
    let title = highlighted_galley(
        ui,
        heading,
        meta.tokens,
        14.5_f32,
        p.text,
        match_fg,
        match_bg,
        text_max_w,
        if narrow { 3 } else { 1 },
    );
    let subtitle = highlighted_galley(
        ui,
        detail,
        meta.tokens,
        12.0_f32,
        p.muted,
        match_fg,
        match_bg,
        (width - left_inset - 10.0_f32).max(40.0_f32),
        if narrow { 2 } else { 1 },
    );
    let clipped = title.elided || subtitle.elided;
    let height = (title.size().y + subtitle.size().y + 14.0_f32).max(50.0_f32);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = response.hovered() || response.has_focus();

    // Row plate surface + active left accent bar
    if selected {
        let sel_fill = p
            .panel
            .lerp_to_gamma(p.accent, if dark { 0.16_f32 } else { 0.12_f32 });
        ui.painter().rect_filled(rect, 6, sel_fill);
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(1.0_f32, p.accent.gamma_multiply(0.65_f32)),
            egui::StrokeKind::Inside,
        );
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.5_f32, rect.top() + 5.0_f32),
            egui::pos2(rect.left() + 4.5_f32, rect.bottom() - 5.0_f32),
        );
        ui.painter().rect_filled(bar, 2, row_accent_ink);
    } else if hovered {
        ui.painter().rect_filled(rect, 6, p.hover);
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(0.85_f32, p.border),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(0.65_f32, p.hairline.gamma_multiply(0.55_f32)),
            egui::StrokeKind::Inside,
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(1.1_f32, p.accent),
            egui::StrokeKind::Inside,
        );
    }

    // Left Emblem: Optical Astrolabe sigil / Format Medallion / Category Icon Crest
    if !narrow {
        let emblem_rect = egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(23.0_f32, 0.0_f32),
            egui::Vec2::splat(28.0_f32),
        );
        if is_persona_row {
            app.paint_persona_sigil(ui, emblem_rect, reference, None);
        } else if let Some((ext_code, fmt_col, _)) = &file_format {
            let ink = p.ink(*fmt_col);
            ui.painter().rect_filled(
                emblem_rect,
                6,
                p.panel
                    .lerp_to_gamma(*fmt_col, if dark { 0.22_f32 } else { 0.14_f32 }),
            );
            ui.painter().rect_stroke(
                emblem_rect,
                6,
                Stroke::new(0.85_f32, ink.gamma_multiply(0.48_f32)),
                egui::StrokeKind::Inside,
            );
            let font_sz = if ext_code.len() >= 4 { 8.5_f32 } else { 9.5_f32 };
            let g = ui.painter().layout_no_wrap(
                ext_code.clone(),
                FontId::monospace(font_sz),
                ink,
            );
            ui.painter().galley(
                egui::pos2(
                    emblem_rect.center().x - g.size().x * 0.5_f32,
                    emblem_rect.center().y - g.size().y * 0.5_f32,
                ),
                g,
                ink,
            );
        } else if actor_is_persona {
            app.paint_persona_sigil(ui, emblem_rect, meta.actor, None);
        } else {
            ui.painter().rect_filled(emblem_rect, 6, p.plinth);
            ui.painter().rect_stroke(
                emblem_rect,
                6,
                Stroke::new(0.85_f32, row_accent_ink.gamma_multiply(0.38_f32)),
                egui::StrokeKind::Inside,
            );
            theme::paint_icon(
                ui.painter(),
                emblem_rect.shrink(6.0_f32),
                kind.icon(),
                row_accent_ink,
            );
        }
    }

    // Paint title + subtitle galleys
    let title_top = rect.left_top() + egui::vec2(left_inset, 6.0_f32);
    let sub_top = title_top + egui::vec2(0.0_f32, title.size().y + 3.0_f32);
    let title_center_y = title_top.y + title.size().y * 0.5_f32;
    ui.painter().galley(title_top, title, p.text);
    ui.painter().galley(sub_top, subtitle, p.muted);

    // Paint right-aligned pills + inline mini Astrolabe sigils on the title baseline
    if !narrow {
        let right_min_x = title_top.x + text_max_w + 4.0_f32;
        let mut cursor_x = rect.right() - 8.0_f32;
        for (galley, fg, bg, border) in &measured_pills {
            let pill_w = galley.size().x + 10.0_f32;
            let pill_h = (galley.size().y + 4.0_f32).max(16.0_f32);
            let pill_left = cursor_x - pill_w;
            if pill_left < right_min_x {
                break;
            }
            let pill_rect = egui::Rect::from_min_size(
                egui::pos2(pill_left, title_center_y - pill_h * 0.5_f32),
                egui::vec2(pill_w, pill_h),
            );
            ui.painter().rect(
                pill_rect,
                4,
                *bg,
                Stroke::new(0.75_f32, *border),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(
                egui::pos2(
                    pill_rect.center().x - galley.size().x * 0.5_f32,
                    pill_rect.center().y - galley.size().y * 0.5_f32,
                ),
                galley.clone(),
                *fg,
            );
            cursor_x = pill_left - 4.0_f32;
        }
        for &sigil_id in inline_sigils.iter().rev() {
            let sig_left = cursor_x - sigil_size;
            if sig_left < right_min_x {
                break;
            }
            let sig_rect = egui::Rect::from_min_size(
                egui::pos2(sig_left, title_center_y - sigil_size * 0.5_f32),
                egui::Vec2::splat(sigil_size),
            );
            app.paint_persona_sigil(ui, sig_rect, sigil_id, None);
            cursor_x = sig_left - sigil_gap;
        }
    }

    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            format!("{heading} · {detail}"),
        )
    });
    response.context_menu(|ui| {
        ui.small(reference);
        if ui.button("Copy reference").clicked() {
            ui.ctx().copy_text(reference.to_owned());
            ui.close();
        }
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if clipped {
        response.on_hover_ui(|ui| {
            let viewport = ui.ctx().content_rect();
            let hover_w = (viewport.width() - 24.0_f32).clamp(1.0_f32, 460.0_f32);
            ui.set_max_width(hover_w);
            // Hover popups close on wheel input. Offer an honest bounded
            // preview rather than a scrollbar that cannot remain usable.
            let preview = |text: &str, font_size: f32, color: Color32, rows: usize| {
                let mut job = egui::text::LayoutJob::simple(
                    text.to_owned(),
                    FontId::proportional(font_size),
                    color,
                    hover_w,
                );
                job.wrap.max_rows = rows;
                job
            };
            let rows = ((viewport.height() * 0.35_f32) / 20.0_f32)
                .floor()
                .clamp(1.0_f32, 6.0_f32) as usize;
            ui.add(
                egui::Label::new(preview(heading, 15.0_f32, ui.visuals().text_color(), rows))
                    .wrap()
                    .show_tooltip_when_elided(false),
            );
            ui.add(
                egui::Label::new(preview(detail, 12.5_f32, ui.visuals().weak_text_color(), 2))
                    .wrap()
                    .show_tooltip_when_elided(false),
            );
            ui.weak("Open result for full details");
        })
    } else {
        response
    }
}

fn file_format_badge(path: &str) -> (String, Color32, &'static str) {
    let filename = path.rsplit('/').next().unwrap_or(path);
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let is_gerber = matches!(
        ext.as_str(),
        "gbr"
            | "ger"
            | "gerber"
            | "gbrjob"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gtp"
            | "gbp"
            | "gko"
            | "gml"
            | "gm1"
            | "exc"
    ) || ecosystem::is_numbered_gerber_ext(&ext);
    if is_gerber {
        let code = if !ext.is_empty() && ext.len() <= 4 {
            ext.to_ascii_uppercase()
        } else {
            "GBR".to_owned()
        };
        return (code, GERBER_COLOR, "GERBER");
    }
    match ext.as_str() {
        "kicad_pcb" => ("PCB".to_owned(), EDA_COLOR, "EDA"),
        "kicad_sch" => ("SCH".to_owned(), EDA_COLOR, "EDA"),
        "kicad_pro" | "kicad_prl" => ("KPRO".to_owned(), EDA_COLOR, "EDA"),
        "kicad_sym" => ("SYM".to_owned(), EDA_COLOR, "EDA"),
        "kicad_mod" => ("MOD".to_owned(), EDA_COLOR, "EDA"),
        "markdown" => ("MD".to_owned(), TEAL, "MD"),
        "sqlite3" | "sqlite" => ("SQL".to_owned(), PURPLE, "DATA"),
        _ => {
            let (tag, col) = ecosystem::format_pill(path);
            let code = if !ext.is_empty() && ext.len() <= 4 {
                ext.to_ascii_uppercase()
            } else {
                tag.to_owned()
            };
            (code, col, tag)
        }
    }
}

fn match_spans(text: &str, tokens: &[&str]) -> Vec<(usize, usize)> {
    if tokens.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let mut folded = String::with_capacity(text.len());
    let mut byte_map: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lc in ch.to_lowercase() {
            let mut buf = [0u8; 4];
            let encoded = lc.encode_utf8(&mut buf);
            folded.push_str(encoded);
            for _ in 0..encoded.len() {
                byte_map.push((orig_start, orig_end));
            }
        }
    }
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &tok in tokens {
        if tok.is_empty() {
            continue;
        }
        let mut search_from = 0usize;
        while let Some(rel) = folded[search_from..].find(tok) {
            let f_start = search_from + rel;
            let f_end = f_start + tok.len();
            if let (Some(&(o_start, _)), Some(&(_, o_end))) =
                (byte_map.get(f_start), byte_map.get(f_end.saturating_sub(1)))
            {
                if o_start < o_end
                    && text.is_char_boundary(o_start)
                    && text.is_char_boundary(o_end)
                {
                    spans.push((o_start, o_end));
                }
            }
            search_from = f_end.max(search_from + 1);
            while search_from < folded.len() && !folded.is_char_boundary(search_from) {
                search_from += 1;
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

#[allow(clippy::too_many_arguments)]
fn highlighted_galley(
    ui: &Ui,
    text: &str,
    tokens: &[&str],
    font_size: f32,
    base_color: Color32,
    match_fg: Color32,
    match_bg: Color32,
    max_width: f32,
    max_rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let font_id = FontId::proportional(font_size);
    let spans = match_spans(text, tokens);
    let mut job = egui::text::LayoutJob::default();
    if spans.is_empty() {
        job.append(text, 0.0_f32, egui::TextFormat::simple(font_id, base_color));
    } else {
        let base_fmt = egui::TextFormat::simple(font_id.clone(), base_color);
        let mut match_fmt = egui::TextFormat::simple(font_id, match_fg);
        match_fmt.background = match_bg;
        let mut cursor = 0usize;
        for (start, end) in spans {
            if start > cursor {
                job.append(&text[cursor..start], 0.0_f32, base_fmt.clone());
            }
            if end > start {
                job.append(&text[start..end], 0.0_f32, match_fmt.clone());
            }
            cursor = end;
        }
        if cursor < text.len() {
            job.append(&text[cursor..], 0.0_f32, base_fmt);
        }
    }
    job.wrap.max_width = max_width.max(1.0_f32);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = max_rows == 1;
    ui.painter().layout_job(job)
}

fn paint_keycap(ui: &mut Ui, key: &str, p: theme::Palette) {
    let galley = ui
        .painter()
        .layout_no_wrap(key.to_owned(), FontId::monospace(9.5_f32), p.text);
    let pad = egui::vec2(5.0_f32, 2.0_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).max(18.0_f32),
        (galley.size().y + pad.y * 2.0_f32).max(16.0_f32),
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        4,
        p.field,
        Stroke::new(0.75_f32, p.border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        p.text,
    );
}

fn keycap_hint(ui: &mut Ui, key: &str, action: &str) {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0_f32;
        paint_keycap(ui, key, p);
        ui.label(RichText::new(action).size(11.0_f32).color(p.muted));
    });
}
