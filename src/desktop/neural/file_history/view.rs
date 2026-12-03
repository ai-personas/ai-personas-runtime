use super::*;
use crate::desktop::renderers::kicad::diff::{
    paint_kicad_diff_interactive, KicadDiffViewState,
};
use crate::desktop::renderers::{probe_path, ShellAction};

#[derive(Clone, Default)]
struct KicadComparisonUiState {
    kicad_diff_state: KicadDiffViewState,
    show_kicad_line_diff: bool,
}

fn revision(reference: &str) -> &str {
    reference.rsplit_once('@').map_or("?", |(_, n)| n)
}

fn verb(tool: &str) -> &'static str {
    match tool {
        "asset.save" => "Saved",
        "asset.organize" => "Organized",
        "asset.register" => "Registered",
        "asset.import" => "Imported",
        _ => "Retained",
    }
}

fn link(ui: &mut Ui, label: &str, target: Option<&str>, action: &mut Option<Action>) {
    if let Some(target) = target {
        evidence_link(ui.link(label), target, action);
    }
}

fn evidence_link(response: egui::Response, target: &str, action: &mut Option<Action>) {
    response.context_menu(|ui| {
        if ui.button("Copy reference").clicked() {
            ui.ctx().copy_text(target.to_owned());
            ui.close();
        }
    });
    let response = response.on_hover_ui(|ui| {
        // Hashes have no natural breakpoints. Keep even an enlarged
        // preview inside the viewport; Copy reference is always exact.
        let bounds = ui.ctx().content_rect().size();
        let width = (bounds.x - 24.).clamp(1., 460.);
        ui.set_max_width(width);
        let mut job = egui::text::LayoutJob::simple(
            target.into(),
            FontId::monospace(12.),
            ui.visuals().text_color(),
            width,
        );
        job.wrap.break_anywhere = true;
        job.wrap.max_rows = ((bounds.y - 24.) / 18.).floor().clamp(1., 8.) as usize;
        ui.add(egui::Label::new(job).wrap().show_tooltip_when_elided(false));
    });
    if response.clicked() {
        *action = Some(Action::Open(Target::File(target.into())));
    }
}

// The same pane moves between columns and tabs. Keep scroll position and
// expanded sections with the edition, not its current place in the UI tree.
fn reading_pane(ui: &mut Ui, id: egui::Id, height: f32, contents: impl FnOnce(&mut Ui)) {
    let clamped = height.max(60.0_f32);
    ui.scope_builder(egui::UiBuilder::new().id(id), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .min_scrolled_height(clamped)
            .max_height(clamped)
            .show(ui, contents);
    });
}

