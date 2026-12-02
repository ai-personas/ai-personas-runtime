//! Workspace-wide Deliveries Showcase Hub: filter, compare, quick-preview,
//! and export everything personas have formally delivered across activities.
use super::*;
use ecosystem::format_pill;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FilterMode {
    #[default]
    All,
    Checked,
    Reviewed,
    Unreviewed,
    WithOpenItems,
    CompleteClaims,
    Partial,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SortMode {
    #[default]
    Newest,
    MostFiles,
}

#[derive(Default)]
pub(super) struct Hub {
    query: String,
    activity: Option<String>,
    owner: Option<String>,
    selected_format: String,
    filter: FilterMode,
    sort: SortMode,
    page: usize,
}

impl Hub {
    fn has_active_filters(&self) -> bool {
        !self.query.trim().is_empty()
            || self.activity.is_some()
            || self.owner.is_some()
            || !self.selected_format.is_empty()
            || self.filter != FilterMode::All
    }

    fn clear_filters(&mut self) {
        self.query.clear();
        self.activity = None;
        self.owner = None;
        self.selected_format.clear();
        self.filter = FilterMode::All;
        self.page = 0;
    }
}

enum HubAction {
    OpenDelivery(String, String),
    OpenFile { delivery: String, work: String, file: String },
    OpenActivity(String),
    OpenPerson(String),
    SaveHandoff(String, String, usize),
    SaveZip(String, String),
    Feedback { reference: String, work: String, owner: String, title: String },
    ExportAll,
}

fn delivery_has_format(
    body: &Value,
    asset_paths: &BTreeMap<String, String>,
    selected_format: &str,
) -> bool {
    if selected_format.is_empty() {
        return true;
    }
    body["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|f| {
            let path = asset_paths.get(f).map(String::as_str).unwrap_or(f);
            format_pill(path).0 == selected_format
        })
}

impl App {
    fn delivery_is_reviewed(&self, href: &str) -> bool {
        self.snapshot.status["delivery_reviews"][href]["decision_count"]
            .as_u64()
            .unwrap_or(0)
            > 0
    }

