use super::*;
use eframe::egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use theme::Icon;

impl App {
    pub(super) fn library(&mut self, ctx: &egui::Context) {
        let content_w = ctx.content_rect().width();
        let wide = content_w >= 920.0_f32;
        let wide_bar = content_w >= 880.0_f32;
        let dark = self.library_dark;
        let p = theme::Palette::new(dark);
        let mut start_create_bar = false;
        let mut pick_folder_bar = false;
        let mut open_restore_bar = false;
        let mut toggle_theme_bar = false;

        let bar = egui::TopBottomPanel::top("library-header")
            .exact_height(42.0_f32)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                    ui.spacing_mut().button_padding = egui::vec2(10.0_f32, 3.5_f32);
                    paint_studio_monogram(ui, p);
                    if self.create_mode {
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new("Persona Studio")
                                        .strong()
                                        .size(14.0_f32)
                                        .color(p.text),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Back to workspaces")
                            .clicked()
                        {
                            self.create_mode = false;
                        }
                    } else {
                        ui.label(
                            RichText::new("Persona Studio")
                                .strong()
                                .size(14.0_f32)
                                .color(p.text),
                        );
                    }
                    top_bar_divider(ui, p);
                    ui.label(
                        RichText::new(if self.create_mode {
                            "New workspace"
                        } else {
                            "Workspaces"
                        })
                        .size(12.5_f32)
                        .color(p.muted),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        let (theme_label, theme_hover, swatch_fill, swatch_ring) = if dark {
                            (
                                "Graphite",
                                "Current theme: Graphite dark — click to switch to Paper light",
                                Color32::from_rgb(38, 40, 44),
                                Color32::from_rgb(235, 155, 111),
                            )
                        } else {
                            (
                                "Paper",
                                "Current theme: Paper light — click to switch to Graphite dark",
                                Color32::from_rgb(252, 249, 242),
                                Color32::from_rgb(144, 63, 41),
                            )
                        };
                        let galley = egui::WidgetText::from(
                            RichText::new(theme_label).monospace().size(11.0_f32),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::FontSelection::Default,
                        );
                        let pill_w = (galley.size().x + 30.0_f32).ceil();
                        let (pill_rect, pill_resp) = ui.allocate_exact_size(
                            egui::vec2(pill_w, 24.0_f32),
                            Sense::click(),
                        );
                        pill_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                ui.is_enabled(),
                                theme_label,
                            )
                        });
                        let pill_fill = if pill_resp.hovered() || pill_resp.has_focus() {
                            p.hover
                        } else {
                            p.field
                        };
                        let pill_border = if pill_resp.has_focus() {
                            Stroke::new(1.25_f32, p.accent)
                        } else if pill_resp.hovered() {
                            Stroke::new(1.0_f32, p.muted)
                        } else {
                            Stroke::new(
                                1.0_f32,
                                p.border.lerp_to_gamma(p.muted, if dark { 0.35_f32 } else { 0.45_f32 }),
                            )
                        };
                        ui.painter().rect(
                            pill_rect,
                            12.0_f32,
                            pill_fill,
                            pill_border,
                            egui::StrokeKind::Inside,
                        );
                        let dot_c = Pos2::new(pill_rect.left() + 11.0_f32, pill_rect.center().y);
                        ui.painter().circle_filled(dot_c, 4.2_f32, swatch_fill);
                        ui.painter()
                            .circle_stroke(dot_c, 4.2_f32, Stroke::new(1.2_f32, swatch_ring));
                        let fg = if pill_resp.hovered() { p.text } else { p.ink_on(p.text, pill_fill) };
                        let gh = galley.size().y;
                        ui.painter().galley(
                            Pos2::new(pill_rect.left() + 20.0_f32, pill_rect.center().y - gh * 0.5_f32),
                            galley,
                            fg,
                        );
                        if pill_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(theme_hover)
                            .clicked()
                        {
                            toggle_theme_bar = true;
                        }

                        if !self.create_mode
                            && ui
                                .add_enabled(
                                    !self.busy,
                                    theme::primary("+ New workspace")
                                        .min_size(egui::vec2(0.0_f32, 24.0_f32)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        {
                            start_create_bar = true;
                        }

                        if wide_bar {
                            if crate::desktop::llm_tracker::ui::paint_topbar_pill(
                                ui,
                                &self.llm_tracker.global_summary,
                                true,
                                content_w < 1160.0_f32,
                                p,
                                dark,
                            ) {
                                self.show_global_tracker = !self.show_global_tracker;
                                if self.show_global_tracker {
                                    self.llm_tracker.force_refresh();
                                }
                            }
                            if ui
                                .add(top_bar_action("File viewer", p, dark))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                file_desk::request(ctx, false);
                            }
                            if ui
                                .add_enabled(
                                    !self.busy,
                                    top_bar_action("Restore archive…", p, dark),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                open_restore_bar = true;
                            }
                            if ui
                                .add_enabled(!self.busy, top_bar_action("Open folder…", p, dark))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                pick_folder_bar = true;
                            }
                        } else {
                            ui.scope(|ui| {
                                let v = &mut ui.visuals_mut().widgets;
                                v.inactive.weak_bg_fill = p.field;
                                v.inactive.bg_fill = p.field;
                                v.inactive.bg_stroke = top_bar_button_stroke(p, dark);
                                v.inactive.corner_radius = egui::CornerRadius::same(7);
                                v.hovered.corner_radius = egui::CornerRadius::same(7);
                                v.open.corner_radius = egui::CornerRadius::same(7);
                                ui.menu_button(
                                    RichText::new("More ▾").size(12.5_f32).color(p.text),
                                    |ui| {
                                        if ui
                                            .add_enabled(!self.busy, egui::Button::new("Open folder…"))
                                            .clicked()
                                        {
                                            pick_folder_bar = true;
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(!self.busy, egui::Button::new("Open by path…"))
                                            .clicked()
                                        {
                                            self.open_path = true;
                                            self.open_path_focus = true;
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                !self.busy,
                                                egui::Button::new("Restore archive…"),
                                            )
                                            .clicked()
                                        {
                                            open_restore_bar = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("Global LLM API Tracker").clicked() {
                                            self.show_global_tracker = true;
                                            self.llm_tracker.force_refresh();
                                            ui.close();
                                        }
                                        if ui.button("File viewer").clicked() {
                                            file_desk::request(ctx, false);
                                            ui.close();
                                        }
                                    },
                                )
                                .response
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            });
                        }
                    });
                });
            });
        let bar_rect = bar.response.rect;
        ctx.layer_painter(bar.response.layer_id).line_segment(
            [
                Pos2::new(bar_rect.left(), bar_rect.bottom() - 0.5_f32),
                Pos2::new(bar_rect.right(), bar_rect.bottom() - 0.5_f32),
            ],
            Stroke::new(1.0_f32, p.border),
        );
        if start_create_bar {
            self.create_mode = true;
            self.error = None;
            self.refresh_default_paths();
            self.ensure_codex_probed(ctx);
        }
        if pick_folder_bar {
            self.choose_workspace(ctx);
        }
        if open_restore_bar {
            self.error = None;
            self.restore_desk = Some(restore::Form::default());
        }
        if self.create_mode {
            self.ensure_codex_probed(ctx);
            self.create_launch_bar(ctx, wide);
        }
        let pad = if wide { 22 } else { 14 };
        egui::CentralPanel::default()
            .frame(design::page_frame(ctx, pad))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("library-content", self.create_mode))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let width = ui.available_width().min(1340.0_f32);
                        let indent = ((ui.available_width() - width) * 0.5_f32).max(0.0_f32);
                        ui.horizontal_top(|ui| {
                            if indent > 1.0_f32 {
                                ui.add_space(indent - ui.spacing().item_spacing.x);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                if self.create_mode {
                                    let p = theme::palette(ui);
                                    let dark = ui.visuals().dark_mode;
                                    let draft_hues: Vec<Color32> = persona_slug_ids(&self.personas)
                                        .into_iter()
                                        .take(5)
                                        .map(|slug_id| neural::persona_color(&slug_id))
                                        .collect();
                                    let lead_hue = draft_hues.first().copied().unwrap_or(p.accent);
                                    let lead_ink = p.ink(lead_hue);
                                    let draft_count = self.personas.len();
                                    let mut go_back = false;

                                    let mut banner = egui::Frame::new()
                                        .fill(p.panel)
                                        .corner_radius(10)
                                        .inner_margin(egui::Margin::symmetric(18, 11))
                                        .begin(ui);
                                    let wash_painter = banner.content_ui.painter().clone();
                                    let wash_slot = wash_painter.add(egui::Shape::Noop);
                                    {
                                        let ui = &mut banner.content_ui;
                                        ui.set_min_width(ui.available_width());
                                        let draw_copy = |ui: &mut Ui, large: bool, go_back: &mut bool| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                                if ui
                                                    .add_enabled(
                                                        !self.busy,
                                                        egui::Button::new(
                                                            RichText::new("← Workspaces")
                                                                .size(12.5_f32)
                                                                .color(p.muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    *go_back = true;
                                                }
                                                ui.label(
                                                    RichText::new("·")
                                                        .size(12.0_f32)
                                                        .color(p.muted),
                                                );
                                                ui.label(design::caption("New workspace", lead_ink));
                                            });
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 12.0_f32;
                                                ui.label(
                                                    design::display(
                                                        "Create a workspace",
                                                        if large { 28.0_f32 } else { 25.0_f32 },
                                                    )
                                                    .color(p.text),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(
                                                            "Seed your starting ensemble, connect a model, and pick workspace paths.",
                                                        )
                                                        .size(13.0_f32)
                                                        .color(p.muted),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                        };
                                        let draw_constellation_medallion = |ui: &mut Ui| {
                                            let medallion_fill = p.field.lerp_to_gamma(
                                                lead_hue,
                                                if dark { 0.085_f32 } else { 0.045_f32 },
                                            );
                                            let medallion_ink = p.ink_on(lead_hue, medallion_fill);
                                            let medallion_border = p.border.lerp_to_gamma(
                                                if dark { lead_hue } else { medallion_ink },
                                                if dark { 0.34_f32 } else { 0.24_f32 },
                                            );
                                            egui::Frame::new()
                                                .fill(medallion_fill)
                                                .stroke(Stroke::new(1.0_f32, medallion_border))
                                                .corner_radius(8)
                                                .inner_margin(egui::Margin::symmetric(12, 6))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                                                        let (stage_rect, _) = ui
                                                            .allocate_exact_size(
                                                                egui::vec2(66.0_f32, 26.0_f32),
                                                                Sense::hover(),
                                                            );
                                                        paint_persona_constellation(
                                                            ui.painter(),
                                                            stage_rect,
                                                            &draft_hues,
                                                            p,
                                                            dark,
                                                            true,
                                                        );
                                                        let count_text = if draft_count == 0 {
                                                            "NO PERSONAS".to_owned()
                                                        } else if draft_count == 1 {
                                                            "1 PERSONA".to_owned()
                                                        } else {
                                                            format!("{draft_count} PERSONAS")
                                                        };
                                                        ui.label(
                                                            RichText::new(count_text)
                                                                .monospace()
                                                                .size(10.5_f32)
                                                                .extra_letter_spacing(0.7_f32)
                                                                .color(if draft_count == 0 {
                                                                    p.muted
                                                                } else {
                                                                    medallion_ink
                                                                }),
                                                        );
                                                    });
                                                });
                                        };
                                        let avail_w = ui.available_width();
                                        let preview_w = 176.0_f32;
                                        let gap = 14.0_f32;
                                        if avail_w >= 620.0_f32 {
                                            let left_w = (avail_w - preview_w - gap).max(160.0_f32);
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_width(left_w);
                                                    draw_copy(ui, true, &mut go_back);
                                                });
                                                ui.add_space(
                                                    (gap - ui.spacing().item_spacing.x)
                                                        .max(0.0_f32),
                                                );
                                                ui.vertical(|ui| {
                                                    ui.set_width(preview_w);
                                                    draw_constellation_medallion(ui);
                                                });
                                            });
                                        } else {
                                            draw_copy(ui, false, &mut go_back);
                                            ui.add_space(6.0_f32);
                                            draw_constellation_medallion(ui);
                                        }
                                    }
                                    let banner_rect = banner.end(ui).rect;
                                    if banner_rect.width() > 26.0_f32
                                        && banner_rect.height() > 24.0_f32
                                    {
                                        let wash_bands: [(f32, f32, f32); 3] = [
                                            (24.0_f32, 0.032_f32, 0.018_f32),
                                            (16.0_f32, 0.064_f32, 0.036_f32),
                                            (8.0_f32, 0.098_f32, 0.056_f32),
                                        ];
                                        let wash_shapes: Vec<egui::Shape> = wash_bands
                                            .into_iter()
                                            .map(|(h, dark_t, light_t)| {
                                                let band_rect = Rect::from_min_max(
                                                    Pos2::new(
                                                        banner_rect.left() + 1.0_f32,
                                                        banner_rect.top() + 1.0_f32,
                                                    ),
                                                    Pos2::new(
                                                        banner_rect.right() - 1.0_f32,
                                                        banner_rect.top() + 1.0_f32 + h,
                                                    ),
                                                );
                                                let tint = p.panel.lerp_to_gamma(
                                                    lead_hue,
                                                    if dark { dark_t } else { light_t },
                                                );
                                                egui::epaint::RectShape::filled(
                                                    band_rect,
                                                    egui::CornerRadius {
                                                        nw: 9,
                                                        ne: 9,
                                                        sw: 0,
                                                        se: 0,
                                                    },
                                                    tint,
                                                )
                                                .into()
                                            })
                                            .collect();
                                        wash_painter.set(wash_slot, egui::Shape::Vec(wash_shapes));

                                        let spec_rect = Rect::from_min_max(
                                            Pos2::new(
                                                banner_rect.left() + 10.0_f32,
                                                banner_rect.top() + 1.0_f32,
                                            ),
                                            Pos2::new(
                                                banner_rect.right() - 10.0_f32,
                                                banner_rect.top() + 3.5_f32,
                                            ),
                                        );
                                        paint_spectrum_bar(
                                            ui.painter(),
                                            spec_rect,
                                            &draft_hues,
                                            p.accent,
                                            p,
                                            dark,
                                            false,
                                        );
                                    }
                                    ui.painter().rect_stroke(
                                        banner_rect,
                                        10,
                                        Stroke::new(1.0_f32, p.border),
                                        egui::StrokeKind::Inside,
                                    );
                                    if go_back {
                                        self.create_mode = false;
                                    }
                                    ui.add_space(10.0_f32);
                                    self.connection_status(ui);
                                    ui.add_enabled_ui(!self.busy, |ui| self.setup(ui, ctx));
                                    ui.add_space(8.0_f32);
                                } else {
                                    if self.restore_desk.is_none() {
                                        self.connection_status(ui);
                                    }
                                    self.welcome(ui, ctx);
                                }
                            });
                        });
                    });
            });
        self.show_restore_desk(ctx);
        if self.show_global_tracker {
            let mut open = true;
            let mut open_ws: Option<PathBuf> = None;
            let scrim_id = egui::Id::new("global-llm-tracker-scrim");
            let win_id = egui::Id::new("global-llm-tracker-win");
            let scrim_resp = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
            ctx.set_sublayer(
                egui::LayerId::new(egui::Order::Foreground, scrim_id),
                egui::LayerId::new(egui::Order::Foreground, win_id),
            );
            let viewport = ctx.content_rect().shrink(18.0_f32);
            let modal_w = (viewport.width() * 0.92_f32).clamp(640.0_f32, 1300.0_f32);
            let modal_h = (viewport.height() * 0.90_f32).clamp(440.0_f32, 920.0_f32);
            let modal_frame = egui::Frame::new()
                .fill(p.canvas)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(16, 12));
            egui::Window::new("Global LLM API Tracker & Economics")
                .id(win_id)
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(true)
                .open(&mut open)
                .default_size(egui::vec2(modal_w, modal_h))
                .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .frame(modal_frame)
                .show(ctx, |ui| {
                    let (acts, _) = crate::desktop::llm_tracker::ui::show_console(
                        ui,
                        &mut self.llm_tracker,
                        false,
                        false,
                    );
                    for a in acts {
                        match a {
                            crate::desktop::llm_tracker::TrackerAction::OpenWorkspace(dir) => {
                                open_ws = Some(dir);
                            }
                            crate::desktop::llm_tracker::TrackerAction::OpenConnectionSettings => {}
                        }
                    }
                });
            if scrim_resp.clicked()
                || (!ctx.wants_keyboard_input()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
            {
                open = false;
            }
            self.show_global_tracker = open;
            if let Some(ws) = open_ws {
                self.show_global_tracker = false;
                self.open(ctx, ws);
            }
        }
        if self.open_path {
            let mut open = true;
            let mut submit_path = false;
            let scrim_id = egui::Id::new("open-path-scrim");
            let win_id = egui::Id::new("open-workspace-by-path");
            let _scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
            ctx.set_sublayer(
                egui::LayerId::new(egui::Order::Foreground, scrim_id),
                egui::LayerId::new(egui::Order::Foreground, win_id),
            );
            let viewport = ctx.content_rect().shrink(14.0_f32);
            let modal_w = (viewport.width() - 32.0_f32).clamp(260.0_f32, 490.0_f32);
            let modal_frame = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(
                    1.0_f32,
                    p.border.lerp_to_gamma(p.muted, 0.25_f32),
                ))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(14))
                .shadow(p.elevated_shadow());
            let win_resp = egui::Window::new("Open workspace by path")
                .id(win_id)
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_frame)
                .collapsible(false)
                .resizable(false)
                .constrain_to(viewport)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .min_width(1.0_f32)
                .max_width(modal_w)
                .default_width(modal_w)
                .show(ctx, |ui| {
                    ui.set_width(modal_w);
                    let p = theme::palette(ui);
                    if design::sheet_header_bar(
                        ui,
                        "Open workspace by path",
                        Some(
                            "Enter the folder path of a saved persona workspace or session journal.",
                        ),
                        true,
                    ) {
                        open = false;
                    }
                    let title = ui.label(
                        RichText::new("Workspace folder")
                            .size(13.0_f32)
                            .strong()
                            .color(p.text),
                    );
                    ui.add_space(4.0_f32);
                    let edit = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.existing_root)
                                .hint_text("/path/to/workspace…")
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(title.id);
                    if std::mem::take(&mut self.open_path_focus) {
                        edit.request_focus();
                    }
                    let can_open = !self.busy && !self.existing_root.trim().is_empty();
                    if can_open
                        && edit.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        submit_path = true;
                    }
                    ui.add_space(10.0_f32);
                    design::divider_h(ui);
                    ui.add_space(8.0_f32);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            if ui
                                .add_enabled_ui(can_open, |ui| {
                                    theme::primary_btn(ui, "Open workspace")
                                })
                                .inner
                                .clicked()
                            {
                                submit_path = true;
                            }
                            if theme::ghost_btn(ui, "Cancel").clicked() {
                                open = false;
                            }
                        });
                    });
                });
            if let Some(resp) = win_resp {
                let layer_painter = ctx.layer_painter(resp.response.layer_id);
                design::specimen_card_chrome(
                    &layer_painter,
                    resp.response.rect,
                    10.0_f32,
                    Some(p.accent),
                    p,
                    dark,
                );
            }
            if submit_path {
                self.open(
                    ctx,
                    journal::expand(&PathBuf::from(self.existing_root.trim())),
                );
                self.open_path = false;
            } else {
                if !egui::Popup::is_any_open(ctx)
                    && ctx.memory(|m| m.top_modal_layer().is_none())
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    open = false;
                }
                self.open_path &= open;
            }
        }
        if toggle_theme_bar {
            self.library_dark = !self.library_dark;
            theme::apply(ctx, self.library_dark, ctx.zoom_factor());
            ctx.request_repaint();
        }
    }

    fn welcome(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let total_studios = self.saved.len();
        let total_personas: usize = self.saved.iter().map(|entry| entry.people.len()).sum();
        let total_works: usize = self.saved.iter().map(|entry| entry.tasks).sum();
        let total_deliveries: usize = self.saved.iter().map(|entry| entry.deliveries).sum();
        let scanning_index = self.library_read.is_some() && self.saved.is_empty();

        // Collect up to 5 real persona seeds from the user's saved workspaces (never fabricated).
        let mut constellation_seeds: Vec<(String, String, Color32)> = Vec::with_capacity(5);
        for entry in &self.saved {
            for (id, label) in &entry.people {
                if constellation_seeds
                    .iter()
                    .any(|(seen_id, seen_lbl, _)| seen_id == id || seen_lbl.eq_ignore_ascii_case(label))
                {
                    continue;
                }
                constellation_seeds.push((id.clone(), label.clone(), neural::persona_color(id)));
                if constellation_seeds.len() >= 5 {
                    break;
                }
            }
            if constellation_seeds.len() >= 5 {
                break;
            }
        }

        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let wide_hero = ui.available_width() >= 760.0_f32;
        let hero_hues: Vec<Color32> = constellation_seeds.iter().map(|(_, _, c)| *c).collect();

        let hero_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(20, 12))
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                ui.set_min_width(avail_w);
                let draw_left = |ui: &mut Ui| {
                    ui.label(design::caption(
                        "Workspace library",
                        p.ink_on(p.accent, p.panel),
                    ));
                    ui.add_space(1.0_f32);
                    ui.label(
                        design::display(
                            "Your workspaces",
                            if wide_hero { 30.0_f32 } else { 27.0_f32 },
                        )
                        .color(p.text),
                    );
                    ui.add_space(2.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Pick up a saved studio, inspect deliveries, or start a new workspace.",
                            )
                            .size(13.0_f32)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0_f32);
                    let index_fg = if dark {
                        Color32::from_rgb(206, 203, 194)
                    } else {
                        Color32::from_rgb(71, 59, 47)
                    };
                    let warm_dot = p.ink_on(p.accent, p.panel);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        if scanning_index {
                            paint_inline_micro_dot(ui, warm_dot, 2.5_f32);
                            ui.label(
                                RichText::new("INDEXING LOCAL STUDIOS…")
                                    .monospace()
                                    .size(10.5_f32)
                                    .extra_letter_spacing(0.9_f32)
                                    .color(index_fg),
                            );
                        } else {
                            let items: [(String, Color32); 4] = [
                                (
                                    format!(
                                        "{total_studios} {}",
                                        if total_studios == 1 {
                                            "STUDIO"
                                        } else {
                                            "STUDIOS"
                                        }
                                    ),
                                    warm_dot,
                                ),
                                (
                                    format!(
                                        "{total_personas} {}",
                                        if total_personas == 1 {
                                            "PERSONA"
                                        } else {
                                            "PERSONAS"
                                        }
                                    ),
                                    warm_dot,
                                ),
                                (
                                    format!(
                                        "{total_works} {}",
                                        if total_works == 1 { "WORK" } else { "WORKS" }
                                    ),
                                    p.ink_on(theme::BLUE, p.panel),
                                ),
                                (
                                    format!(
                                        "{total_deliveries} {}",
                                        if total_deliveries == 1 {
                                            "DELIVERY"
                                        } else {
                                            "DELIVERIES"
                                        }
                                    ),
                                    p.ink_on(theme::GREEN, p.panel),
                                ),
                            ];
                            for (idx, (item, dot_col)) in items.iter().enumerate() {
                                paint_inline_micro_dot(
                                    ui,
                                    *dot_col,
                                    if idx == 0 { 2.5_f32 } else { 2.1_f32 },
                                );
                                ui.label(
                                    RichText::new(item.as_str())
                                        .monospace()
                                        .size(10.5_f32)
                                        .extra_letter_spacing(0.85_f32)
                                        .color(index_fg),
                                );
                            }
                        }
                    });
                };

                if wide_hero {
                    let gap = 18.0_f32;
                    let art_w = (avail_w * 0.44_f32).clamp(300.0_f32, 520.0_f32);
                    let left_w = (avail_w - art_w - gap).max(260.0_f32);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(left_w);
                            draw_left(ui);
                        });
                        ui.add_space((gap - ui.spacing().item_spacing.x).max(0.0_f32));
                        let (art_rect, _) = ui.allocate_exact_size(
                            egui::vec2(art_w, 98.0_f32),
                            Sense::hover(),
                        );
                        paint_constellation_art(ui, art_rect, &constellation_seeds, p, dark);
                    });
                } else {
                    draw_left(ui);
                    ui.add_space(10.0_f32);
                    let (art_rect, _) = ui.allocate_exact_size(
                        egui::vec2(avail_w.max(120.0_f32), 88.0_f32),
                        Sense::hover(),
                    );
                    paint_constellation_art(ui, art_rect, &constellation_seeds, p, dark);
                }
            })
            .response;

        // Multi-persona top spectrum bar along the Hero Plate
        let hr = hero_resp.rect;
        if hr.width() > 36.0_f32 {
            let spec_rect = Rect::from_min_max(
                Pos2::new(hr.left() + 11.0_f32, hr.top() + 1.0_f32),
                Pos2::new(hr.right() - 11.0_f32, hr.top() + 3.5_f32),
            );
            paint_spectrum_bar(ui.painter(), spec_rect, &hero_hues, p.accent, p, dark, false);
        }
        ui.add_space(10.0_f32);
        let mut query = self.library_filter.trim().to_lowercase();
        let mut matches: Vec<&SavedWorkspace> = if query.is_empty() {
            self.saved.iter().collect()
        } else {
            self.saved
                .iter()
                .filter(|entry| workspace_matches(entry, &query))
                .collect()
        };
        let count_detail = if query.is_empty() {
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
            format!("{} of {}", matches.len(), self.saved.len())
        };
        let mut filter_changed = false;
        if ui.available_width() >= 560.0_f32 {
            ui.horizontal(|ui| {
                ui.label(design::display("Saved workspaces", 24.0_f32).color(p.text));
                ui.add_space(4.0_f32);
                library_count_pill(ui, &count_detail);
                design::action_at_right(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(272.0_f32, ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            filter_changed = design::search_field(
                                ui,
                                &mut self.library_filter,
                                "Find workspace or persona…",
                                "library-search",
                            );
                        },
                    );
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label(design::display("Saved workspaces", 24.0_f32).color(p.text));
                ui.add_space(4.0_f32);
                library_count_pill(ui, &count_detail);
            });
            ui.add_space(6.0_f32);
            filter_changed = design::search_field(
                ui,
                &mut self.library_filter,
                "Find workspace or persona…",
                "library-search",
            );
        }
        if filter_changed {
            query = self.library_filter.trim().to_lowercase();
            matches = if query.is_empty() {
                self.saved.iter().collect()
            } else {
                self.saved
                    .iter()
                    .filter(|entry| workspace_matches(entry, &query))
                    .collect()
            };
        }
        ui.add_space(8.0_f32);
        let mut selected = None;
        let mut clear_filter = false;
        let mut start_create_empty = false;
        {
            if matches.is_empty() {
                let is_reading = self.library_read.is_some();
                let saved_empty = self.saved.is_empty();
                let show_quickstart = !is_reading && saved_empty && query.is_empty();
                let empty_card = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(20, 20))
                    .shadow(p.shadow())
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let header_wide = ui.available_width() >= 520.0_f32;
                        let busy = self.busy;
                        let draw_header =
                            |ui: &mut Ui, clear_filter: &mut bool, start_create: &mut bool| {
                                if is_reading {
                                    ui.spinner();
                                } else {
                                    let icon = if !query.is_empty() {
                                        Icon::Search
                                    } else {
                                        Icon::Workspaces
                                    };
                                    theme::glyph(ui, icon, p.muted);
                                }
                                ui.add_space(6.0_f32);
                                ui.vertical(|ui| {
                                    let (headline, detail) = if is_reading {
                                        (
                                            "Reading saved workspaces…",
                                            "Scanning local studio folders on this computer.",
                                        )
                                    } else if saved_empty {
                                        (
                                            "No saved workspaces yet",
                                            "Create your first workspace in three steps, or open an existing folder.",
                                        )
                                    } else {
                                        (
                                            "No matching workspaces",
                                            "Try another workspace folder name or persona name.",
                                        )
                                    };
                                    ui.label(
                                        RichText::new(headline)
                                            .strong()
                                            .size(15.5_f32)
                                            .color(p.text),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(detail).size(13.0_f32).color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                                if !query.is_empty() {
                                    design::action_at_right(ui, |ui| {
                                        if ui.button("Clear search").clicked() {
                                            *clear_filter = true;
                                        }
                                    });
                                } else if !is_reading && saved_empty {
                                    design::action_at_right(ui, |ui| {
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::primary_btn(ui, "+ New workspace")
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            *start_create = true;
                                        }
                                    });
                                }
                            };
                        if header_wide {
                            ui.horizontal(|ui| {
                                draw_header(ui, &mut clear_filter, &mut start_create_empty)
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                draw_header(ui, &mut clear_filter, &mut start_create_empty)
                            });
                        }
                        if show_quickstart {
                            ui.add_space(16.0_f32);
                            let steps = [
                                (
                                    "01",
                                    "Seed an ensemble",
                                    "Name your author credit and give each persona starting traits and voice.",
                                    p.accent,
                                ),
                                (
                                    "02",
                                    "Connect a model",
                                    "Use a Codex account, an OpenAI API key file, or a provider config.",
                                    theme::BLUE,
                                ),
                                (
                                    "03",
                                    "Run & review work",
                                    "Pick a project folder, assign tasks, and inspect deliveries locally.",
                                    theme::GREEN,
                                ),
                            ];
                            if ui.available_width() >= 680.0_f32 {
                                let gap = ui.spacing().item_spacing.x;
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                                    ui.columns(3, |cols| {
                                        for (col, (num, title, desc, tint)) in
                                            cols.iter_mut().zip(steps)
                                        {
                                            col.spacing_mut().item_spacing.x = gap;
                                            quickstart_step_card(col, num, title, desc, tint);
                                        }
                                    });
                                });
                            } else {
                                for (idx, (num, title, desc, tint)) in
                                    steps.into_iter().enumerate()
                                {
                                    if idx > 0 {
                                        ui.add_space(8.0_f32);
                                    }
                                    quickstart_step_card(ui, num, title, desc, tint);
                                }
                            }
                        }
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    empty_card.response.rect,
                    10.0_f32,
                    None,
                    p,
                    dark,
                );
            } else {
                let columns = if ui.available_width() >= 980.0_f32 && matches.len() != 4 {
                    3
                } else if ui.available_width() >= 600.0_f32 {
                    2
                } else {
                    1
                };
                let gap = ui.spacing().item_spacing.x;
                for group in matches.chunks(columns) {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0_f32;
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
                    ui.add_space(9.0_f32);
                }
            }
        }
        if clear_filter {
            self.library_filter.clear();
        }
        if start_create_empty {
            self.create_mode = true;
            self.error = None;
            self.refresh_default_paths();
            self.ensure_codex_probed(ui.ctx());
        }
        ui.add_space(6.0_f32);
        if ui.available_width() >= 480.0_f32 {
            ui.horizontal(|ui| {
                theme::glyph(ui, Icon::Files, p.muted);
                ui.label(
                    RichText::new("Drop files anywhere to inspect them in File viewer.")
                        .size(12.0_f32)
                        .color(p.muted),
                );
                design::action_at_right(ui, |ui| {
                    if ui
                        .add_enabled(
                            !self.busy,
                            egui::Button::new(
                                RichText::new("Open by path…")
                                    .size(12.0_f32)
                                    .color(p.muted),
                            )
                            .frame(false),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.open_path = true;
                        self.open_path_focus = true;
                    }
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                theme::glyph(ui, Icon::Files, p.muted);
                ui.label(
                    RichText::new("Drop files anywhere to inspect them in File viewer.")
                        .size(12.0_f32)
                        .color(p.muted),
                );
                if ui
                    .add_enabled(
                        !self.busy,
                        egui::Button::new(
                            RichText::new("Open by path…")
                                .size(12.0_f32)
                                .color(p.muted),
                        )
                        .frame(false),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.open_path = true;
                    self.open_path_focus = true;
                }
            });
        }
        ui.add_space(6.0_f32);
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

fn library_count_pill(ui: &mut Ui, text: &str) {
    let p = theme::palette(ui);
    let galley = egui::WidgetText::from(RichText::new(text).size(12.0_f32).strong().color(p.muted))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
    let pad = egui::vec2(8.0_f32, 2.0_f32);
    let size = egui::vec2(
        galley.size().x.ceil() + pad.x * 2.0_f32,
        galley.size().y.ceil() + pad.y * 2.0_f32,
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 10, p.header);
    painter.rect_stroke(
        rect,
        10,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        p.muted,
    );
}

fn quickstart_step_card(ui: &mut Ui, number: &str, title: &str, detail: &str, tint: Color32) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let pill_fill = p
        .panel
        .lerp_to_gamma(tint, if dark { 0.18_f32 } else { 0.13_f32 });
    let tint_ink = p.ink_on(tint, pill_fill);
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(13, 11))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(66.0_f32);
            ui.horizontal(|ui| {
                let (pill, _) = ui.allocate_exact_size(egui::vec2(26.0_f32, 20.0_f32), Sense::hover());
                ui.painter().rect(
                    pill,
                    6,
                    pill_fill,
                    Stroke::new(
                        1.0_f32,
                        if dark {
                            tint.gamma_multiply(0.42_f32)
                        } else {
                            tint_ink.gamma_multiply(0.46_f32)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    number,
                    FontId::monospace(10.5_f32),
                    tint_ink,
                );
                ui.label(RichText::new(title).strong().size(13.5_f32).color(p.text));
            });
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(RichText::new(detail).size(12.0_f32).color(p.muted)).wrap(),
            );
        });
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

