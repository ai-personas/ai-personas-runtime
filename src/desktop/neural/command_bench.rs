//! Native editor for portable command invocations and their immutable results.
use super::*;
use ai_personas::neural::commands::{Engine, History, Install, Run};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Run,
    Install,
    History,
}
#[derive(Clone, Copy, PartialEq)]
enum Pending {
    Install,
    Run,
    List,
    Inspect,
}

#[derive(Default)]
pub(super) struct Bench {
    pub open: bool,
    tab: Tab,
    installation: String,
    arguments: Vec<String>,
    files: Vec<(String, String)>,
    outputs: Vec<String>,
    stdin: String,
    asset_filter: String,
    engine: Option<Engine>,
    local: String,
    retained: String,
    from_library: bool,
    file_picker: Option<mpsc::Receiver<Option<PathBuf>>>,
    pending: Option<Pending>,
    error: Option<String>,
    notice: String,
    filter: String,
    history: Value,
    page_reference: Option<String>,
    detail: Value,
}

impl Bench {
    pub fn mount(&mut self, reference: &str, path: &str) {
        self.open = true;
        self.tab = Tab::Run;
        let name = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("input");
        self.files.push((name.into(), reference.into()));
    }
    pub fn locate(&mut self, reference: String) -> Command {
        self.open = true;
        self.tab = Tab::History;
        self.filter = reference.clone();
        self.page_reference = Some(reference.clone());
        self.history = Value::Null;
        self.detail = Value::Null;
        self.error = None;
        self.notice.clear();
        self.pending = Some(if reference.starts_with("command_run:") {
            Pending::Inspect
        } else {
            Pending::List
        });
        Command::CommandHistory(History {
            reference: Some(reference),
            offset: 0,
            page_size: 12,
        })
    }
    pub fn executing(&self) -> bool {
        matches!(self.pending, Some(Pending::Install | Pending::Run))
    }
    pub fn receive(&mut self, result: Result<Value, String>) {
        let pending = self.pending.take();
        let v = match result {
            Ok(v) => v,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        match pending {
            Some(Pending::Install) => {
                self.installation = s(&v, "installation").into();
                self.notice = format!("{} available in this workspace", s(&v["record"], "name"));
                self.tab = Tab::Run;
            }
            Some(Pending::Run) => {
                self.detail = v;
                self.history = Value::Null;
                self.tab = Tab::History;
            }
            Some(Pending::List) => {
                // A pasted exact receipt can be opened immediately. A different
                // edition or an empty page must not inherit the previous detail.
                self.detail = v["selected"].clone();
                self.history = v;
            }
            Some(Pending::Inspect) => self.detail = v["selected"].clone(),
            None => {}
        }
    }
    fn submit(&mut self, ui: &Ui, app: &mut App, action: Pending, command: Command) {
        self.pending = Some(action);
        self.error = None;
        self.notice.clear();
        app.command(ui.ctx(), command);
    }
    fn lookup(
        &mut self,
        ui: &Ui,
        app: &mut App,
        reference: Option<String>,
        offset: usize,
        detail: bool,
    ) {
        self.detail = Value::Null;
        if !detail {
            self.page_reference = reference.clone();
            self.history = Value::Null;
        }
        self.submit(
            ui,
            app,
            if detail {
                Pending::Inspect
            } else {
                Pending::List
            },
            Command::CommandHistory(History {
                reference,
                offset,
                page_size: 12,
            }),
        );
    }
    pub fn window(&mut self, ctx: &egui::Context, app: &mut App) {
        if let Some(rx) = &self.file_picker {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.local = path.to_string_lossy().into_owned();
                    self.file_picker = None;
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.file_picker = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.open {
            return;
        }
        let mut open = true;
        let dark = ctx.style().visuals.dark_mode;
        let p = theme::Palette::new(dark);
        let viewport = ctx.content_rect().shrink(14.0_f32);
        let bounds = viewport.size().max(egui::vec2(280.0_f32, 200.0_f32));
        let default_size = egui::vec2(860.0_f32, 580.0_f32).min(bounds);
        let min_size = egui::vec2(320.0_f32, 220.0_f32).min(bounds);
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let scrim_id = egui::Id::new("command-bench-scrim");
        let win_id = egui::Id::new("command-bench");
        let scrim_resp = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );
        let window_frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(16, 14))
            .shadow(p.elevated_shadow());
        let subtitle = format!("Operator · {}", app.operator);
        let history_count = self.history["total"].as_u64().map(|n| n as usize);
        let win = egui::Window::new("Command bench")
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .frame(window_frame)
            .constrain_to(viewport)
            .default_pos(viewport.center() - default_size * 0.5_f32)
            .default_size(default_size)
            .min_size(min_size)
            .max_size(bounds)
            .resizable(true)
            .show(ctx, |ui| {
                if design::sheet_header_bar(ui, "Command bench", Some(&subtitle), true) {
                    open = false;
                }
                let tabs = [
                    (Tab::Run, "Run", None),
                    (Tab::Install, "Install", None),
                    (Tab::History, "Receipts", history_count),
                ];
                let tab_changed =
                    design::segmented_tabs(ui, "command-bench-tabs", &mut self.tab, &tabs, None);
                if self.tab == Tab::History
                    && self.history.is_null()
                    && self.pending.is_none()
                    && !app.busy
                    && (tab_changed || (self.detail.is_null() && self.error.is_none()))
                    && self.detail.is_null()
                {
                    let anchor = (!self.filter.trim().is_empty()).then(|| self.filter.trim().into());
                    self.lookup(ui, app, anchor, 0, false);
                }
                ui.add_space(6.0_f32);
                if self.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Waiting for the workspace…");
                    });
                    ui.add_space(4.0_f32);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    ui.add_space(4.0_f32);
                }
                if !self.notice.is_empty() {
                    ui.colored_label(theme::palette(ui).ink(TEAL), &self.notice);
                    ui.add_space(4.0_f32);
                }
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                let enabled = !app.busy && self.pending.is_none();
                match self.tab {
                    Tab::History => {
                        ui.add_enabled_ui(enabled, |ui| self.receipts(ui, app));
                    }
                    Tab::Run | Tab::Install => {
                        egui::ScrollArea::vertical()
                            .id_salt(("command-form", matches!(self.tab, Tab::Install)))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_enabled_ui(enabled, |ui| match self.tab {
                                    Tab::Install => self.install_form(ui, app),
                                    Tab::Run => self.run_form(ui, app),
                                    Tab::History => {}
                                });
                            });
                    }
                }
            });
        if let Some(resp) = win {
            let layer_painter = ctx.layer_painter(resp.response.layer_id);
            design::specimen_card_chrome(
                &layer_painter,
                resp.response.rect,
                10.0_f32,
                Some(TEAL),
                p,
                dark,
            );
        }
        if open
            && !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && !app.workspace_find.open
            && self.file_picker.is_none()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && (scrim_resp.clicked()
                || (!ctx.wants_keyboard_input()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))))
        {
            open = false;
        }
        self.open &= open;
    }
    fn install_form(&mut self, ui: &mut Ui, app: &mut App) {
        ui.heading("Install a command");
        ui.horizontal_wrapped(|ui| {
            let engine = self.engine.get_or_insert(Engine::Python);
            ui.selectable_value(engine, Engine::Python, "Python");
            ui.selectable_value(engine, Engine::Wasi, "WASI program");
            ui.selectable_value(engine, Engine::Ngspice, "ngspice");
        });
        ui.add_space(7.0_f32);
        let engine = self.engine.unwrap_or(Engine::Python);
        if engine == Engine::Wasi {
            ui.label("Select a module with an exported _start function and memory.");
        } else if engine == Engine::Python {
            ui.label("CPython 3.12 with its bundled standard library. Studio checks the published module and runs its version command.");
        } else {
            ui.label("Studio verifies the published simulator and runs its version command. An exact local copy can also supply the package.");
        }
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.from_library, false, "Local file");
            ui.radio_value(&mut self.from_library, true, "Retained bytes");
        });
        if self.from_library {
            ui.add(
                egui::TextEdit::singleline(&mut self.retained)
                    .hint_text("asset:…@revision or object:…")
                    .desired_width(f32::INFINITY),
            );
        } else {
            let picking = self.file_picker.is_some();
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.local)
                        .hint_text(if engine == Engine::Wasi {
                            "Path to a .wasm or .wat file"
                        } else {
                            "Leave empty to download the published release"
                        })
                        .desired_width((ui.available_width() - 108.0_f32).max(96.0_f32)),
                );
                if ui
                    .add_enabled(
                        !picking,
                        egui::Button::new(if picking { "Choosing…" } else { "Browse…" })
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text("Choose a local command package file")
                    .on_disabled_hover_text("File chooser is open…")
                    .clicked()
                {
                    let (tx, rx) = mpsc::channel();
                    self.file_picker = Some(rx);
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let picked = rfd::FileDialog::new()
                            .set_title("Select a command package")
                            .pick_file();
                        let _ = tx.send(picked);
                        ctx.request_repaint();
                    });
                }
            });
        }
        let retained = self
            .from_library
            .then(|| self.retained.trim().to_owned())
            .filter(|s| !s.is_empty());
        let local = (!self.from_library)
            .then(|| self.local.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if ui
            .add_enabled(
                engine != Engine::Wasi || retained.is_some() || local.is_some(),
                theme::primary("Install command"),
            )
            .clicked()
        {
            self.submit(
                ui,
                app,
                Pending::Install,
                Command::InstallCommand {
                    package: Install {
                        engine,
                        source: retained,
                    },
                    from_file: local,
                },
            );
        }
    }
    fn run_form(&mut self, ui: &mut Ui, app: &mut App) {
        let installations: Vec<_> = app
            .records("installations")
            .iter()
            .filter(|record| record["body"]["format"] == "portable-command-v1")
            .filter_map(|record| {
                let reference: ai_personas::neural::store::Reference =
                    serde_json::from_value(record["reference"].clone()).ok()?;
                Some((reference.handle(), &record["body"]))
            })
            .collect();
        if self.installation.is_empty() {
            if let Some((reference, _)) = installations.first() {
                self.installation = reference.clone();
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.heading("Run an installed command");
            if (!self.arguments.is_empty()
                || !self.files.is_empty()
                || !self.outputs.is_empty()
                || !self.stdin.is_empty())
                && ui.small_button("Clear form").clicked()
            {
                self.arguments.clear();
                self.files.clear();
                self.outputs.clear();
                self.stdin.clear();
            }
        });
        if installations.is_empty() {
            ui.label("This workspace has no portable commands installed.");
            if ui.button("Choose a command to install").clicked() {
                self.tab = Tab::Install;
            }
            return;
        }
        egui::ComboBox::from_id_salt("command-installation")
            .width(ui.available_width().min(500.0_f32))
            .selected_text(
                installations
                    .iter()
                    .find(|(reference, _)| reference == &self.installation)
                    .map(|(_, record)| s(record, "name"))
                    .unwrap_or("Select command"),
            )
            .show_ui(ui, |ui| {
                for (reference, record) in installations {
                    ui.selectable_value(
                        &mut self.installation,
                        reference.clone(),
                        format!("{} · {}", s(record, "name"), s(record, "engine")),
                    )
                    .on_hover_text(reference);
                }
            });
        ui.add_space(4.0_f32);
        rows(
            ui,
            "Arguments",
            &mut self.arguments,
            "Add argument",
            "Literal argument",
        );
        ui.separator();
        ui.strong("Project files");
        let mut remove = None;
        for (i, (name, reference)) in self.files.iter_mut().enumerate() {
            ui.push_id(("command-file", i), |ui| {
                let avail = ui.available_width();
                if avail >= 360.0_f32 {
                    let remove_w = 72.0_f32;
                    let spacing = ui.spacing().item_spacing.x * 2.0_f32;
                    let usable = (avail - remove_w - spacing).max(160.0_f32);
                    let name_w = (usable * 0.34_f32).clamp(96.0_f32, 240.0_f32);
                    let ref_w = (usable - name_w).max(96.0_f32);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .desired_width(name_w)
                                .hint_text("Relative filename"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(reference)
                                .desired_width(ref_w)
                                .hint_text("Exact asset or object"),
                        );
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                } else {
                    let p = theme::palette(ui);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(name)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Relative filename"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(reference)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Exact asset or object"),
                            );
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                }
            });
        }
        if let Some(i) = remove {
            self.files.remove(i);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Add file reference").clicked() {
                self.files.push(Default::default());
            }
            egui::containers::menu::MenuButton::new("Choose library file").ui(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.asset_filter).hint_text("Filter paths"),
                );
                let filter = self.asset_filter.to_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("bench-library")
                    .max_height(185.0_f32)
                    .show(ui, |ui| {
                        for asset in &app.snapshot.assets {
                            let path = s(&asset["body"], "path");
                            if path.to_lowercase().contains(&filter)
                                && ui
                                    .button(format!("{path} · v{}", asset["revision"]))
                                    .clicked()
                            {
                                self.mount(s(asset, "reference"), path);
                                ui.close();
                            }
                        }
                    });
            });
        });
        ui.collapsing("Standard input", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.stdin)
                    .desired_width(f32::INFINITY)
                    .hint_text("Optional exact asset or object"),
            );
        });
        ui.separator();
        rows(
            ui,
            "Files to capture",
            &mut self.outputs,
            "Add output",
            "Relative output filename",
        );
        let mut files = BTreeMap::new();
        let valid = self.files.iter().all(|(name, reference)| {
            !name.is_empty()
                && !reference.trim().is_empty()
                && files
                    .insert(name.clone(), reference.trim().to_owned())
                    .is_none()
        }) && self.outputs.iter().all(|path| !path.is_empty());
        if !valid {
            ui.weak("Give each mounted file a unique filename and reference, and name every requested output.");
        }
        ui.add_space(5.0_f32);
        if ui
            .add_enabled(
                valid && !self.installation.is_empty(),
                theme::primary("Run command"),
            )
            .clicked()
        {
            self.submit(
                ui,
                app,
                Pending::Run,
                Command::RunCommand {
                    installation: self.installation.clone(),
                    arguments: serde_json::json!(self.arguments).to_string(),
                    files: serde_json::json!(files).to_string(),
                    outputs: self.outputs.clone(),
                    stdin: (!self.stdin.trim().is_empty()).then(|| self.stdin.trim().into()),
                },
            );
        }
    }
    fn receipts(&mut self, ui: &mut Ui, app: &mut App) {
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .desired_width((ui.available_width() - 120.0_f32).max(120.0_f32))
                    .hint_text("All activity, or filter by exact reference"),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if theme::tinted_btn(ui, "Find receipts", TEAL).clicked() || enter {
                self.lookup(
                    ui,
                    app,
                    (!self.filter.trim().is_empty()).then(|| self.filter.trim().into()),
                    0,
                    false,
                );
            }
        });
        ui.add_space(6.0_f32);
        let wide = ui.available_width() >= 640.0_f32;
        if wide {
            let gap = 12.0_f32;
            let total_w = (ui.available_width() - gap * 2.0_f32 - 1.0_f32).max(240.0_f32);
            let list_w = (total_w * 0.43_f32).floor().max(200.0_f32);
            let detail_w = (total_w - list_w).max(240.0_f32);
            let pane_h = ui.available_height().max(180.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    egui::vec2(list_w, pane_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(list_w);
                        ui.set_max_width(list_w);
                        egui::ScrollArea::vertical()
                            .id_salt("command-receipts-list")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.receipt_list(ui, app);
                            });
                    },
                );
                design::divider_v(ui, pane_h);
                ui.allocate_ui_with_layout(
                    egui::vec2(detail_w, pane_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(detail_w);
                        ui.set_max_width(detail_w);
                        let detail_id = s(&self.detail, "receipt").to_owned();
                        egui::ScrollArea::vertical()
                            .id_salt(("command-receipt-detail", detail_id))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if self.detail.is_null() {
                                    design::state_card(
                                        ui,
                                        design::StateKind::Empty,
                                        "No receipt selected",
                                        "Select a run from the list to inspect its arguments, inputs, captured outputs, and streams.",
                                        |_| {},
                                    );
                                } else {
                                    self.receipt_detail(ui, app);
                                }
                            });
                    },
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("command-receipts-narrow")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.receipt_list(ui, app);
                    if !self.detail.is_null() {
                        ui.add_space(8.0_f32);
                        design::divider_h(ui);
                        ui.add_space(8.0_f32);
                        self.receipt_detail(ui, app);
                    }
                });
        }
    }

    fn receipt_list(&mut self, ui: &mut Ui, app: &mut App) {
        let p = theme::palette(ui);
        let mut selected = None;
        let mut page_nav: Option<(Option<String>, usize)> = None;
        if !self.history.is_null() {
            let total = self.history["total"].as_u64().unwrap_or(0) as usize;
            let offset = self.history["offset"].as_u64().unwrap_or(0) as usize;
            let count = self.history["runs"].as_array().map_or(0, Vec::len);
            if count > 0 && self.history["reference"].is_string() {
                ui.small("A matching byte address need not name this edition. An input file is not proof the program read it.");
                ui.add_space(4.0_f32);
            }
            for row in self.history["runs"].as_array().into_iter().flatten() {
                let row_receipt = s(row, "receipt");
                let is_selected = !row_receipt.is_empty() && row["receipt"] == self.detail["receipt"];
                let program = row["argv0"].as_str().unwrap_or_else(|| s(row, "engine"));
                let actor = if row["origin"] == "persona" {
                    app.label(s(row, "actor"))
                } else {
                    s(row, "actor")
                };
                let status_text = exit_label(row);
                let status_tone = exit_status_tone(row);
                let captured = row["captured_file_count"].as_u64().map_or_else(
                    || "File count unavailable".to_owned(),
                    |n| counted(n, "captured file", "captured files"),
                );
                let row_fill = if is_selected { p.selection } else { p.field };
                let row_stroke = if is_selected {
                    Stroke::new(1.0_f32, p.border_for(p.accent))
                } else {
                    Stroke::new(0.85_f32, p.border)
                };
                ui.push_id(("command-receipt-row", row_receipt), |ui| {
                    let frame_resp = egui::Frame::new()
                        .fill(row_fill)
                        .stroke(row_stroke)
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            let inner_w = ui.available_width().max(100.0_f32);
                            ui.set_width(inner_w);
                            ui.set_max_width(inner_w);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                ui.label(
                                    RichText::new(program)
                                        .strong()
                                        .size(13.5_f32)
                                        .color(p.text),
                                );
                                design::pill_tag(ui, &status_text, status_tone, true, true);
                            });
                            ui.add_space(2.0_f32);
                            ui.label(
                                RichText::new(format!("{actor}  ·  {captured}"))
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                        })
                        .response;
                    let click_resp = ui
                        .interact(
                            frame_resp.rect,
                            ui.id().with("select"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(row_receipt);
                    if click_resp.hovered() && !is_selected {
                        ui.painter().rect_stroke(
                            frame_resp.rect,
                            6,
                            Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.5_f32)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if click_resp.clicked() {
                        selected = Some(row_receipt.to_owned());
                    }
                    if let Some(hits) = row["matches"].as_array() {
                        if let [hit] = hits.as_slice() {
                            ui.small(match_label(hit));
                        } else if !hits.is_empty() {
                            egui::CollapsingHeader::new(format!(
                                "Why this run matched · {}",
                                hits.len()
                            ))
                            .id_salt(("command-history-matches", row_receipt))
                            .show(ui, |ui| {
                                for hit in hits {
                                    ui.small(match_label(hit));
                                }
                            });
                        }
                    }
                });
                ui.add_space(5.0_f32);
            }
            if total == 0 {
                ui.weak(if self.history["reference"].is_string() {
                    "No recorded run matches this reference."
                } else {
                    "No command runs recorded."
                });
            } else {
                let range = if count == 0 {
                    format!("0 shown of {total}")
                } else {
                    format!("{}–{} of {total}", offset + 1, offset + count)
                };
                let (prev, next) = design::editorial_pager(
                    ui,
                    &range,
                    offset > 0,
                    offset + count < total,
                );
                if prev {
                    page_nav = Some((self.page_reference.clone(), offset.saturating_sub(12)));
                } else if next {
                    page_nav = Some((self.page_reference.clone(), offset + count));
                }
            }
        } else if self.detail.is_null() {
            ui.weak("Find receipts to inspect runs from personas and operators.");
        } else {
            ui.weak("Showing the latest receipt. Click Find receipts to browse history.");
        }
        if let Some(receipt) = selected {
            self.lookup(ui, app, Some(receipt), 0, true);
        } else if let Some((anchor, next_offset)) = page_nav {
            self.lookup(ui, app, anchor, next_offset, false);
        }
    }

    fn receipt_detail(&mut self, ui: &mut Ui, app: &mut App) {
        let r = &self.detail["result"];
        let receipt = s(&self.detail, "receipt");
        let status_text = exit_label(r);
        let status_tone = exit_status_tone(r);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
            ui.label(
                RichText::new(s(r, "argv0"))
                    .size(18.0_f32)
                    .strong()
                    .color(theme::palette(ui).text),
            );
            design::pill_tag(ui, &status_text, status_tone, true, true);
            let actor = s(r, "actor");
            let name = if r["origin"] == "persona" {
                app.label(actor)
            } else {
                actor
            };
            ui.weak(format!("{} · {name}", s(r, "origin")))
                .on_hover_text(actor);
        });
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.collapsing("Arguments", |ui| {
                for (i, arg) in r["arguments"].as_array().into_iter().flatten().enumerate() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{}  {}", i + 1, arg.as_str().unwrap_or("")))
                                .monospace(),
                        )
                        .wrap(),
                    );
                }
            });
            if r["engine"] != "local"
                && ui
                    .small_button("Load as new run")
                    .on_hover_text("Edit these exact inputs and arguments before running again")
                    .clicked()
            {
                match serde_json::from_value::<Run>(r["intent"].clone()) {
                    Ok(input) => {
                        self.installation = input.installation;
                        self.arguments = input.arguments;
                        self.files = input.files.into_iter().collect();
                        self.outputs = input.outputs;
                        self.stdin = input.stdin.unwrap_or_default();
                        self.tab = Tab::Run;
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        });
        if let Some(error) = r["error"].as_str() {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        for (name, value) in r["file_errors"].as_object().into_iter().flatten() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("{name} · {}", value.as_str().unwrap_or("unavailable")),
            );
        }
        let mut show = None;
        ui.collapsing("Program and input files", |ui| {
            if r["engine"] == "local" {
                if let Some(path) = r["host"]["executable"].as_str() {
                    ui.label(
                        if r["host"]["receiving_environment"] == "receiving_launcher" {
                            "Receiving launcher · resolves the requested program"
                        } else {
                            "Local executable"
                        },
                    );
                    ui.monospace(path);
                    if let Some(digest) = r["host"]["executable_sha256_before_launch"].as_str() {
                        ui.small(format!(
                            "SHA-256 before launch · {}",
                            digest.get(..12).unwrap_or(digest)
                        ))
                        .on_hover_text(digest);
                    }
                } else {
                    ui.weak("No executable resolved");
                }
            } else if ui
                .link(format!("Installed program · {}", s(r, "argv0")))
                .on_hover_text(s(r, "installation"))
                .clicked()
            {
                show = Some((s(r, "installation").to_owned(), None));
            }
            for (name, file) in r["files_supplied"].as_object().into_iter().flatten() {
                let reference = s(file, "reference");
                let pres = crate::desktop::renderers::probe_path(name, None);
                ui.horizontal_wrapped(|ui| {
                    design::pill_tag(ui, pres.tag, pres.color, true, false)
                        .on_hover_text(format!("{} · {}", pres.display_name, pres.discipline));
                    if ui
                        .link(format!("{name}  ·  {}", format_bytes(&file["bytes"])))
                        .on_hover_text(reference)
                        .clicked()
                    {
                        let binding = reference
                            .starts_with("object:")
                            .then(|| (receipt.to_owned(), name.clone()));
                        show = Some((reference.to_owned(), binding));
                    }
                });
            }
            if let Some(reference) = r["stdin"]["reference"].as_str() {
                if ui
                    .link(format!("Standard input  ·  {}", format_bytes(&r["stdin"]["bytes"])))
                    .on_hover_text(reference)
                    .clicked()
                {
                    show = Some((reference.to_owned(), None));
                }
            }
        });
        if let Some(outputs) = r["outputs"].as_object().filter(|m| !m.is_empty()) {
            ui.add_space(4.0_f32);
            design::section_header(ui, "Captured outputs", Some(&counted(outputs.len() as u64, "file", "files")));
            for (name, value) in outputs {
                let pres = crate::desktop::renderers::probe_path(name, None);
                ui.horizontal_wrapped(|ui| {
                    design::pill_tag(ui, pres.tag, pres.color, true, false)
                        .on_hover_text(format!("{} · {}", pres.display_name, pres.discipline));
                    if ui
                        .link(format!("{name}  ·  {}", format_bytes(&value["bytes"])))
                        .clicked()
                    {
                        show = Some((
                            s(value, "object").into(),
                            Some((receipt.to_owned(), name.clone())),
                        ));
                    }
                });
            }
        }
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            for (key, label) in [("stdout", "Standard output"), ("stderr", "Standard error")] {
                if ui
                    .link(format!("{label} · {}", format_bytes(&r[key]["bytes"])))
                    .clicked()
                {
                    show = Some((s(&r[key], "object").into(), None));
                }
            }
            if ui.link("Full receipt").clicked() {
                show = Some((receipt.into(), None));
            }
            if ui.small_button("Copy receipt").clicked() {
                ui.ctx().copy_text(receipt.into());
            }
        });
        if let Some((reference, source)) = show {
            self.open = false;
            app.open_named_resource(ui.ctx(), reference, source);
        }
    }
}
fn format_bytes(value: &Value) -> String {
    value
        .as_u64()
        .map(size)
        .unwrap_or_else(|| "size unavailable".into())
}
fn exit_status_tone(value: &Value) -> Color32 {
    if value["process_started"] == false {
        theme::CORAL
    } else if value["success"] == true && value["outputs_complete"] != false {
        TEAL
    } else if value["exit_code"].as_i64() == Some(0) {
        theme::ACCENT
    } else {
        theme::CORAL
    }
}
fn match_label(hit: &Value) -> String {
    let role = match s(hit, "role") {
        "file_input" => "File input", "captured_output" => "Captured output",
        "stdin" => "Standard input", "stdout" => "Standard output", "stderr" => "Standard error",
        "installation" => "Installation", "program" => "Installed program", "receiving_edition" => "Receiving edition",
        "receipt" => "Receipt", other => other,
    };
    let basis = match s(hit, "basis") {
        "exact_reference" => "Named reference",
        "same_content_address" => "Same byte address",
        _ => "Match type unavailable",
    };
    let mut label = format!("{role} · {basis}");
    if let Some(path) = hit["path"].as_str() { label.push_str(" · "); label.push_str(path); }
    label
}
fn exit_label(value: &Value) -> String {
    if value["process_started"] == false { return "Not launched".into(); }
    match value["exit_code"].as_i64() {
        Some(0) if value["outputs_complete"] == false => "Exit 0 · output missing".into(),
        Some(0) if value["success"] == false => "Exit 0 · incomplete".into(),
        Some(code) => format!("Exit {code}"),
        None => "Execution failed".into(),
    }
}
fn rows(ui: &mut Ui, label: &str, items: &mut Vec<String>, add: &str, hint: &str) {
    ui.push_id(label, |ui| {
        ui.strong(label);
        let mut remove = None;
        for (i, value) in items.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .desired_width((ui.available_width() - 80.0_f32).max(96.0_f32))
                            .hint_text(hint),
                    );
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                })
            });
        }
        if let Some(i) = remove {
            items.remove(i);
        }
        if ui.small_button(add).clicked() {
            items.push(String::new());
        }
    });
}