fn status_pill(ui: &mut Ui, text: &str, tone: Color32, surface: Color32, dark: bool) {
    let p = theme::palette(ui);
    let fill = surface.lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.14_f32 });
    let ink = p.ink_on(tone, fill);
    let border = ink.gamma_multiply(0.40_f32);
    let galley = egui::WidgetText::from(RichText::new(text).monospace().strong().size(10.0_f32))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
    let pad = egui::vec2(5.5_f32, 2.0_f32);
    let sz = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, _) = ui.allocate_exact_size(sz, egui::Sense::hover());
    ui.painter().rect(
        rect,
        4.0_f32,
        fill,
        Stroke::new(0.8_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
}

impl App {
    pub(super) fn file_history_contents(
        &mut self,
        ui: &mut Ui,
        width: f32,
        height: f32,
        action: &mut Option<Action>,
    ) -> bool {
        ui.set_width(width);
        let p = theme::palette(ui);
        let page = self
            .file_history
            .page
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .cloned();

        let path_title = if self.file_history.opened_path.is_empty() {
            self.file_history.opened.as_str()
        } else {
            self.file_history.opened_path.as_str()
        };
        let subtitle = match page.as_ref().and_then(|pg| pg["total"].as_u64()) {
            Some(total) => format!(
                "{path_title}  ·  {}",
                counted(total, "retained revision", "retained revisions")
            ),
            None => path_title.to_owned(),
        };

        let closed = design::sheet_header_bar(ui, "File history", Some(&subtitle), true);

        let compact = width < 760.0_f32 || height < 340.0_f32;
        if compact && page.is_some() {
            let rev_label = format!("Revision {}", revision(&self.file_history.selected));
            let total = page
                .as_ref()
                .and_then(|pg| pg["total"].as_u64())
                .map(|n| n as usize);
            design::segmented_tabs(
                ui,
                "file-history-compact-tabs",
                &mut self.file_history.show_list,
                &[
                    (false, rev_label.as_str(), None),
                    (true, "All revisions", total),
                ],
                None,
            );
            ui.add_space(6.0_f32);
        }

        let body_height = ui.available_height().max(120.0_f32);
        let list_id = egui::Id::new(("file-history-list", &self.file_history.opened));
        let detail_id = egui::Id::new(("file-history-edition", &self.file_history.selected));

        if let Some(page) = page.filter(|_| !compact) {
            let split_id = egui::Id::new(("file-history-split", &self.file_history.opened));
            let default_left = (width * 0.30_f32).clamp(240.0_f32, 330.0_f32);
            let max_left = (width * 0.48_f32).max(240.0_f32);
            ui.allocate_ui_with_layout(
                egui::vec2(width, body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_size(egui::vec2(width, body_height));
                    ui.set_max_size(egui::vec2(width, body_height));
                    egui::SidePanel::left(split_id)
                        .resizable(true)
                        .default_width(default_left)
                        .width_range(210.0_f32..=max_left)
                        .frame(egui::Frame::new().fill(p.canvas).inner_margin(egui::Margin {
                            left: 0,
                            right: 10,
                            top: 2,
                            bottom: 2,
                        }))
                        .show_inside(ui, |ui| {
                            let h = ui.available_height().max(80.0_f32);
                            reading_pane(ui, list_id, h, |ui| self.revision_list(ui, &page, action));
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(p.canvas).inner_margin(egui::Margin {
                            left: 10,
                            right: 0,
                            top: 2,
                            bottom: 2,
                        }))
                        .show_inside(ui, |ui| {
                            let h = ui.available_height().max(80.0_f32);
                            reading_pane(ui, detail_id, h, |ui| {
                                self.history_pane(ui, false, action)
                            });
                        });
                },
            );
        } else {
            let list = compact && self.file_history.show_list;
            reading_pane(ui, if list { list_id } else { detail_id }, body_height, |ui| {
                self.history_pane(ui, list, action)
            });
        }

        closed
    }

    fn history_pane(&mut self, ui: &mut Ui, list: bool, action: &mut Option<Action>) {
        let p = theme::palette(ui);
        let history = &self.file_history;
        let loaded = history.page.result.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let mut focus = |ui: &mut Ui, label: String, r: &str| {
                if r == history.selected || history.page.pending.is_some() {
                    ui.label(RichText::new(label).size(12.5_f32).color(p.muted))
                        .on_hover_text(r);
                } else if ui
                    .link(RichText::new(label).size(12.5_f32))
                    .on_hover_text(r)
                    .clicked()
                {
                    *action = Some(Action::Select(r.into()));
                }
            };
            focus(
                ui,
                format!("Opened revision {}", revision(&history.opened)),
                &history.opened,
            );
            if let Some(Ok(page)) = &loaded {
                match page["current_reference"].as_str() {
                    Some(current) => {
                        ui.weak("·");
                        focus(ui, format!("Current head {}", revision(current)), current);
                    }
                    None => {
                        ui.weak("·  Current head unavailable");
                    }
                }
            }
            if history.page.pending.is_some() {
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(13.0_f32), egui::Sense::hover());
                design::calm_spinner(ui, rect, p.ink(theme::TEAL));
            }
        });
        ui.add_space(4.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);

        let page = match loaded {
            None => {
                design::state_card(
                    ui,
                    design::StateKind::Loading,
                    "Reading retained revisions…",
                    "Verifying revision chain, authorship, and byte digests.",
                    |_| {},
                );
                return;
            }
            Some(Err(reason)) => {
                design::state_card(
                    ui,
                    design::StateKind::Error,
                    "File history unavailable",
                    &reason,
                    |ui| {
                        if ui
                            .button("Retry history")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            *action = Some(Action::RetryHistory);
                        }
                        link(ui, "Open exact file", Some(&history.opened), action);
                    },
                );
                return;
            }
            Some(Ok(page)) => page,
        };
        if list {
            self.revision_list(ui, &page, action);
        } else if let Some(row) = rows(&page).iter().find(|r| r["reference"] == history.selected) {
            self.revision_detail(ui, row, action);
        } else if history.page.pending.is_some() {
            ui.horizontal(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(13.0_f32), egui::Sense::hover());
                design::calm_spinner(ui, rect, p.ink(theme::TEAL));
                ui.weak("Locating this revision…");
            });
        } else {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No revisions on this page",
                "This page has no retained file revisions.",
                |_| {},
            );
        }
    }

    fn revision_list(&self, ui: &mut Ui, page: &Value, action: &mut Option<Action>) {
        let total = page["total"].as_u64().unwrap_or(0) as usize;
        let offset = page["offset"].as_u64().unwrap_or(0) as usize;
        let meta = counted(total as u64, "revision", "revisions");
        design::section_header(ui, "Retained revisions", Some(&meta));

        if total > PAGE {
            let ready = self.file_history.page.pending.is_none();
            let range_text = format!(
                "{}–{} of {total}",
                offset + 1,
                (offset + PAGE).min(total)
            );
            let (prev, next) = design::editorial_pager(
                ui,
                &range_text,
                ready && offset > 0,
                ready && offset + PAGE < total,
            );
            if prev {
                *action = Some(Action::Page(offset.saturating_sub(PAGE)));
            } else if next {
                *action = Some(Action::Page(offset + PAGE));
            }
            ui.add_space(4.0_f32);
        }

        let dark = ui.visuals().dark_mode;
        for row in rows(page) {
            let reference = s(row, "reference");
            ui.push_id(reference, |ui| {
                ui.add_space(5.0_f32);
                let selected = reference == self.file_history.selected;
                let p = theme::palette(ui);
                let highlight = if selected {
                    p.panel
                        .lerp_to_gamma(p.accent, if dark { 0.16_f32 } else { 0.12_f32 })
                } else {
                    p.panel
                };
                let border = if selected {
                    p.border_for(p.accent)
                } else {
                    p.hairline
                };
                let text_ink = p.ink_on(p.text, highlight);
                let muted_ink = p.ink_on(p.muted, highlight);

                let response = egui::Frame::new()
                    .fill(highlight)
                    .stroke(Stroke::new(if selected { 1.1_f32 } else { 0.85_f32 }, border))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .corner_radius(6)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0_f32;

                        // Row 1: Revision title + crisp status pills
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                            ui.label(
                                RichText::new(format!("Revision {}", revision(reference)))
                                    .size(13.5_f32)
                                    .strong()
                                    .color(text_ink),
                            );
                            if row["current"] == true {
                                status_pill(ui, "Current", theme::GREEN, highlight, dark);
                            }
                            if reference == self.file_history.opened {
                                status_pill(ui, "Opened", TEAL, highlight, dark);
                            }
                            if row["retired"] == true {
                                status_pill(ui, "Retired", p.muted, highlight, dark);
                            }
                        });

                        // Row 2: Editor with Optical Astrolabe persona_sigil
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            match row["editor"]["person"].as_str() {
                                Some(who) => {
                                    let is_persona = self.is_persona(who);
                                    if is_persona {
                                        let (sig_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(17.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            sig_rect,
                                            who,
                                            row["editor"]["work"].as_str(),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(verb(s(row, "tool")))
                                            .size(12.0_f32)
                                            .color(muted_ink),
                                    );
                                    let who_col = if is_persona {
                                        p.ink_on(persona_color(who), highlight)
                                    } else {
                                        text_ink
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(self.label(who))
                                                .size(12.0_f32)
                                                .strong()
                                                .color(who_col),
                                        )
                                        .truncate()
                                        .selectable(false)
                                        .sense(egui::Sense::hover()),
                                    );
                                }
                                None => {
                                    ui.label(
                                        RichText::new("Editor unverified")
                                            .size(12.0_f32)
                                            .color(muted_ink),
                                    );
                                }
                            }
                        });

                        // Row 3: Timestamp + human-readable file size
                        ui.horizontal(|ui| {
                            let bytes = row["bytes"].as_u64();
                            if let Some(b) = bytes {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(size(b))
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(muted_ink),
                                        )
                                        .on_hover_text(counted(b, "byte", "bytes"));
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                if let Some(stamp) = row["created_utc"].as_str() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(stamp)
                                                                .monospace()
                                                                .size(10.5_f32)
                                                                .color(muted_ink),
                                                        )
                                                        .truncate()
                                                        .selectable(false)
                                                        .sense(egui::Sense::hover()),
                                                    );
                                                }
                                            },
                                        );
                                    },
                                );
                            } else if let Some(stamp) = row["created_utc"].as_str() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(stamp)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(muted_ink),
                                    )
                                    .truncate()
                                    .selectable(false)
                                    .sense(egui::Sense::hover()),
                                );
                            }
                        });
                    })
                    .response;
                design::specimen_card_chrome(
                    ui.painter(),
                    response.rect,
                    6.0_f32,
                    selected.then_some(p.accent),
                    p,
                    dark,
                );
                let button = ui
                    .interact(response.rect, ui.id().with("select"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(reference);
                button.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        selected,
                        format!("Revision {}", revision(reference)),
                    )
                });
                if button.has_focus() || (button.hovered() && !selected) {
                    ui.painter().rect_stroke(
                        response.rect,
                        6.0_f32,
                        Stroke::new(1.0_f32, p.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if button.clicked() {
                    *action = Some(Action::Select(reference.into()));
                }
            });
        }
    }

    fn revision_detail(&mut self, ui: &mut Ui, row: &Value, action: &mut Option<Action>) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let reference = s(row, "reference");
        let path = s(row, "path");
        let media = s(row, "media");
        let probed = probe_path(path, (!media.is_empty()).then_some(media));

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
            ui.label(
                RichText::new(format!("Revision {}", revision(reference)))
                    .size(19.0_f32)
                    .strong()
                    .color(p.text),
            );
            design::pill_tag(ui, probed.tag, probed.color, true, false);
            if row["current"] == true {
                status_pill(ui, "Current", theme::GREEN, p.canvas, dark);
            }
            if reference == self.file_history.opened {
                status_pill(ui, "Opened", TEAL, p.canvas, dark);
            }
            if row["retired"] == true {
                status_pill(ui, "Retired", p.muted, p.canvas, dark);
            }
            if let Some(bytes) = row["bytes"].as_u64() {
                ui.label(
                    RichText::new(size(bytes))
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .on_hover_text(counted(bytes, "byte", "bytes"));
            }
            link(ui, "Open exact file ↗", Some(reference), action);
            if row["record_verified"] == true
                && print_preview::is_html(path, media)
                && ui
                    .add_enabled(
                        row["bytes_verified"] == true,
                        egui::Button::new("Print preview").small(),
                    )
                    .on_disabled_hover_text("The retained contents are unavailable.")
                    .clicked()
            {
                *action = Some(Action::Print {
                    reference: reference.into(),
                    path: path.into(),
                });
            }
        });
        if let Some(row_path) = row["path"].as_str() {
            if row_path != self.file_history.opened_path {
                ui.add(
                    egui::Label::new(RichText::new(row_path).monospace().size(12.0_f32).color(p.muted))
                        .wrap(),
                );
            }
        }
        if row["record_verified"] != true {
            ui.label(
                RichText::new("The retained version record could not be verified.")
                    .size(12.0_f32)
                    .color(p.ink(theme::ACCENT)),
            );
        }
        ui.add_space(5.0_f32);

        // Provenance summary
        let editor = &row["editor"];
        let origin = &row["content_origin"];
        let same_source = editor.is_object() && editor == origin;
        if let Some(who) = editor["person"].as_str() {
            let edit = if same_source && s(editor, "tool") == "asset.save" {
                "Saved and authored"
            } else {
                verb(s(editor, "tool"))
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let is_persona = self.is_persona(who);
                if is_persona {
                    let (sig_rect, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(18.0_f32), egui::Sense::hover());
                    self.paint_persona_sigil(ui, sig_rect, who, editor["work"].as_str());
                }
                ui.label(RichText::new(format!("{edit} by")).color(p.muted));
                let who_col = if is_persona {
                    p.ink_on(persona_color(who), p.canvas)
                } else {
                    p.text
                };
                ui.label(RichText::new(self.label(who)).strong().color(who_col))
                    .on_hover_text(who);
            });
        } else {
            ui.label(RichText::new("Revision editor unverified").color(p.muted));
        }
        self.file_evidence(ui, editor, "Revision", action);
        if same_source {
            if matches!(s(origin, "tool"), "asset.register" | "asset.import") {
                ui.weak("Original content author unrecorded");
            }
        } else if let Some(who) = origin["person"].as_str() {
            let role = match s(origin, "tool") {
                "asset.save" => "Content authored by",
                "asset.register" => "Content registered by",
                "asset.import" => "Content imported by",
                _ => "Content supplied by",
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if self.is_persona(who) {
                    let (sig_rect, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(16.0_f32), egui::Sense::hover());
                    self.paint_persona_sigil(ui, sig_rect, who, origin["work"].as_str());
                }
                ui.label(format!("{role} {}", self.label(who)))
                    .on_hover_text(who);
                if let Some(source) = origin["reference"].as_str().filter(|r| *r != reference) {
                    link(
                        ui,
                        &format!("Source revision {}", revision(source)),
                        Some(source),
                        action,
                    );
                }
            });
            if origin["decision"] != editor["decision"] || origin["receipt"] != editor["receipt"] {
                self.file_evidence(ui, origin, "Content", action);
            }
        } else {
            ui.weak("Content origin unverified");
        }
        let capture = &origin["command_capture"];
        if let Some(capture_path) = capture["path"].as_str() {
            egui::CollapsingHeader::new("Matching command capture")
                .id_salt(("file-capture", reference))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(capture_path).wrap().selectable(true));
                    ui.small(if capture["seen_in"] == origin["decision"] {
                        "The registering decision received this command’s file index."
                    } else {
                        "The preceding decision received this file index. The registration used the retained bytes."
                    });
                    ui.weak("A capture is not proof that the program created the file or that the persona read its contents.");
                    ui.horizontal_wrapped(|ui| {
                        link(
                            ui,
                            "Command receipt",
                            capture["command_receipt"].as_str(),
                            action,
                        );
                        link(
                            ui,
                            "Receiving decision",
                            capture["seen_in"].as_str(),
                            action,
                        );
                    });
                });
        }
        self.file_deliveries(ui, reference, action);

        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);

        // Mode switcher: Changes (Diff / Comparison) vs Inline preview (ViewerShell)
        let previous = row["previous"].as_str();
        let changes_tab_label = if previous.is_some() {
            "Changes"
        } else {
            "Summary"
        };
        let tab_changed = design::segmented_tabs(
            ui,
            ("file-history-detail-tab", reference),
            &mut self.file_history.detail_tab,
            &[
                (DetailTab::Changes, changes_tab_label, None),
                (DetailTab::Preview, "Inline preview", None),
            ],
            None,
        );
        if tab_changed && self.file_history.detail_tab == DetailTab::Preview {
            self.file_history.sync_inline_preview(ui.ctx(), &self.root);
        }
        ui.add_space(6.0_f32);

        match self.file_history.detail_tab {
            DetailTab::Changes => {
                self.revision_changes_section(ui, row, reference, previous, action);
            }
            DetailTab::Preview => {
                self.revision_preview_section(ui, reference, previous, action);
            }
        }

        ui.add_space(8.0_f32);
        egui::CollapsingHeader::new("Exact references")
            .id_salt(("file-history-refs", reference))
            .show(ui, |ui| {
                ui.label(RichText::new(reference).monospace())
                    .on_hover_text("Exact retained file");
                if ui.small_button("Copy file reference").clicked() {
                    ui.ctx().copy_text(reference.into());
                }
                if let Some(sha) = row["sha256"].as_str() {
                    ui.small("Verified SHA-256");
                    ui.add(egui::Label::new(RichText::new(sha).monospace()).wrap());
                }
            });
    }

    fn revision_changes_section(
        &mut self,
        ui: &mut Ui,
        row: &Value,
        reference: &str,
        previous: Option<&str>,
        action: &mut Option<Action>,
    ) {
        let p = theme::palette(ui);
        if let Some(previous) = previous {
            ui.label(
                RichText::new(format!("Changes from revision {}", revision(previous)))
                    .size(16.0_f32)
                    .strong()
                    .color(p.text),
            );
            let changed = fields(row);
            if !changed.is_empty() {
                ui.label(
                    RichText::new(format!("Changed metadata · {}", changed.join(", ")))
                        .size(12.0_f32)
                        .color(p.muted),
                );
            }
            ui.add_space(4.0_f32);
            let pair_matches = self.file_history.comparison.matches(previous, reference);
            let comp_result = self.file_history.comparison.result.clone();
            if !pair_matches || comp_result.is_none() {
                design::state_card(
                    ui,
                    design::StateKind::Loading,
                    "Reading both revisions…",
                    "Comparing exact retained bytes and computing line alignment.",
                    |_| {},
                );
            } else if let Some(result) = comp_result {
                match result {
                    Ok(comparison) => {
                        if let compare::Content::KicadDiff { text_diff, .. } = &comparison.content {
                            if let Some(compare::Content::Lines {
                                rows, shortened, ..
                            }) = (**text_diff).as_ref()
                            {
                                let key_matches =
                                    self.file_history.diff_view.as_ref().is_some_and(|(a, b, _)| {
                                        *a == comparison.before.reference
                                            && *b == comparison.after.reference
                                    });
                                if !key_matches {
                                    let diff = DiffView::from_aligned_lines(
                                        comparison.after.path.clone(),
                                        rows.iter().map(|l| (l.old, l.new, l.text.clone(), l.gap)),
                                    )
                                    .with_toolbar(true)
                                    .with_truncated(*shortened)
                                    .with_id_salt(format!(
                                        "file-history-diff-{}-{}",
                                        comparison.before.reference, comparison.after.reference
                                    ));
                                    self.file_history.diff_view = Some((
                                        comparison.before.reference.clone(),
                                        comparison.after.reference.clone(),
                                        diff,
                                    ));
                                }
                            }
                        }
                        let diff_view = self
                            .file_history
                            .diff_view
                            .as_mut()
                            .filter(|(a, b, _)| {
                                *a == comparison.before.reference
                                    && *b == comparison.after.reference
                            })
                            .map(|(_, _, view)| view);
                        show_comparison(ui, &comparison, diff_view, action);
                    }
                    Err(reason) => {
                        design::state_card(
                            ui,
                            design::StateKind::Error,
                            "Comparison unavailable",
                            &reason,
                            |ui| {
                                if ui
                                    .small_button("Retry comparison")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    *action = Some(Action::RetryComparison);
                                }
                                link(ui, "Open previous file", Some(previous), action);
                                link(ui, "Open selected file", Some(reference), action);
                            },
                        );
                    }
                }
            }
        } else if row["changes"]["content"] == "created" {
            let detail = row["bytes"]
                .as_u64()
                .map(|b| format!("{} ({})", size(b), counted(b, "byte", "bytes")))
                .unwrap_or_else(|| "Initial retained revision.".to_owned());
            design::state_card(
                ui,
                design::StateKind::Empty,
                "First retained revision",
                &detail,
                |ui| {
                    if theme::tinted_btn(
                        ui,
                        &format!("Preview revision {}", revision(reference)),
                        TEAL,
                    )
                    .clicked()
                    {
                        *action = Some(Action::Preview(PreviewSide::Selected));
                    }
                },
            );
        } else {
            ui.label(
                RichText::new("No verified adjacent revision is available for comparison.")
                    .size(12.5_f32)
                    .color(p.muted),
            );
        }
    }

    fn revision_preview_section(
        &mut self,
        ui: &mut Ui,
        reference: &str,
        previous: Option<&str>,
        action: &mut Option<Action>,
    ) {
        if let Some(prev) = previous {
            let sel_label = format!("Revision {} (selected)", revision(reference));
            let prev_label = format!("Revision {} (previous)", revision(prev));
            let changed = design::segmented_tabs(
                ui,
                ("file-history-preview-side", reference),
                &mut self.file_history.preview_side,
                &[
                    (PreviewSide::Selected, sel_label.as_str(), None),
                    (PreviewSide::Previous, prev_label.as_str(), None),
                ],
                None,
            );
            if changed {
                self.file_history.sync_inline_preview(ui.ctx(), &self.root);
            }
            ui.add_space(6.0_f32);
        }

        let target_ref = match (self.file_history.preview_side, previous) {
            (PreviewSide::Previous, Some(prev)) => prev,
            _ => reference,
        };
        let loading = self.file_history.preview.pending.is_some()
            || self.file_history.preview.target_ref != target_ref;
        if loading {
            design::state_card(
                ui,
                design::StateKind::Loading,
                &format!("Loading revision {}…", revision(target_ref)),
                "Probing format and preparing rendered preview.",
                |_| {},
            );
            return;
        }
        if let Some(reason) = self.file_history.preview.error.clone() {
            design::state_card(
                ui,
                design::StateKind::Error,
                "Inline preview unavailable",
                &reason,
                |ui| {
                    if ui
                        .small_button("Retry preview")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *action = Some(Action::RetryPreview);
                    }
                    link(ui, "Open in full viewer", Some(target_ref), action);
                },
            );
            return;
        }

        let viewport_h = ui.ctx().content_rect().height();
        let preview_h = (viewport_h * 0.50_f32).clamp(280.0_f32, 560.0_f32);
        let avail_w = ui.available_width().max(200.0_f32);
        let shell_actions = ui
            .allocate_ui_with_layout(
                egui::vec2(avail_w, preview_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_size(egui::vec2(avail_w, preview_h));
                    ui.set_max_height(preview_h);
                    self.file_history.preview_shell.ui(ui)
                },
            )
            .inner;
        let mut switch_renderer: Option<String> = None;
        for act in shell_actions {
            match act {
                ShellAction::CopyText(text) => {
                    ui.ctx().copy_text(text);
                }
                ShellAction::SwitchRenderer(id) => {
                    switch_renderer = Some(id);
                }
                _ => {}
            }
        }
        if let Some(renderer_id) = switch_renderer {
            self.file_history
                .switch_inline_preview_renderer(ui.ctx(), &self.root, renderer_id);
        }
    }

    fn file_evidence(&self, ui: &mut Ui, source: &Value, label: &str, action: &mut Option<Action>) {
        if !source.is_object() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(work) = source["work"].as_str() {
                let name = self.work_name(work);
                ui.small("Activity");
                if ui
                    .link(excerpt(&name, 52))
                    .on_hover_text(format!("{name}\n{work}"))
                    .clicked()
                {
                    *action = Some(Action::Open(Target::Activity(work.into())));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (field, name) in [("decision", "decision"), ("receipt", "receipt")] {
                if let Some(exact) = source[field].as_str() {
                    evidence_link(ui.small_button(format!("{label} {name}")), exact, action);
                }
            }
        });
    }
}