fn workspace_display_title(path: &std::path::Path) -> (String, bool) {
    let basename = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if basename.eq_ignore_ascii_case("state") {
        if let Some(parent_name) = path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
        {
            return (parent_name, true);
        }
    }
    (basename, false)
}

fn abbreviate_home(path: &std::path::Path) -> String {
    if let Some(home) = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
    {
        if let Ok(rel) = path.strip_prefix(&home) {
            return if rel.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", rel.display())
            };
        }
    }
    path.display().to_string()
}

fn abbreviated_parent(path: &std::path::Path) -> String {
    path.parent().map(abbreviate_home).unwrap_or_default()
}

fn fit_path_label(
    ui: &Ui,
    path: &str,
    max_width: f32,
    font_size: f32,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let measure_truncated = |text: &str| {
        egui::WidgetText::from(RichText::new(text).monospace().size(font_size).color(color))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                max_width.max(1.0_f32),
                egui::TextStyle::Body,
            )
    };
    let full = egui::WidgetText::from(RichText::new(path).monospace().size(font_size).color(color))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        );
    if full.size().x <= max_width {
        return full;
    }
    let parts: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
    if parts.len() >= 3 {
        let prefix = if path.starts_with('/') {
            format!("/{}", parts[0])
        } else {
            parts[0].to_owned()
        };
        for tail_count in (1..parts.len().saturating_sub(1)).rev() {
            let tail = parts[parts.len() - tail_count..].join("/");
            let candidate = format!("{prefix}/…/{tail}");
            let galley = egui::WidgetText::from(
                RichText::new(candidate.as_str())
                    .monospace()
                    .size(font_size)
                    .color(color),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
            if galley.size().x <= max_width {
                return galley;
            }
        }
        let tail_only = format!("…/{}", parts[parts.len() - 1]);
        return measure_truncated(&tail_only);
    }
    measure_truncated(path)
}

