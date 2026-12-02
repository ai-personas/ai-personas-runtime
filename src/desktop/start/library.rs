use super::*;
use eframe::egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use theme::Icon;

impl App {
    pub(super) fn library(&mut self, ctx: &egui::Context) {
        let wide = ctx.content_rect().width() >= 920.;
        let page = if self.create_mode {
            "New workspace"
        } else {
            "Workspace library"
        };
        if wide {
            design::rail(
                ctx,
                "library-rail",
                "Local library",
                "On this computer",
                |ui| {
                    design::rail_group(ui, "Studio");
                    if design::rail_link(ui, Icon::Workspaces, "Workspaces", !self.create_mode)
                        .clicked()
                    {
                        self.create_mode = false;
                    }
                    if design::rail_link(ui, Icon::Files, "File viewer", false).clicked() {
                        file_desk::request(ctx, false);
                    }
                    design::rail_group(ui, "Workspace actions");
                    ui.add_enabled_ui(!self.busy, |ui| {
                        if design::rail_link(ui, Icon::Folder, "Open folder…", false).clicked() {
                            self.choose_workspace(ctx);
                        }
                        if design::rail_link(ui, Icon::Search, "Open by path…", false).clicked() {
                            self.open_path = true;
                        }
                        if design::rail_link(ui, Icon::Refresh, "Restore archive…", false).clicked()
                        {
                            self.error = None;
                            self.restore_desk = Some(restore::Form::default());
                        }
                    });
                },
            );
        }
        egui::TopBottomPanel::top("library-header")
            .frame(
                egui::Frame::new()
                    .fill(theme::Palette::new(self.library_dark).panel)
                    .inner_margin(egui::Margin::symmetric(26, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    design::breadcrumb(ui, if wide { "Studio" } else { "Persona Studio" }, page);
                    if wide {
                        design::action_at_right(ui, |ui| self.appearance(ui, ctx));
                    } else {
                        design::action_at_right(ui, |ui| {
                            if ui.button("File viewer").clicked() {
                                file_desk::request(ctx, false);
                            }
                            self.appearance(ui, ctx);
                            ui.menu_button("Workspace actions", |ui| {
                                if ui.button("Open by path…").clicked() {
                                    self.open_path = true;
                                    ui.close();
                                }
                                if ui.button("Restore archive…").clicked() {
                                    self.error = None;
                                    self.restore_desk = Some(restore::Form::default());
                                    ui.close();
                                }
                            });
                        });
                    }
                });
            });
        let pad = if wide { 30 } else { 16 };
        egui::CentralPanel::default()
            .frame(design::page_frame(ctx, pad))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("library-content", self.create_mode))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let width = ui.available_width().min(1340.);
                        let indent = ((ui.available_width() - width) * 0.5).max(0.);
                        ui.horizontal_top(|ui| {
                            if indent > 1. {
                                ui.add_space(indent - ui.spacing().item_spacing.x);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                if self.create_mode {
                                    let p = theme::palette(ui);
                                    if ui
                                        .add_enabled(
                                            !self.busy,
                                            egui::Button::new(
                                                RichText::new("←  Workspaces")
                                                    .size(14.0)
                                                    .color(p.muted),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.create_mode = false;
                                    }
                                    ui.add_space(8.0);
                                    ui.label(design::caption("New workspace", p.ink(p.accent)));
                                    ui.add_space(2.0);
                                    ui.label(
                                        design::display("Create a workspace", 42.0).color(p.text),
                                    );
                                    ui.add_space(3.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Define your starting ensemble, connect a model provider, and choose where files live.",
                                            )
                                            .size(14.5)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(16.0);
                                    self.connection_status(ui);
                                    ui.add_enabled_ui(!self.busy, |ui| self.setup(ui, ctx));
                                } else {
                                    self.welcome(ui, ctx);
                                    if self.restore_desk.is_none() {
                                        self.connection_status(ui);
                                    }
                                }
                            });
                        });
                    });
            });
        self.show_restore_desk(ctx);
        if self.open_path {
            let mut open = true;
            egui::Window::new("Open workspace by path")
                .open(&mut open)
                .collapsible(false)
                .default_width(470.0)
                .show(ctx, |ui| {
                    let p = theme::palette(ui);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Enter the folder path of a saved persona workspace or session journal.",
                            )
                            .size(13.0)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    field(ui, "Workspace folder", &mut self.existing_root);
                    ui.add_space(8.0);
                    if ui
                        .add_enabled(
                            !self.busy && !self.existing_root.trim().is_empty(),
                            theme::primary("Open workspace"),
                        )
                        .clicked()
                    {
                        self.open(
                            ctx,
                            journal::expand(&PathBuf::from(self.existing_root.trim())),
                        );
                        self.open_path = false;
                    }
                });
            self.open_path &= open;
        }
    }

    fn appearance(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.menu_button("Appearance", |ui| {
            for (dark, label) in [(true, "Graphite"), (false, "Paper")] {
                if ui
                    .selectable_label(self.library_dark == dark, label)
                    .clicked()
                {
                    self.library_dark = dark;
                    theme::apply(ctx, dark, 1.0);
                    ui.close();
                }
            }
        });
    }

    fn welcome(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        design::cover(
            ui,
            "Workspace library",
            "Your workspaces",
            "Pick up a conversation, review a delivery or start a new workspace.",
            |ui| {
                if ui
                    .add_enabled(!self.busy, theme::primary("+  New workspace"))
                    .clicked()
                {
                    self.create_mode = true;
                    self.error = None;
                }
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Open folder…"))
                    .clicked()
                {
                    self.choose_workspace(ctx);
                }
            },
        );
        ui.add_space(22.0);
        let current_query = self.library_filter.trim().to_lowercase();
        let count_detail = if current_query.is_empty() {
            format!(
                "{} {}",
                self.saved.len(),
                if self.saved.len() == 1 {
                    "workspace"
                } else {
                    "workspaces"
                }
            )
        } else {
            let matching = self
                .saved
                .iter()
                .filter(|entry| workspace_matches(entry, &current_query))
                .count();
            format!("{matching} of {}", self.saved.len())
        };
        ui.horizontal_wrapped(|ui| {
            design::section_heading(ui, "Saved workspaces", &count_detail);
            if ui.available_width() > 260.0 {
                design::action_at_right(ui, |ui| {
                    if !self.library_filter.is_empty()
                        && ui.small_button("×").on_hover_text("Clear search").clicked()
                    {
                        self.library_filter.clear();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.library_filter)
                            .desired_width(210.0)
                            .hint_text("Find workspace or persona…"),
                    );
                });
            } else {
                ui.add(
                    egui::TextEdit::singleline(&mut self.library_filter)
                        .desired_width(145.0)
                        .hint_text("Find workspace or persona…"),
                );
                if !self.library_filter.is_empty()
                    && ui.small_button("×").on_hover_text("Clear search").clicked()
                {
                    self.library_filter.clear();
                }
            }
        });
        ui.add_space(10.0);
        let query = self.library_filter.trim().to_lowercase();
        let matches: Vec<_> = self
            .saved
            .iter()
            .filter(|entry| workspace_matches(entry, &query))
            .collect();
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        if matches.is_empty() {
            let mut clear_filter = false;
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(20, 22))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let icon = if !query.is_empty() {
                            Icon::Search
                        } else {
                            Icon::Workspaces
                        };
                        theme::glyph(ui, icon, p.muted);
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            let (headline, detail) = if self.library_read.is_some() {
                                (
                                    "Reading saved workspaces…",
                                    "Scanning local studio folders on this computer.",
                                )
                            } else if self.saved.is_empty() {
                                (
                                    "No saved workspaces yet",
                                    "Workspaces you create or open will appear here.",
                                )
                            } else {
                                (
                                    "No matching workspaces",
                                    "Try another workspace folder name or persona name.",
                                )
                            };
                            ui.label(RichText::new(headline).strong().size(15.5).color(p.text));
                            ui.label(RichText::new(detail).size(13.0).color(p.muted));
                        });
                        if !query.is_empty() {
                            design::action_at_right(ui, |ui| {
                                if ui.button("Clear search").clicked() {
                                    clear_filter = true;
                                }
                            });
                        }
                    });
                });
            if clear_filter {
                self.library_filter.clear();
            }
        }
        let columns = if ui.available_width() >= 940.0 && matches.len() != 4 {
            3
        } else if ui.available_width() >= 560.0 {
            2
        } else {
            1
        };
        let mut selected = None;
        let gap = ui.spacing().item_spacing.x;
        for group in matches.chunks(columns) {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.columns(columns, |cells| {
                    for (cell, root) in cells.iter_mut().zip(group) {
                        cell.spacing_mut().item_spacing.x = gap;
                        cell.add_enabled_ui(!self.busy, |ui| {
                            if workspace_tile(ui, root).clicked() {
                                selected = Some(root.path.clone());
                            }
                        });
                    }
                });
            });
            ui.add_space(12.0);
        }
        ui.add_space(12.0);
        let accent_ink = p.ink(p.accent);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(18, 15))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let (badge_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    ui.painter().rect(
                        badge_rect,
                        8,
                        p.panel.lerp_to_gamma(p.accent, if dark { 0.20 } else { 0.12 }),
                        Stroke::new(
                            1.0_f32,
                            if dark {
                                p.accent.gamma_multiply(0.35)
                            } else {
                                accent_ink.gamma_multiply(0.24)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    theme::paint_icon(ui.painter(), badge_rect.shrink(8.0), Icon::Files, accent_ink);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Inspect a file").strong().size(16.5).color(p.text));
                        ui.label(
                            RichText::new(
                                "Drop files anywhere in Studio to open them in the file viewer.",
                            )
                            .size(13.0)
                            .color(p.muted),
                        );
                    });
                    let button = |ui: &mut Ui| {
                        if ui.button("Choose files…").clicked() {
                            file_desk::request(ctx, true);
                        }
                    };
                    if ui.available_width() > 130.0 {
                        design::action_at_right(ui, button);
                    } else {
                        button(ui);
                    }
                });
            });
        if let Some(root) = selected {
            self.open(ctx, root);
        }
    }

    fn choose_workspace(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open a workspace")
            .pick_folder()
        {
            self.open(ctx, path);
        }
    }

    pub(super) fn restore(&mut self, ctx: &egui::Context, archive: PathBuf, root: PathBuf, working_directory: Option<PathBuf>) {
        self.error = None;
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let (tx, ctx, operator) = (self.tx.clone(), ctx.clone(), self.operator.clone());
        std::thread::spawn(move || {
            let result = (|| {
                tokio::runtime::Runtime::new()
                    .map_err(|e| e.to_string())?
                    .block_on(cli::execute(
                        &root,
                        &operator,
                        cli::Command::Restore {
                            archive,
                            sha256: None,
                            working_directory,
                        },
                    ))
                    .map_err(|e| e.to_string())?;
                root.canonicalize().map_err(|e| e.to_string())
            })();
            let _ = tx.send(Update::Opened(result));
            ctx.request_repaint();
        });
    }
}