fn fields(row: &Value) -> Vec<String> {
    row["changes"]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| {
            !matches!(
                *k,
                "blob"
                    | "previous_revision"
                    | "last_content_author"
                    | "content_authority"
                    | "origin_decision"
                    | "origin_operation"
                    | "organized_in_work"
                    | "organized_by"
                    | "owner"
            )
        })
        .map(|k| k.replace('_', " "))
        .collect()
}

fn show_comparison(
    ui: &mut Ui,
    comparison: &compare::Comparison,
    diff_view: Option<&mut crate::desktop::renderers::diff::DiffView>,
    action: &mut Option<Action>,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let previous = &comparison.before;
    let current = &comparison.after;

    let card_resp = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 8))
        .fill(p.panel)
        .stroke(Stroke::new(0.85_f32, p.border))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (role, file) in [("Previous", previous), ("Selected", current)] {
                let probed = probe_path(&file.path, None);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(RichText::new(role).monospace().size(10.5_f32).color(p.muted));
                    link(
                        ui,
                        &format!("Revision {}", revision(&file.reference)),
                        Some(&file.reference),
                        action,
                    );
                    design::pill_tag(ui, probed.tag, probed.color, true, false);
                    ui.label(
                        RichText::new(format!("{}  ·  {}", file.format, size(file.bytes)))
                            .size(12.0_f32)
                            .color(p.muted),
                    )
                    .on_hover_text(counted(file.bytes, "byte", "bytes"));
                    if previous.path != current.path {
                        ui.label(
                            RichText::new(&file.path)
                                .monospace()
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                    }
                });
            }
        })
        .response;
    design::specimen_card_chrome(ui.painter(), card_resp.rect, 6.0_f32, None, p, dark);
    ui.add_space(6.0_f32);

    show_comparison_content(ui, previous, current, &comparison.content, diff_view, action);
}

