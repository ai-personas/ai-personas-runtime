use super::*;

#[derive(Default)]
pub(super) struct Form {
    archive: String,
    destination: String,
    select_project: bool,
    project: String,
}

impl Form {
    fn destination(&self) -> Option<PathBuf> {
        let parent = self.destination.trim();
        let archive = std::path::Path::new(self.archive.trim());
        Some(PathBuf::from(parent).join(format!(
            "{}-restored",
            archive.file_stem().filter(|_| !parent.is_empty())?.to_string_lossy()
        )))
    }
}

fn location(ui: &mut egui::Ui, title: &str, path: &mut String, folder: bool) -> bool {
    let p = theme::palette(ui);
    let label = ui.label(RichText::new(title).size(12.5_f32).strong().color(p.text));
    ui.add_space(2.0_f32);
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let mut picked = false;
        if ui
            .button("Browse…")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            let picker = rfd::FileDialog::new().set_title(title);
            if let Some(chosen) = if folder { picker.pick_folder() } else { picker.pick_file() } {
                *path = chosen.display().to_string();
                picked = true;
            }
        }
        let size = egui::vec2(ui.available_width().max(1.0_f32), ui.spacing().interact_size.y);
        ui.add_sized(
            size,
            egui::TextEdit::singleline(path)
                .margin(egui::Margin::symmetric(8, 4))
                .hint_text(if folder {
                    "Choose destination folder…"
                } else {
                    "Choose workspace archive…"
                }),
        )
        .labelled_by(label.id)
        .changed()
            || picked
    })
    .inner
}