fn paint_inline_micro_dot(ui: &mut Ui, color: Color32, radius: f32) {
    let row_h = ui.text_style_height(&egui::TextStyle::Small).max(14.0_f32);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2((radius * 2.0_f32 + 2.0_f32).max(6.0_f32), row_h),
        Sense::hover(),
    );
    ui.painter().circle_filled(rect.center(), radius, color);
}

fn paint_spectrum_bar(
    painter: &egui::Painter,
    rect: Rect,
    hues: &[Color32],
    fallback: Color32,
    p: theme::Palette,
    dark: bool,
    active: bool,
) {
    if rect.width() <= 4.0_f32 || rect.height() <= 0.0_f32 {
        return;
    }
    let count = hues.len().min(5);
    let tone = |hue: Color32| {
        let ink = p.ink(hue);
        if active {
            ink
        } else if dark {
            hue.lerp_to_gamma(p.panel, 0.16_f32)
        } else {
            ink.lerp_to_gamma(hue, 0.38_f32)
        }
    };
    if count <= 1 {
        let hue = hues.first().copied().unwrap_or(fallback);
        painter.rect_filled(
            rect,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            },
            tone(hue),
        );
        return;
    }
    let gap = if rect.width() > 90.0_f32 {
        2.0_f32
    } else {
        1.0_f32
    };
    let total_gap = gap * (count - 1) as f32;
    let seg_w = ((rect.width() - total_gap) / count as f32).max(1.0_f32);
    for (idx, &hue) in hues.iter().take(count).enumerate() {
        let left = rect.left() + idx as f32 * (seg_w + gap);
        let right = if idx + 1 == count {
            rect.right()
        } else {
            (left + seg_w).min(rect.right())
        };
        if right <= left {
            continue;
        }
        let seg_rect =
            Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(right, rect.bottom()));
        let corners = egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: if idx == 0 { 2 } else { 1 },
            se: if idx + 1 == count { 2 } else { 1 },
        };
        painter.rect_filled(seg_rect, corners, tone(hue));
    }
}