fn show_comparison_content(
    ui: &mut Ui,
    previous: &compare::File,
    current: &compare::File,
    content: &compare::Content,
    diff_view: Option<&mut crate::desktop::renderers::diff::DiffView>,
    action: &mut Option<Action>,
) {
    let p = theme::palette(ui);

    match content {
        compare::Content::Identical => {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "File bytes are identical",
                "Only metadata or path organization changed between these revisions.",
                |_| {},
            );
        }
        compare::Content::Summary(reason) => {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "Inline line diff unavailable",
                reason,
                |ui| {
                    if theme::tinted_btn(
                        ui,
                        &format!("Preview revision {}", revision(&current.reference)),
                        TEAL,
                    )
                    .clicked()
                    {
                        *action = Some(Action::Preview(PreviewSide::Selected));
                    }
                    if ui
                        .button(format!("Preview revision {}", revision(&previous.reference)))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *action = Some(Action::Preview(PreviewSide::Previous));
                    }
                },
            );
        }
        compare::Content::Region {
            before,
            after,
            before_count,
            after_count,
        } => {
            ui.label(
                RichText::new(
                    "The differing region is too large to align inline. These excerpts start after the common prefix.",
                )
                .size(12.5_f32)
                .color(p.muted),
            );
            ui.add_space(4.0_f32);
            let max_line = before
                .iter()
                .chain(after.iter())
                .flat_map(|l| [l.old, l.new])
                .flatten()
                .max()
                .unwrap_or(1);
            let num_width = max_line.to_string().len().max(2);
            for (file, lines, n, is_after) in [
                (previous, before, before_count, false),
                (current, after, after_count, true),
            ] {
                ui.label(
                    RichText::new(format!(
                        "Revision {} · first {} of {} lines in the region",
                        revision(&file.reference),
                        lines.len(),
                        n
                    ))
                    .monospace()
                    .size(11.5_f32)
                    .color(p.muted),
                );
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.85_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        for line in lines {
                            region_source_line(ui, line, num_width, is_after);
                        }
                    });
                ui.add_space(6.0_f32);
            }
        }
        compare::Content::Lines {
            added,
            removed,
            shortened,
            ..
        } => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                design::pill_tag(
                    ui,
                    &format!("+{} added", number(*added as u64)),
                    theme::GREEN,
                    true,
                    false,
                );
                design::pill_tag(
                    ui,
                    &format!("−{} removed", number(*removed as u64)),
                    theme::CORAL,
                    true,
                    false,
                );
            });
            if *shortened {
                ui.label(
                    RichText::new(
                        "Long lines are shortened here. Switch to Inline preview or open either revision to inspect complete lines.",
                    )
                    .size(12.0_f32)
                    .color(p.muted),
                );
                ui.add_space(4.0_f32);
            }
            if let Some(view) = diff_view {
                let viewport_h = ui.ctx().content_rect().height();
                let diff_h = (viewport_h * 0.46_f32).clamp(240.0_f32, 540.0_f32);
                let avail_w = ui.available_width().max(200.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(avail_w, diff_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_size(egui::vec2(avail_w, diff_h));
                        ui.set_max_height(diff_h);
                        view.ui(ui);
                    },
                );
            }
        }
        compare::Content::KicadDiff { diff, text_diff } => {
            let state_id = egui::Id::new((
                "file-history-kicad-diff-state",
                &previous.reference,
                &current.reference,
            ));
            let mut kicad_ui_state = ui
                .data_mut(|d| d.get_temp::<KicadComparisonUiState>(state_id))
                .unwrap_or_default();
            let has_line_diff = text_diff.is_some();
            if !has_line_diff {
                kicad_ui_state.show_kicad_line_diff = false;
            }

            let chips = diff.summary_chips();
            let summary = diff.summary_line();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                if has_line_diff {
                    design::segmented_tabs(
                        ui,
                        (
                            "file-history-kicad-mode",
                            &previous.reference,
                            &current.reference,
                        ),
                        &mut kicad_ui_state.show_kicad_line_diff,
                        &[(false, "Visual Diff", None), (true, "Line Diff", None)],
                        Some(TEAL),
                    );
                }
                for (chip_text, chip_color) in &chips {
                    design::pill_tag(ui, chip_text, *chip_color, true, false);
                }
                ui.label(RichText::new(summary).size(12.0_f32).color(p.muted));
            });
            ui.add_space(6.0_f32);

            if kicad_ui_state.show_kicad_line_diff {
                if let Some(inner_content) = (**text_diff).as_ref() {
                    show_comparison_content(
                        ui,
                        previous,
                        current,
                        inner_content,
                        diff_view,
                        action,
                    );
                }
            } else {
                let viewport_h = ui.ctx().content_rect().height();
                let avail_h = ui
                    .available_height()
                    .max(viewport_h * 0.48_f32)
                    .clamp(280.0_f32, 560.0_f32);
                paint_kicad_diff_interactive(
                    ui,
                    diff,
                    &mut kicad_ui_state.kicad_diff_state,
                    avail_h,
                );
            }

            ui.data_mut(|d| d.insert_temp(state_id, kicad_ui_state));
        }
    }
}

fn region_source_line(ui: &mut Ui, line: &compare::Line, num_width: usize, is_after: bool) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let tone = if is_after { theme::GREEN } else { theme::CORAL };
    let row_bg = p
        .field
        .lerp_to_gamma(tone, if dark { 0.12_f32 } else { 0.10_f32 });
    let gutter_ink = p.ink_on(tone, row_bg);
    let text_ink = p.ink_on(p.text, row_bg);
    let mark = if is_after { "+" } else { "−" };
    let num = line
        .old
        .or(line.new)
        .map(|n| n.to_string())
        .unwrap_or_default();
    let gutter = format!(" {:>width$} {mark} ", num, width = num_width);

    egui::Frame::new()
        .fill(row_bg)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(
                    RichText::new(gutter)
                        .monospace()
                        .size(12.0_f32)
                        .color(gutter_ink),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&line.text)
                            .monospace()
                            .size(13.0_f32)
                            .color(text_ink),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
        });
}
