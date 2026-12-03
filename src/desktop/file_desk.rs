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
        self.selected
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|name| format!("{} · {DEFAULT_TITLE}", name.to_string_lossy()))
            .unwrap_or_else(|| DEFAULT_TITLE.to_owned())
    }

    fn active_file(&self) -> Option<&OpenFile> {
        let selected = self.selected.as_deref()?;
        self.files
            .iter()
            .find(|entry| entry.path.as_path() == selected)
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
                Ok(_) => {
                    self.message = Some(format!(
                        "Choose a regular file. {} is a directory or device.",
                        path.display()
                    ))
                }
                Err(e) => self.message = Some(format!("Could not open {}. {e}", path.display())),
            }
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
        let title = self.desired_title();
        if self.window_title != title {
            self.window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        let p = theme::Palette::new(ctx.style().visuals.dark_mode);
        let dragging_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let active_meta = self.active_file().map(|f| (f.path.clone(), f.size));
        egui::TopBottomPanel::top("file-window-header")
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    design::breadcrumb(ui, "Studio", "File viewer");
                    if ui.available_width() >= 270.0_f32 {
                        design::action_at_right(ui, |ui| self.open_controls(ui, ctx, false));
                    } else {
                        self.open_controls(ui, ctx, true);
                    }
                });
                if let Some((path, size)) = &active_meta {
                    ui.add_space(4.0_f32);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        ui.label(
                            RichText::new(size_label(*size))
                                .monospace()
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        )
                        .on_hover_text(format!("{} bytes", format_u64(*size)));
                        if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                            ui.label(RichText::new("·").size(theme::SMALL_TEXT).color(p.muted));
                            let dir = parent.display().to_string();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&dir)
                                        .monospace()
                                        .size(theme::SMALL_TEXT)
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                        }
                    });
                }
                if dragging_files {
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Drop files anywhere in this window to open them.")
                                .size(theme::SMALL_TEXT)
                                .color(p.accent),
                        )
                        .wrap(),
                    );
                }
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
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&note)
                                    .size(theme::SMALL_TEXT)
                                    .color(p.ink(theme::ACCENT)),
                            )
                            .wrap(),
                        );
                        if ui.small_button("Dismiss").clicked() {
                            self.message = None;
                        }
                    });
                }
            });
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
                            let pad =
                                ((ui.available_height() - 250.0_f32) * 0.30_f32).clamp(8.0_f32, 110.0_f32);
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
                                                p.accent,
                                            );
                                            ui.add_space(12.0_f32);
                                            let heading_size =
                                                if avail_w < 420.0_f32 { 28.0_f32 } else { 36.0_f32 };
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
                                            ui.add_space(8.0_f32);
                                            let shortcut = if cfg!(target_os = "macos") {
                                                "Shortcut: ⌘O"
                                            } else {
                                                "Shortcut: Ctrl+O"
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
            let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            if response.hovered() || response.has_focus() || selected {
                painter.rect_filled(r, 6, if selected { p.selection } else { p.hover });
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
            let text_w = (r.right() - text_left - 8.0_f32).max(1.0_f32);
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
            if response.clicked() {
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

fn format_u64(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