fn paint_persona_constellation(
    painter: &egui::Painter,
    rect: Rect,
    hues: &[Color32],
    p: theme::Palette,
    dark: bool,
    active: bool,
) {
    let count = hues.len().min(5);
    if count == 0 {
        let c = rect.center();
        let ring_r = (rect.height() * 0.34_f32).clamp(6.0_f32, 10.0_f32);
        painter.circle_stroke(
            c,
            ring_r,
            Stroke::new(0.85_f32, p.border.lerp_to_gamma(p.muted, 0.30_f32)),
        );
        painter.circle_filled(c, 2.2_f32, p.muted.gamma_multiply(0.55_f32));
        return;
    }

    let lead_ink = p.ink(hues[0]);

    if count == 1 {
        let hue = hues[0];
        let orb_ink = p.ink(hue);
        let c = rect.center();
        let halo_r = (rect.height() * 0.34_f32).clamp(6.8_f32, 10.0_f32);
        let aura_fill = if dark {
            hue.gamma_multiply(if active { 0.22_f32 } else { 0.15_f32 })
        } else {
            orb_ink.gamma_multiply(if active { 0.14_f32 } else { 0.09_f32 })
        };
        let halo_stroke = p
            .border
            .lerp_to_gamma(orb_ink, if active { 0.62_f32 } else { 0.42_f32 });
        let orb_fill = if dark {
            hue.lerp_to_gamma(orb_ink, 0.35_f32)
        } else {
            orb_ink
        };
        painter.circle_filled(c, 5.4_f32, aura_fill);
        painter.circle_stroke(c, halo_r, Stroke::new(0.85_f32, halo_stroke));
        painter.circle_filled(c, 3.2_f32, orb_fill);
        return;
    }

    let stage = rect.shrink2(egui::vec2(5.5_f32, 4.5_f32));
    let at = |nx: f32, ny: f32| {
        Pos2::new(
            stage.left() + nx * stage.width(),
            stage.top() + ny * stage.height(),
        )
    };

    let (coords, primary_edges, secondary_edges): (
        &[(f32, f32)],
        &[(usize, usize)],
        &[(usize, usize)],
    ) = match count {
        2 => (
            &[(0.18_f32, 0.66_f32), (0.82_f32, 0.34_f32)],
            &[(0, 1)],
            &[],
        ),
        3 => (
            &[
                (0.12_f32, 0.74_f32),
                (0.50_f32, 0.16_f32),
                (0.88_f32, 0.70_f32),
            ],
            &[(0, 1), (1, 2)],
            &[(0, 2)],
        ),
        4 => (
            &[
                (0.08_f32, 0.70_f32),
                (0.36_f32, 0.18_f32),
                (0.66_f32, 0.78_f32),
                (0.92_f32, 0.26_f32),
            ],
            &[(0, 1), (1, 2), (2, 3)],
            &[(1, 3)],
        ),
        _ => (
            &[
                (0.05_f32, 0.66_f32),
                (0.28_f32, 0.16_f32),
                (0.51_f32, 0.76_f32),
                (0.74_f32, 0.20_f32),
                (0.95_f32, 0.68_f32),
            ],
            &[(0, 1), (1, 2), (2, 3), (3, 4)],
            &[(1, 3)],
        ),
    };

    let points: Vec<Pos2> = coords.iter().map(|&(nx, ny)| at(nx, ny)).collect();

    let chord_secondary = p
        .border
        .lerp_to_gamma(lead_ink, if active { 0.30_f32 } else { 0.20_f32 });
    for &(a, b) in secondary_edges {
        painter.line_segment([points[a], points[b]], Stroke::new(0.6_f32, chord_secondary));
    }

    let chord_primary = p
        .border
        .lerp_to_gamma(lead_ink, if active { 0.52_f32 } else { 0.35_f32 });
    for &(a, b) in primary_edges {
        painter.line_segment([points[a], points[b]], Stroke::new(0.75_f32, chord_primary));
    }

    for (pos, &hue) in points.iter().copied().zip(hues.iter().take(count)) {
        let orb_ink = p.ink(hue);
        let aura = if dark {
            hue.gamma_multiply(if active { 0.24_f32 } else { 0.17_f32 })
        } else {
            orb_ink.gamma_multiply(if active { 0.15_f32 } else { 0.10_f32 })
        };
        let core = if dark {
            hue.lerp_to_gamma(orb_ink, 0.35_f32)
        } else {
            orb_ink
        };
        painter.circle_filled(pos, 5.2_f32, aura);
        painter.circle_filled(pos, 3.0_f32, core);
    }
}

