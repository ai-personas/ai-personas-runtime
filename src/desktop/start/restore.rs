use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RestoreField {
    Archive,
    Destination,
    Project,
}

#[derive(Default)]
struct VerifyCache {
    archive_key: String,
    dest_key: String,
    archive_found: bool,
    archive_bytes: Option<u64>,
    dest_exists: bool,
}

#[derive(Default)]
pub(super) struct Form {
    archive: String,
    destination: String,
    select_project: bool,
    project: String,
    picker: Option<(RestoreField, mpsc::Receiver<Option<PathBuf>>)>,
    verify: VerifyCache,
}

impl Form {
    fn destination(&self) -> Option<PathBuf> {
        let parent = self.destination.trim();
        let archive = std::path::Path::new(self.archive.trim());
        Some(PathBuf::from(parent).join(format!(
            "{}-restored",
            archive
                .file_stem()
                .filter(|_| !parent.is_empty())?
                .to_string_lossy()
        )))
    }

    fn drain_picker(&mut self) -> bool {
        let Some((field, rx)) = &self.picker else {
            return false;
        };
        match rx.try_recv() {
            Ok(chosen) => {
                let field = *field;
                self.picker = None;
                if let Some(path) = chosen {
                    let s = path.display().to_string();
                    match field {
                        RestoreField::Archive => self.archive = s,
                        RestoreField::Destination => self.destination = s,
                        RestoreField::Project => self.project = s,
                    }
                    return true;
                }
                false
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.picker = None;
                false
            }
            Err(mpsc::TryRecvError::Empty) => false,
        }
    }

    fn refresh_verify_cache(&mut self) {
        let archive_trimmed = self.archive.trim();
        let dest_path = self.destination();
        let dest_str = dest_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        if self.verify.archive_key == archive_trimmed && self.verify.dest_key == dest_str {
            return;
        }
        self.verify.archive_key = archive_trimmed.to_owned();
        self.verify.dest_key = dest_str;
        if archive_trimmed.is_empty() {
            self.verify.archive_found = false;
            self.verify.archive_bytes = None;
        } else {
            let expanded = journal::expand(&PathBuf::from(archive_trimmed));
            match std::fs::metadata(&expanded) {
                Ok(meta) if meta.is_file() => {
                    self.verify.archive_found = true;
                    self.verify.archive_bytes = Some(meta.len());
                }
                _ => {
                    self.verify.archive_found = false;
                    self.verify.archive_bytes = None;
                }
            }
        }
        self.verify.dest_exists = dest_path
            .as_ref()
            .is_some_and(|p| journal::expand(p).exists());
    }
}

fn format_archive_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn location(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    title: &str,
    path: &mut String,
    folder: bool,
    field: RestoreField,
    picker_slot: &mut Option<(RestoreField, mpsc::Receiver<Option<PathBuf>>)>,
) -> bool {
    let p = theme::palette(ui);
    let picking_this = picker_slot
        .as_ref()
        .is_some_and(|(active, _)| *active == field);
    let label = ui.label(RichText::new(title).size(12.5_f32).strong().color(p.text));
    ui.add_space(2.0_f32);
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .add_enabled(
                picker_slot.is_none(),
                egui::Button::new(if picking_this { "Choosing…" } else { "Browse…" }),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *picker_slot = Some((
                field,
                spawn_file_picker(ctx, title.to_owned(), folder),
            ));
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
    })
    .inner
}

impl App {
    pub(super) fn show_restore_desk(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.restore_desk.take() else {
            return;
        };
        if form.drain_picker() {
            self.error = None;
        }
        form.refresh_verify_cache();
        let mut open = true;
        let mut submit = false;
        let dark = ctx.style().visuals.dark_mode;
        let pal = theme::Palette::new(dark);
        let accent_ink = pal.ink(pal.accent);
        let teal_ink = pal.ink(pal.teal);
        let scrim_id = egui::Id::new("restore-workspace-scrim");
        let win_id = egui::Id::new("restore-workspace");
        let _scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );

