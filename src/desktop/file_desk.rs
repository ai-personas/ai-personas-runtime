//! A local inspection window. The workspace keeps receiving updates while it is open.
use super::{artifacts::Viewer, design, theme};
use eframe::egui::{self, RichText, Ui};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
};
use theme::Icon;

const DEFAULT_TITLE: &str = "File viewer · Persona Studio";

fn request_id() -> egui::Id {
    egui::Id::new("studio/open-file-viewer")
}

pub fn request(ctx: &egui::Context, choose_files: bool) {
    ctx.data_mut(|d| d.insert_temp(request_id(), choose_files));
    ctx.request_repaint();
}

fn open_shortcut(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O))
}

fn dropped(ctx: &egui::Context) -> Vec<PathBuf> {
    ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| f.path.clone())
            .collect()
    })
}

pub struct Host {
    app: Box<dyn eframe::App>,
    desk: Option<Desk>,
    gl: Option<Arc<eframe::glow::Context>>,
    visible: bool,
    initial_files: Vec<PathBuf>,
}

impl Host {
    pub fn new(
        app: Box<dyn eframe::App>,
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
    ) -> Self {
        Self {
            app,
            gl: cc.gl.clone(),
            desk: None,
            visible: !files.is_empty(),
            initial_files: files,
        }
    }
}

impl eframe::App for Host {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.update(ctx, frame);
        let action = ctx.data_mut(|d| d.remove_temp::<bool>(request_id()));
        let mut files = std::mem::take(&mut self.initial_files);
        files.extend(dropped(ctx));
        let choose = open_shortcut(ctx) || action == Some(true);
        let reveal = action.is_some() || choose || !files.is_empty();
        self.visible |= reveal;
        if !self.visible {
            return;
        }
        let id = egui::ViewportId::from_hash_of("studio-file-viewer");
        let desk = self
            .desk
            .get_or_insert_with(|| Desk::new(ctx, self.gl.as_ref()));
        desk.open(files);
        if choose {
            desk.choose(ctx);
        }
        let window = egui::ViewportBuilder::default()
            .with_title(desk.desired_title())
            .with_inner_size([1100.0_f32, 740.0_f32])
            .with_min_inner_size([460.0_f32, 330.0_f32])
            .with_app_id("org.ai-personas.desktop");
        let close = ctx.show_viewport_immediate(id, window, |ctx, _| {
            if reveal {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            desk.open(dropped(ctx));
            if open_shortcut(ctx) {
                desk.choose(ctx);
            }
            desk.ui(ctx);
            ctx.input(|i| i.viewport().close_requested())
        });
        if close {
            self.visible = false;
            if let Some(mut desk) = self.desk.take() {
                desk.viewer.destroy();
            }
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(desk) = &mut self.desk {
            desk.viewer.destroy();
        }
        self.app.on_exit(gl);
    }
}

struct OpenFile {
    path: PathBuf,
    size: u64,
}

struct Desk {
    viewer: Viewer,
    files: Vec<OpenFile>,
    selected: Option<PathBuf>,
    picker: Option<mpsc::Receiver<Vec<PathBuf>>>,
    path_field: Option<String>,
    focus_path_field: bool,
    message: Option<String>,
    window_title: String,
}

impl Desk {
    fn new(ctx: &egui::Context, gl: Option<&Arc<eframe::glow::Context>>) -> Self {
        Self {
            viewer: Viewer::new(ctx, gl),
            files: vec![],
            selected: None,
            picker: None,
            path_field: None,
            focus_path_field: false,
            message: None,
            window_title: DEFAULT_TITLE.to_owned(),
        }
    }

    fn desired_title(&self) -> String {
        let trail = self.viewer.breadcrumb_trail();
        if !trail.is_empty() {
            let parts: Vec<&str> = trail.iter().rev().map(String::as_str).collect();
            return format!("{} · {DEFAULT_TITLE}", parts.join(" · "));
        }
        self.selected
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|name| format!("{} · {DEFAULT_TITLE}", name.to_string_lossy()))
            .unwrap_or_else(|| DEFAULT_TITLE.to_owned())
    }