/// Paints procedural constellation art directly via `egui::Painter` using only real
/// saved personas (honest empty / small-team display, zero fabricated placeholders).
fn paint_constellation_art(
    ui: &Ui,
    rect: Rect,
    seeds: &[(String, String, Color32)],
    p: theme::Palette,
    dark: bool,
) {
    if rect.width() < 40.0_f32 || rect.height() < 40.0_f32 {
        return;
    }
    let clip = ui.painter().clip_rect().intersect(rect);
    if clip.width() <= 0.0_f32 || clip.height() <= 0.0_f32 {
        return;
    }
    let painter = ui.painter().with_clip_rect(clip);
    let corner = egui::CornerRadius::same(8);

    // 1. Recessed optical instrument plinth + soft atmospheric glows derived from real personas.
    let well_bg = if dark {
        p.plinth.lerp_to_gamma(Color32::from_rgb(18, 22, 27), 0.50_f32)
    } else {
        p.canvas.lerp_to_gamma(p.plinth, 0.45_f32)
    };
    painter.rect_filled(rect, corner, well_bg);

    let base_r = rect.height().min(rect.width() * 0.5_f32);
    if let Some(first) = seeds.first() {
        let lead_warm = first.2;
        let glow_warm_c = Pos2::new(
            rect.left() + rect.width() * 0.30_f32,
            rect.top() + rect.height() * 0.40_f32,
        );
        for (factor, alpha_dark, alpha_light) in [
            (1.30_f32, 0.042_f32, 0.028_f32),
            (0.88_f32, 0.064_f32, 0.040_f32),
            (0.52_f32, 0.082_f32, 0.052_f32),
        ] {
            let a = if dark { alpha_dark } else { alpha_light };
            painter.circle_filled(glow_warm_c, base_r * factor, lead_warm.gamma_multiply(a));
        }
        if let Some(second) = seeds.get(1) {
            let lead_cool = second.2;
            let glow_cool_c = Pos2::new(
                rect.left() + rect.width() * 0.74_f32,
                rect.top() + rect.height() * 0.60_f32,
            );
            for (factor, alpha_dark, alpha_light) in [
                (1.25_f32, 0.040_f32, 0.026_f32),
                (0.84_f32, 0.060_f32, 0.038_f32),
                (0.50_f32, 0.078_f32, 0.048_f32),
            ] {
                let a = if dark { alpha_dark } else { alpha_light };
                painter.circle_filled(glow_cool_c, base_r * factor, lead_cool.gamma_multiply(a));
            }
        }
    }

    // 2. Ultra-fine drafting micro-dot matrix.
    let pitch = 20.0_f32;
    let dot_col = if dark {
        p.hairline.gamma_multiply(0.55_f32)
    } else {
        p.muted.gamma_multiply(0.32_f32)
    };
    let mut gx = rect.left() + 12.0_f32;
    while gx < rect.right() - 8.0_f32 {
        let mut gy = rect.top() + 12.0_f32;
        while gy < rect.bottom() - 8.0_f32 {
            painter.circle_filled(Pos2::new(gx, gy), 0.75_f32, dot_col);
            gy += pitch;
        }
        gx += pitch;
    }

    // 3. Calibration rings, vernier ticks, and subtle reticle hairlines.
    let center = Pos2::new(rect.center().x, rect.center().y + 1.0_f32);
    let r_inner = (rect.height() * 0.28_f32).clamp(20.0_f32, 36.0_f32);
    let r_mid = (rect.height() * 0.54_f32).clamp(38.0_f32, 68.0_f32);
    let r_outer = (rect.width() * 0.34_f32).clamp(72.0_f32, 156.0_f32);

    let ring_col = p
        .border
        .lerp_to_gamma(p.muted, if dark { 0.20_f32 } else { 0.36_f32 });
    painter.circle_stroke(center, r_inner, Stroke::new(0.8_f32, ring_col.gamma_multiply(0.55_f32)));
    painter.circle_stroke(center, r_mid, Stroke::new(0.85_f32, ring_col.gamma_multiply(0.70_f32)));
    painter.circle_stroke(center, r_outer, Stroke::new(0.75_f32, ring_col.gamma_multiply(0.42_f32)));

    let tick_col = p.hairline.lerp_to_gamma(p.muted, 0.32_f32);
    for k in 0..24 {
        let a = (k as f32) * std::f32::consts::TAU / 24.0_f32;
        let len = if k % 6 == 0 { 6.0_f32 } else { 2.8_f32 };
        let q0 = center + egui::vec2(a.cos() * (r_mid - len), a.sin() * (r_mid - len));
        let q1 = center + egui::vec2(a.cos() * (r_mid + 1.5_f32), a.sin() * (r_mid + 1.5_f32));
        painter.line_segment([q0, q1], Stroke::new(0.75_f32, tick_col));
    }

    let reticle = Stroke::new(
        0.65_f32,
        if dark {
            p.hairline.gamma_multiply(0.60_f32)
        } else {
            p.muted.gamma_multiply(0.32_f32)
        },
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() + 14.0_f32, center.y),
            Pos2::new(rect.right() - 14.0_f32, center.y),
        ],
        reticle,
    );
    painter.line_segment(
        [
            Pos2::new(center.x, rect.top() + 8.0_f32),
            Pos2::new(center.x, rect.bottom() - 8.0_f32),
        ],
        reticle,
    );

    if seeds.is_empty() {
        // Honest empty aperture when no local personas exist yet.
        painter.circle_filled(center, 2.5_f32, p.muted.gamma_multiply(0.45_f32));
        painter.text(
            Pos2::new(center.x, rect.bottom() - 10.0_f32),
            Align2::CENTER_BOTTOM,
            "NO PERSONAS YET",
            FontId::monospace(10.5_f32),
            p.muted,
        );
    } else {
        // Sweeping honey-amber growth arc when real personas are present.
        let arc_steps = 28usize;
        let mut arc_pts = Vec::with_capacity(arc_steps + 1);
        let a0 = -2.42_f32;
        let a1 = -0.34_f32;
        for i in 0..=arc_steps {
            let t = (i as f32) / (arc_steps as f32);
            let a = a0 + (a1 - a0) * t;
            arc_pts.push(center + egui::vec2(a.cos() * r_mid, a.sin() * r_mid));
        }
        painter.add(egui::Shape::line(
            arc_pts,
            Stroke::new(
                1.35_f32,
                p.ink(p.amber)
                    .gamma_multiply(if dark { 0.65_f32 } else { 0.85_f32 }),
            ),
        ));

        // 4. Honest per-count constellation geometry for 1..=5 real personas.
        let count = seeds.len().min(5);
        let (layout, edges): (&[(f32, f32, f32)], &[(usize, usize, f32)]) = match count {
            1 => (&[(0.50_f32, 0.50_f32, 46.0_f32)], &[]),
            2 => (
                &[(0.34_f32, 0.52_f32, 42.0_f32), (0.66_f32, 0.48_f32, 40.0_f32)],
                &[(0, 1, -14.0_f32)],
            ),
            3 => (
                &[
                    (0.50_f32, 0.48_f32, 44.0_f32),
                    (0.22_f32, 0.56_f32, 34.0_f32),
                    (0.78_f32, 0.44_f32, 34.0_f32),
                ],
                &[(0, 1, -14.0_f32), (0, 2, 14.0_f32), (1, 2, -18.0_f32)],
            ),
            4 => (
                &[
                    (0.50_f32, 0.48_f32, 44.0_f32),
                    (0.20_f32, 0.36_f32, 34.0_f32),
                    (0.28_f32, 0.74_f32, 30.0_f32),
                    (0.80_f32, 0.50_f32, 34.0_f32),
                ],
                &[
                    (0, 1, -14.0_f32),
                    (0, 2, 12.0_f32),
                    (0, 3, -14.0_f32),
                    (1, 2, -10.0_f32),
                ],
            ),
            _ => (
                &[
                    (0.52_f32, 0.50_f32, 46.0_f32),
                    (0.16_f32, 0.34_f32, 34.0_f32),
                    (0.28_f32, 0.76_f32, 30.0_f32),
                    (0.84_f32, 0.30_f32, 34.0_f32),
                    (0.75_f32, 0.74_f32, 28.0_f32),
                ],
                &[
                    (0, 1, -16.0_f32),
                    (0, 2, 14.0_f32),
                    (0, 3, -14.0_f32),
                    (0, 4, 16.0_f32),
                    (1, 2, -10.0_f32),
                    (3, 4, 10.0_f32),
                    (1, 3, -20.0_f32),
                ],
            ),
        };
        let nodes: Vec<(Pos2, f32, &str, &str, Color32)> = seeds
            .iter()
            .take(count)
            .zip(layout)
            .map(|((id, label, col), &(nx, ny, raw_d))| {
                let d = (raw_d * (rect.height() / 118.0_f32).clamp(0.72_f32, 1.02_f32))
                    .clamp(22.0_f32, 46.0_f32);
                let pos = Pos2::new(
                    rect.left() + nx * rect.width(),
                    rect.top() + ny * rect.height(),
                );
                (pos, d, id.as_str(), label.as_str(), *col)
            })
            .collect();

        for &(ia, ib, bend) in edges {
            if let (Some(a), Some(b)) = (nodes.get(ia), nodes.get(ib)) {
                let mid = Pos2::new((a.0.x + b.0.x) * 0.5_f32, (a.0.y + b.0.y) * 0.5_f32 + bend);
                let chord_col = p
                    .ink(a.4.lerp_to_gamma(b.4, 0.5_f32))
                    .gamma_multiply(if dark { 0.42_f32 } else { 0.70_f32 });
                let bloom_col = chord_col.gamma_multiply(0.32_f32);
                let steps = 16usize;
                let mut pts = Vec::with_capacity(steps + 1);
                for s in 0..=steps {
                    let t = (s as f32) / (steps as f32);
                    let omt = 1.0_f32 - t;
                    let x = omt * omt * a.0.x + 2.0_f32 * omt * t * mid.x + t * t * b.0.x;
                    let y = omt * omt * a.0.y + 2.0_f32 * omt * t * mid.y + t * t * b.0.y;
                    pts.push(Pos2::new(x, y));
                }
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(3.0_f32, bloom_col)));
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(0.95_f32, chord_col)));
                if ia == 0 {
                    let pearl = pts[steps / 2];
                    painter.circle_filled(pearl, 2.0_f32, p.ink(b.4).gamma_multiply(0.75_f32));
                }
            }
        }

        // 5. Render each real persona node as an Optical Astrolabe crystal.
        for &(pos, diameter, id, label, col) in nodes.iter().rev() {
            let glow_r = diameter * 0.72_f32;
            painter.circle_filled(
                pos,
                glow_r,
                col.gamma_multiply(if dark { 0.14_f32 } else { 0.08_f32 }),
            );
            let sigil_rect = Rect::from_center_size(pos, Vec2::splat(diameter));
            let spec = seeded_crystal_spec(id, label, 0);
            design::persona_sigil(ui, sigil_rect, label, col, &spec);
        }
    }

    // 6. Corner registration brackets + crisp well frame.
    let tick_stroke = Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.ink(p.accent), 0.30_f32));
    let ins = 6.0_f32;
    let arm = 7.0_f32;
    let (l, r, t, b) = (
        rect.left() + ins,
        rect.right() - ins,
        rect.top() + ins,
        rect.bottom() - ins,
    );
    painter.line_segment([Pos2::new(l, t), Pos2::new(l + arm, t)], tick_stroke);
    painter.line_segment([Pos2::new(l, t), Pos2::new(l, t + arm)], tick_stroke);
    painter.line_segment([Pos2::new(r, t), Pos2::new(r - arm, t)], tick_stroke);
    painter.line_segment([Pos2::new(r, t), Pos2::new(r, t + arm)], tick_stroke);
    painter.line_segment([Pos2::new(l, b), Pos2::new(l + arm, b)], tick_stroke);
    painter.line_segment([Pos2::new(l, b), Pos2::new(l, b - arm)], tick_stroke);
    painter.line_segment([Pos2::new(r, b), Pos2::new(r - arm, b)], tick_stroke);
    painter.line_segment([Pos2::new(r, b), Pos2::new(r, b - arm)], tick_stroke);

    painter.rect_stroke(
        rect,
        corner,
        Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.hairline, 0.5_f32)),
        egui::StrokeKind::Inside,
    );
}