        let viewport = ctx.content_rect().shrink(14.0_f32);
        let width = (viewport.width() - 16.0_f32)
            .min(550.0_f32)
            .max(220.0_f32)
            .min(viewport.width().max(1.0_f32));
        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(egui::Stroke::new(
                1.0_f32,
                pal.border.lerp_to_gamma(pal.muted, 0.25_f32),
            ))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(14))
            .shadow(pal.elevated_shadow());

        let mut missing: Vec<&str> = Vec::new();
        if form.archive.trim().is_empty() {
            missing.push("workspace archive");
        } else if !form.verify.archive_found {
            missing.push("existing archive file");
        }
        if form.destination.trim().is_empty() {
            missing.push("destination parent folder");
        } else if form.destination().is_none() {
            missing.push("valid archive filename");
        } else if form.verify.dest_exists {
            missing.push("unused destination folder");
        }
        if form.select_project && form.project.trim().is_empty() {
            missing.push("project folder");
        }
        let ready = missing.is_empty();
        if !self.busy
            && ready
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter))
        {
            submit = true;
        }

        let win_resp = egui::Window::new("Restore workspace")
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .frame(modal_frame)
            .collapsible(false)
            .constrain_to(viewport)
            .max_size(viewport.size())
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .resizable(false)
            .min_width(1.0_f32)
            .max_width(width)
            .default_width(width)
            .show(ctx, |ui| {
                ui.set_width(width);
                let p = theme::palette(ui);

                // Single unified Studio modal header
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        if theme::icon_button(ui, theme::Icon::Close, "Close restore dialog")
                            .clicked()
                        {
                            open = false;
                        }
                        if width >= 360.0_f32 {
                            design::pill_tag(ui, "ARCHIVE RESTORE", p.accent, true, false);
                        }
                        ui.with_layout(
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                theme::glyph(ui, theme::Icon::Refresh, accent_ink);
                                ui.add(
                                    egui::Label::new(
                                        design::safe_display(
                                            "Restore a workspace",
                                            23.0_f32,
                                            p.text,
                                        ),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                    });
                });
                ui.add_space(2.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Bring saved personas, decision records, and issued work into a fresh local workspace.",
                        )
                        .size(12.5_f32)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(8.0_f32);

                let error_reserve = if self.error.is_some() { 64.0_f32 } else { 0.0_f32 };
                let footer_reserve = 56.0_f32 + error_reserve;
                let header_used = (ui.cursor().top() - ui.min_rect().top()).max(60.0_f32);
                let dynamic_scroll_h =
                    (viewport.height() - header_used - footer_reserve - 28.0_f32).max(96.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("restore-locations")
                    .max_height(dynamic_scroll_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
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
                                    ctx,
                                    "Workspace archive",
                                    &mut form.archive,
                                    false,
                                    RestoreField::Archive,
                                    &mut form.picker,
                                );
                                if !form.archive.trim().is_empty() {
                                    ui.add_space(4.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        if form.verify.archive_found {
                                            let size_txt = form
                                                .verify
                                                .archive_bytes
                                                .map(format_archive_size)
                                                .unwrap_or_default();
                                            let label = if size_txt.is_empty() {
                                                "Archive found".to_owned()
                                            } else {
                                                format!("Archive found · {size_txt}")
                                            };
                                            design::pill_tag(ui, &label, p.green, true, true);
                                        } else {
                                            design::pill_tag(
                                                ui,
                                                "Archive file not found",
                                                p.coral,
                                                true,
                                                true,
                                            );
                                        }
                                    });
                                }
                                ui.add_space(6.0_f32);
                                edited |= location(
                                    ui,
                                    ctx,
                                    "Destination parent folder",
                                    &mut form.destination,
                                    true,
                                    RestoreField::Destination,
                                    &mut form.picker,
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
                                        ctx,
                                        "Project folder for this copy",
                                        &mut form.project,
                                        true,
                                        RestoreField::Project,
                                        &mut form.picker,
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
                            let dest_tone = if form.verify.dest_exists {
                                p.amber
                            } else {
                                p.green
                            };
                            let target_fill = p.wash(dest_tone);
                            let target_ink = p.ink_on(dest_tone, target_fill);
                            egui::Frame::new()
                                .fill(target_fill)
                                .stroke(egui::Stroke::new(0.85_f32, p.border_for(dest_tone)))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("RESTORE TARGET")
                                                .monospace()
                                                .size(10.5_f32)
                                                .strong()
                                                .color(target_ink),
                                        );
                                        if form.verify.dest_exists {
                                            design::pill_tag(
                                                ui,
                                                "Destination already exists",
                                                p.amber,
                                                true,
                                                true,
                                            );
                                        } else {
                                            design::pill_tag(
                                                ui,
                                                "Available",
                                                p.green,
                                                true,
                                                true,
                                            );
                                        }
                                    });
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
                        ui.add_space(4.0_f32);
                    });

                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                if let Some(error) = &self.error {
                    let err_fill = p.wash(theme::CORAL);
                    let err_ink = p.ink_on(theme::CORAL, err_fill);
                    egui::Frame::new()
                        .fill(err_fill)
                        .stroke(egui::Stroke::new(0.85_f32, p.border_for(theme::CORAL)))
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
                    ui.add_space(6.0_f32);
                }

                let disabled_tip = if self.busy {
                    "Restoring workspace archive…".to_owned()
                } else {
                    format!("Still needed: {}.", missing.join(", "))
                };
                let status_hue = if ready { theme::GREEN } else { p.accent };
                let status_fill = p.panel.lerp_to_gamma(
                    status_hue,
                    if dark { 0.18_f32 } else { 0.11_f32 },
                );
                let status_ink = p.ink_on(status_hue, status_fill);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        let primary_resp = ui
                            .add_enabled_ui(!self.busy && ready, |ui| {
                                theme::primary_btn(ui, "Restore and open")
                            })
                            .inner
                            .on_hover_text("Restore archive and open workspace (⌘Enter / Ctrl+Enter)")
                            .on_disabled_hover_text(disabled_tip);
                        if primary_resp.clicked() {
                            submit = true;
                        }
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new("Cancel")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            open = false;
                        }
                        if self.busy {
                            design::inline_calm_spinner(ui, 14.0_f32, p.accent);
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
                            if ready && width >= 380.0_f32 {
                                ui.add_space(4.0_f32);
                                design::paint_keycap(ui, "⌘↵", p);
                            }
                        });
                    });
                });
            });
        if let Some(resp) = win_resp {
            let layer_painter = ctx.layer_painter(resp.response.layer_id);
            design::specimen_card_chrome(
                &layer_painter,
                resp.response.rect,
                10.0_f32,
                Some(pal.accent),
                pal,
                dark,
            );
        }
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