    fn choose(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.picker = Some(rx);
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new()
                .set_title("Open files in Persona Studio")
                .pick_files()
                .unwrap_or_default();
            let _ = tx.send(files);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    fn open(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.message = None;
        let mut first = None;
        let mut errors: Vec<String> = Vec::new();
        for path in paths {
            match std::fs::metadata(&path) {
                Ok(m) if m.is_file() => {
                    if let Some(existing) = self.files.iter_mut().find(|entry| entry.path == path) {
                        existing.size = m.len();
                    } else {
                        self.files.push(OpenFile {
                            path: path.clone(),
                            size: m.len(),
                        });
                    }
                    first.get_or_insert(path);
                }
                Ok(_) => errors.push(format!(
                    "Choose a regular file. {} is a directory or device.",
                    path.display()
                )),
                Err(e) => errors.push(format!("Could not open {}. {e}", path.display())),
            }
        }
        if !errors.is_empty() {
            self.message = Some(if errors.len() == 1 {
                errors.remove(0)
            } else {
                const MAX_SHOWN: usize = 5;
                let mut lines: Vec<String> = errors.iter().take(MAX_SHOWN).cloned().collect();
                if errors.len() > MAX_SHOWN {
                    lines.push(format!("… and {} more.", errors.len() - MAX_SHOWN));
                }
                format!(
                    "{} paths could not be opened:\n{}",
                    errors.len(),
                    lines.join("\n")
                )
            });
        }
        if let Some(path) = first {
            self.select(path);
        }
    }

    fn select(&mut self, path: PathBuf) {
        self.viewer.open_file(path.clone());
        self.selected = Some(path);
    }

    fn remove_file(&mut self, target: &Path) {
        let Some(index) = self
            .files
            .iter()
            .position(|entry| entry.path.as_path() == target)
        else {
            return;
        };
        self.files.remove(index);
        if self.selected.as_deref() == Some(target) {
            if let Some(next) = self
                .files
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| self.files.get(i)))
            {
                let path = next.path.clone();
                self.select(path);
            } else {
                self.selected = None;
                self.viewer.clear_selection();
            }
        }
    }

    fn toggle_path_field(&mut self) {
        if self.path_field.is_some() {
            self.path_field = None;
            self.focus_path_field = false;
        } else {
            self.path_field = Some(String::new());
            self.focus_path_field = true;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.selected.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W))
        {
            if let Some(active) = self.selected.clone() {
                self.remove_file(&active);
            }
        }
        if self.selected.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::R))
        {
            if let Some(active) = self.selected.clone() {
                if let Ok(meta) = std::fs::metadata(&active) {
                    if let Some(entry) = self.files.iter_mut().find(|e| e.path == active) {
                        entry.size = meta.len();
                    }
                }
            }
            self.viewer.reload_current();
        }
        if self.selected.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            self.viewer.focus_find();
        }
        if !egui::Popup::is_any_open(ctx) {
            if self.message.is_some()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.message = None;
            } else if !ctx.wants_keyboard_input()
                && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            {
                if self.path_field.is_some() {
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                    self.path_field = None;
                    self.focus_path_field = false;
                } else if self.viewer.dismiss_find() {
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                }
            }
        }
    }

    fn ui(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Ok(paths) => {
                    self.picker = None;
                    self.open(paths);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.picker = None;
                    self.message =
                        Some("File picker closed. Use Open by path to enter a filename.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.handle_shortcuts(ctx);
        let title = self.desired_title();
        if self.window_title != title {
            self.window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        let p = theme::Palette::new(ctx.style().visuals.dark_mode);
        let hovered_files = ctx.input(|i| i.raw.hovered_files.clone());
        let trail = self.viewer.breadcrumb_trail();
        let active_full_path = self
            .selected
            .as_ref()
            .map(|path| path.display().to_string());
        let mut navigate_depth: Option<usize> = None;

        egui::TopBottomPanel::top("file-window-header")
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(16, 7)),
            )
            .show(ctx, |ui| {
                egui::Sides::new()
                    .shrink_left()
                    .spacing(10.0_f32)
                    .height(28.0_f32)
                    .show(
                        ui,
                        |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                theme::glyph(ui, Icon::Workspaces, p.muted);
                                ui.label(RichText::new("Studio").size(13.0_f32).color(p.muted));
                                ui.label(RichText::new("/").size(13.0_f32).color(p.muted));
                                if trail.is_empty() {
                                    ui.label(
                                        RichText::new("File viewer")
                                            .size(13.0_f32)
                                            .strong()
                                            .color(p.text),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("File viewer")
                                            .size(13.0_f32)
                                            .color(p.muted),
                                    );
                                    for (i, segment) in trail.iter().enumerate() {
                                        ui.label(RichText::new("/").size(13.0_f32).color(p.muted));
                                        let is_last = i + 1 == trail.len();
                                        if is_last {
                                            let tip = active_full_path
                                                .as_deref()
                                                .unwrap_or(segment.as_str());
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(segment)
                                                        .size(13.0_f32)
                                                        .strong()
                                                        .color(p.text),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(tip);
                                        } else {
                                            let link = RichText::new(segment)
                                                .size(13.0_f32)
                                                .color(p.ink_on(p.accent, p.panel));
                                            if ui
                                                .add(
                                                    egui::Button::new(link)
                                                        .frame(false)
                                                        .truncate(),
                                                )
                                                .on_hover_text(format!("Return to {segment}"))
                                                .clicked()
                                            {
                                                navigate_depth = Some(i);
                                            }
                                        }
                                    }
                                }
                            });
                        },
                        |ui| self.open_controls(ui, ctx, false),
                    );

                let mut open_path = None;
                let mut cancel_path = false;
                if let Some(value) = &mut self.path_field {
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("File path").size(theme::SMALL_TEXT).color(p.muted));
                        let avail = ui.available_width().max(60.0_f32);
                        let field_w = (avail - 150.0_f32).min(540.0_f32).max(120.0_f32).min(avail);
                        let response = ui.add(
                            egui::TextEdit::singleline(value)
                                .hint_text("Enter or paste a file path")
                                .desired_width(field_w),
                        );
                        if self.focus_path_field {
                            response.request_focus();
                            self.focus_path_field = false;
                        }
                        let enter = response.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let escape = response.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Escape));
                        let can_open = !value.trim().is_empty();
                        if (enter && can_open)
                            || ui
                                .add_enabled(can_open, egui::Button::new("Open"))
                                .clicked()
                        {
                            open_path = Some(super::journal::expand(Path::new(value.trim())));
                        }
                        if escape || ui.button("Cancel").clicked() {
                            cancel_path = true;
                        }
                    });
                }
                if cancel_path {
                    self.path_field = None;
                    self.focus_path_field = false;
                } else if let Some(path) = open_path {
                    self.open(vec![path]);
                    if self.message.is_none() {
                        self.path_field = None;
                    }
                }
                if let Some(note) = self.message.clone() {
                    ui.add_space(6.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(0.75_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            egui::Sides::new()
                                .height(20.0_f32)
                                .shrink_left()
                                .spacing(8.0_f32)
                                .show(
                                    ui,
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&note)
                                                    .size(theme::SMALL_TEXT)
                                                    .color(p.ink_on(theme::ACCENT, p.field)),
                                            )
                                            .wrap(),
                                        );
                                    },
                                    |ui| {
                                        if ui
                                            .small_button("Dismiss")
                                            .on_hover_text("Dismiss notice (Esc)")
                                            .clicked()
                                        {
                                            self.message = None;
                                        }
                                    },
                                );
                        });
                }
            });

        if let Some(depth) = navigate_depth {
            self.viewer.navigate_trail(depth);
        }

        let viewport_w = ctx.content_rect().width();
        if viewport_w >= 760.0_f32 {
            let max_shelf_w = (viewport_w * 0.36_f32).clamp(180.0_f32, 340.0_f32);
            egui::SidePanel::left("file-shelf")
                .resizable(true)
                .default_width(220.0_f32)
                .width_range(168.0_f32..=max_shelf_w)
                .frame(
                    egui::Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(12, 12)),
                )
                .show(ctx, |ui| {
                    ui.add_space(2.0_f32);
                    ui.label(design::caption(
                        &format!("Open files  /  {}", self.files.len()),
                        p.muted,
                    ));
                    ui.add_space(8.0_f32);
                    if self.files.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new("Files you open appear here.")
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("file-shelf-list")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.file_list(ui));
                });
        }
        egui::CentralPanel::default()
            .frame(design::page_frame(ctx, 16))
            .show(ctx, |ui| {
                if viewport_w < 760.0_f32 && !self.files.is_empty() {
                    ui.menu_button(
                        RichText::new(format!("Open files  ·  {}  ▼", self.files.len()))
                            .size(theme::SMALL_TEXT),
                        |ui| {
                            let menu_w = (viewport_w - 48.0_f32)
                                .min(320.0_f32)
                                .max(140.0_f32)
                                .min((viewport_w - 16.0_f32).max(100.0_f32));
                            ui.set_min_width(menu_w);
                            ui.set_max_width(menu_w);
                            egui::ScrollArea::vertical()
                                .id_salt("file-menu-list")
                                .max_height(320.0_f32)
                                .show(ui, |ui| self.file_list(ui));
                        },
                    );
                    ui.add_space(8.0_f32);
                }
                if self.selected.is_some() {
                    self.viewer.preview_ui(ui);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("file-desk-empty")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let avail_w = ui.available_width().max(1.0_f32);
                            let card_w = avail_w.min(540.0_f32);
                            let pad = ((ui.available_height() - 250.0_f32) * 0.30_f32)
                                .clamp(8.0_f32, 110.0_f32);
                            ui.add_space(pad);
                            ui.vertical_centered(|ui| {
                                egui::Frame::new()
                                    .fill(p.panel)
                                    .corner_radius(12)
                                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                                    .inner_margin(egui::Margin::symmetric(24, 24))
                                    .show(ui, |ui| {
                                        let inner_w = (card_w - 48.0_f32).max(60.0_f32);
                                        ui.set_max_width(inner_w);
                                        ui.set_min_width(inner_w);
                                        ui.vertical_centered(|ui| {
                                            let (r, _) = ui.allocate_exact_size(
                                                egui::Vec2::splat(44.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(r, 10, p.selection);
                                            theme::paint_icon(
                                                ui.painter(),
                                                r.shrink(11.0_f32),
                                                Icon::Files,
                                                p.ink_on(p.accent, p.selection),
                                            );
                                            ui.add_space(12.0_f32);
                                            let heading_size = if avail_w < 420.0_f32 {
                                                28.0_f32
                                            } else {
                                                36.0_f32
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    design::display(
                                                        "Open a file to inspect",
                                                        heading_size,
                                                    )
                                                    .color(p.text),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(4.0_f32);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(
                                                        "Drop files here or choose them from your computer.",
                                                    )
                                                    .color(p.muted),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(14.0_f32);
                                            if ui
                                                .add_enabled(
                                                    self.picker.is_none(),
                                                    theme::primary("Choose files…"),
                                                )
                                                .clicked()
                                            {
                                                self.choose(ctx);
                                            }
                                            ui.add_space(10.0_f32);
                                            let shortcut = if cfg!(target_os = "macos") {
                                                "⌘O Open · ⌘W Close · ⌘R Reload · ⌘F Find"
                                            } else {
                                                "Ctrl+O Open · Ctrl+W Close · Ctrl+R Reload · Ctrl+F Find"
                                            };
                                            ui.label(
                                                RichText::new(shortcut)
                                                    .monospace()
                                                    .size(theme::SMALL_TEXT)
                                                    .color(p.muted),
                                            );
                                        });
                                    });
                            });
                        });
                }
            });

        // Clean visual drag-and-drop overlay whenever OS files hover over the window.
        if !hovered_files.is_empty() {
            let screen = ctx.content_rect();
            let dark = ctx.style().visuals.dark_mode;
            let scrim = if dark {
                egui::Color32::from_rgba_unmultiplied(16, 18, 21, 178)
            } else {
                egui::Color32::from_rgba_unmultiplied(242, 238, 230, 200)
            };
            let subtitle = if hovered_files.len() == 1 {
                hovered_files[0]
                    .path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| format!("Release to inspect {}", name.to_string_lossy()))
                    .unwrap_or_else(|| "Release to inspect file".to_owned())
            } else {
                format!(
                    "Release to inspect {} files in Persona Studio",
                    hovered_files.len()
                )
            };
            egui::Area::new(egui::Id::new("file-desk-drop-overlay"))
                .order(egui::Order::Foreground)
                .interactable(false)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(screen.size(), egui::Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(rect, 0, scrim);
                    let inset_rect = rect.shrink(16.0_f32);
                    if inset_rect.width() > 40.0_f32 && inset_rect.height() > 40.0_f32 {
                        painter.rect_stroke(
                            inset_rect,
                            12,
                            egui::Stroke::new(2.0_f32, p.accent.gamma_multiply(0.75_f32)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let card_w = (rect.width() - 64.0_f32).clamp(240.0_f32, 440.0_f32);
                    let card_h = 156.0_f32;
                    let card_rect =
                        egui::Rect::from_center_size(rect.center(), egui::vec2(card_w, card_h));
                    painter.rect_filled(card_rect, 12, p.panel);
                    painter.rect_stroke(
                        card_rect,
                        12,
                        egui::Stroke::new(1.5_f32, p.accent),
                        egui::StrokeKind::Inside,
                    );
                    let badge_rect = egui::Rect::from_center_size(
                        egui::pos2(card_rect.center().x, card_rect.top() + 42.0_f32),
                        egui::Vec2::splat(42.0_f32),
                    );
                    painter.rect_filled(badge_rect, 10, p.selection);
                    theme::paint_icon(
                        painter,
                        badge_rect.shrink(10.0_f32),
                        Icon::Files,
                        p.ink_on(p.accent, p.selection),
                    );
                    painter.text(
                        egui::pos2(card_rect.center().x, card_rect.top() + 86.0_f32),
                        egui::Align2::CENTER_CENTER,
                        "Drop files to open",
                        egui::FontId::new(24.0_f32, egui::FontFamily::Name("Studio display".into())),
                        p.text,
                    );
                    painter.text(
                        egui::pos2(card_rect.center().x, card_rect.top() + 118.0_f32),
                        egui::Align2::CENTER_CENTER,
                        subtitle,
                        egui::FontId::proportional(theme::SMALL_TEXT),
                        p.muted,
                    );
                });
        }
    }

    fn open_controls(&mut self, ui: &mut Ui, ctx: &egui::Context, wrap: bool) {
        let buttons = |ui: &mut Ui| {
            if ui.button("Open by path…").clicked() {
                self.toggle_path_field();
            }
            if ui
                .add_enabled(self.picker.is_none(), theme::primary("Open files…"))
                .clicked()
            {
                self.choose(ctx);
            }
        };
        if wrap {
            ui.horizontal_wrapped(buttons);
        } else {
            ui.horizontal(buttons);
        }
    }

    fn file_list(&mut self, ui: &mut Ui) {
        let mut choice = None;
        let mut remove = None;
        let p = theme::palette(ui);
        for entry in &self.files {
            let path = &entry.path;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let selected = self.selected.as_ref() == Some(path);
            let width = ui.available_width().max(100.0_f32);
            let (r, response) =
                ui.allocate_exact_size(egui::vec2(width, 44.0_f32), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    selected,
                    name.as_ref(),
                )
            });
            let row_hovered = ui.rect_contains_pointer(r);
            let show_close = row_hovered || selected || response.has_focus();
            let close_rect = egui::Rect::from_center_size(
                egui::pos2(r.right() - 16.0_f32, r.center().y),
                egui::Vec2::splat(20.0_f32),
            );
            let close_resp = if show_close {
                let resp = ui
                    .interact(
                        close_rect,
                        ui.id().with(("open-file-close", path)),
                        egui::Sense::click(),
                    )
                    .on_hover_text("Close file (Ctrl+W)")
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("Close {name}"),
                    )
                });
                Some(resp)
            } else {
                None
            };
            let close_hovered = close_resp.as_ref().is_some_and(|c| c.hovered());
            let close_clicked = close_resp.as_ref().is_some_and(|c| c.clicked());

            let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            let row_fill = if selected {
                p.selection
            } else if row_hovered || response.has_focus() {
                p.hover
            } else {
                p.panel
            };
            if row_hovered || response.has_focus() || selected {
                painter.rect_filled(r, 6, row_fill);
            }
            if selected {
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(r.left() + 1.5_f32, r.center().y),
                        egui::vec2(3.0_f32, 18.0_f32),
                    ),
                    2,
                    p.accent,
                );
            }
            if response.has_focus() {
                painter.rect_stroke(
                    r,
                    6,
                    egui::Stroke::new(1.0_f32, p.accent),
                    egui::StrokeKind::Inside,
                );
            }
            let stamp = egui::Rect::from_center_size(
                egui::pos2(r.left() + 21.0_f32, r.center().y),
                egui::Vec2::splat(26.0_f32),
            );
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            design::file_stamp(ui, stamp, &ext);
            let text_left = r.left() + 40.0_f32;
            let right_reserve = if show_close { 32.0_f32 } else { 8.0_f32 };
            let text_w = (r.right() - text_left - right_reserve).max(1.0_f32);
            let title_text = if selected {
                RichText::new(name.as_ref()).size(13.5_f32).strong()
            } else {
                RichText::new(name.as_ref()).size(13.5_f32)
            };
            let title_galley = egui::WidgetText::from(title_text).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                text_w,
                egui::TextStyle::Body,
            );
            let parent_leaf = path
                .parent()
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy());
            let meta = match parent_leaf {
                Some(dir) if !dir.is_empty() => format!("{} · {dir}", size_label(entry.size)),
                _ => size_label(entry.size),
            };
            let meta_galley = egui::WidgetText::from(RichText::new(meta).size(11.5_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    text_w,
                    egui::TextStyle::Small,
                );
            let title_h = title_galley.size().y;
            let total_h = title_h + 1.0_f32 + meta_galley.size().y;
            let top = r.center().y - total_h * 0.5_f32;
            painter.galley(egui::pos2(text_left, top), title_galley, p.text);
            painter.galley(
                egui::pos2(text_left, top + title_h + 1.0_f32),
                meta_galley,
                p.muted,
            );

            if show_close {
                let close_bg = if close_hovered {
                    p.panel.lerp_to_gamma(p.border, 0.65_f32)
                } else {
                    row_fill
                };
                if close_hovered {
                    painter.rect_filled(close_rect, 4, close_bg);
                }
                let x_col = if close_hovered {
                    p.ink_on(p.accent, close_bg)
                } else {
                    p.ink_on(p.muted, close_bg)
                };
                let c = close_rect.center();
                let d = 3.6_f32;
                let stroke = egui::Stroke::new(1.35_f32, x_col);
                painter.line_segment(
                    [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                    stroke,
                );
                painter.line_segment(
                    [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
                    stroke,
                );
            }

            let tooltip = format!("{}\n{}", path.display(), size_label(entry.size));
            let response = response
                .on_hover_text(tooltip)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            response.context_menu(|ui| {
                if ui.button("Copy full path").clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                    ui.close();
                }
                if ui.button("Remove from open files").clicked() {
                    remove = Some(path.clone());
                    ui.close();
                }
            });
            if close_clicked {
                remove = Some(path.clone());
            } else if response.clicked() && !close_hovered {
                choice = Some(path.clone());
                ui.close_kind(egui::UiKind::Menu);
            }
        }
        if let Some(path) = remove {
            self.remove_file(&path);
        } else if let Some(path) = choice {
            self.select(path);
        }
    }
}

fn size_label(size: u64) -> String {
    if size >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", size as f64 / 1_073_741_824.0_f64)
    } else if size >= 1024 * 1024 {
        format!("{:.1} MiB", size as f64 / 1_048_576.0_f64)
    } else if size >= 1024 {
        format!("{:.1} KiB", size as f64 / 1024.0_f64)
    } else {
        format!("{size} B")
    }
}
