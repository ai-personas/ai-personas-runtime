//! Workspace browser: locations, a compact file-style list, and selection details.
use super::*;

impl App {
    pub(super) fn library_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("library-locations")
            .default_width(195.0)
            .width_range(160.0_f32..=270.0_f32)
            .frame(theme::panel(ctx))
            .show(ctx, |ui| {
                theme::header(ui, Icon::Folder, "Locations", "");
                ui.add_space(8.0);
                let saved = self.choices.iter().filter(|w| w.ready).count();
                let unfinished = self.choices.len() - saved;
                for (scope, label, count) in [
                    (LibraryScope::All, "All workspaces", saved),
                    (
                        LibraryScope::Recent,
                        "Last 7 days",
                        self.choices
                            .iter()
                            .filter(|w| {
                                w.ready
                                    && w.updated.elapsed().unwrap_or_default().as_secs() < 604800
                            })
                            .count(),
                    ),
                    (LibraryScope::Unfinished, "Unfinished setup", unfinished),
                ] {
                    let text = format!("{label}   {count}");
                    if ui
                        .add_sized(
                            [ui.available_width(), 27.0_f32],
                            egui::Button::new(text).selected(self.library_scope == scope),
                        )
                        .clicked()
                    {
                        self.library_scope = scope;
                    }
                }
                ui.add_space(12.0);
                ui.separator();
                ui.label(RichText::new("WORKSPACE ACTIONS").small().weak());
                if ui
                    .add_enabled(!self.busy, theme::primary("New workspace"))
                    .clicked()
                {
                    self.new_workspace();
                }
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Open another folder…"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::OpenWorkspace);
                }
                if self.view.progress.is_some() {
                    ui.separator();
                    ui.label(RichText::new("CURRENT WORKSPACE").small().weak());
                    ui.add(
                        egui::Label::new(
                            self.view
                                .root
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy(),
                        )
                        .wrap(),
                    );
                    if ui.button("Return to workspace").clicked() {
                        self.choose_progress = false;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(RichText::new("Local workspaces").small().weak());
                    ui.add(
                        egui::Label::new("Saved tasks and session history stay on this computer.")
                            .wrap()
                            .selectable(false),
                    );
                });
            });
    }
    pub(super) fn workspace_details(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("workspace-details")
            .default_width(255.0)
            .width_range(205.0_f32..=350.0_f32)
            .frame(theme::panel(ctx))
            .show(ctx, |ui| {
                theme::header(ui, Icon::Workspaces, "Workspace properties", "");
                let Some(w) = self
                    .choices
                    .iter()
                    .find(|w| Some(&w.root) == self.browse_selected.as_ref())
                    .cloned()
                else {
                    ui.label("Select a workspace to inspect its saved work.");
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("workspace-properties")
                    .show(ui, |ui| {
                        let p = theme::palette(ui);
                        ui.add_space(10.0);
                        theme::glyph(ui, Icon::Folder, p.ink_on(theme::ACCENT, p.panel));
                        ui.add(
                            egui::Label::new(design::semibold(&w.title, 18.0_f32).color(p.text))
                                .wrap(),
                        );
                        theme::badge(
                            ui,
                            if w.ready {
                                "SAVED WORKSPACE"
                            } else {
                                "SETUP INCOMPLETE"
                            },
                            if w.ready { theme::GREEN } else { theme::ACCENT },
                        );
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(
                                !self.busy,
                                theme::primary(if w.ready {
                                    "Open workspace"
                                } else {
                                    "Review setup"
                                })
                                .min_size(egui::vec2(ui.available_width(), 28.0)),
                            )
                            .clicked()
                        {
                            self.progress = w.root.to_string_lossy().into_owned();
                            self.open();
                        }
                        ui.separator();
                        theme::property(ui, "Tasks", &w.tasks.to_string());
                        theme::property(ui, "Sessions", &w.sessions.to_string());
                        theme::property(ui, "Updated", &updated(&w));
                        ui.separator();
                        ui.label(RichText::new("LATEST TASK").small().weak());
                        ui.add(
                            egui::Label::new(document::excerpt(&w.summary, 240))
                                .wrap()
                                .selectable(true),
                        );
                        if let Some(issue) = &w.issue {
                            ui.colored_label(p.ink_on(theme::ACCENT, p.panel), issue);
                        }
                        ui.add_space(8.0);
                        ui.collapsing("Storage location", |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(w.root.display().to_string()).small(),
                                )
                                .wrap()
                                .selectable(true),
                            );
                            if ui.small_button("Copy path").clicked() {
                                ui.ctx().copy_text(w.root.display().to_string());
                            }
                        });
                    });
            });
    }
    pub(super) fn new_workspace(&mut self) {
        match journal::id("personas-workspace") {
            Ok(name) => {
                let base = journal::candidates()
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| PathBuf::from(&self.progress));
                self.progress = base.with_file_name(name).to_string_lossy().into_owned();
                self.open();
            }
            Err(error) => self.error = Some(error),
        }
    }
    pub(super) fn workspaces(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        theme::header(ui, Icon::Workspaces, "Workspace browser", "LOCAL");
        self.banner(ui);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let width = (ui.available_width() - 34.0_f32).max(80.0_f32);
            ui.allocate_ui_with_layout(
                egui::vec2(width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    design::search_field(
                        ui,
                        &mut self.workspace_filter,
                        "Search workspaces or tasks…",
                        "workspace-browser-search",
                    );
                },
            );
            if ui
                .add_enabled_ui(!self.busy, |ui| {
                    theme::icon_button(ui, Icon::Refresh, "Refresh workspace list")
                })
                .inner
                .clicked()
            {
                self.discover();
            }
        });
        let query = self.workspace_filter.trim().to_lowercase();
        let choices: Vec<_> = self
            .choices
            .iter()
            .filter(|w| {
                let scope = match self.library_scope {
                    LibraryScope::All => w.ready,
                    LibraryScope::Recent => {
                        w.ready && w.updated.elapsed().unwrap_or_default().as_secs() < 604800
                    }
                    LibraryScope::Unfinished => !w.ready,
                };
                scope
                    && (query.is_empty()
                        || w.title.to_lowercase().contains(&query)
                        || w.summary.to_lowercase().contains(&query)
                        || w.root.to_string_lossy().to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        if !choices
            .iter()
            .any(|w| Some(&w.root) == self.browse_selected.as_ref())
        {
            let selected = choices.first().map(|w| w.root.clone());
            if selected != self.browse_selected {
                self.browse_selected = selected;
                ui.ctx().request_repaint();
            }
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(match self.library_scope {
                    LibraryScope::All => "All workspaces",
                    LibraryScope::Recent => "Last 7 days",
                    LibraryScope::Unfinished => "Unfinished setup",
                })
                .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} workspace{} · newest first",
                        choices.len(),
                        if choices.len() == 1 { "" } else { "s" }
                    ))
                    .small()
                    .weak(),
                );
            });
        });
        ui.add_space(4.0_f32);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                let width = ui.available_width();
                let wide = width >= 500.0_f32;
                let date_w = 104.0_f32;
                let sessions_w = 72.0_f32;
                let tasks_w = 56.0_f32;
                let right_cols = date_w + if wide { sessions_w + tasks_w } else { 0.0_f32 };
                let (head, _) =
                    ui.allocate_exact_size(egui::vec2(width, 28.0_f32), egui::Sense::hover());
                ui.painter().rect_filled(
                    head,
                    egui::CornerRadius {
                        nw: 7,
                        ne: 7,
                        sw: 0,
                        se: 0,
                    },
                    p.header,
                );
                let font = egui::FontId::proportional(theme::SMALL_TEXT);
                ui.painter().text(
                    egui::pos2(head.left() + 10.0_f32, head.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Name",
                    font.clone(),
                    p.muted,
                );
                if wide {
                    let tasks_x = head.right() - date_w - sessions_w - tasks_w * 0.5_f32;
                    let sessions_x = head.right() - date_w - sessions_w * 0.5_f32;
                    ui.painter().text(
                        egui::pos2(tasks_x, head.center().y),
                        egui::Align2::CENTER_CENTER,
                        "Tasks",
                        font.clone(),
                        p.muted,
                    );
                    ui.painter().text(
                        egui::pos2(sessions_x, head.center().y),
                        egui::Align2::CENTER_CENTER,
                        "Sessions",
                        font.clone(),
                        p.muted,
                    );
                }
                ui.painter().text(
                    egui::pos2(head.right() - 10.0_f32, head.center().y),
                    egui::Align2::RIGHT_CENTER,
                    "Updated",
                    font,
                    p.muted,
                );
                ui.painter().line_segment(
                    [
                        egui::pos2(head.left(), head.bottom() - 0.5_f32),
                        egui::pos2(head.right(), head.bottom() - 0.5_f32),
                    ],
                    egui::Stroke::new(1.0_f32, p.hairline),
                );
                if self.busy {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                design::inline_calm_spinner(ui, 14.0_f32, p.accent);
                                ui.label(RichText::new("Finding workspaces…").color(p.muted));
                            });
                        });
                }
                if choices.is_empty() && !self.busy {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            design::state_card(
                                ui,
                                design::StateKind::Empty,
                                "No matching workspaces",
                                "Try another search, or open a saved progress folder.",
                                |_| {},
                            );
                        });
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt("workspace-file-list")
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        for (index, w) in choices.iter().enumerate() {
                            let selected = self.browse_selected.as_ref() == Some(&w.root);
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 32.0_f32),
                                egui::Sense::click(),
                            );
                            let fill = if selected {
                                p.selection
                            } else if response.hovered() {
                                p.hover
                            } else if index % 2 == 0 {
                                p.canvas
                            } else {
                                p.panel
                            };
                            ui.painter().rect_filled(rect, 0, fill);
                            if selected {
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(
                                        rect.min,
                                        egui::vec2(3.0_f32, rect.height()),
                                    ),
                                    0,
                                    p.ink_on(p.accent, p.selection),
                                );
                            }
                            let icon_rect = egui::Rect::from_center_size(
                                egui::pos2(rect.left() + 16.0_f32, rect.center().y),
                                egui::vec2(14.0_f32, 14.0_f32),
                            );
                            theme::paint_icon(
                                ui.painter(),
                                icon_rect,
                                Icon::Folder,
                                if w.ready {
                                    p.ink_on(theme::ACCENT, fill)
                                } else {
                                    p.muted
                                },
                            );
                            let name_right =
                                (rect.right() - right_cols - 8.0_f32).max(rect.left() + 80.0_f32);
                            let text_rect = egui::Rect::from_min_max(
                                rect.min + egui::vec2(30.0_f32, 0.0_f32),
                                egui::pos2(name_right, rect.bottom()),
                            );
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(text_rect)
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&w.title).color(p.ink_on(p.text, fill)),
                                        )
                                        .truncate()
                                        .selectable(false)
                                        .sense(egui::Sense::hover()),
                                    );
                                },
                            );
                            let meta_col = p.ink_on(p.muted, fill);
                            if wide {
                                let tasks_x =
                                    rect.right() - date_w - sessions_w - tasks_w * 0.5_f32;
                                let sessions_x = rect.right() - date_w - sessions_w * 0.5_f32;
                                ui.painter().text(
                                    egui::pos2(tasks_x, rect.center().y),
                                    egui::Align2::CENTER_CENTER,
                                    w.tasks.to_string(),
                                    egui::FontId::monospace(theme::MONO_TEXT),
                                    meta_col,
                                );
                                ui.painter().text(
                                    egui::pos2(sessions_x, rect.center().y),
                                    egui::Align2::CENTER_CENTER,
                                    w.sessions.to_string(),
                                    egui::FontId::monospace(theme::MONO_TEXT),
                                    meta_col,
                                );
                            }
                            ui.painter().text(
                                egui::pos2(rect.right() - 10.0_f32, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                updated(w),
                                egui::FontId::proportional(theme::SMALL_TEXT),
                                meta_col,
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    ui.is_enabled(),
                                    selected,
                                    &w.title,
                                )
                            });
                            let response = response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}\n{} · {}\n{}",
                                    w.title,
                                    counted(w.tasks as u64, "task", "tasks"),
                                    counted(w.sessions as u64, "session", "sessions"),
                                    w.root.display()
                                ));
                            if response.clicked() {
                                self.browse_selected = Some(w.root.clone());
                            }
                            if !self.busy
                                && (response.double_clicked()
                                    || (response.has_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                            {
                                self.progress = w.root.to_string_lossy().into_owned();
                                self.open();
                            }
                        }
                    });
            });
    }
}
fn updated(w: &journal::SavedWorkspace) -> String {
    let age = w.updated.elapsed().unwrap_or_default().as_secs();
    if age < 60 {
        "Just now".into()
    } else if age < 3600 {
        format!("{} min ago", age / 60)
    } else if age < 86400 {
        format!("{} hr ago", age / 3600)
    } else {
        format!("{} ago", counted(age / 86400, "day", "days"))
    }
}