    fn delivery_matches_base(
        &self,
        rec: &Value,
        asset_paths: &BTreeMap<String, String>,
        needle: &str,
    ) -> bool {
        let b = &rec["body"];
        let href = inbox::handle(rec);
        if self
            .deliveries_hub
            .activity
            .as_deref()
            .is_some_and(|w| s(b, "work") != w)
        {
            return false;
        }
        if self
            .deliveries_hub
            .owner
            .as_deref()
            .is_some_and(|o| s(b, "owner") != o)
        {
            return false;
        }
        if !delivery_has_format(b, asset_paths, &self.deliveries_hub.selected_format) {
            return false;
        }
        if needle.is_empty() {
            return true;
        }
        if s(b, "title").to_lowercase().contains(needle)
            || s(b, "supported_use").to_lowercase().contains(needle)
            || self.label(s(b, "owner")).to_lowercase().contains(needle)
            || href.to_lowercase().contains(needle)
        {
            return true;
        }
        b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|f| {
                asset_paths
                    .get(f)
                    .map(|path| path.to_lowercase().contains(needle))
                    .unwrap_or(false)
            })
    }

    fn delivery_matches_filter(&self, rec: &Value, mode: FilterMode) -> bool {
        let b = &rec["body"];
        let href = inbox::handle(rec);
        match mode {
            FilterMode::All => true,
            FilterMode::Checked => !self.home_index.receiving_checks(&href).is_empty(),
            FilterMode::Reviewed => self.delivery_is_reviewed(&href),
            FilterMode::Unreviewed => !self.delivery_is_reviewed(&href),
            FilterMode::WithOpenItems => b["remaining"].as_array().is_some_and(|r| !r.is_empty()),
            FilterMode::CompleteClaims => s(b, "scope") == "claimed_complete",
            FilterMode::Partial => s(b, "scope") == "partial",
        }
    }

    pub(super) fn deliveries_hub(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let all = self.records("deliveries").to_vec();
        let asset_paths: BTreeMap<String, String> = self
            .snapshot
            .assets
            .iter()
            .map(|a| (s(a, "reference").to_owned(), s(&a["body"], "path").to_owned()))
            .collect();

        let total_deliveries = all.len();
        let total_files: usize = all
            .iter()
            .map(|d| d["body"]["artifacts"].as_array().map_or(0, Vec::len))
            .sum();
        let checked_count = all
            .iter()
            .filter(|d| !self.home_index.receiving_checks(&inbox::handle(d)).is_empty())
            .count();
        let reviewed_count = all
            .iter()
            .filter(|d| self.delivery_is_reviewed(&inbox::handle(d)))
            .count();

        // Dynamically collect format_pill tags strictly from files present across workspace deliveries
        let mut available_formats: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        for rec in &all {
            let mut seen: BTreeSet<&'static str> = BTreeSet::new();
            for f in rec["body"]["artifacts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let path = asset_paths.get(f).map(String::as_str).unwrap_or(f);
                let (tag, col) = format_pill(path);
                if seen.insert(tag) {
                    available_formats.entry(tag).or_insert((0, col)).0 += 1;
                }
            }
        }

        let mut action: Option<HubAction> = None;

        egui::ScrollArea::vertical()
            .id_salt("deliveries-hub-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Hero header (responsive: avoids right-to-left overlap on narrow widths)
                let hero_badges = |ui: &mut Ui, action: &mut Option<HubAction>| {
                    theme::badge(ui, &counted(total_deliveries as u64, "edition", "editions"), theme::ACCENT);
                    theme::badge(ui, &format!("{total_files} listed files"), TEAL);
                    theme::badge(ui, &format!("✓ {checked_count} receiving checks"), theme::GREEN);
                    theme::badge(ui, &format!("{reviewed_count} reviewed"), PURPLE);
                    if ui
                        .add_enabled(total_deliveries > 0, egui::Button::new("Export deliveries…"))
                        .clicked()
                    {
                        *action = Some(HubAction::ExportAll);
                    }
                };
                if ui.available_width() >= 760. {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            eyebrow(ui, "PERSONA STUDIO  /  DELIVERIES SHOWCASE");
                            ui.label(design::display("Deliveries", 30.).color(p.text));
                        });
                        design::action_at_right(ui, |ui| {
                            ui.horizontal_wrapped(|ui| hero_badges(ui, &mut action));
                        });
                    });
                } else {
                    eyebrow(ui, "PERSONA STUDIO  /  DELIVERIES SHOWCASE");
                    ui.label(design::display("Deliveries", 28.).color(p.text));
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| hero_badges(ui, &mut action));
                }
                ui.add_space(8.);

                // Filter & Search bar
                let base_indices: Vec<usize> = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.deliveries_hub.query)
                                        .hint_text("Search title, author, file path, supported use…")
                                        .desired_width(ui.available_width().clamp(180., 310.)),
                                )
                                .changed()
                            {
                                self.deliveries_hub.page = 0;
                            }

                            // Activity selector
                            let act_label = self
                                .deliveries_hub
                                .activity
                                .as_deref()
                                .and_then(|w| self.home_index.activity(w))
                                .map(|a| home::short_text(&a.title, 28))
                                .unwrap_or_else(|| "All activities".into());
                            egui::ComboBox::from_id_salt("hub-activity-filter")
                                .selected_text(act_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.activity.is_none(), "All activities")
                                        .clicked()
                                    {
                                        self.deliveries_hub.activity = None;
                                        self.deliveries_hub.page = 0;
                                    }
                                    for a in &self.home_index.activities {
                                        let sel = self.deliveries_hub.activity.as_deref() == Some(&a.id);
                                        if ui
                                            .selectable_label(sel, home::short_text(&a.title, 44))
                                            .clicked()
                                        {
                                            self.deliveries_hub.activity = Some(a.id.clone());
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                });

                            // Author selector
                            let owner_label = self
                                .deliveries_hub
                                .owner
                                .as_deref()
                                .map(|id| self.label(id).to_owned())
                                .unwrap_or_else(|| "All issuers".into());
                            let persona_choices: Vec<(String, String)> = self
                                .records("personas")
                                .iter()
                                .map(|pr| {
                                    let id = s(&pr["body"], "id").to_owned();
                                    let label = self.label(&id).to_owned();
                                    (id, label)
                                })
                                .collect();
                            egui::ComboBox::from_id_salt("hub-owner-filter")
                                .selected_text(owner_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.owner.is_none(), "All issuers")
                                        .clicked()
                                    {
                                        self.deliveries_hub.owner = None;
                                        self.deliveries_hub.page = 0;
                                    }
                                    for (id, label) in &persona_choices {
                                        let sel = self.deliveries_hub.owner.as_deref() == Some(id.as_str());
                                        if ui.selectable_label(sel, label).clicked() {
                                            self.deliveries_hub.owner = Some(id.clone());
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                });

                            // Dynamic format selector (strictly from format_pill tags present in workspace deliveries)
                            let selected_format_color = available_formats
                                .iter()
                                .find_map(|(&tag, &(_, col))| {
                                    (tag == self.deliveries_hub.selected_format.as_str()).then_some(col)
                                });
                            let format_label = if self.deliveries_hub.selected_format.is_empty() {
                                RichText::new("All formats")
                            } else if let Some(col) = selected_format_color {
                                RichText::new(format!("Format · {}", self.deliveries_hub.selected_format))
                                    .strong()
                                    .color(p.ink(col))
                            } else {
                                RichText::new(format!("Format · {}", self.deliveries_hub.selected_format)).strong()
                            };
                            egui::ComboBox::from_id_salt("hub-format-filter")
                                .selected_text(format_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.selected_format.is_empty(), "All formats")
                                        .clicked()
                                    {
                                        self.deliveries_hub.selected_format.clear();
                                        self.deliveries_hub.page = 0;
                                    }
                                    for (&tag, &(count, col)) in &available_formats {
                                        let sel = self.deliveries_hub.selected_format == tag;
                                        let text = RichText::new(format!("{tag} · {count}")).color(p.ink(col));
                                        if ui.selectable_label(sel, text).clicked() {
                                            self.deliveries_hub.selected_format = tag.to_owned();
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                    if available_formats.is_empty() {
                                        ui.label(
                                            RichText::new("No file formats yet")
                                                .size(theme::SMALL_TEXT)
                                                .color(p.muted),
                                        );
                                    }
                                });

                            // Sort
                            egui::ComboBox::from_id_salt("hub-sort")
                                .selected_text(match self.deliveries_hub.sort {
                                    SortMode::Newest => "Newest first",
                                    SortMode::MostFiles => "Most files",
                                })
                                .show_ui(ui, |ui| {
                                    let newest_changed = ui
                                        .selectable_value(&mut self.deliveries_hub.sort, SortMode::Newest, "Newest first")
                                        .changed();
                                    let files_changed = ui
                                        .selectable_value(&mut self.deliveries_hub.sort, SortMode::MostFiles, "Most files")
                                        .changed();
                                    if newest_changed || files_changed {
                                        self.deliveries_hub.page = 0;
                                    }
                                });
                        });

                        let needle = self.deliveries_hub.query.trim().to_lowercase();
                        let base_indices: Vec<usize> = self
                            .home_index
                            .deliveries
                            .iter()
                            .copied()
                            .filter(|&i| {
                                all.get(i).is_some_and(|rec| {
                                    self.delivery_matches_base(rec, &asset_paths, &needle)
                                })
                            })
                            .collect();

                        let count_all = base_indices.len();
                        let mut count_checked = 0usize;
                        let mut count_reviewed = 0usize;
                        let mut count_unreviewed = 0usize;
                        let mut count_open_items = 0usize;
                        let mut count_complete = 0usize;
                        let mut count_partial = 0usize;
                        for &i in &base_indices {
                            let rec = &all[i];
                            let b = &rec["body"];
                            let href = inbox::handle(rec);
                            if !self.home_index.receiving_checks(&href).is_empty() {
                                count_checked += 1;
                            }
                            if self.delivery_is_reviewed(&href) {
                                count_reviewed += 1;
                            } else {
                                count_unreviewed += 1;
                            }
                            if b["remaining"].as_array().is_some_and(|r| !r.is_empty()) {
                                count_open_items += 1;
                            }
                            match s(b, "scope") {
                                "claimed_complete" => count_complete += 1,
                                "partial" => count_partial += 1,
                                _ => {}
                            }
                        }

                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            for (mode, label, count) in [
                                (FilterMode::All, "All", count_all),
                                (FilterMode::Checked, "Checked", count_checked),
                                (FilterMode::Reviewed, "Reviewed", count_reviewed),
                                (FilterMode::Unreviewed, "Unreviewed", count_unreviewed),
                                (FilterMode::WithOpenItems, "With open items", count_open_items),
                                (FilterMode::CompleteClaims, "Claimed complete", count_complete),
                                (FilterMode::Partial, "Partial", count_partial),
                            ] {
                                let selected = self.deliveries_hub.filter == mode;
                                let text = if selected {
                                    RichText::new(format!("{label} · {count}")).strong()
                                } else if count == 0 {
                                    RichText::new(format!("{label} · {count}")).color(p.muted)
                                } else {
                                    RichText::new(format!("{label} · {count}")).color(p.text)
                                };
                                if ui
                                    .selectable_label(selected, text)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.deliveries_hub.filter = mode;
                                    self.deliveries_hub.page = 0;
                                }
                            }
                        });

                        base_indices
                    })
                    .inner;

                // Filter by selected mode and order indices
                let mut indices: Vec<usize> = base_indices
                    .into_iter()
                    .filter(|&i| {
                        all.get(i).is_some_and(|rec| {
                            self.delivery_matches_filter(rec, self.deliveries_hub.filter)
                        })
                    })
                    .collect();

                if self.deliveries_hub.sort == SortMode::MostFiles {
                    indices.sort_by_key(|&i| {
                        std::cmp::Reverse(
                            all[i]["body"]["artifacts"]
                                .as_array()
                                .map_or(0, Vec::len),
                        )
                    });
                }

                // Inline count & filter reset strip
                let mut cleared = false;
                if total_deliveries > 0 || self.deliveries_hub.has_active_filters() {
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Showing {} of {}",
                                number(indices.len() as u64),
                                counted(total_deliveries as u64, "edition", "editions")
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        );
                        if self.deliveries_hub.has_active_filters() {
                            ui.add_space(4.);
                            let clear_ink = p.ink(theme::ACCENT);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Clear filters")
                                            .size(theme::SMALL_TEXT)
                                            .color(clear_ink),
                                    )
                                    .fill(p.panel)
                                    .stroke(Stroke::new(0.8_f32, clear_ink.gamma_multiply(0.45)))
                                    .corner_radius(5),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.deliveries_hub.clear_filters();
                                cleared = true;
                            }
                        }
                    });
                }
                if cleared {
                    indices = self
                        .home_index
                        .deliveries
                        .iter()
                        .copied()
                        .filter(|&i| i < all.len())
                        .collect();
                    if self.deliveries_hub.sort == SortMode::MostFiles {
                        indices.sort_by_key(|&i| {
                            std::cmp::Reverse(
                                all[i]["body"]["artifacts"]
                                    .as_array()
                                    .map_or(0, Vec::len),
                            )
                        });
                    }
                }
                ui.add_space(8.);

                if indices.is_empty() {
                    card(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add_space(16.);
                        if total_deliveries == 0 {
                            ui.strong("No deliveries have been issued in this workspace yet.");
                            ui.add_space(4.);
                            ui.label(
                                RichText::new("Deliveries will appear here as personas issue completed packages.")
                                    .color(p.muted),
                            );
                        } else {
                            ui.strong("No deliveries match the current filters.");
                            ui.add_space(4.);
                            ui.label(
                                RichText::new("Adjust your search, format, or filter tab, or clear filters to see every issued edition.")
                                    .color(p.muted),
                            );
                        }
                        if self.deliveries_hub.has_active_filters() {
                            ui.add_space(8.);
                            let clear_ink = p.ink(theme::ACCENT);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Clear filters")
                                            .color(clear_ink),
                                    )
                                    .fill(p.field)
                                    .stroke(Stroke::new(0.8_f32, clear_ink.gamma_multiply(0.45)))
                                    .corner_radius(5),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.deliveries_hub.clear_filters();
                            }
                        }
                        ui.add_space(16.);
                    });
                    return;
                }

                const PAGE: usize = 8;
                let last_page = (indices.len() - 1) / PAGE;
                self.deliveries_hub.page = self.deliveries_hub.page.min(last_page);
                let slice = &indices[self.deliveries_hub.page * PAGE..((self.deliveries_hub.page + 1) * PAGE).min(indices.len())];

                let cols = if ui.available_width() >= 920. { 2 } else { 1 };
                let gap = 12.;
                let card_w = (ui.available_width() - gap * (cols - 1) as f32) / cols as f32;

                for row in slice.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &idx in row {
                            let rec = &all[idx];
                            ui.vertical(|ui| {
                                ui.set_width(card_w);
                                self.delivery_showcase_card(ui, rec, &asset_paths, &mut action);
                            });
                        }
                    });
                    ui.add_space(12.);
                }

                if last_page > 0 {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(self.deliveries_hub.page > 0, egui::Button::new("← Previous"))
                            .clicked()
                        {
                            self.deliveries_hub.page -= 1;
                        }
                        ui.small(format!(
                            "Page {} of {} ({} matching)",
                            self.deliveries_hub.page + 1,
                            last_page + 1,
                            indices.len()
                        ));
                        if ui
                            .add_enabled(self.deliveries_hub.page < last_page, egui::Button::new("Next →"))
                            .clicked()
                        {
                            self.deliveries_hub.page += 1;
                        }
                    });
                }
            });

        match action {
            Some(HubAction::OpenDelivery(reference, work)) => self.open_home_delivery(&reference, &work),
            Some(HubAction::OpenFile { delivery, work, file }) => {
                self.open_home_delivery(&delivery, &work);
                self.delivery_desk.select_file_reference(&delivery, &file);
            }
            Some(HubAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(HubAction::OpenPerson(id)) => self.show_person(&id),
            Some(HubAction::SaveHandoff(reference, title, count)) => {
                self.save_delivery_handoff(&reference, &title, count);
            }
            Some(HubAction::SaveZip(reference, title)) => self.export_package(&reference, &title),
            Some(HubAction::Feedback { reference, work, owner, title }) => {
                self.open_delivery_feedback(&reference, &work, &owner, &title);
            }
            Some(HubAction::ExportAll) => self.export_deliveries(),
            None => {}
        }
    }

    fn delivery_showcase_card(
        &self,
        ui: &mut Ui,
        rec: &Value,
        asset_paths: &BTreeMap<String, String>,
        action: &mut Option<HubAction>,
    ) {
        let p = theme::palette(ui);
        let b = &rec["body"];
        let href = inbox::handle(rec);
        let owner = s(b, "owner");
        let work = s(b, "work");
        let title_txt = s(b, "title");
        let hue = persona_color(owner);
        let ink = p.ink(hue);
        let (scope_label, scope_tint) = delivery_desk::scope(b);
        let files: Vec<&str> = b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let checks = self.home_index.receiving_checks(&href).len();
        let issued_utc = self
            .indexed_issue(&href, b)
            .and_then(|e| e["created_utc"].as_str())
            .unwrap_or("");
        let gaps = b["remaining"].as_array().map_or(0, Vec::len);

        // Compute format composition
        let mut counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        for f in &files {
            let path = asset_paths.get(*f).map(String::as_str).unwrap_or(f);
            let (tag, col) = format_pill(path);
            counts.entry(tag).or_insert((0, col)).0 += 1;
        }

        let frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // Top attribution + badges row
                ui.horizontal_wrapped(|ui| {
                    let owner_label = self.label(owner);
                    let clickable_owner = !owner.is_empty();
                    let (av, av_resp) = ui.allocate_exact_size(
                        egui::vec2(24., 24.),
                        if clickable_owner { egui::Sense::click() } else { egui::Sense::hover() },
                    );
                    design::persona_mark(ui, av, owner_label, hue);
                    if clickable_owner {
                        if av_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {owner_label} profile"))
                            .clicked()
                        {
                            *action = Some(HubAction::OpenPerson(owner.to_owned()));
                        }
                        let name_resp = ui
                            .add(
                                egui::Label::new(RichText::new(owner_label).strong().color(ink))
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {owner_label} profile"));
                        if name_resp.hovered() {
                            let nr = name_resp.rect;
                            ui.painter().line_segment(
                                [egui::pos2(nr.left(), nr.bottom() - 1.), egui::pos2(nr.right(), nr.bottom() - 1.)],
                                Stroke::new(1.0_f32, ink.gamma_multiply(0.75)),
                            );
                        }
                        if name_resp.clicked() {
                            *action = Some(HubAction::OpenPerson(owner.to_owned()));
                        }
                    } else {
                        ui.label(RichText::new(owner_label).strong().color(ink));
                    }
                    if let Some((_, rev)) = href.rsplit_once('@') {
                        theme::badge(ui, &format!("v{rev}"), p.muted);
                    }
                    theme::badge(ui, scope_label, scope_tint);
                    if checks > 0 {
                        theme::badge(ui, &format!("✓ {checks} check{}", if checks == 1 { "" } else { "s" }), theme::GREEN);
                    }
                    if !issued_utc.is_empty() {
                        ui.weak(issued_utc);
                    }
                });
                ui.add_space(5.);

                // Prominent title
                if ui
                    .add(
                        egui::Label::new(RichText::new(title_txt).size(17.).strong().color(p.text))
                            .wrap()
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&href)
                    .clicked()
                {
                    *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                }

                // Activity provenance link
                if let Some(act) = self.home_index.activity(work) {
                    if ui
                        .link(RichText::new(format!("Activity · {}", home::short_text(&act.title, 62))).small())
                        .on_hover_text(&act.title)
                        .clicked()
                    {
                        *action = Some(HubAction::OpenActivity(work.to_owned()));
                    }
                }
                ui.add_space(6.);

                // Proportional Visual File Composition Bar (normalized + hover summary)
                if !files.is_empty() {
                    let bar_w = ui.available_width();
                    let (bar_r, bar_resp) = ui.allocate_exact_size(egui::vec2(bar_w, 7.), egui::Sense::hover());
                    let bp = ui.painter();
                    bp.rect_filled(bar_r, 3.5, p.field);
                    let total_f = files.len() as f32;
                    let raw: Vec<(&'static str, usize, Color32, f32)> = counts
                        .iter()
                        .map(|(&tag, &(n, col))| (tag, n, col, (bar_w * (n as f32 / total_f)).max(6.)))
                        .collect();
                    let sum_w: f32 = raw.iter().map(|r| r.3).sum::<f32>().max(1.);
                    let scale = if sum_w > bar_w { bar_w / sum_w } else { 1. };
                    let mut x = bar_r.left();
                    for (idx, &(_tag, _n, col, w)) in raw.iter().enumerate() {
                        let is_last = idx + 1 == raw.len();
                        let next_x = if is_last { bar_r.right() } else { (x + w * scale).min(bar_r.right()) };
                        let seg = egui::Rect::from_min_max(
                            egui::pos2(x, bar_r.top()),
                            egui::pos2(next_x, bar_r.bottom()),
                        );
                        bp.rect_filled(seg, if idx == 0 || is_last { 2.5 } else { 0. }, p.ink(col));
                        if !is_last && next_x < bar_r.right() {
                            bp.vline(next_x, bar_r.y_range(), Stroke::new(1.0_f32, p.panel));
                        }
                        x = next_x;
                    }
                    let summary = counts
                        .iter()
                        .map(|(tag, (n, _))| format!("{n} {tag}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    bar_resp.on_hover_text(format!("{} — {summary}", counted(files.len() as u64, "file", "files")));
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.small(counted(files.len() as u64, "file", "files"));
                        for (tag, (n, col)) in &counts {
                            theme::badge(ui, &format!("{n} {tag}"), *col);
                        }
                    });
                }

                // Supported use excerpt
                let use_txt = s(b, "supported_use");
                if !use_txt.is_empty() {
                    ui.add_space(5.);
                    ui.add(
                        egui::Label::new(RichText::new(home::short_text(use_txt, 175)).size(13.).color(p.muted))
                            .wrap(),
                    );
                }

                // Quick-open file chips (basename visible, full path on hover)
                if !files.is_empty() {
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        for f in files.iter().take(6) {
                            let path = asset_paths.get(*f).map(String::as_str).unwrap_or(f);
                            let (tag, col) = format_pill(path);
                            let basename = ai_personas::library_folders::split(path).1;
                            let short_name = home::short_text(basename, 26);
                            let btn = egui::Button::new(
                                RichText::new(format!("{tag} · {short_name}")).size(11.5).color(p.text),
                            )
                            .fill(p.field)
                            .stroke(Stroke::new(0.8_f32, p.ink(col).gamma_multiply(0.45)))
                            .corner_radius(5);
                            if ui.add(btn).on_hover_text(format!("Preview {path}\n{f}")).clicked() {
                                *action = Some(HubAction::OpenFile {
                                    delivery: href.clone(),
                                    work: work.to_owned(),
                                    file: (*f).to_owned(),
                                });
                            }
                        }
                        if files.len() > 6
                            && ui
                                .link(RichText::new(format!("+{} more", files.len() - 6)).small())
                                .clicked()
                        {
                            *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                        }
                    });
                }

                let review = &self.snapshot.status["delivery_reviews"][&href];
                let has_review = review["accepted"].as_bool().is_some();
                if has_review || gaps > 0 {
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        edition_review::summary(ui, review);
                        if gaps > 0 {
                            theme::badge(
                                ui,
                                &format!("{} open item{}", gaps, if gaps == 1 { "" } else { "s" }),
                                theme::ACCENT,
                            );
                        }
                    });
                }

                ui.add_space(6.);
                ui.separator();
                ui.add_space(5.);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(theme::primary("Inspect package →")).clicked() {
                        *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                    }
                    if ui.button("Save handoff…").clicked() {
                        *action = Some(HubAction::SaveHandoff(href.clone(), title_txt.to_owned(), files.len()));
                    }
                    if files.len() > 1 && ui.button("Save ZIP…").clicked() {
                        *action = Some(HubAction::SaveZip(href.clone(), title_txt.to_owned()));
                    }
                    if ui.button("Feedback…").clicked() {
                        *action = Some(HubAction::Feedback {
                            reference: href.clone(),
                            work: work.to_owned(),
                            owner: owner.to_owned(),
                            title: title_txt.to_owned(),
                        });
                    }
                });
            });

        // Colored top accent bar per issuer (cleanly inset from rounded corners)
        let r = frame.response.rect;
        if r.width() > 24. {
            ui.painter().line_segment(
                [
                    egui::pos2(r.left() + 12., r.top() + 1.5),
                    egui::pos2(r.right() - 12., r.top() + 1.5),
                ],
                Stroke::new(2.5_f32, ink),
            );
        }
    }
}