impl App {
    pub(super) fn show_restore_desk(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.restore_desk.take() else {
            return;
        };
        let mut open = true;
        let mut submit = false;
        let dark = ctx.style().visuals.dark_mode;
        let pal = theme::Palette::new(dark);
        let accent_ink = pal.ink(pal.accent);
        let teal = Color32::from_rgb(76, 174, 152);
        let teal_ink = pal.ink(teal);
        let width = (ctx.content_rect().width() - 60.0_f32).clamp(260.0_f32, 550.0_f32);
        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(egui::Stroke::new(
                1.0_f32,
                pal.border.lerp_to_gamma(pal.muted, 0.25_f32),
            ))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(12))
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if dark { 140 } else { 48 }),
            });

        egui::Window::new("Restore workspace")
            .id(egui::Id::new("restore-workspace"))
            .title_bar(false)
            .frame(modal_frame)
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .resizable(false)
            .min_width(1.0_f32)
            .max_width(width)
            .default_width(width)
            .show(ctx, |ui| {
                ui.set_width(width);
                let p = theme::palette(ui);

                // Header strip
                let header_resp = egui::Frame::new()
                    .fill(p.header)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(15.0_f32).strong().color(p.text),
                                        )
                                        .small()
                                        .min_size(egui::vec2(24.0_f32, 22.0_f32)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Close restore dialog")
                                    .clicked()
                                {
                                    open = false;
                                }
                                ui.with_layout(
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                                        theme::glyph(ui, theme::Icon::Refresh, accent_ink);
                                        let badge_fill = p.panel.lerp_to_gamma(
                                            p.accent,
                                            if dark { 0.20_f32 } else { 0.12_f32 },
                                        );
                                        let badge_ink = p.ink_on(p.accent, badge_fill);
                                        egui::Frame::new()
                                            .fill(badge_fill)
                                            .stroke(egui::Stroke::new(
                                                0.85_f32,
                                                badge_ink.gamma_multiply(if dark {
                                                    0.45_f32
                                                } else {
                                                    0.30_f32
                                                }),
                                            ))
                                            .corner_radius(4)
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new("ARCHIVE RESTORE")
                                                        .monospace()
                                                        .size(10.5_f32)
                                                        .strong()
                                                        .color(badge_ink),
                                                );
                                            });
                                        ui.label(
                                            RichText::new("Local Studio")
                                                .size(12.0_f32)
                                                .color(p.muted),
                                        );
                                    },
                                );
                            });
                        });
                    })
                    .response;

                // Subtle copper-to-teal accent hairline along the top of the header strip
                let hr = header_resp.rect;
                if hr.width() > 36.0_f32 {
                    let mid_x = hr.left() + hr.width() * 0.45_f32;
                    let y = hr.top() + 1.0_f32;
                    ui.painter().line_segment(
                        [egui::pos2(hr.left() + 8.0_f32, y), egui::pos2(mid_x, y)],
                        egui::Stroke::new(
                            1.75_f32,
                            accent_ink.gamma_multiply(if dark { 0.80_f32 } else { 0.68_f32 }),
                        ),
                    );
                    ui.painter().line_segment(
                        [egui::pos2(mid_x, y), egui::pos2(hr.right() - 8.0_f32, y)],
                        egui::Stroke::new(
                            1.75_f32,
                            teal_ink.gamma_multiply(if dark { 0.68_f32 } else { 0.58_f32 }),
                        ),
                    );
                }

                ui.add_space(8.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("restore-locations")
                    .max_height((ctx.content_rect().height() - 210.0_f32).max(120.0_f32))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(design::display("Restore a workspace", 26.0_f32).color(p.text));
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Bring saved personas, decision records, and issued work into a fresh local workspace.",
                                )
                                .size(13.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.0_f32);

                        // Section 01: Archive & destination parent
                        let mut edited = false;
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(egui::Stroke::new(1.0_f32, p.border))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(design::caption(
                                    "01  /  Archive & destination",
                                    accent_ink,
                                ));
                                ui.add_space(5.0_f32);
                                edited |= location(
                                    ui,
                                    "Workspace archive",
                                    &mut form.archive,
                                    false,
                                );
                                ui.add_space(6.0_f32);
                                edited |= location(
                                    ui,
                                    "Destination parent folder",
                                    &mut form.destination,
                                    true,
                                );
                            });

                        ui.add_space(8.0_f32);

                        // Section 02: Project workspace binding
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(egui::Stroke::new(1.0_f32, p.border))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(design::caption(
                                    "02  /  Project files for future work",
                                    teal_ink,
                                ));
                                ui.add_space(4.0_f32);
                                edited |= ui
                                    .radio_value(
                                        &mut form.select_project,
                                        false,
                                        "Use the folder saved in the archive",
                                    )
                                    .changed();
                                edited |= ui
                                    .radio_value(
                                        &mut form.select_project,
                                        true,
                                        "Use a different project folder",
                                    )
                                    .changed();
                                if form.select_project {
                                    ui.add_space(5.0_f32);
                                    edited |= location(
                                        ui,
                                        "Project folder for this copy",
                                        &mut form.project,
                                        true,
                                    );
                                    ui.add_space(3.0_f32);
                                    ui.label(
                                        RichText::new(
                                            "Choose an existing folder. External project files are not copied during restore.",
                                        )
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                }
                            });

                        if edited {
                            self.error = None;
                        }

                        if let Some(path) = form.destination() {
                            ui.add_space(8.0_f32);
                            let green_fill = p.panel.lerp_to_gamma(
                                theme::GREEN,
                                if dark { 0.14_f32 } else { 0.08_f32 },
                            );
                            let green_ink = p.ink_on(theme::GREEN, green_fill);
                            egui::Frame::new()
                                .fill(green_fill)
                                .stroke(egui::Stroke::new(
                                    0.85_f32,
                                    green_ink.gamma_multiply(if dark { 0.42_f32 } else { 0.30_f32 }),
                                ))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new("RESTORE TARGET")
                                            .monospace()
                                            .size(10.5_f32)
                                            .strong()
                                            .color(green_ink),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(path.display().to_string())
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                });
                        }
                        if let Some(error) = &self.error {
                            ui.add_space(8.0_f32);
                            let err_hue = Color32::from_rgb(237, 133, 130);
                            let err_fill = p.panel.lerp_to_gamma(
                                err_hue,
                                if dark { 0.16_f32 } else { 0.10_f32 },
                            );
                            let err_ink = p.ink_on(err_hue, err_fill);
                            egui::Frame::new()
                                .fill(err_fill)
                                .stroke(egui::Stroke::new(
                                    0.85_f32,
                                    err_ink.gamma_multiply(0.45_f32),
                                ))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error).size(12.0_f32).color(err_ink),
                                        )
                                        .wrap(),
                                    );
                                });
                        }
                        ui.add_space(4.0_f32);
                    });

                ui.add_space(6.0_f32);
                ui.separator();
                ui.add_space(6.0_f32);
                let ready = form.destination().is_some()
                    && (!form.select_project || !form.project.trim().is_empty());
                let status_hue = if ready { theme::GREEN } else { p.accent };
                let status_fill = p.panel.lerp_to_gamma(
                    status_hue,
                    if dark { 0.18_f32 } else { 0.11_f32 },
                );
                let status_ink = p.ink_on(status_hue, status_fill);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        if ui
                            .add_enabled(!self.busy && ready, theme::primary("Restore and open"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            submit = true;
                        }
                        if ui
                            .add_enabled(!self.busy, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            open = false;
                        }
                        if self.busy {
                            ui.spinner();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            egui::Frame::new()
                                .fill(status_fill)
                                .stroke(egui::Stroke::new(
                                    0.85_f32,
                                    status_ink.gamma_multiply(if dark { 0.42_f32 } else { 0.30_f32 }),
                                ))
                                .corner_radius(4)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(if ready { "READY" } else { "SETUP" })
                                            .monospace()
                                            .size(10.5_f32)
                                            .strong()
                                            .color(status_ink),
                                    );
                                });
                        });
                    });
                });
            });
        if !self.busy
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            open = false;
        }
        if submit {
            let archive = journal::expand(&PathBuf::from(form.archive.trim()));
            let Some(destination) = form.destination() else { return };
            let root = journal::expand(&destination);
            let project = form.select_project.then(|| journal::expand(&PathBuf::from(form.project.trim())));
            self.restore_desk = Some(form);
            self.restore(ctx, archive, root, project);
        } else if open {
            self.restore_desk = Some(form);
        }
    }
}
