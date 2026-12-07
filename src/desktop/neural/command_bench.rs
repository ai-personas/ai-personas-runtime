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

struct CachedInstallation {
    reference: String,
    name: String,
    label: String,
}

struct CachedAsset {
    reference: String,
    path: String,
    path_lower: String,
    label: String,
}

struct HistoryRowView {
    receipt: String,
    program: String,
    origin_is_persona: bool,
    actor: String,
    captured_label: String,
    static_subtitle: Option<String>,
    status_text: String,
    status_tone: Color32,
    matches: Vec<String>,
}

struct HistoryPageView {
    total: usize,
    offset: usize,
    has_reference: bool,
    range_label: String,
    rows: Vec<HistoryRowView>,
}

impl HistoryPageView {
    fn from_value(v: &Value) -> Option<Self> {
        if !v.is_object() {
            return None;
        }
        let total = v["total"].as_u64().unwrap_or(0) as usize;
        let offset = v["offset"].as_u64().unwrap_or(0) as usize;
        let has_reference = v["reference"].is_string();
        let rows: Vec<HistoryRowView> = v["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                let receipt = s(row, "receipt").to_owned();
                let program = row["argv0"]
                    .as_str()
                    .unwrap_or_else(|| s(row, "engine"))
                    .to_owned();
                let origin_is_persona = row["origin"] == "persona";
                let actor = s(row, "actor").to_owned();
                let captured_label = row["captured_file_count"].as_u64().map_or_else(
                    || "File count unavailable".to_owned(),
                    |n| counted(n, "captured file", "captured files"),
                );
                let static_subtitle =
                    (!origin_is_persona).then(|| format!("{actor}  ·  {captured_label}"));
                let matches = row["matches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(match_label)
                    .collect();
                HistoryRowView {
                    receipt,
                    program,
                    origin_is_persona,
                    actor,
                    captured_label,
                    static_subtitle,
                    status_text: exit_label(row),
                    status_tone: exit_status_tone(row),
                    matches,
                }
            })
            .collect();
        let count = rows.len();
        let range_label = if count == 0 {
            format!("0 shown of {total}")
        } else {
            format!("{}-{} of {total}", offset + 1, offset + count)
        };
        Some(Self {
            total,
            offset,
            has_reference,
            range_label,
            rows,
        })
    }
}

struct StreamView {
    key: &'static str,
    object: String,
    link_label: String,
    header_title: String,
    open_link_label: String,
    open_hover: String,
    copy_hover: String,
    excerpt: Option<String>,
    is_stderr: bool,
}

impl StreamView {
    fn from_value(
        stream: &Value,
        key: &'static str,
        label: &'static str,
        short_label: &'static str,
        is_stderr: bool,
    ) -> Self {
        let object = s(stream, "object").to_owned();
        let bytes_label = format_bytes(&stream["bytes"]);
        let link_label = format!("{label} · {bytes_label}");
        let excerpt = stream["excerpt"]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(|text| {
                let trimmed = text.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    text.to_owned()
                } else {
                    trimmed.to_owned()
                }
            });
        let excerpt_complete = stream["excerpt_complete"].as_bool();
        let header_title = if excerpt_complete == Some(false) {
            format!("{short_label} · excerpt")
        } else {
            short_label.to_owned()
        };
        let open_link_label = format!("{bytes_label} ↗");
        let open_hover = if object.is_empty() {
            format!("Open full {label}")
        } else {
            format!("Open full {label} · {object}")
        };
        let copy_hover = format!("Copy {short_label} excerpt");
        Self {
            key,
            object,
            link_label,
            header_title,
            open_link_label,
            open_hover,
            copy_hover,
            excerpt,
            is_stderr,
        }
    }
}

struct SuppliedFileView {
    name: String,
    reference: String,
    is_object: bool,
    link_label: String,
    pres: crate::desktop::renderers::FormatPresentation,
    pres_hover: String,
}

struct CapturedOutputView {
    name: String,
    object: String,
    link_label: String,
    pres: crate::desktop::renderers::FormatPresentation,
    pres_hover: String,
}

struct ReceiptDetailView {
    receipt: String,
    argv0: String,
    status_text: String,
    status_tone: Color32,
    origin: String,
    origin_is_persona: bool,
    actor: String,
    elapsed_label: Option<String>,
    timing_hover: Option<String>,
    working_directory: Option<String>,
    directory_mode: Option<String>,
    is_local: bool,
    installed_program_link: String,
    installation: String,
    intent: Value,
    arguments: Vec<String>,
    error: Option<String>,
    file_errors: Vec<String>,
    host_executable: Option<String>,
    receiving_launcher: bool,
    executable_sha256: Option<(String, String)>,
    files_supplied: Vec<SuppliedFileView>,
    stdin: Option<(String, String)>,
    outputs_meta: Option<String>,
    outputs: Vec<CapturedOutputView>,
    stdout: StreamView,
    stderr: StreamView,
}