fn workspace_tile(ui: &mut Ui, entry: &SavedWorkspace) -> egui::Response {
    let root = &entry.path;
    let (r, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 176.0_f32), Sense::click());
    let enabled = ui.is_enabled();
    if !ui.is_rect_visible(r) {
        response.widget_info(|| {
            let (name, _) = workspace_display_title(root);
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                enabled,
                format!("Open {name}"),
            )
        });
        return response;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let (name, promoted_from_state) = workspace_display_title(root);
    let ui_ref: &Ui = ui;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            enabled,
            format!("Open {name}"),
        )
    });

    // Collect up to 5 persona hues for the spectrum hairline and miniature constellation.
    let persona_hues: Vec<Color32> = entry
        .people
        .iter()
        .take(5)
        .map(|(id, _)| neural::persona_color(id))
        .collect();

    // Match the workspace's lead persona color when available; otherwise use a deterministic hash accent.
    let accent = if let Some(&lead_hue) = persona_hues.first() {
        lead_hue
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
            r.translate(egui::vec2(0.0_f32, 3.0_f32)).expand(0.5_f32),
            10,
            Color32::from_black_alpha(if dark { 72 } else { 22 }),
        );
        painter.rect_filled(
            r.translate(egui::vec2(0.0_f32, 1.0_f32)),
            10,
            Color32::from_black_alpha(if dark { 42 } else { 14 }),
        );
    } else {
        painter.rect_filled(
            r.translate(egui::vec2(0.0_f32, 1.5_f32)),
            10,
            Color32::from_black_alpha(if dark { 34 } else { 11 }),
        );
    }

    let fill = if pressed {
        p.panel
            .lerp_to_gamma(accent, if dark { 0.10_f32 } else { 0.06_f32 })
    } else if active {
        if dark {
            p.panel
                .lerp_to_gamma(p.hover, 0.55_f32)
                .lerp_to_gamma(accent, 0.04_f32)
        } else {
            p.panel.lerp_to_gamma(accent, 0.028_f32)
        }
    } else {
        p.panel
    };

    let border_stroke = if response.has_focus() {
        Stroke::new(1.5_f32, p.accent)
    } else if active {
        Stroke::new(
            1.5_f32,
            accent_ink.lerp_to_gamma(accent, if dark { 0.25_f32 } else { 0.15_f32 }),
        )
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    painter.rect_filled(r, 10, fill);

    // Subtle atmospheric interior top wash clipped cleanly inside the card's rounded top corners.
    if r.width() > 24.0_f32 && r.height() > 30.0_f32 {
        let wash_bands: [(f32, f32, f32); 3] = [
            (26.0_f32, 0.032_f32, 0.018_f32),
            (18.0_f32, 0.066_f32, 0.038_f32),
            (10.0_f32, 0.100_f32, 0.060_f32),
        ];
        let boost = if active { 1.22_f32 } else { 1.0_f32 };
        for (h, dark_t, light_t) in wash_bands {
            let band_rect = Rect::from_min_max(
                Pos2::new(r.left() + 1.0_f32, r.top() + 1.0_f32),
                Pos2::new(r.right() - 1.0_f32, r.top() + 1.0_f32 + h),
            );
            let tint = fill.lerp_to_gamma(accent, (if dark { dark_t } else { light_t }) * boost);
            painter.rect_filled(
                band_rect,
                egui::CornerRadius {
                    nw: 9,
                    ne: 9,
                    sw: 0,
                    se: 0,
                },
                tint,
            );
        }
    }

    // Multi-persona top spectrum hairline nestled cleanly between the top rounded corners.
    if r.width() > 28.0_f32 {
        let hairline_h = if active { 3.0_f32 } else { 2.5_f32 };
        let hairline_rect = Rect::from_min_max(
            Pos2::new(r.left() + 10.0_f32, r.top() + 1.0_f32),
            Pos2::new(r.right() - 10.0_f32, r.top() + 1.0_f32 + hairline_h),
        );
        paint_spectrum_bar(painter, hairline_rect, &persona_hues, accent, p, dark, active);
    }

    painter.rect_stroke(r, 10, border_stroke, egui::StrokeKind::Inside);

    let pad_x = 16.0_f32;
    let inner_left = r.left() + pad_x;
    let inner_right = r.right() - pad_x;
    let inner_w = (inner_right - inner_left).max(1.0_f32);

    // Row 1: Accent stamp + kind/recency metadata + miniature persona constellation + open chip.
    let stamp = Rect::from_min_size(
        Pos2::new(inner_left, r.top() + 12.0_f32),
        Vec2::splat(30.0_f32),
    );
    let stamp_fill = p
        .panel
        .lerp_to_gamma(accent, if dark { 0.22_f32 } else { 0.13_f32 });
    let stamp_ink = p.ink_on(accent, stamp_fill);
    let stamp_stroke = Stroke::new(
        1.0_f32,
        if dark {
            accent.gamma_multiply(0.36_f32)
        } else {
            stamp_ink.gamma_multiply(0.46_f32)
        },
    );
    painter.rect(stamp, 8, stamp_fill, stamp_stroke, egui::StrokeKind::Inside);
    theme::paint_icon(
        painter,
        stamp.shrink(7.0_f32),
        if entry.editable {
            Icon::Folder
        } else {
            Icon::Sessions
        },
        stamp_ink,
    );

    let open_chip = Rect::from_center_size(
        Pos2::new(inner_right - 12.0_f32, stamp.center().y),
        Vec2::splat(24.0_f32),
    );
    let open_chip_fill = if active {
        p.panel
            .lerp_to_gamma(accent, if dark { 0.22_f32 } else { 0.13_f32 })
    } else {
        p.panel.lerp_to_gamma(p.header, 0.65_f32)
    };
    let open_arrow_ink = if active {
        p.ink_on(accent, open_chip_fill)
    } else {
        p.muted
    };
    let open_chip_stroke = if active {
        if dark {
            accent.gamma_multiply(0.45_f32)
        } else {
            open_arrow_ink.gamma_multiply(0.46_f32)
        }
    } else {
        p.panel.lerp_to_gamma(p.border, 0.75_f32)
    };
    painter.rect(
        open_chip,
        7,
        open_chip_fill,
        Stroke::new(1.0_f32, open_chip_stroke),
        egui::StrokeKind::Inside,
    );
    let arrow_pos = Pos2::new(
        open_chip.center().x + if active { 1.0_f32 } else { 0.0_f32 },
        open_chip.center().y + if active { -1.0_f32 } else { 0.0_f32 },
    );
    painter.text(
        arrow_pos,
        Align2::CENTER_CENTER,
        "↗",
        FontId::proportional(14.0_f32),
        open_arrow_ink,
    );

    let show_constellation = !persona_hues.is_empty() && inner_w >= 200.0_f32;
    let meta_right = if show_constellation {
        let constellation_rect = Rect::from_center_size(
            Pos2::new(open_chip.left() - 8.0_f32 - 23.0_f32, stamp.center().y),
            egui::vec2(46.0_f32, 24.0_f32),
        );
        paint_persona_constellation(painter, constellation_rect, &persona_hues, p, dark, active);
        constellation_rect.left() - 8.0_f32
    } else {
        open_chip.left() - 8.0_f32
    };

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
            width.max(1.0_f32),
            egui::TextStyle::Body,
        )
    };

    let meta_x = stamp.right() + 10.0_f32;
    let meta_w = (meta_right - meta_x).max(1.0_f32);
    let kind_galley = galley(
        RichText::new(kind).size(12.0_f32).strong().color(p.text),
        meta_w,
    );
    let recent_galley = galley(
        RichText::new(recent.as_str()).size(11.5_f32).color(p.muted),
        meta_w,
    );
    painter.galley(
        Pos2::new(meta_x, stamp.top() + 1.0_f32),
        kind_galley,
        p.text,
    );
    painter.galley(
        Pos2::new(meta_x, stamp.bottom() - recent_galley.size().y - 1.0_f32),
        recent_galley,
        p.muted,
    );

    let divider_y = r.bottom() - 37.0_f32;

    // Row 2: Editorial serif workspace title (single-line truncated and clipped cleanly).
    let title_y = r.top() + 48.0_f32;
    let title_galley = galley(design::display(name.as_str(), 21.5_f32).color(p.text), inner_w);
    let title_h = title_galley.size().y;
    let title_clip = painter.with_clip_rect(painter.clip_rect().intersect(Rect::from_min_max(
        Pos2::new(inner_left, title_y - 2.0_f32),
        Pos2::new(inner_right, (title_y + title_h + 4.0_f32).min(divider_y)),
    )));
    title_clip.galley(Pos2::new(inner_left, title_y), title_galley, p.text);

    // Row 3: Smart middle-elided directory path hint.
    let path_y = title_y + title_h + 1.5_f32;
    let mut path_bottom = path_y + 13.0_f32;
    let path_hint = if promoted_from_state {
        abbreviate_home(root)
    } else {
        abbreviated_parent(root)
    };
    if !path_hint.is_empty() {
        let path_galley = fit_path_label(ui_ref, &path_hint, inner_w, 11.0_f32, p.muted);
        path_bottom = path_y + path_galley.size().y;
        painter.galley(Pos2::new(inner_left, path_y), path_galley, p.muted);
    }

    // Row 4: Crisp live telemetry badges (Personas · Works · Deliveries).
    let badge_h = 19.0_f32;
    let min_cy = path_bottom + badge_h * 0.5_f32 + 4.0_f32;
    let max_cy = divider_y - badge_h * 0.5_f32 - 5.0_f32;
    let telemetry_cy = ((path_bottom + divider_y) * 0.5_f32)
        .max(min_cy)
        .min(max_cy);
    let muted_dot = p.border.lerp_to_gamma(p.muted, 0.55_f32);
    let mut badges: Vec<(Option<usize>, &'static str, Color32, bool)> = Vec::with_capacity(3);
    if entry.editable {
        let p_n = entry.people.len();
        badges.push((
            Some(p_n),
            if p_n == 1 { "Persona" } else { "Personas" },
            accent,
            p_n > 0,
        ));
        let w_n = entry.tasks;
        badges.push((
            Some(w_n),
            if w_n == 1 { "Work" } else { "Works" },
            theme::BLUE,
            w_n > 0,
        ));
        let d_n = entry.deliveries;
        badges.push((
            Some(d_n),
            if d_n == 1 { "Delivery" } else { "Deliveries" },
            theme::GREEN,
            d_n > 0,
        ));
    } else {
        badges.push((None, "Read-only", accent, true));
        badges.push((None, "Session archive", p.muted, false));
    }

    let badge_pad_x = 6.0_f32;
    let dot_r = 2.4_f32;
    let dot_gap = 4.5_f32;
    let mut tx = inner_left;
    for (count, label, hue, is_active) in badges {
        let b_fill = if is_active {
            p.panel
                .lerp_to_gamma(hue, if dark { 0.14_f32 } else { 0.085_f32 })
        } else {
            p.field.lerp_to_gamma(p.panel, 0.35_f32)
        };
        let badge_ink = if is_active {
            p.ink_on(hue, b_fill)
        } else {
            p.muted
        };
        let num_galley = count.map(|n| {
            let num_col = if is_active { badge_ink } else { p.muted };
            let mut rt = RichText::new(n.to_string())
                .monospace()
                .size(10.5_f32)
                .color(num_col);
            if is_active {
                rt = rt.strong();
            }
            egui::WidgetText::from(rt).into_galley(
                ui_ref,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            )
        });
        let lbl_col = if is_active {
            if count.is_some() {
                p.text
                    .lerp_to_gamma(badge_ink, if dark { 0.24_f32 } else { 0.16_f32 })
            } else {
                badge_ink
            }
        } else {
            p.muted
        };
        let lbl_galley = egui::WidgetText::from(RichText::new(label).size(10.5_f32).color(lbl_col))
            .into_galley(
                ui_ref,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
        let num_span = num_galley
            .as_ref()
            .map_or(0.0_f32, |g| g.size().x + 3.0_f32);
        let badge_w =
            badge_pad_x * 2.0_f32 + dot_r * 2.0_f32 + dot_gap + num_span + lbl_galley.size().x;
        if tx > inner_left && tx + badge_w > inner_right {
            break;
        }
        if badge_w > inner_w {
            break;
        }
        let b_rect = Rect::from_min_size(
            Pos2::new(tx, telemetry_cy - badge_h * 0.5_f32),
            egui::vec2(badge_w, badge_h),
        );
        let b_border = if is_active {
            if dark {
                hue.gamma_multiply(0.38_f32)
            } else {
                badge_ink.gamma_multiply(0.46_f32)
            }
        } else {
            p.border.gamma_multiply(0.85_f32)
        };
        painter.rect(
            b_rect,
            5,
            b_fill,
            Stroke::new(if is_active { 0.85_f32 } else { 0.75_f32 }, b_border),
            egui::StrokeKind::Inside,
        );
        let dot_c = Pos2::new(b_rect.left() + badge_pad_x + dot_r, telemetry_cy);
        if is_active {
            painter.circle_filled(dot_c, dot_r, badge_ink);
        } else {
            painter.circle_stroke(dot_c, dot_r - 0.3_f32, Stroke::new(1.0_f32, muted_dot));
        }
        let mut cx = b_rect.left() + badge_pad_x + dot_r * 2.0_f32 + dot_gap;
        if let Some(ng) = num_galley {
            let nw = ng.size().x;
            let nh = ng.size().y;
            let num_col = if is_active { badge_ink } else { p.muted };
            painter.galley(Pos2::new(cx, telemetry_cy - nh * 0.5_f32), ng, num_col);
            cx += nw + 3.0_f32;
        }
        let lh = lbl_galley.size().y;
        painter.galley(Pos2::new(cx, telemetry_cy - lh * 0.5_f32), lbl_galley, lbl_col);
        tx += badge_w + 5.5_f32;
    }

    // Divider above footer persona roster.
    if r.width() > pad_x * 2.0_f32 {
        painter.hline(
            r.shrink2(egui::vec2(pad_x, 0.0_f32)).x_range(),
            divider_y,
            Stroke::new(1.0_f32, p.panel.lerp_to_gamma(p.border, 0.65_f32)),
        );
    }

    // Row 5: Footer persona roster chips with fair dynamic widths and zero premature truncation.
    let chip_cy = r.bottom() - 18.5_f32;
    let chip_h = 23.0_f32;
    if entry.people.is_empty() {
        let empty_label = if entry.editable {
            "Ready for personas"
        } else {
            "Historical session record"
        };
        let empty_galley = galley(
            RichText::new(empty_label).size(12.0_f32).color(p.muted),
            inner_w,
        );
        painter.galley(
            Pos2::new(inner_left, chip_cy - empty_galley.size().y * 0.5_f32),
            empty_galley,
            p.muted,
        );
    } else {
        let mut x = inner_left;
        let max_right = inner_right;
        let total = entry.people.len();
        let mut shown = 0usize;
        for (idx, (id, label)) in entry.people.iter().enumerate() {
            let remaining_after = total.saturating_sub(idx + 1);
            let overflow_reserve = if remaining_after > 0 {
                44.0_f32
            } else {
                0.0_f32
            };
            let avail_for_chip = max_right - x - overflow_reserve;
            if shown > 0 && avail_for_chip < 66.0_f32 {
                break;
            }
            let color = neural::persona_color(id);
            let chip_fill = p
                .panel
                .lerp_to_gamma(color, if dark { 0.17_f32 } else { 0.10_f32 });
            let chip_ink = p.ink_on(color, chip_fill);
            let max_text_w = if remaining_after == 0 {
                (avail_for_chip - 34.0_f32).max(1.0_f32)
            } else if shown == 0 {
                let fair_cap = ((inner_w - 50.0_f32) * 0.52_f32).clamp(96.0_f32, 168.0_f32);
                (avail_for_chip - 34.0_f32).clamp(1.0_f32, fair_cap)
            } else {
                let fair_cap = ((inner_w - 50.0_f32) * 0.44_f32).clamp(84.0_f32, 140.0_f32);
                (avail_for_chip - 34.0_f32).clamp(1.0_f32, fair_cap)
            };
            let label_galley = galley(
                RichText::new(label.as_str()).size(12.0_f32).color(chip_ink),
                max_text_w,
            );
            let chip_w = (34.0_f32 + label_galley.size().x).min((max_right - x).max(1.0_f32));
            if shown > 0 && x + chip_w + overflow_reserve > max_right {
                break;
            }
            let chip_rect = Rect::from_min_size(
                Pos2::new(x, chip_cy - chip_h * 0.5_f32),
                egui::vec2(chip_w, chip_h),
            );
            let chip_border = if dark {
                color.gamma_multiply(0.36_f32)
            } else {
                chip_ink.gamma_multiply(0.46_f32)
            };
            painter.rect(
                chip_rect,
                7,
                chip_fill,
                Stroke::new(1.0_f32, chip_border),
                egui::StrokeKind::Inside,
            );
            let mark = Rect::from_center_size(
                Pos2::new(chip_rect.left() + 12.5_f32, chip_cy),
                Vec2::splat(17.0_f32),
            );
            let chip_spec = seeded_crystal_spec(id, label, 1);
            design::persona_sigil(ui_ref, mark, label, color, &chip_spec);
            let chip_clip = painter.with_clip_rect(
                painter
                    .clip_rect()
                    .intersect(chip_rect.shrink2(egui::vec2(2.0_f32, 0.0_f32))),
            );
            chip_clip.galley(
                Pos2::new(
                    chip_rect.left() + 26.0_f32,
                    chip_cy - label_galley.size().y * 0.5_f32,
                ),
                label_galley,
                chip_ink,
            );
            x = chip_rect.right() + 6.0_f32;
            shown += 1;
        }
        let hidden = total.saturating_sub(shown);
        if hidden > 0 && max_right - x >= 26.0_f32 {
            let more_text = format!("+{hidden}");
            let more_galley = galley(
                RichText::new(more_text.as_str())
                    .size(11.5_f32)
                    .strong()
                    .color(p.muted),
                (max_right - x - 10.0_f32).max(1.0_f32),
            );
            let more_w = (more_galley.size().x + 14.0_f32).min(max_right - x);
            let more_rect = Rect::from_min_size(
                Pos2::new(x, chip_cy - chip_h * 0.5_f32),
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
                    more_rect.center().x - more_galley.size().x * 0.5_f32,
                    more_rect.center().y - more_galley.size().y * 0.5_f32,
                ),
                more_galley,
                p.muted,
            );
        }
    }

    response
        .on_hover_ui(|ui| {
            let tip_p = theme::palette(ui);
            ui.set_max_width(390.0_f32);
            ui.spacing_mut().item_spacing.y = 5.0_f32;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(name.as_str())
                        .strong()
                        .size(14.5_f32)
                        .color(tip_p.text),
                );
                ui.label(
                    RichText::new(format!("·  {kind}"))
                        .size(12.0_f32)
                        .color(tip_p.muted),
                );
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
                                .size(11.5_f32)
                                .color(tip_p.text),
                        )
                        .wrap(),
                    );
                });
            if entry.editable {
                ui.label(
                    RichText::new(format!(
                        "{} {}  ·  {} {}  ·  {} {}",
                        entry.people.len(),
                        if entry.people.len() == 1 {
                            "persona"
                        } else {
                            "personas"
                        },
                        entry.tasks,
                        if entry.tasks == 1 {
                            "work"
                        } else {
                            "works"
                        },
                        entry.deliveries,
                        if entry.deliveries == 1 {
                            "delivery"
                        } else {
                            "deliveries"
                        },
                    ))
                    .size(12.0_f32)
                    .color(tip_p.muted),
                );
            }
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
                        .size(12.5_f32)
                        .color(tip_p.text),
                    )
                    .wrap(),
                );
            }
            ui.label(
                RichText::new(recent.as_str())
                    .size(11.5_f32)
                    .color(tip_p.muted),
            );
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Stylized 16px Persona Studio amber compass-star/diamond monogram matching Stage.
fn paint_studio_monogram(ui: &mut Ui, p: theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let r = 7.2_f32;
    let w = 2.4_f32;
    let star_fill = p.amber;
    let halo_pts = vec![
        Pos2::new(c.x, c.y - r),
        Pos2::new(c.x + r, c.y),
        Pos2::new(c.x, c.y + r),
        Pos2::new(c.x - r, c.y),
    ];
    painter.add(egui::Shape::closed_line(
        halo_pts,
        Stroke::new(0.8_f32, star_fill.gamma_multiply(0.32_f32)),
    ));
    let vert = vec![
        Pos2::new(c.x, c.y - r),
        Pos2::new(c.x + w, c.y),
        Pos2::new(c.x, c.y + r),
        Pos2::new(c.x - w, c.y),
    ];
    let horiz = vec![
        Pos2::new(c.x + r, c.y),
        Pos2::new(c.x, c.y + w),
        Pos2::new(c.x - r, c.y),
        Pos2::new(c.x, c.y - w),
    ];
    painter.add(egui::Shape::convex_polygon(vert, star_fill, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(horiz, star_fill, Stroke::NONE));
    painter.circle_filled(c, 1.4_f32, p.panel);
}

fn top_bar_divider(ui: &mut Ui, p: theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(6.0_f32, 18.0_f32), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top()),
            Pos2::new(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0_f32, p.hairline),
    );
}

fn top_bar_button_stroke(p: theme::Palette, dark: bool) -> Stroke {
    if dark {
        Stroke::new(0.8_f32, p.border)
    } else {
        Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.25_f32))
    }
}

fn top_bar_action(label: &str, p: theme::Palette, dark: bool) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5_f32).color(p.text))
        .fill(p.field)
        .stroke(top_bar_button_stroke(p, dark))
        .corner_radius(7)
        .min_size(egui::vec2(0.0_f32, 24.0_f32))
        .wrap_mode(egui::TextWrapMode::Extend)
}
