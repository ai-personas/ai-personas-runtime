//! Browse handoffs by edition, not by the union of the asset revisions they list.
use super::*;
use crate::desktop::renderers::probe_path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArtifactView {
    Retained,
    Editions,
    Workspace,
}

#[derive(Default)]
pub(super) struct List {
    work: String,
    query: String,
    generation: Option<u64>,
    matches: Vec<(usize, Option<String>)>,
    page: usize,
}

impl App {
    pub(super) fn browse_editions(&mut self) {
        self.clear_file_preview();
        self.artifact_mode = ArtifactView::Editions;
        self.tool = Some(Tool::Artifacts);
    }

    /// A projected notice for navigation, not the verification done at read/save.
    pub(super) fn indexed_issue(&self, reference: &str, body: &Value) -> Option<&Value> {
        let seq = self.home_index.delivery_issue(reference)?;
        let i = self
            .events
            .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            .ok()?;
        let e = &self.events[i];
        (e["actor"] == body["owner"]
            && e["work"] == body["work"]
            && e["body"]["title"] == body["title"]
            && e["body"]["scope"] == body["scope"])
            .then_some(e)
    }

    fn matching_editions(&self, needle: &str) -> Vec<(usize, Option<String>)> {
        let Some(activity) = self.home_index.activity(&self.work) else {
            return Vec::new();
        };
        // Projected paths are for discovery only. Do not open a retained file
        // as a stand-in for this edition, even when its digest is identical.
        let paths: BTreeMap<_, _> = self
            .snapshot
            .assets
            .iter()
            .filter(|_| !needle.is_empty())
            .map(|a| (s(a, "reference"), s(&a["body"], "path")))
            .collect();
        activity
            .deliveries
            .iter()
            .copied()
            .filter_map(|index| {
                let d = self.records("deliveries").get(index)?;
                let body = &d["body"];
                if needle.is_empty()
                    || [
                        s(body, "title"),
                        self.label(s(body, "owner")),
                        &inbox::handle(d),
                    ]
                    .iter()
                    .any(|t| t.to_lowercase().contains(needle))
                {
                    return Some((index, None));
                }
                body["artifacts"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .find_map(|r| {
                        let path = paths.get(r).copied().filter(|s| !s.is_empty()).unwrap_or(r);
                        (path.to_lowercase().contains(needle) || r.to_lowercase().contains(needle))
                            .then(|| (index, Some(path.to_owned())))
                    })
            })
            .collect()
    }

    fn edition_activity_picker(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let mut activities: Vec<(String, String, usize)> = self
            .home_index
            .activities
            .iter()
            .map(|a| (a.id.clone(), a.title.clone(), a.deliveries.len()))
            .collect();
        if activities.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No activities yet",
                "Once an activity starts and issues handoffs, its editions will appear here.",
                |_| {},
            );
            return;
        }
        // Surface activities with recorded editions first.
        activities.sort_by_key(|(_, _, n)| std::cmp::Reverse(*n));
        let mut pick: Option<String> = None;
        let card_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(680.0_f32));
                ui.label(
                    RichText::new("Select an activity")
                        .size(15.5_f32)
                        .strong()
                        .color(p.text),
                );
                ui.label(
                    RichText::new("Choose an activity below to inspect its issued handoff editions.")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
                ui.add_space(8.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("edition-activity-picker")
                    .max_height((ui.available_height() - 16.0_f32).max(160.0_f32))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 5.0_f32;
                        for (id, title, deliveries) in &activities {
                            let row_w = ui.available_width().max(120.0_f32);
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(row_w, 38.0_f32),
                                egui::Sense::click(),
                            );
                            let hovered = resp.hovered() || resp.has_focus();
                            let fill = if hovered { p.hover } else { p.field };
                            let border = if resp.has_focus() {
                                p.accent
                            } else if hovered {
                                p.border.lerp_to_gamma(p.muted, 0.4_f32)
                            } else {
                                p.hairline
                            };
                            ui.painter().rect(
                                rect,
                                6.0_f32,
                                fill,
                                Stroke::new(1.0_f32, border),
                                egui::StrokeKind::Inside,
                            );
                            let inner = rect.shrink2(egui::vec2(10.0_f32, 4.0_f32));
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(inner)
                                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                                |ui| {
                                    ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                                    let tone = if *deliveries > 0 { TEAL } else { p.muted };
                                    design::pill_tag(
                                        ui,
                                        &counted(*deliveries as u64, "edition", "editions"),
                                        tone,
                                        true,
                                        *deliveries > 0,
                                    );
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(excerpt(title, 96))
                                                        .size(13.5_f32)
                                                        .strong()
                                                        .color(p.ink_on(p.text, fill)),
                                                )
                                                .truncate()
                                                .selectable(false)
                                                .sense(egui::Sense::hover()),
                                            );
                                        },
                                    );
                                },
                            );
                            let resp = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(title);
                            if resp.clicked() {
                                pick = Some(id.clone());
                            }
                        }
                    });
            })
            .response;
        design::specimen_card_chrome(ui.painter(), card_resp.rect, 8.0_f32, None, p, dark);
        if let Some(work_id) = pick {
            self.select_activity(&work_id);
        }
    }

    pub(super) fn edition_library(&mut self, ui: &mut Ui) {
        const PAGE: usize = 12;
        if self.edition_list.work != self.work {
            self.edition_list = List {
                work: self.work.clone(),
                ..Default::default()
            };
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        ui.horizontal(|ui| {
            let switcher_works: Option<Vec<(String, String, usize)>> =
                (!self.work.is_empty() && self.home_index.activities.len() > 1).then(|| {
                    self.home_index
                        .activities
                        .iter()
                        .map(|a| (a.id.clone(), a.title.clone(), a.deliveries.len()))
                        .collect()
                });
            let mut picked: Option<String> = None;
            if let Some(works) = switcher_works {
                let current = widgets::short_text(self.task_title(), 28);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("edition-library-work-switch")
                        .selected_text(current)
                        .width(210.0_f32)
                        .show_ui(ui, |ui| {
                            for (id, title, n) in works {
                                let label =
                                    format!("{} ({})", widgets::short_text(&title, 36), n);
                                if ui
                                    .selectable_label(self.work == id, label)
                                    .on_hover_text(title)
                                    .clicked()
                                {
                                    picked = Some(id);
                                }
                            }
                        });
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.label(design::caption("Issued editions  /  Selected work", p.muted));
                            ui.label(design::display("Issued editions", 22.0_f32).color(p.text));
                        });
                    });
                });
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    ui.label(design::caption("Issued editions  /  Selected work", p.muted));
                    ui.label(design::display("Issued editions", 22.0_f32).color(p.text));
                });
            }
            if let Some(id) = picked {
                self.select_activity(&id);
                self.edition_list = List {
                    work: self.work.clone(),
                    ..Default::default()
                };
            }
        });
        ui.add_space(4.0_f32);

        if self.work.is_empty() {
            self.edition_activity_picker(ui);
            return;
        }

        ui.label(
            RichText::new(excerpt(self.task_title(), 150))
                .size(14.0_f32)
                .color(p.text),
        )
        .on_hover_text(self.task_title());
        ui.label(
            RichText::new(
                "Choose a handoff before opening its files. The same file can belong to more than one edition.",
            )
            .size(12.5_f32)
            .color(p.muted),
        );
        ui.add_space(6.0_f32);

        let search_w = ui.available_width().min(540.0_f32);
        let changed = ui
            .scope(|ui| {
                ui.set_max_width(search_w);
                design::search_field(
                    ui,
                    &mut self.edition_list.query,
                    "Find an edition, issuer, file or exact reference…",
                    ("edition-library-search", &self.work),
                )
            })
            .inner;
        if changed {
            self.edition_list.page = 0;
        }
        if changed || self.edition_list.generation != Some(self.home_index.generation) {
            self.edition_list.matches =
                self.matching_editions(&self.edition_list.query.trim().to_lowercase());
            self.edition_list.generation = Some(self.home_index.generation);
        }

        ui.add_space(6.0_f32);
        let count = self.edition_list.matches.len();
        if count == 0 {
            let has_query = !self.edition_list.query.trim().is_empty();
            let mut clear_q = false;
            design::state_card(
                ui,
                design::StateKind::Empty,
                if has_query {
                    "No matching editions"
                } else {
                    "No issued editions yet"
                },
                if has_query {
                    "Try a different title, persona, file path, or clear the search filter."
                } else {
                    "No handoff edition has been recorded for this activity yet."
                },
                |ui| {
                    if has_query
                        && ui
                            .small_button("Clear search")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        clear_q = true;
                    }
                },
            );
            if clear_q {
                self.edition_list.query.clear();
                self.edition_list.page = 0;
                self.edition_list.generation = None;
            }
            return;
        }

        let last = (count - 1) / PAGE;
        self.edition_list.page = self.edition_list.page.min(last);
        let page = self.edition_list.page;
        let first_idx = page * PAGE + 1;
        let last_idx = ((page + 1) * PAGE).min(count);

        if last > 0 {
            let range_text = format!(
                "{first_idx}–{last_idx} of {}",
                counted(count as u64, "edition", "editions")
            );
            let (prev, next) = design::editorial_pager(ui, &range_text, page > 0, page < last);
            if prev {
                self.edition_list.page = page.saturating_sub(1);
            } else if next {
                self.edition_list.page = (page + 1).min(last);
            }
        } else {
            ui.label(
                RichText::new(counted(count as u64, "edition", "editions"))
                    .monospace()
                    .size(11.5_f32)
                    .color(p.muted),
            );
        }
        ui.add_space(6.0_f32);

        let page = self.edition_list.page;
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt(("edition-list", &self.work, page))
            .show(ui, |ui| {
                for (index, found) in self
                    .edition_list
                    .matches
                    .iter()
                    .skip(page * PAGE)
                    .take(PAGE)
                {
                    let record = &self.records("deliveries")[*index];
                    let b = &record["body"];
                    let reference = inbox::handle(record);
                    let (scope_label, scope_tint) = delivery_desk::scope(b);
                    ui.push_id(&reference, |ui| {
                        let card_resp = card(ui)
                            .show(ui, |ui| {
                                let p = theme::palette(ui);
                                ui.set_width(ui.available_width());

                                // Card header: edition title + single primary Open button (no duplicate title link)
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if theme::tinted_btn(ui, "Open edition ↗", scope_tint)
                                                .on_hover_text(&reference)
                                                .clicked()
                                            {
                                                open = Some(reference.clone());
                                            }
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    theme::glyph(
                                                        ui,
                                                        Icon::Files,
                                                        p.ink_on(TEAL, p.panel),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(s(b, "title"))
                                                                .size(15.5_f32)
                                                                .strong()
                                                                .color(p.text),
                                                        )
                                                        .wrap(),
                                                    )
                                                    .on_hover_text(&reference);
                                                },
                                            );
                                        },
                                    );
                                });

                                ui.add_space(4.0_f32);

                                // Metadata row: owner Optical Astrolabe sigil + persona hue + scope + file count + notice
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                                    let owner = s(b, "owner");
                                    let owner_is_persona = self.is_persona(owner);
                                    if owner_is_persona {
                                        let (sig_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            sig_rect,
                                            owner,
                                            Some(&self.work),
                                        );
                                    }
                                    let owner_col = if owner_is_persona {
                                        p.ink_on(persona_color(owner), p.panel)
                                    } else {
                                        p.muted
                                    };
                                    ui.label(
                                        RichText::new(self.label(owner))
                                            .size(13.0_f32)
                                            .strong()
                                            .color(owner_col),
                                    )
                                    .on_hover_text(owner);

                                    design::pill_tag(ui, scope_label, scope_tint, false, true);

                                    ui.label(
                                        RichText::new(counted(
                                            b["artifacts"].as_array().map_or(0, Vec::len) as u64,
                                            "listed file",
                                            "listed files",
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                    if let Some(seq) = self
                                        .indexed_issue(&reference, b)
                                        .and_then(|e| e["event"].as_i64())
                                    {
                                        ui.label(
                                            RichText::new(format!("Notice #{seq}"))
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    } else {
                                        design::pill_tag(
                                            ui,
                                            "No public notice indexed",
                                            theme::ACCENT,
                                            false,
                                            false,
                                        );
                                    }
                                });

                                // Clickable styled matching-file discovery pill (always opens the edition, never bypasses it)
                                if let Some(path) = found {
                                    ui.add_space(5.0_f32);
                                    let probed = probe_path(path, None);
                                    let match_fill = p.field;
                                    let frame_resp = egui::Frame::new()
                                        .fill(match_fill)
                                        .stroke(Stroke::new(0.85_f32, p.border))
                                        .corner_radius(5)
                                        .inner_margin(egui::Margin::symmetric(8, 4))
                                        .show(ui, |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                design::pill_tag(
                                                    ui,
                                                    probed.tag,
                                                    probed.color,
                                                    true,
                                                    false,
                                                );
                                                ui.label(
                                                    RichText::new("Matching file")
                                                        .size(11.5_f32)
                                                        .color(p.muted),
                                                );
                                                ui.label(
                                                    RichText::new(path)
                                                        .monospace()
                                                        .size(12.0_f32)
                                                        .color(p.ink_on(p.accent, match_fill)),
                                                );
                                                ui.label(
                                                    RichText::new("↗")
                                                        .size(11.5_f32)
                                                        .color(p.muted),
                                                );
                                            });
                                        })
                                        .response;
                                    let click = ui
                                        .interact(
                                            frame_resp.rect,
                                            ui.id().with(("matching-file", &reference)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "Open this edition to inspect {path}"
                                        ));
                                    if click.hovered() || click.has_focus() {
                                        ui.painter().rect_stroke(
                                            frame_resp.rect,
                                            5.0_f32,
                                            Stroke::new(1.0_f32, p.accent),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    if click.clicked() {
                                        open = Some(reference.clone());
                                    }
                                }

                                let supported = s(b, "supported_use");
                                if !supported.is_empty() {
                                    ui.add_space(4.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(excerpt(supported, 180))
                                                .size(13.5_f32)
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                }

                                ui.add_space(4.0_f32);
                                if !edition_review::summary(
                                    ui,
                                    &self.snapshot.status["delivery_reviews"][&reference],
                                ) {
                                    ui.label(
                                        RichText::new("No operator decision recorded")
                                            .size(12.0_f32)
                                            .color(p.muted),
                                    );
                                }
                            })
                            .response;
                        design::specimen_card_chrome(
                            ui.painter(),
                            card_resp.rect,
                            6.0_f32,
                            Some(scope_tint),
                            p,
                            dark,
                        );
                    });
                    ui.add_space(7.0_f32);
                }
            });
        if let Some(reference) = open {
            self.open_home_delivery(&reference, &self.work.clone());
        }
    }
}