fn workspace_matches(entry: &SavedWorkspace, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    entry.path.to_string_lossy().to_lowercase().contains(query)
        || entry
            .people
            .iter()
            .any(|(_, name)| name.to_lowercase().contains(query))
}

fn abbreviated_parent(path: &std::path::Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    if let Some(home) = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
    {
        if let Ok(rel) = parent.strip_prefix(&home) {
            return if rel.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", rel.display())
            };
        }
    }
    parent.display().to_string()
}

fn workspace_tile(ui: &mut Ui, entry: &SavedWorkspace) -> egui::Response {
    let root = &entry.path;
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let (r, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 144.0), Sense::click());
    let enabled = ui.is_enabled();
    let ui_ref: &Ui = ui;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            enabled,
            format!("Open {name}"),
        )
    });

    // Match the workspace's lead persona color when available; otherwise use a deterministic hash accent.
    let accent = if let Some((lead_id, _)) = entry.people.first() {
        neural::persona_color(lead_id)
    } else {
        let fallback_accents = [
            Color32::from_rgb(206, 134, 96),
            Color32::from_rgb(106, 162, 132),
            Color32::from_rgb(104, 146, 174),
            Color32::from_rgb(154, 124, 172),
        ];
        let hash = name
            .bytes()
            .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
        fallback_accents[hash % fallback_accents.len()]
    };
    let accent_ink = p.ink(accent);
    let active = response.hovered() || response.has_focus();
    let pressed = response.is_pointer_button_down_on();
    let painter = ui_ref.painter();

    // Soft elevation shadow that deepens cleanly on hover/focus.
    if active && !pressed {
        painter.rect_filled(
            r.translate(egui::vec2(0.0, 3.0)).expand(0.5),
            10,
            Color32::from_black_alpha(if dark { 72 } else { 22 }),
        );
        painter.rect_filled(
            r.translate(egui::vec2(0.0, 1.0)),
            10,
            Color32::from_black_alpha(if dark { 42 } else { 14 }),
        );
    } else {
        painter.rect_filled(
            r.translate(egui::vec2(0.0, 1.5)),
            10,
            Color32::from_black_alpha(if dark { 34 } else { 11 }),
        );
    }

    let fill = if pressed {
        p.panel.lerp_to_gamma(accent, if dark { 0.10 } else { 0.06 })
    } else if active {
        if dark {
            p.panel
                .lerp_to_gamma(p.hover, 0.55)
                .lerp_to_gamma(accent, 0.04)
        } else {
            p.panel.lerp_to_gamma(accent, 0.028)
        }
    } else {
        p.panel
    };

    let border_stroke = if response.has_focus() {
        Stroke::new(1.5_f32, p.accent)
    } else if active {
        Stroke::new(
            1.5_f32,
            accent_ink.lerp_to_gamma(accent, if dark { 0.25 } else { 0.15 }),
        )
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    painter.rect(r, 10, fill, border_stroke, egui::StrokeKind::Inside);

    // Crisp top accent hairline nestled cleanly between the top rounded corners.
    if r.width() > 28.0 {
        let hairline_h = if active { 3.0 } else { 2.5 };
        let hairline_rect = Rect::from_min_max(
            Pos2::new(r.left() + 10.0, r.top() + 1.0),
            Pos2::new(r.right() - 10.0, r.top() + 1.0 + hairline_h),
        );
        let hairline_color = if active {
            accent_ink
        } else if dark {
            accent.lerp_to_gamma(p.panel, 0.18)
        } else {
            accent_ink.lerp_to_gamma(accent, 0.45)
        };
        painter.rect_filled(
            hairline_rect,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            },
            hairline_color,
        );
    }

    let stamp = Rect::from_min_size(r.min + egui::vec2(15.0, 15.0), Vec2::splat(32.0));
    let stamp_fill = p.panel.lerp_to_gamma(accent, if dark { 0.22 } else { 0.13 });
    let stamp_stroke = Stroke::new(
        1.0_f32,
        if dark {
            accent.gamma_multiply(0.36)
        } else {
            accent_ink.gamma_multiply(0.22)
        },
    );
    painter.rect(stamp, 8, stamp_fill, stamp_stroke, egui::StrokeKind::Inside);
    theme::paint_icon(
        painter,
        stamp.shrink(7.0),
        if entry.editable {
            Icon::Folder
        } else {
            Icon::Sessions
        },
        accent_ink,
    );

    let kind = if entry.editable {
        "Persona workspace"
    } else {
        "Session journal"
    };
    let recent = entry
        .opened
        .and_then(|date| date.elapsed().ok())
        .map(|age| match age.as_secs() / 86400 {
            0 => "Opened today".to_owned(),
            1 => "Opened yesterday".to_owned(),
            n => format!("Opened {n} days ago"),
        })
        .unwrap_or_else(|| "On this computer".into());

    let galley = |text: RichText, width: f32| {
        egui::WidgetText::from(text).into_galley(
            ui_ref,
            Some(egui::TextWrapMode::Truncate),
            width.max(1.0),
            egui::TextStyle::Body,
        )
    };

    let arrow_pos = egui::pos2(
        r.right() - 15.0 + if active { 1.5 } else { 0.0 },
        stamp.center().y + if active { -1.5 } else { 0.0 },
    );
    painter.text(
        arrow_pos,
        Align2::RIGHT_CENTER,
        "↗",
        FontId::proportional(16.0),
        if active { accent_ink } else { p.muted },
    );

    // Member count badge (or Journal pill for read-only session journals).
    let badge_text = if !entry.editable {
        "Journal".to_owned()
    } else if entry.people.is_empty() {
        "No personas".to_owned()
    } else if entry.people.len() == 1 {
        "1 persona".to_owned()
    } else {
        format!("{} personas", entry.people.len())
    };
    let badge_tinted = entry.editable && !entry.people.is_empty();
    let badge_fg = if badge_tinted { accent_ink } else { p.muted };
    let badge_galley = galley(
        RichText::new(badge_text.as_str())
            .size(11.5)
            .strong()
            .color(badge_fg),
        110.0,
    );
    let badge_w = badge_galley.size().x + 14.0;
    let badge_h = 22.0;
    let badge_right = r.right() - 34.0;
    let mut meta_max_x = badge_right - 8.0;
    if badge_right - badge_w > stamp.right() + 56.0 {
        let badge_rect = Rect::from_min_max(
            Pos2::new(badge_right - badge_w, stamp.center().y - badge_h * 0.5),
            Pos2::new(badge_right, stamp.center().y + badge_h * 0.5),
        );
        let badge_fill = if badge_tinted {
            p.panel.lerp_to_gamma(accent, if dark { 0.20 } else { 0.12 })
        } else {
            p.header
        };
        let badge_border = if badge_tinted {
            if dark {
                accent.gamma_multiply(0.38)
            } else {
                accent_ink.gamma_multiply(0.24)
            }
        } else {
            p.border
        };
        painter.rect(
            badge_rect,
            11,
            badge_fill,
            Stroke::new(1.0_f32, badge_border),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(
                badge_rect.center().x - badge_galley.size().x * 0.5,
                badge_rect.center().y - badge_galley.size().y * 0.5,
            ),
            badge_galley,
            badge_fg,
        );
        meta_max_x = badge_rect.left() - 8.0;
    }

    let meta_x = stamp.right() + 10.0;
    let meta_w = (meta_max_x - meta_x).max(1.0);
    let kind_galley = galley(RichText::new(kind).size(12.0).strong().color(p.text), meta_w);
    let recent_galley = galley(RichText::new(recent.as_str()).size(11.5).color(p.muted), meta_w);
    painter.galley(Pos2::new(meta_x, stamp.top() + 1.0), kind_galley, p.text);
    painter.galley(
        Pos2::new(meta_x, stamp.bottom() - recent_galley.size().y - 1.0),
        recent_galley,
        p.muted,
    );

    let title_galley = galley(
        RichText::new(name.as_ref()).size(18.5).strong().color(p.text),
        r.width() - 30.0,
    );
    painter.galley(Pos2::new(r.left() + 15.0, r.top() + 56.0), title_galley, p.text);

    let parent_hint = abbreviated_parent(root);
    if !parent_hint.is_empty() {
        let path_galley = galley(
            RichText::new(parent_hint)
                .monospace()
                .size(11.0)
                .color(p.muted),
            r.width() - 30.0,
        );
        painter.galley(Pos2::new(r.left() + 15.0, r.top() + 81.0), path_galley, p.muted);
    }

    let divider_y = r.bottom() - 42.0;
    if r.width() > 30.0 {
        painter.hline(
            r.shrink2(egui::vec2(15.0, 0.0)).x_range(),
            divider_y,
            Stroke::new(1.0_f32, p.panel.lerp_to_gamma(p.border, 0.65)),
        );
    }

    let chip_cy = r.bottom() - 21.0;
    let chip_h = 24.0;
    if entry.people.is_empty() {
        let empty_label = if entry.editable {
            "Ready for personas"
        } else {
            "Historical session record"
        };
        let empty_galley = galley(
            RichText::new(empty_label).size(12.0).color(p.muted),
            r.width() - 30.0,
        );
        painter.galley(
            Pos2::new(r.left() + 15.0, chip_cy - empty_galley.size().y * 0.5),
            empty_galley,
            p.muted,
        );
    } else {
        let mut x = r.left() + 15.0;
        let max_right = r.right() - 15.0;
        let total = entry.people.len();
        let mut shown = 0usize;
        for (idx, (id, label)) in entry.people.iter().enumerate() {
            let remaining_after = total.saturating_sub(idx + 1);
            let overflow_reserve = if remaining_after > 0 { 42.0 } else { 0.0 };
            let avail_for_chip = max_right - x - overflow_reserve;
            if shown > 0 && avail_for_chip < 62.0 {
                break;
            }
            let color = neural::persona_color(id);
            let chip_ink = p.ink(color);
            let max_text_w = if shown == 0 {
                (avail_for_chip - 34.0).clamp(1.0, 118.0)
            } else {
                (avail_for_chip - 34.0).clamp(1.0, 96.0)
            };
            let label_galley = galley(
                RichText::new(label.as_str()).size(12.0).color(chip_ink),
                max_text_w,
            );
            let chip_w = (34.0 + label_galley.size().x).min(max_right - x);
            if shown > 0 && x + chip_w + overflow_reserve > max_right {
                break;
            }
            let chip_rect = Rect::from_min_size(
                Pos2::new(x, chip_cy - chip_h * 0.5),
                egui::vec2(chip_w, chip_h),
            );
            let chip_fill = p.panel.lerp_to_gamma(color, if dark { 0.17 } else { 0.10 });
            let chip_border = if dark {
                color.gamma_multiply(0.36)
            } else {
                chip_ink.gamma_multiply(0.24)
            };
            painter.rect(
                chip_rect,
                7,
                chip_fill,
                Stroke::new(1.0_f32, chip_border),
                egui::StrokeKind::Inside,
            );
            let mark = Rect::from_center_size(
                Pos2::new(chip_rect.left() + 12.5, chip_cy),
                Vec2::splat(17.0),
            );
            design::persona_mark(ui_ref, mark, label, color);
            painter.galley(
                Pos2::new(chip_rect.left() + 26.0, chip_cy - label_galley.size().y * 0.5),
                label_galley,
                chip_ink,
            );
            x = chip_rect.right() + 6.0;
            shown += 1;
        }
        let hidden = total.saturating_sub(shown);
        if hidden > 0 && max_right - x >= 26.0 {
            let more_text = format!("+{hidden}");
            let more_galley = galley(
                RichText::new(more_text.as_str())
                    .size(11.5)
                    .strong()
                    .color(p.muted),
                (max_right - x - 10.0).max(1.0),
            );
            let more_w = (more_galley.size().x + 14.0).min(max_right - x);
            let more_rect = Rect::from_min_size(
                Pos2::new(x, chip_cy - chip_h * 0.5),
                egui::vec2(more_w, chip_h),
            );
            painter.rect(
                more_rect,
                7,
                p.header,
                Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
            painter.galley(
                Pos2::new(
                    more_rect.center().x - more_galley.size().x * 0.5,
                    more_rect.center().y - more_galley.size().y * 0.5,
                ),
                more_galley,
                p.muted,
            );
        }
    }

    response
        .on_hover_ui(|ui| {
            let tip_p = theme::palette(ui);
            ui.set_max_width(390.0);
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(name.as_ref())
                        .strong()
                        .size(14.5)
                        .color(tip_p.text),
                );
                ui.label(RichText::new(format!("·  {kind}")).size(12.0).color(tip_p.muted));
            });
            egui::Frame::new()
                .fill(tip_p.field)
                .stroke(Stroke::new(1.0_f32, tip_p.border))
                .corner_radius(5)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(root.display().to_string())
                                .monospace()
                                .size(11.5)
                                .color(tip_p.text),
                        )
                        .wrap(),
                    );
                });
            if !entry.people.is_empty() {
                let roster = entry
                    .people
                    .iter()
                    .map(|(_, person_name)| person_name.as_str())
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} ({}): {roster}",
                            if entry.people.len() == 1 {
                                "Persona"
                            } else {
                                "Personas"
                            },
                            entry.people.len()
                        ))
                        .size(12.5)
                        .color(tip_p.text),
                    )
                    .wrap(),
                );
            }
            ui.label(RichText::new(recent.as_str()).size(11.5).color(tip_p.muted));
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