impl ReceiptDetailView {
    fn from_value(v: &Value) -> Option<Self> {
        if !v.is_object() {
            return None;
        }
        let r = &v["result"];
        let receipt = s(v, "receipt").to_owned();
        let argv0 = s(r, "argv0").to_owned();
        let is_local = r["engine"] == "local";
        let (elapsed_label, timing_hover) = match (r["started"].as_i64(), r["finished"].as_i64()) {
            (Some(started), Some(finished)) if finished >= started => {
                let label = format_elapsed_secs(finished - started);
                let hover = format!(
                    "Elapsed {label} · started {} · finished {}",
                    time_label(started),
                    time_label(finished),
                );
                (Some(label), Some(hover))
            }
            _ => (None, None),
        };
        let working_directory = r["host"]["working_directory"]
            .as_str()
            .map(str::trim)
            .filter(|dir| !dir.is_empty())
            .map(str::to_owned);
        let directory_mode = r["host"]["directory_mode"]
            .as_str()
            .map(str::trim)
            .filter(|mode| !mode.is_empty())
            .map(str::to_owned);
        let arguments = r["arguments"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, arg)| format!("{}  {}", i + 1, arg.as_str().unwrap_or("")))
            .collect();
        let file_errors = r["file_errors"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, value)| {
                format!("{name} · {}", value.as_str().unwrap_or("unavailable"))
            })
            .collect();
        let executable_sha256 = r["host"]["executable_sha256_before_launch"]
            .as_str()
            .map(|digest| {
                (
                    format!(
                        "SHA-256 before launch · {}",
                        digest.get(..12).unwrap_or(digest)
                    ),
                    digest.to_owned(),
                )
            });
        let files_supplied = r["files_supplied"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, file)| {
                let reference = s(file, "reference").to_owned();
                let is_object = reference.starts_with("object:");
                let pres = crate::desktop::renderers::probe_path(name, None);
                SuppliedFileView {
                    name: name.clone(),
                    reference,
                    is_object,
                    link_label: format!("{name}  ·  {}", format_bytes(&file["bytes"])),
                    pres,
                    pres_hover: format!("{} · {}", pres.display_name, pres.discipline),
                }
            })
            .collect();
        let stdin = r["stdin"]["reference"].as_str().map(|reference| {
            (
                reference.to_owned(),
                format!("Standard input  ·  {}", format_bytes(&r["stdin"]["bytes"])),
            )
        });
        let outputs: Vec<CapturedOutputView> = r["outputs"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, value)| {
                let pres = crate::desktop::renderers::probe_path(name, None);
                CapturedOutputView {
                    name: name.clone(),
                    object: s(value, "object").to_owned(),
                    link_label: format!("{name}  ·  {}", format_bytes(&value["bytes"])),
                    pres,
                    pres_hover: format!("{} · {}", pres.display_name, pres.discipline),
                }
            })
            .collect();
        let outputs_meta =
            (!outputs.is_empty()).then(|| counted(outputs.len() as u64, "file", "files"));
        Some(Self {
            receipt,
            installed_program_link: format!("Installed program · {argv0}"),
            argv0,
            status_text: exit_label(r),
            status_tone: exit_status_tone(r),
            origin: s(r, "origin").to_owned(),
            origin_is_persona: r["origin"] == "persona",
            actor: s(r, "actor").to_owned(),
            elapsed_label,
            timing_hover,
            working_directory,
            directory_mode,
            is_local,
            installation: s(r, "installation").to_owned(),
            intent: if is_local {
                Value::Null
            } else {
                r["intent"].clone()
            },
            arguments,
            error: r["error"].as_str().map(str::to_owned),
            file_errors,
            host_executable: r["host"]["executable"].as_str().map(str::to_owned),
            receiving_launcher: r["host"]["receiving_environment"] == "receiving_launcher",
            executable_sha256,
            files_supplied,
            stdin,
            outputs_meta,
            outputs,
            stdout: StreamView::from_value(
                &r["stdout"],
                "stdout",
                "Standard output",
                "stdout",
                false,
            ),
            stderr: StreamView::from_value(
                &r["stderr"],
                "stderr",
                "Standard error",
                "stderr",
                true,
            ),
        })
    }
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
    history: Option<HistoryPageView>,
    page_reference: Option<String>,
    detail: Option<ReceiptDetailView>,
    installations_key: Option<(u64, usize)>,
    installations_cache: Vec<CachedInstallation>,
    assets_key: Option<(u64, usize)>,
    assets_cache: Vec<CachedAsset>,
    filtered_assets_key: Option<((u64, usize), String)>,
    filtered_assets: Vec<usize>,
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
        self.history = None;
        self.detail = None;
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
                self.installations_key = None;
                self.tab = Tab::Run;
            }
            Some(Pending::Run) => {
                self.detail = ReceiptDetailView::from_value(&v);
                self.history = None;
                self.tab = Tab::History;
            }
            Some(Pending::List) => {
                // A pasted exact receipt can be opened immediately. A different
                // edition or an empty page must not inherit the previous detail.
                self.detail = ReceiptDetailView::from_value(&v["selected"]);
                self.history = HistoryPageView::from_value(&v);
            }
            Some(Pending::Inspect) => {
                self.detail = ReceiptDetailView::from_value(&v["selected"]);
            }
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
        self.detail = None;
        if !detail {
            self.page_reference = reference.clone();
            self.history = None;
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
        let history_count = self.history.as_ref().map(|h| h.total);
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
                    && self.history.is_none()
                    && self.pending.is_none()
                    && !app.busy
                    && (tab_changed || (self.detail.is_none() && self.error.is_none()))
                    && self.detail.is_none()
                {
                    let anchor = (!self.filter.trim().is_empty()).then(|| self.filter.trim().into());
                    self.lookup(ui, app, anchor, 0, false);
                }
                ui.add_space(6.0_f32);
                if self.pending.is_some() {
                    ui.horizontal(|ui| {
                        design::inline_calm_spinner(ui, 14.0_f32, TEAL);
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
                        let footer_h = 46.0_f32;
                        let scroll_h = (ui.available_height() - footer_h).max(110.0_f32);
                        egui::ScrollArea::vertical()
                            .id_salt(("command-form", matches!(self.tab, Tab::Install)))
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_enabled_ui(enabled, |ui| match self.tab {
                                    Tab::Install => self.install_form(ui),
                                    Tab::Run => self.run_form(ui, app),
                                    Tab::History => {}
                                });
                            });
                        ui.add_space(4.0_f32);
                        design::divider_h(ui);
                        ui.add_space(6.0_f32);
                        let (primary_label, primary_valid) = match self.tab {
                            Tab::Install => {
                                let engine = self.engine.unwrap_or(Engine::Python);
                                let has_src = if self.from_library {
                                    !self.retained.trim().is_empty()
                                } else {
                                    !self.local.trim().is_empty()
                                };
                                ("Install command", engine != Engine::Wasi || has_src)
                            }
                            Tab::Run => (
                                "Run command",
                                !self.installations_cache.is_empty()
                                    && !self.installation.is_empty()
                                    && self.run_inputs_valid(),
                            ),
                            Tab::History => ("", false),
                        };
                        let can_submit = enabled && primary_valid;
                        let cmd_enter = can_submit
                            && !popup_open_before
                            && !egui::Popup::is_any_open(ctx)
                            && !app.workspace_find.open
                            && ctx.memory(|m| m.top_modal_layer().is_none())
                            && ctx.input_mut(|i| {
                                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                            });
                        let mut trigger_submit = cmd_enter;
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 7.0_f32;
                                if ui
                                    .add_enabled_ui(can_submit, |ui| {
                                        theme::primary_btn(ui, primary_label)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    trigger_submit = true;
                                }
                                if theme::ghost_btn(ui, "Close").clicked() {
                                    open = false;
                                }
                                ui.with_layout(
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                                        let submit_key = if cfg!(target_os = "macos") {
                                            "⌘↵"
                                        } else {
                                            "Ctrl+↵"
                                        };
                                        design::paint_keycap(ui, submit_key, p);
                                        ui.label(
                                            RichText::new(if self.tab == Tab::Install {
                                                "to install"
                                            } else {
                                                "to run"
                                            })
                                            .size(11.0_f32)
                                            .color(p.muted),
                                        );
                                    },
                                );
                            });
                        });
                        if trigger_submit {
                            match self.tab {
                                Tab::Install => self.submit_install(ui, app),
                                Tab::Run => self.submit_run(ui, app),
                                Tab::History => {}
                            }
                        }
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
        {
            if scrim_resp.clicked() {
                open = false;
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                // Two-step Escape: first blurs focused input / clears active filter; second closes.
                let had_focus = ctx.wants_keyboard_input();
                if had_focus {
                    ctx.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id);
                        }
                    });
                } else if self.tab == Tab::History && !self.filter.trim().is_empty() {
                    self.filter.clear();
                    self.page_reference = None;
                    self.history = None;
                    self.detail = None;
                } else {
                    open = false;
                }
            }
        }
        self.open &= open;
    }
    fn submit_install(&mut self, ui: &Ui, app: &mut App) {
        let engine = self.engine.unwrap_or(Engine::Python);
        let retained = self
            .from_library
            .then(|| self.retained.trim().to_owned())
            .filter(|s| !s.is_empty());
        let local = (!self.from_library)
            .then(|| self.local.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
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
    fn submit_run(&mut self, ui: &Ui, app: &mut App) {
        let files: BTreeMap<&str, &str> = self
            .files
            .iter()
            .map(|(name, reference)| (name.as_str(), reference.trim()))
            .collect();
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
    fn run_inputs_valid(&self) -> bool {
        let files_ok = if self.files.len() <= 16 {
            self.files.iter().enumerate().all(|(i, (name, reference))| {
                !name.is_empty()
                    && !reference.trim().is_empty()
                    && !self.files[..i].iter().any(|(prev, _)| prev == name)
            })
        } else {
            let mut seen = BTreeSet::new();
            self.files.iter().all(|(name, reference)| {
                !name.is_empty()
                    && !reference.trim().is_empty()
                    && seen.insert(name.as_str())
            })
        };
        files_ok && self.outputs.iter().all(|path| !path.is_empty())
    }
    fn install_form(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        design::section_header(ui, "Install portable command", None);
        let engine = self.engine.get_or_insert(Engine::Python);
        design::segmented_tabs(
            ui,
            "command-bench-engine",
            engine,
            &[
                (Engine::Python, "Python", None),
                (Engine::Wasi, "WASI program", None),
                (Engine::Ngspice, "ngspice", None),
            ],
            None,
        );
        ui.add_space(7.0_f32);
        let engine = self.engine.unwrap_or(Engine::Python);
        let desc = if engine == Engine::Wasi {
            "Select a module with an exported _start function and memory."
        } else if engine == Engine::Python {
            "CPython 3.12 with its bundled standard library. Studio checks the published module and runs its version command."
        } else {
            "Studio verifies the published simulator and runs its version command. An exact local copy can also supply the package."
        };
        ui.add(egui::Label::new(RichText::new(desc).size(theme::SMALL_TEXT).color(p.muted)).wrap());
        ui.add_space(5.0_f32);
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.from_library, false, "Local file");
            ui.radio_value(&mut self.from_library, true, "Retained bytes");
        });
        ui.add_space(4.0_f32);
        if self.from_library {
            ui.add(
                egui::TextEdit::singleline(&mut self.retained)
                    .hint_text("asset:…@revision or object:…")
                    .desired_width(f32::INFINITY),
            );
        } else {
            let picking = self.file_picker.is_some();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if ui
                        .add_enabled(
                            !picking,
                            egui::Button::new(if picking { "Choosing…" } else { "Browse…" })
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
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
                    ui.add(
                        egui::TextEdit::singleline(&mut self.local)
                            .hint_text(if engine == Engine::Wasi {
                                "Path to a .wasm or .wat file"
                            } else {
                                "Leave empty to download the published release"
                            })
                            .desired_width(ui.available_width().max(80.0_f32)),
                    );
                });
            });
        }
    }
    fn ensure_installations_cache(&mut self, app: &App) {
        let records = app.records("installations");
        let key = (app.home_index.generation, records.len());
        if self.installations_key == Some(key) {
            return;
        }
        self.installations_cache.clear();
        for record in records {
            if record["body"]["format"] != "portable-command-v1" {
                continue;
            }
            let Some(reference) = serde_json::from_value::<ai_personas::neural::store::Reference>(
                record["reference"].clone(),
            )
            .ok()
            .map(|r| r.handle()) else {
                continue;
            };
            let body = &record["body"];
            let name = s(body, "name").to_owned();
            let engine = s(body, "engine");
            let label = format!("{name} · {engine}");
            self.installations_cache.push(CachedInstallation {
                reference,
                name,
                label,
            });
        }
        self.installations_key = Some(key);
    }

    fn ensure_filtered_assets(&mut self, app: &App) {
        let key = (app.home_index.generation, app.snapshot.assets.len());
        if self.assets_key != Some(key) {
            self.assets_cache.clear();
            self.assets_cache.reserve(app.snapshot.assets.len());
            for asset in &app.snapshot.assets {
                let path = s(&asset["body"], "path");
                let reference = s(asset, "reference");
                let rev = &asset["revision"];
                self.assets_cache.push(CachedAsset {
                    reference: reference.to_owned(),
                    path: path.to_owned(),
                    path_lower: path.to_lowercase(),
                    label: format!("{path} · v{rev}"),
                });
            }
            self.assets_key = Some(key);
            self.filtered_assets_key = None;
        }
        let needs_filter = match &self.filtered_assets_key {
            Some((cached_key, cached_filter)) => {
                *cached_key != key || cached_filter != &self.asset_filter
            }
            None => true,
        };
        if needs_filter {
            let needle = self.asset_filter.to_lowercase();
            self.filtered_assets.clear();
            if needle.is_empty() {
                self.filtered_assets.extend(0..self.assets_cache.len());
            } else {
                for (idx, item) in self.assets_cache.iter().enumerate() {
                    if item.path_lower.contains(&needle) {
                        self.filtered_assets.push(idx);
                    }
                }
            }
            self.filtered_assets_key = Some((key, self.asset_filter.clone()));
        }
    }

    fn run_form(&mut self, ui: &mut Ui, app: &mut App) {
        self.ensure_installations_cache(app);
        if self.installation.is_empty() {
            if let Some(first) = self.installations_cache.first() {
                self.installation = first.reference.clone();
            }
        }
        let p = theme::palette(ui);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if (!self.arguments.is_empty()
                    || !self.files.is_empty()
                    || !self.outputs.is_empty()
                    || !self.stdin.is_empty())
                    && theme::ghost_btn(ui, "Clear form").clicked()
                {
                    self.arguments.clear();
                    self.files.clear();
                    self.outputs.clear();
                    self.stdin.clear();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(design::caption("Installed command", p.muted));
                });
            });
        });
        ui.add_space(4.0_f32);
        if self.installations_cache.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No portable commands installed",
                "Install Python, ngspice, or a WASI module to run reproducible commands in this workspace.",
                |ui| {
                    if theme::tinted_btn(ui, "Choose a command to install", TEAL).clicked() {
                        self.tab = Tab::Install;
                    }
                },
            );
            return;
        }
        let selected_installation = &mut self.installation;
        let cached_installations = &self.installations_cache;
        let selected_text = cached_installations
            .iter()
            .find(|item| item.reference == *selected_installation)
            .map(|item| item.name.as_str())
            .unwrap_or("Select command");
        egui::ComboBox::from_id_salt("command-installation")
            .width(ui.available_width().min(500.0_f32))
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                for item in cached_installations {
                    let is_selected = *selected_installation == item.reference;
                    if ui
                        .selectable_label(is_selected, &item.label)
                        .on_hover_text(&item.reference)
                        .clicked()
                    {
                        *selected_installation = item.reference.clone();
                    }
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
                if ui.available_width() >= 360.0_f32 {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                            let usable = ui.available_width().max(120.0_f32);
                            let gap = ui.spacing().item_spacing.x;
                            let name_w = ((usable - gap) * 0.36_f32).clamp(80.0_f32, 240.0_f32);
                            let ref_w = (usable - gap - name_w).max(60.0_f32);
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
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
                            });
                        });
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
        let mut picked_asset: Option<(String, String)> = None;
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Add file reference").clicked() {
                self.files.push(Default::default());
            }
            egui::containers::menu::MenuButton::new("Choose library file").ui(ui, |ui| {
                ui.set_min_width(240.0_f32);
                ui.set_max_width(420.0_f32);
                ui.add(
                    egui::TextEdit::singleline(&mut self.asset_filter)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filter paths"),
                );
                self.ensure_filtered_assets(app);
                if self.filtered_assets.is_empty() {
                    ui.weak("No matching library files.");
                } else {
                    let row_h = (ui.text_style_height(&egui::TextStyle::Button)
                        + ui.spacing().button_padding.y * 2.0_f32)
                        .max(ui.spacing().interact_size.y);
                    egui::ScrollArea::vertical()
                        .id_salt("bench-library")
                        .max_height(185.0_f32)
                        .show_rows(ui, row_h, self.filtered_assets.len(), |ui, range| {
                            let row_w = ui.available_width().max(200.0_f32);
                            for &idx in &self.filtered_assets[range] {
                                let asset = &self.assets_cache[idx];
                                if ui
                                    .add_sized(
                                        [row_w, row_h],
                                        egui::Button::new(&asset.label).truncate(),
                                    )
                                    .on_hover_text(&asset.path)
                                    .clicked()
                                {
                                    picked_asset =
                                        Some((asset.reference.clone(), asset.path.clone()));
                                    ui.close();
                                }
                            }
                        });
                }
            });
        });
        if let Some((reference, path)) = picked_asset {
            self.mount(&reference, &path);
        }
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
        if !self.run_inputs_valid() {
            ui.add_space(4.0_f32);
            ui.weak("Give each mounted file a unique filename and reference, and name every requested output.");
        }
    }
    fn receipts(&mut self, ui: &mut Ui, app: &mut App) {
        let mut do_find = false;
        let mut do_clear = false;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if theme::tinted_btn(ui, "Find receipts", TEAL).clicked() {
                    do_find = true;
                }
                if !self.filter.is_empty()
                    && theme::ghost_btn(ui, "×")
                        .on_hover_text("Clear filter and show all receipts")
                        .clicked()
                {
                    do_clear = true;
                }
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .desired_width(ui.available_width().max(80.0_f32))
                        .hint_text("All activity, or filter by exact reference"),
                );
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_find = true;
                }
            });
        });
        if do_clear {
            self.filter.clear();
            self.lookup(ui, app, None, 0, false);
        } else if do_find {
            self.lookup(
                ui,
                app,
                (!self.filter.trim().is_empty()).then(|| self.filter.trim().into()),
                0,
                false,
            );
        }
        // ↑ / ↓ keyboard receipt navigation when History list is active and input isn't focused
        if !ui.ctx().wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.ctx().memory(|m| m.top_modal_layer().is_none())
        {
            let nav_delta = ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    Some(1_isize)
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    Some(-1_isize)
                } else {
                    None
                }
            });
            if let Some(delta) = nav_delta {
                let target_receipt = self.history.as_ref().and_then(|h| {
                    if h.rows.is_empty() {
                        return None;
                    }
                    let cur = self
                        .detail
                        .as_ref()
                        .and_then(|d| h.rows.iter().position(|r| r.receipt == d.receipt));
                    let next = match cur {
                        Some(idx) => {
                            if delta > 0 {
                                (idx + 1).min(h.rows.len() - 1)
                            } else {
                                idx.saturating_sub(1)
                            }
                        }
                        None => {
                            if delta > 0 {
                                0
                            } else {
                                h.rows.len() - 1
                            }
                        }
                    };
                    let candidate = h.rows[next].receipt.clone();
                    (self.detail.as_ref().map(|d| d.receipt.as_str()) != Some(candidate.as_str()))
                        .then_some(candidate)
                });
                if let Some(receipt) = target_receipt {
                    self.lookup(ui, app, Some(receipt), 0, true);
                }
            }
        }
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
                        egui::ScrollArea::vertical()
                            .id_salt((
                                "command-receipt-detail",
                                self.detail.as_ref().map_or("", |d| d.receipt.as_str()),
                            ))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if self.detail.is_none() {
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
                    if self.detail.is_some() {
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
        if let Some(history) = &self.history {
            let selected_receipt = self.detail.as_ref().map_or("", |d| d.receipt.as_str());
            let count = history.rows.len();
            if count > 0 && history.has_reference {
                ui.small("A matching byte address need not name this edition. An input file is not proof the program read it.");
                ui.add_space(4.0_f32);
            }
            for row in &history.rows {
                let is_selected = !row.receipt.is_empty() && row.receipt == selected_receipt;
                let row_fill = if is_selected { p.selection } else { p.field };
                let row_stroke = if is_selected {
                    Stroke::new(1.0_f32, p.border_for(p.accent))
                } else {
                    Stroke::new(0.85_f32, p.border)
                };
                ui.push_id(("command-receipt-row", row.receipt.as_str()), |ui| {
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
                                    RichText::new(&row.program)
                                        .strong()
                                        .size(13.5_f32)
                                        .color(p.text),
                                );
                                design::pill_tag(ui, &row.status_text, row.status_tone, true, true);
                            });
                            ui.add_space(2.0_f32);
                            if let Some(subtitle) = &row.static_subtitle {
                                ui.label(RichText::new(subtitle).size(11.5_f32).color(p.muted));
                            } else {
                                let actor = if row.origin_is_persona {
                                    app.label(&row.actor)
                                } else {
                                    row.actor.as_str()
                                };
                                ui.label(
                                    RichText::new(format!("{actor}  ·  {}", row.captured_label))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                            }
                        })
                        .response;
                    let click_resp = ui
                        .interact(
                            frame_resp.rect,
                            ui.id().with("select"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&row.receipt);
                    if click_resp.hovered() && !is_selected {
                        ui.painter().rect_stroke(
                            frame_resp.rect,
                            6,
                            Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.5_f32)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if click_resp.clicked() {
                        selected = Some(row.receipt.clone());
                    }
                    if let [hit] = row.matches.as_slice() {
                        ui.small(hit);
                    } else if !row.matches.is_empty() {
                        egui::CollapsingHeader::new(format!(
                            "Why this run matched · {}",
                            row.matches.len()
                        ))
                        .id_salt(("command-history-matches", row.receipt.as_str()))
                        .show(ui, |ui| {
                            for hit in &row.matches {
                                ui.small(hit);
                            }
                        });
                    }
                });
                ui.add_space(5.0_f32);
            }
            if history.total == 0 {
                ui.weak(if history.has_reference {
                    "No recorded run matches this reference."
                } else {
                    "No command runs recorded."
                });
            } else {
                let (prev, next) = design::editorial_pager(
                    ui,
                    &history.range_label,
                    history.offset > 0,
                    history.offset + count < history.total,
                );
                if prev {
                    page_nav = Some((self.page_reference.clone(), history.offset.saturating_sub(12)));
                } else if next {
                    page_nav = Some((self.page_reference.clone(), history.offset + count));
                }
            }
        } else if self.detail.is_none() {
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
        let Some(view) = self.detail.as_ref() else {
            return;
        };
        let p = theme::palette(ui);
        let mut load_as_new_run = false;
        let mut show: Option<(String, Option<(String, String)>)> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
            ui.label(
                RichText::new(&view.argv0)
                    .size(18.0_f32)
                    .strong()
                    .color(p.text),
            );
            design::pill_tag(ui, &view.status_text, view.status_tone, true, true);
            if let Some(elapsed) = &view.elapsed_label {
                let resp = design::pill_tag(ui, elapsed, p.muted, true, false);
                if let Some(hover) = &view.timing_hover {
                    resp.on_hover_text(hover);
                }
            }
            let name = if view.origin_is_persona {
                app.label(&view.actor)
            } else {
                view.actor.as_str()
            };
            ui.weak(format!("{} · {name}", view.origin))
                .on_hover_text(&view.actor);
        });
        if view.directory_mode.is_some() || view.working_directory.is_some() {
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if let Some(mode) = &view.directory_mode {
                    let (tone, hover) = match mode.as_str() {
                        "workspace" => (TEAL, "Shared workspace directory mode"),
                        "scratch" => (p.muted, "Isolated scratch directory mode"),
                        _ => (p.muted, "Working directory mode"),
                    };
                    design::pill_tag(ui, mode, tone, true, false).on_hover_text(hover);
                }
                if let Some(dir) = &view.working_directory {
                    ui.add(
                        egui::Label::new(
                            RichText::new(dir)
                                .monospace()
                                .size(11.5_f32)
                                .color(p.muted),
                        )
                        .truncate()
                        .selectable(true),
                    )
                    .on_hover_text(dir);
                }
            });
        }
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.collapsing("Arguments", |ui| {
                for arg in &view.arguments {
                    ui.add(
                        egui::Label::new(RichText::new(arg).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
            });
            if !view.is_local
                && ui
                    .small_button("Load as new run")
                    .on_hover_text("Edit these exact inputs and arguments before running again")
                    .clicked()
            {
                load_as_new_run = true;
            }
        });
        if let Some(error) = &view.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        for file_error in &view.file_errors {
            ui.colored_label(ui.visuals().error_fg_color, file_error);
        }
        ui.collapsing("Program and input files", |ui| {
            if view.is_local {
                if let Some(path) = &view.host_executable {
                    ui.label(if view.receiving_launcher {
                        "Receiving launcher · resolves the requested program"
                    } else {
                        "Local executable"
                    });
                    ui.monospace(path);
                    if let Some((short_label, digest)) = &view.executable_sha256 {
                        ui.small(short_label).on_hover_text(digest);
                    }
                } else {
                    ui.weak("No executable resolved");
                }
            } else if ui
                .link(&view.installed_program_link)
                .on_hover_text(&view.installation)
                .clicked()
            {
                show = Some((view.installation.clone(), None));
            }
            for file in &view.files_supplied {
                ui.horizontal_wrapped(|ui| {
                    design::pill_tag(ui, file.pres.tag, file.pres.color, true, false)
                        .on_hover_text(&file.pres_hover);
                    if ui
                        .link(&file.link_label)
                        .on_hover_text(&file.reference)
                        .clicked()
                    {
                        let binding = file
                            .is_object
                            .then(|| (view.receipt.clone(), file.name.clone()));
                        show = Some((file.reference.clone(), binding));
                    }
                });
            }
            if let Some((reference, label)) = &view.stdin {
                if ui.link(label).on_hover_text(reference).clicked() {
                    show = Some((reference.clone(), None));
                }
            }
        });
        if let Some(outputs_meta) = &view.outputs_meta {
            ui.add_space(4.0_f32);
            design::section_header(ui, "Captured outputs", Some(outputs_meta));
            for output in &view.outputs {
                ui.horizontal_wrapped(|ui| {
                    design::pill_tag(ui, output.pres.tag, output.pres.color, true, false)
                        .on_hover_text(&output.pres_hover);
                    if ui.link(&output.link_label).clicked() {
                        show = Some((
                            output.object.clone(),
                            Some((view.receipt.clone(), output.name.clone())),
                        ));
                    }
                });
            }
        }
        ui.add_space(6.0_f32);
        design::section_header(ui, "Streams & receipt", None);
        ui.horizontal_wrapped(|ui| {
            for stream in [&view.stdout, &view.stderr] {
                if ui
                    .add_enabled(
                        !stream.object.is_empty(),
                        egui::Link::new(&stream.link_label),
                    )
                    .on_hover_text(&stream.open_hover)
                    .clicked()
                {
                    show = Some((stream.object.clone(), None));
                }
            }
            if ui.link("Full receipt").clicked() {
                show = Some((view.receipt.clone(), None));
            }
            if ui.small_button("Copy receipt").clicked() {
                ui.ctx().copy_text(view.receipt.clone());
            }
        });
        stream_excerpt_box(ui, &view.receipt, &view.stdout, &mut show);
        stream_excerpt_box(ui, &view.receipt, &view.stderr, &mut show);
        if load_as_new_run {
            let intent = self
                .detail
                .as_ref()
                .map(|d| d.intent.clone())
                .unwrap_or(Value::Null);
            match serde_json::from_value::<Run>(intent) {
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
        if let Some((reference, source)) = show {
            self.open = false;
            app.open_named_resource(ui.ctx(), reference, source);
        }
    }
}
fn stream_excerpt_box(
    ui: &mut Ui,
    receipt_id: &str,
    stream: &StreamView,
    show: &mut Option<(String, Option<(String, String)>)>,
) {
    let Some(excerpt) = stream.excerpt.as_deref() else {
        return;
    };
    let p = theme::palette(ui);
    let base_well = if p.dark { p.plinth } else { p.field };
    let (fill, border, header_fill, header_ink, body_ink, divider_color) = if stream.is_stderr {
        let fill = base_well.lerp_to_gamma(
            theme::CORAL,
            if p.dark { 0.08_f32 } else { 0.05_f32 },
        );
        let header_fill = p.wash(theme::CORAL);
        let coral_border = p.border_for(theme::CORAL);
        (
            fill,
            coral_border,
            header_fill,
            p.ink_on(theme::CORAL, header_fill),
            p.ink_on(theme::CORAL, fill),
            coral_border,
        )
    } else {
        (
            base_well,
            p.border,
            p.header,
            p.muted,
            p.ink_on(p.text, base_well),
            p.hairline,
        )
    };
    ui.add_space(5.0_f32);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(6)
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            let box_w = ui.available_width().max(120.0_f32);
            ui.set_width(box_w);
            egui::Frame::new()
                .fill(header_fill)
                .corner_radius(egui::CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(egui::Margin::symmetric(9, 3))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Sides::new().height(22.0_f32).shrink_left().show(
                        ui,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&stream.header_title)
                                        .monospace()
                                        .size(11.5_f32)
                                        .strong()
                                        .color(header_ink),
                                )
                                .truncate(),
                            );
                        },
                        |ui| {
                            // Right side of egui::Sides lays out RTL: add rightmost item first.
                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Copy").size(11.5_f32))
                                        .small()
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(&stream.copy_hover)
                                .clicked()
                            {
                                ui.ctx().copy_text(excerpt.to_owned());
                            }
                            if !stream.object.is_empty()
                                && ui
                                    .link(
                                        RichText::new(&stream.open_link_label)
                                            .size(11.5_f32)
                                            .color(header_ink),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(&stream.open_hover)
                                    .clicked()
                            {
                                *show = Some((stream.object.clone(), None));
                            }
                        },
                    );
                });
            let (div_rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width().max(1.0_f32), 1.0_f32),
                egui::Sense::hover(),
            );
            ui.painter().hline(
                div_rect.x_range(),
                div_rect.center().y,
                Stroke::new(1.0_f32, divider_color),
            );
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(9, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt(("command-stream-excerpt", receipt_id, stream.key))
                        .max_height(120.0_f32)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt)
                                        .monospace()
                                        .size(12.0_f32)
                                        .color(body_ink),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        });
                });
        });
}
fn format_elapsed_secs(secs: i64) -> String {
    if secs <= 0 {
        "<1s".to_owned()
    } else if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {rem}s")
        }
    } else {
        let hrs = secs / 3600;
        let mins = (secs % 3600) / 60;
        format!("{hrs}h {mins}m")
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
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                        ui.add(
                            egui::TextEdit::singleline(value)
                                .desired_width(ui.available_width().max(80.0_f32))
                                .hint_text(hint),
                        );
                    });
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
