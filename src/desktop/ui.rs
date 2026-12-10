use super::{
    backend::{self, Action, Appearance, Event, Input, PersonaDraft, Preferences, Setup, View},
    design, document,
    file_picker::AsyncFilePicker,
    fmt::counted,
    journal::{self, CodexPaths},
    providers::{ApiProvider, Selection},
    theme::{self, Icon},
};
use eframe::egui::{self, Color32, RichText, Ui};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[path = "browser.rs"]
mod browser;
#[path = "society.rs"]
mod society;
#[path = "studio.rs"]
mod studio;
#[path = "navigation.rs"]
mod navigation;
#[path = "personas.rs"]
mod personas;
#[path = "responsibilities.rs"]
mod responsibilities;
#[path = "fragment_map.rs"]
mod fragment_map;

#[derive(Clone)]
enum Folder {
    Progress,
    Helpers,
    Workspace,
    Runtime,
    Codex,
    HostHome,
    CodexHome,
    Export(String),
}
enum Dialog {
    Task,
    Feedback {
        work: String,
        participants: Vec<Value>,
        items: Vec<Value>,
    },
    Answer { work: String, question: Value },
    Amend(String),
    Account,
    OpenWorkspace,
}
#[derive(Clone, Copy, PartialEq)]
enum LibraryScope {
    All,
    Recent,
    Unfinished,
}
pub struct App {
    _signals: Option<tokio::runtime::Runtime>,
    tx: mpsc::Sender<Input>,
    rx: mpsc::Receiver<Event>,
    view: View,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    progress: String,
    helper_dir: String,
    workspace: String,
    existing_runtime: String,
    operator: String,
    codex: CodexPaths,
    native: bool,
    provider_editor: ApiProvider,
    provider_key: String,
    provider_model: String,
    provider_effort: String,
    provider_max: String,
    provider_manual: bool,
    preserve_provider_models: bool,
    preserved_provider_effort: String,
    model: String,
    effort: String,
    manual: bool,
    personas: Vec<PersonaDraft>,
    setup_step: usize,
    dialog: Option<Dialog>,
    text: String,
    basis: String,
    feedback_persona: String,
    replaced: Vec<String>,
    amend_scope: String,
    tab: usize,
    focus_files: bool,
    file_viewer: super::artifacts::Viewer,
    preferences: Preferences,
    restore_window_size: Option<egui::Vec2>,
    show_preferences: bool,
    auth_url: Option<String>,
    auth_code: Option<String>,
    file_picker: AsyncFilePicker<Folder>,
    closing: bool,
    allow_close: bool,
    running_since: Option<Instant>,
    choose_progress: bool,
    choices: Vec<journal::SavedWorkspace>,
    workspace_filter: String,
    library_scope: LibraryScope,
    browse_selected: Option<PathBuf>,
    task_filter: String,
    conversation_filter: String,
    conversation_persona: Option<String>,
    conversation_channel: usize,
    conversation_mode: usize,
    conversation_route: Option<(String, String)>,
    conversation_both_directions: bool,
    conversation_page: usize,
    conversation_target: Option<String>,
    highlight_message: Option<String>,
    scroll_to_message: bool,
    conversation_inputs: bool,
    overview_filter: String,
    persona_filter: String,
    profile_filter: String,
    profile_tab: usize,
    profile_history: bool,
    profile_persona: Option<String>,
    inspected_persona: Option<String>,
    show_session_strip: bool,
    show_persona_properties: bool,
    initialized: bool,
}
impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        progress: Option<PathBuf>,
        helpers: Option<PathBuf>,
    ) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let (tx, rx) = backend::start(cc.egui_ctx.clone());
        // A terminal interrupt uses the same durable pause-and-close path as
        // the window button. Runtime work lives in independently owned helpers.
        let signals = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .ok();
        if let Some(runtime) = &signals {
            let tx = tx.clone();
            runtime.spawn(async move {
                #[cfg(unix)]
                {
                    use tokio::signal::unix::{signal, SignalKind};
                    if let (Ok(mut interrupt), Ok(mut terminate)) = (
                        signal(SignalKind::interrupt()),
                        signal(SignalKind::terminate()),
                    ) {
                        tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
                        let _ = tx.send(Input::Action(Action::Close));
                    }
                }
                #[cfg(not(unix))]
                {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        let _ = tx.send(Input::Action(Action::Close));
                    }
                }
            });
        }
        let root = progress.unwrap_or_else(|| {
            let choices = journal::candidates();
            choices
                .iter()
                .find(|p| p.join("progress.json").exists())
                .cloned()
                .or_else(|| choices.into_iter().next())
                .unwrap_or_default()
        });
        let home = ai_personas::platform::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let codex = super::helpers::codex(None).unwrap_or(CodexPaths {
            executable: String::new(),
            host_home: home.clone(),
            codex_home: format!("{home}/.codex"),
        });
        let mut app = Self {
            _signals: signals,
            tx,
            rx,
            view: View::default(),
            busy: false,
            error: None,
            notice: None,
            progress: root.to_string_lossy().into_owned(),
            helper_dir: helpers
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            workspace: root.join("workspace").to_string_lossy().into_owned(),
            existing_runtime: String::new(),
            operator: "local-operator".into(),
            native: codex.executable.is_empty(),
            provider_editor: ApiProvider::OpenAi,
            provider_key: String::new(),
            provider_model: String::new(),
            provider_effort: "default".into(),
            provider_max: String::new(),
            provider_manual: true,
            preserve_provider_models: true,
            preserved_provider_effort: String::new(),
            codex,
            model: String::new(),
            effort: String::new(),
            manual: false,
            personas: vec![
                PersonaDraft {
                    name: "Persona 1".into(),
                    ..Default::default()
                },
                PersonaDraft {
                    name: "Persona 2".into(),
                    ..Default::default()
                },
            ],
            setup_step: 0,
            dialog: None,
            text: String::new(),
            basis: String::new(),
            feedback_persona: String::new(),
            replaced: vec![],
            amend_scope: String::new(),
            tab: 5,
            focus_files: false,
            file_viewer: super::artifacts::Viewer::new(&cc.egui_ctx, cc.gl.as_ref()),
            preferences: Preferences::default(),
            restore_window_size: None,
            show_preferences: false,
            auth_url: None,
            auth_code: None,
            file_picker: AsyncFilePicker::new(),
            closing: false,
            allow_close: false,
            running_since: None,
            choose_progress: false,
            choices: vec![],
            workspace_filter: String::new(),
            library_scope: LibraryScope::All,
            browse_selected: None,
            task_filter: String::new(),
            conversation_filter: String::new(),
            conversation_persona: None,
            conversation_channel: 0,
            conversation_mode: 0,
            conversation_route: None,
            conversation_both_directions: false,
            conversation_page: 0,
            conversation_target: None,
            highlight_message: None,
            scroll_to_message: false,
            conversation_inputs: false,
            overview_filter: String::new(),
            persona_filter: String::new(),
            profile_filter: String::new(),
            profile_tab: 0,
            profile_history: false,
            profile_persona: None,
            inspected_persona: None,
            show_session_strip: false,
            show_persona_properties: false,
            initialized: false,
        };
        app.apply_style(&cc.egui_ctx);
        if !app.progress.is_empty() {
            app.open();
        }
        app
    }
    fn send(&mut self, a: Action) {
        if let Action::Development(persona) = &a {
            self.inspected_persona = Some(persona.clone());
            self.profile_persona = Some(persona.clone());
            self.view.development = Value::Null;
        }
        if matches!(&a, Action::AmendSnapshot(_)) {
            self.view.amendment = Value::Null;
            self.text.clear();
            self.amend_scope.clear();
        }
        self.busy = true;
        self.error = None;
        let _ = self.tx.send(Input::Action(a));
    }
    fn open(&mut self) {
        self.choose_progress = false;
        self.initialized = false;
        self.view = View::default();
        self.notice = None;
        self.dialog = None;
        self.show_persona_properties = false;
        self.tab = 5;
        self.task_filter.clear();
        self.conversation_filter.clear();
        self.conversation_persona = None;
        self.conversation_route = None;
        self.conversation_both_directions = false;
        self.conversation_page = 0;
        self.conversation_target = None;
        self.highlight_message = None;
        self.scroll_to_message = false;
        self.conversation_inputs = false;
        self.overview_filter.clear();
        self.persona_filter.clear();
        self.profile_persona = None;
        self.inspected_persona = None;
        self.setup_step = 0;
        self.workspace = PathBuf::from(&self.progress)
            .join("workspace")
            .to_string_lossy()
            .into_owned();
        self.auth_url = None;
        self.auth_code = None;
        self.model.clear();
        self.effort.clear();
        self.manual = false;
        self.send(Action::Open {
            root: journal::expand(&PathBuf::from(&self.progress)),
            helpers: (!self.helper_dir.is_empty())
                .then(|| journal::expand(&PathBuf::from(&self.helper_dir))),
        });
    }
    fn discover(&mut self) {
        self.choose_progress = true;
        if self.view.progress.is_some() {
            self.browse_selected = Some(self.view.root.clone());
        }
        self.send(Action::Discover(journal::expand(&PathBuf::from(
            &self.progress,
        ))));
    }
    fn apply_style(&self, ctx: &egui::Context) {
        theme::apply(
            ctx,
            matches!(self.preferences.appearance, Appearance::Dark),
            self.preferences.zoom,
        );
    }
    fn picker(&mut self, ctx: &egui::Context, kind: Folder, file: bool) {
        let start = PathBuf::from(&self.workspace);
        if file {
            self.file_picker
                .pick_file(kind, ctx, |d| d.set_directory(start));
        } else {
            self.file_picker
                .pick_folder(kind, ctx, |d| d.set_directory(start));
        }
    }
    fn events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Workspaces(choices) => {
                    self.busy = false;
                    self.choices = choices;
                    if !self
                        .choices
                        .iter()
                        .any(|w| Some(&w.root) == self.browse_selected.as_ref())
                    {
                        self.browse_selected = self.choices.first().map(|w| w.root.clone());
                    }
                }
                Event::View(view) => {
                    if !self.initialized {
                        if let Some(p) = &view.progress {
                            self.operator = p
                                .operator
                                .clone()
                                .unwrap_or_else(|| "local-operator".into());
                            if let Some(c) = &view.codex {
                                self.codex = c.clone();
                            }
                            self.native = view.native;
                            if let Some(provider) = view.api_provider {
                                self.provider_editor = provider;
                                if let Some(selection) = view.provider_defaults.get(&provider) {
                                    self.provider_model = selection.model.clone();
                                    self.provider_effort = selection.effort.clone();
                                    self.provider_max = selection.max_output_tokens.map(|n| n.to_string()).unwrap_or_default();
                                    self.model = selection.model.clone();
                                    self.effort = selection.effort.clone();
                                }
                            }
                            self.progress = view.root.to_string_lossy().into_owned();
                            if let Some(model) = view.saved_settings["model"].as_str() {
                                self.model = model.into();
                                self.effort = s(&view.saved_settings, "effort").into();
                            }
                            if let Some(seeds) = view.preview["persona_seeds"].as_object() {
                                self.personas = seeds
                                    .values()
                                    .map(|p| PersonaDraft {
                                        name: s(p, "label").into(),
                                        profile: s(p, "text").into(),
                                        model: s(p, "model").into(),
                                        effort: s(p, "effort").into(),
                                        provider: ApiProvider::ALL.into_iter().find(|provider| serde_json::to_value(provider.mode()).ok().as_ref() == Some(&p["provider"]["mode"])),
                                        max_output_tokens: p["provider"]["max_output_tokens"].as_u64(),
                                        manual: true,
                                    })
                                    .collect();
                                if let Some(path) =
                                    view.preview["setup"]["working_directory"].as_str()
                                {
                                    self.workspace = path.into();
                                }
                            }
                            if self.workspace.is_empty() {
                                self.workspace =
                                    view.root.join("workspace").to_string_lossy().into_owned();
                            }
                            self.initialized = true;
                        }
                    }
                    if self.model.is_empty() {
                        if let Some(m) = models(&view.models)
                            .iter()
                            .find(|m| m["is_default"] == true)
                            .or_else(|| models(&view.models).first())
                        {
                            self.model = s(m, "slug").into();
                            self.effort = m["default_effort"].as_str().unwrap_or("medium").into();
                        }
                    }
                    if self.view.running.is_none() && view.running.is_some() {
                        self.running_since = Some(Instant::now());
                        self.notice = None;
                    }
                    if !self.view.closing && view.closing { self.notice = None; }
                    if view.running.is_none() {
                        self.running_since = None;
                    }
                    if !view.login {
                        self.auth_url = None;
                        self.auth_code = None;
                    }
                    if self.view.amendment.is_null() && !view.amendment.is_null() {
                        self.amend_scope =
                            serde_json::to_string_pretty(&view.amendment["current_scope"])
                                .unwrap_or_default();
                        self.text = s(&view.amendment["current_scope"], "request").into();
                    }
                    self.view = *view;
                    self.closing = self.view.closing;
                }
                Event::Error(e) => {
                    self.error = Some(e);
                }
                Event::Notice(n) => {
                    self.notice = Some(n);
                }
                Event::Idle => self.busy = false,
                Event::Authorization { url, code } => {
                    ctx.open_url(egui::OpenUrl::new_tab(url.clone()));
                    self.auth_url = Some(url);
                    self.auth_code = code;
                }
                Event::SafeToClose => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Event::Preferences(p) => {
                    self.preferences = p;
                    self.apply_style(ctx);
                    // Zoom takes effect on the next pass. Restoring a size
                    // measured at that zoom in this pass uses the old scale
                    // and shrinks or enlarges the window on every reopen.
                    self.restore_window_size = Some(egui::vec2(
                        self.preferences.width.clamp(780.0_f32, 2400.0_f32),
                        self.preferences.height.clamp(560.0_f32, 1600.0_f32),
                    ));
                    ctx.request_repaint();
                }
            }
        }
        if let Some((kind, Some(p))) = self.file_picker.poll() {
            let text = p.to_string_lossy().into_owned();
            match kind {
                Folder::Progress => {
                    self.progress = text;
                }
                Folder::Helpers => self.helper_dir = text,
                Folder::Workspace => self.workspace = text,
                Folder::Runtime => self.existing_runtime = text,
                Folder::Codex => self.codex.executable = text,
                Folder::HostHome => self.codex.host_home = text,
                Folder::CodexHome => self.codex.codex_home = text,
                Folder::Export(work) => self.send(Action::Export { work, parent: p }),
            }
        }
    }
    fn banner(&mut self, ui: &mut Ui) {
        if self.view.read_only {
            ui.horizontal_wrapped(|ui| {
                ui.label("Viewing live progress. Another window or terminal controls this workspace.");
                if ui.add_enabled(!self.busy, egui::Button::new("Reopen for controls"))
                    .on_hover_text("Close the controlling launcher, then reopen here to use workspace controls.")
                    .clicked() {
                    self.open();
                }
            });
        }
        if let Some(error) = self.error.clone() {
            let p = theme::palette(ui);
            let fill = p.wash(theme::CORAL);
            egui::Frame::new()
                .fill(fill)
                .stroke(egui::Stroke::new(1.0_f32, p.border_for(theme::CORAL)))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        theme::glyph(ui, Icon::Alert, p.ink_on(theme::CORAL, fill));
                        ui.label(RichText::new(error).color(p.ink_on(p.text, fill)));
                        if ui.small_button("Dismiss").clicked() {
                            self.error = None;
                        }
                    });
                });
        }
        if let Some(notice) = self.notice.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(notice).small());
                if ui.small_button("Dismiss").clicked() {
                    self.notice = None;
                }
            });
        }
    }
    fn startup(&mut self, ui: &mut Ui) {
        theme::header(ui, Icon::Workspaces, "Open workspace", "");
        self.banner(ui);
        ui.add_space(16.0_f32);
        if self.busy {
            ui.horizontal(|ui| {
                ui.label("Opening workspace…");
            });
            ui.add(egui::Label::new(RichText::new(&self.progress).small().weak()).wrap());
            return;
        }
        ui.label("Choose a saved progress folder or an empty folder for a new workspace.");
        self.locations(ui);
        if ui
            .add_enabled(
                !self.busy && !self.progress.is_empty(),
                egui::Button::new("Open / Retry"),
            )
            .clicked()
        {
            self.choose_progress = false;
            self.open();
        }
    }
    fn locations(&mut self, ui: &mut Ui) {
        field(ui, "Saved progress folder", &mut self.progress, false);
        if ui.button("Choose progress folder…").clicked() {
            self.picker(ui.ctx(), Folder::Progress, false);
        }
        ui.collapsing("Runtime installation", |ui| {
            field(
                ui,
                "Helper directory (leave empty for automatic discovery)",
                &mut self.helper_dir,
                false,
            );
            if ui.button("Choose helpers…").clicked() {
                self.picker(ui.ctx(), Folder::Helpers, false);
            }
        });
    }
    fn account(&mut self, ui: &mut Ui) {
        let mut selected = self.view.api_provider;
        let retained = self.view.progress.as_ref().is_some_and(|p| p.bootstrap.is_some() || p.settings.is_some());
        ui.add_enabled_ui(!self.busy && !self.view.login && !retained, |ui| {
            egui::ComboBox::from_label("Connection").selected_text(selected.map_or("ChatGPT sign-in", ApiProvider::label)).show_ui(ui, |ui| {
                for provider in ApiProvider::ALL { ui.selectable_value(&mut selected, Some(provider), provider.label()); }
                ui.selectable_value(&mut selected, None, "ChatGPT sign-in");
            });
        });
        if selected != self.view.api_provider {
            if let Some(provider) = selected { self.edit_provider(provider); }
            self.model = self.provider_model.clone(); self.effort = self.provider_effort.clone();
            self.send(Action::SelectProvider(selected));
        }
        if let Some(active_provider) = selected.or(self.view.api_provider) {
            if self.provider_editor != active_provider {
                self.edit_provider(active_provider);
            }
            self.provider_settings(ui, false);
            return;
        }
        ui.heading("Connect your account");
        ui.label("Use your existing Codex ChatGPT login, or sign in here.");
        ui.add_enabled_ui(
            !self.busy
                && !self.view.login
                && self
                    .view
                    .progress
                    .as_ref()
                    .is_some_and(|p| p.bootstrap.is_none() && p.settings.is_none()),
            |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.native, false, "Codex ChatGPT");
                    ui.radio_value(&mut self.native, true, "Native browser sign-in");
                });
            },
        );
        let connected =
            self.view.account["connected"] == true || self.view.account["grant_connected"] == true;
        let same_route = self.view.native == self.native;
        if connected && same_route {
            ui.label(
                RichText::new(format!(
                    "Connected{}",
                    self.view.account["email"]
                        .as_str()
                        .map(|s| format!(" as {s}"))
                        .unwrap_or_default()
                ))
                .color(theme::palette(ui).ink(theme::GREEN)),
            );
            if let Some(plan) = self.view.account["plan"].as_str() {
                ui.label(format!("Plan: {plan}"));
            }
        } else if !self.view.login {
            ui.label("Sign in to load the account's available models.");
        }
        if !self.native {
            if self.codex.executable.is_empty() {
                ui.label("Codex was not found on this computer.");
                ui.hyperlink_to(
                    "Codex installation guide",
                    "https://learn.chatgpt.com/docs/quickstart",
                );
            } else {
                ui.label(
                    RichText::new(format!("Codex found: {}", self.codex.executable))
                        .small()
                        .weak(),
                );
            }
            ui.collapsing("Advanced Codex locations", |ui| {
                field(ui, "Codex executable", &mut self.codex.executable, false);
                if ui.button("Locate Codex…").clicked() {
                    self.picker(ui.ctx(), Folder::Codex, true);
                }
                field(ui, "Home directory", &mut self.codex.host_home, false);
                if ui.button("Choose home…").clicked() {
                    self.picker(ui.ctx(), Folder::HostHome, false);
                }
                field(
                    ui,
                    "Codex state directory",
                    &mut self.codex.codex_home,
                    false,
                );
                if ui.button("Choose Codex state…").clicked() {
                    self.picker(ui.ctx(), Folder::CodexHome, false);
                }
            });
        } else {
            ui.label("The browser must reach this computer's local sign-in callback.");
        }
        let changed =
            !same_route || (!self.native && self.view.codex.as_ref() != Some(&self.codex));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.busy && !self.view.login,
                    egui::Button::new(if changed {
                        "Use this account route"
                    } else {
                        "Check connection"
                    }),
                )
                .clicked()
            {
                self.send(Action::Account {
                    native: self.native,
                    codex: (!self.native).then(|| self.codex.clone()),
                });
            }
            if !changed {
                if ui
                    .add_enabled(
                        !self.busy
                            && !self.view.login
                            && (self.native || !self.codex.executable.is_empty()),
                        egui::Button::new("Sign in with browser"),
                    )
                    .clicked()
                {
                    self.send(Action::SignIn { device: false });
                }
                if !self.native
                    && ui
                        .add_enabled(
                            !self.busy && !self.view.login && !self.codex.executable.is_empty(),
                            egui::Button::new("Use device code"),
                        )
                        .clicked()
                {
                    self.send(Action::SignIn { device: true });
                }
            }
        });
        if self.view.login {
            ui.horizontal(|ui| {
                ui.label("Waiting for sign-in…");
                if ui.button("Cancel sign-in").clicked() {
                    self.send(Action::CancelLogin);
                }
            });
            if let Some(url) = &self.auth_url {
                ui.hyperlink_to("Open sign-in page", url);
            }
            if let Some(code) = &self.auth_code {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(code).monospace().size(24.0_f32));
                    if ui.button("Copy code").clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                });
            }
        }
    }
    fn setup(&mut self, ui: &mut Ui) {
        self.banner(ui);
        if self.view.refreshing && self.view.progress.as_ref().is_some_and(|p| p.setup_authorized) {
            ui.label("Loading the created workspace…");
            return;
        }
        if !self.view.preview.is_null() {
            self.review(ui);
            return;
        }
        theme::header(ui, Icon::Settings, "Workspace setup", "");
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["Account & model", "Personas", "Workspace"]
                .iter()
                .enumerate()
            {
                if ui
                    .selectable_label(self.setup_step == i, format!("{}  {label}", i + 1))
                    .clicked()
                {
                    self.setup_step = i;
                }
            }
        });
        ui.separator();
        match self.setup_step {
            0 => {
                self.account(ui);
                ui.add_space(22.0_f32);
                ui.heading("Choose a model");
                ui.label("Choose the workspace default. Each persona can use its own configured provider and model.");
                model_picker(
                    ui,
                    "group",
                    &self.view.models,
                    &mut self.model,
                    &mut self.effort,
                    &mut self.manual,
                );
                if ui
                    .add_enabled(
                        !self.busy && !self.view.login,
                        egui::Button::new("Refresh models"),
                    )
                    .clicked()
                {
                    self.send(Action::Models);
                }
                ui.add_space(12.0_f32);
                if ui
                    .add_enabled(
                        !self.model.is_empty() && !self.effort.is_empty(),
                        egui::Button::new("Next: personas"),
                    )
                    .clicked()
                {
                    self.setup_step = 1;
                }
            }
            1 => {
                ui.heading("Meet your personas");
                ui.label("Give each persona a name and starting tendencies. They will develop their own character through their work.");
                ui.label(RichText::new("Describe openness, conscientiousness, extraversion, agreeableness, and sensitivity to stress, plus initial mood, energy, and assertiveness.").weak());
                let mut remove = None;
                for (i, p) in self.personas.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        card_frame(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    design::semibold(format!("Persona {}", i + 1), 14.5_f32)
                                        .color(theme::palette(ui).text),
                                );
                                if i > 0 && ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            field(ui, "Name", &mut p.name, false);
                            field(ui, "Starting profile", &mut p.profile, true);
                            ui.collapsing("Model for this persona", |ui| {
                                let mut custom = !p.model.is_empty() || p.provider.is_some();
                                if ui
                                    .checkbox(&mut custom, "Choose an individual model")
                                    .changed()
                                {
                                    if custom {
                                        p.model = self.model.clone();
                                        p.effort = self.effort.clone();
                                        p.manual = true;
                                    } else {
                                        p.model.clear();
                                        p.effort.clear();
                                        p.provider = None;
                                        p.max_output_tokens = None;
                                    }
                                }
                                if custom {
                                    let previous = p.provider;
                                    if self.view.api_provider.is_some() {
                                        egui::ComboBox::from_label("Provider").selected_text(p.provider.or(self.view.api_provider).map_or("Workspace default", ApiProvider::label)).show_ui(ui, |ui| {
                                            ui.selectable_value(&mut p.provider, None, "Workspace default");
                                            for provider in ApiProvider::ALL {
                                                ui.add_enabled_ui(self.view.configured_providers.contains(&provider), |ui| {
                                                    ui.selectable_value(&mut p.provider, Some(provider), provider.label());
                                                });
                                            }
                                        });
                                    }
                                    if p.provider != previous {
                                        if let Some(defaults) = p.provider.and_then(|provider| self.view.provider_defaults.get(&provider)) {
                                            p.model = defaults.model.clone(); p.effort = defaults.effort.clone(); p.max_output_tokens = defaults.max_output_tokens;
                                        } else { p.model = self.model.clone(); p.effort = self.effort.clone(); p.max_output_tokens = None; }
                                    }
                                    let catalog = p.provider.and_then(|provider| self.view.provider_catalogs.get(&provider)).unwrap_or(&self.view.models);
                                    model_picker(
                                        ui,
                                        &format!("persona-{i}"),
                                        catalog,
                                        &mut p.model,
                                        &mut p.effort,
                                        &mut p.manual,
                                    );
                                    if p.provider.or(self.view.api_provider) == Some(ApiProvider::Anthropic) {
                                        let mut max = p.max_output_tokens.map(|n| n.to_string()).unwrap_or_default();
                                        ui.horizontal(|ui| { ui.label("Max output tokens"); if ui.text_edit_singleline(&mut max).changed() { p.max_output_tokens = max.parse().ok(); } });
                                        ui.small("Required by Anthropic. An empty value uses this provider's saved setting.");
                                    }
                                } else {
                                    ui.label(format!("{} · {} reasoning", self.model, self.effort));
                                }
                            });
                        });
                    });
                    ui.add_space(6.0_f32);
                }
                if let Some(i) = remove {
                    self.personas.remove(i);
                }
                if ui.button("+ Add persona").clicked() {
                    self.personas.push(PersonaDraft {
                        name: format!("Persona {}", self.personas.len() + 1),
                        ..Default::default()
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("Back").clicked() {
                        self.setup_step = 0;
                    }
                    if ui
                        .add_enabled(
                            self.personas
                                .iter()
                                .all(|p| !p.name.trim().is_empty() && !p.profile.trim().is_empty()),
                            egui::Button::new("Next: workspace"),
                        )
                        .clicked()
                    {
                        self.setup_step = 2;
                    }
                });
            }
            _ => {
                ui.heading("A place for your work");
                field(ui, "Working folder", &mut self.workspace, false);
                if ui.button("Choose working folder…").clicked() {
                    self.picker(ui.ctx(), Folder::Workspace, false);
                }
                ui.label("Personas can create files, run host commands, and install tools using this computer's account and environment.");
                ui.collapsing("Advanced", |ui| {
                    field(ui, "Local operator name", &mut self.operator, false);
                    ui.label(format!("Saved progress: {}", self.progress));
                });
                ui.horizontal(|ui| {
                    if ui.button("Back").clicked() {
                        self.setup_step = 1;
                    }
                    if ui
                        .add_enabled(
                            !self.busy && !self.workspace.is_empty(),
                            egui::Button::new("Review workspace"),
                        )
                        .clicked()
                    {
                        self.send(Action::Prepare(Setup {
                            operator: self.operator.clone(),
                            workspace: self.workspace.clone(),
                            model: self.model.clone(),
                            effort: self.effort.clone(),
                            personas: self.personas.clone(),
                        }));
                    }
                });
            }
        }
        ui.add_space(22.0_f32);
        ui.collapsing("Open an existing runtime", |ui| {
            field(
                ui,
                "Existing runtime folder",
                &mut self.existing_runtime,
                false,
            );
            if ui.button("Browse runtime…").clicked() {
                self.picker(ui.ctx(), Folder::Runtime, false);
            }
            field(ui, "Its operator name", &mut self.operator, false);
            if ui
                .add_enabled(
                    !self.busy && !self.existing_runtime.is_empty(),
                    egui::Button::new("Open existing runtime"),
                )
                .clicked()
            {
                self.send(Action::Attach {
                    root: PathBuf::from(&self.existing_runtime),
                    operator: self.operator.clone(),
                });
            }
        });
    }
    fn review(&mut self, ui: &mut Ui) {
        ui.heading("Your workspace is ready to create");
        let preview = self.view.preview.clone();
        ui.label(format!(
            "Working folder: {}",
            s(&preview["setup"], "working_directory")
        ));
        if let Some(seeds) = preview["persona_seeds"].as_object() {
            for (id, seed) in seeds {
                card_frame(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        design::semibold(s(seed, "label"), 14.5_f32)
                            .color(theme::palette(ui).text),
                    );
                    document::message_markdown(ui, s(seed, "text"));
                    let choice = &preview["persona_models"][id];
                    ui.label(
                        RichText::new(format!(
                            "{} · {} · {} reasoning",
                            s(choice, "provider"),
                            s(choice, "model"),
                            s(choice, "effort")
                        ))
                        .small(),
                    );
                });
                ui.add_space(6.0_f32);
            }
        }
        ui.label("Starting a task shares its context with the selected providers and participating personas. Creating the workspace makes no model call.");
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0_f32;
            if self
                .view
                .progress
                .as_ref()
                .is_some_and(|p| !p.setup_authorized)
                && ui
                    .add_enabled(!self.busy, egui::Button::new("Edit setup"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.send(Action::EditSetup);
            }
            if ui
                .add_enabled_ui(!self.busy, |ui| theme::primary_btn(ui, "Create workspace"))
                .inner
                .clicked()
            {
                self.send(Action::Create);
            }
        });
        ui.collapsing("Configuration details", |ui| {
            json_view(ui, &preview);
        });
    }
    fn selected(&self) -> Option<&Value> {
        models_at(&self.view.inspection, "works")
            .iter()
            .find(|w| w["id"].as_str() == self.view.selected.as_deref())
    }
    fn pending(&mut self, ui: &mut Ui) {
        if let Some(p) = self.view.progress.clone() {
            for n in &p.needs {
                if n["work"].is_null() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("A saved task is waiting for submission confirmation.");
                        if ui
                            .add_enabled(!self.busy && !self.view.read_only, egui::Button::new("Confirm saved task"))
                            .clicked()
                        {
                            self.send(Action::ConfirmPendingNeed(s(n, "id").into()));
                        }
                    });
                }
            }
            if p.work_input
                .as_ref()
                .is_some_and(|i| i["delivered"] == false)
            {
                ui.horizontal_wrapped(|ui| {
                    ui.label("An earlier input is awaiting its receipt.");
                    if ui
                        .add_enabled(!self.busy && !self.view.read_only, egui::Button::new("Confirm saved input"))
                        .clicked()
                    {
                        self.send(Action::ConfirmPendingInput);
                    }
                });
            }
            if self.view.pending_control {
                ui.horizontal_wrapped(|ui| {
                    ui.label("An earlier task control is awaiting its receipt.");
                    if ui
                        .add_enabled(!self.busy && !self.view.read_only, egui::Button::new("Confirm saved control"))
                        .clicked()
                    {
                        self.send(Action::ConfirmPendingControl);
                    }
                });
            }
            if p.session.is_some()
                && self.view.running.is_none()
                && matches!(
                    self.view.session_status["status"].as_str(),
                    Some("not_recorded" | "outcome_unrecorded")
                )
            {
                let pal = theme::palette(ui);
                let fill = pal.wash(theme::CORAL);
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border_for(theme::CORAL)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(if self.view.read_only {
                                "The controlling launcher has not recorded a final session outcome yet."
                            } else {
                                "The previous session has no recorded final outcome. Opening this window has not repeated it."
                            })
                            .color(pal.ink_on(pal.text, fill)),
                        );
                        ui.collapsing("Review retained session", |ui| {
                            json_view(ui, &self.view.session_status);
                        });
                        if !self.view.read_only
                            && ui
                                .add_enabled(
                                    !self.busy,
                                    egui::Button::new(
                                        "Keep unresolved session in history; allow a new session",
                                    ),
                                )
                                .clicked()
                        {
                            self.send(Action::ArchiveSession);
                        }
                    });
            }
        }
    }
    fn messages<'a>(&mut self, ui: &mut Ui, messages: impl IntoIterator<Item = &'a Value>) {
        let colors = theme::palette(ui);
        for m in messages {
            let id = s(m, "id");
            let highlighted = self.highlight_message.as_deref() == Some(id);
            ui.push_id(id, |ui| {
                let response = egui::Frame::new()
                    .fill(colors.panel)
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if highlighted {
                            colors.ink_on(theme::BLUE, colors.panel)
                        } else {
                            colors.border
                        },
                    ))
                    .inner_margin(10)
                    .corner_radius(8)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            self.persona_link(ui, s(m, "sender"));
                            ui.weak("→");
                            self.persona_link(ui, s(m, "recipient"));
                            if let Some(epoch) = m["accepted_epoch"].as_u64() {
                                ui.label(RichText::new(format!("Decision epoch {epoch}")).small().weak());
                            }
                            if ui.small_button("Copy text").clicked() {
                                ui.ctx().copy_text(s(m, "text").to_owned());
                            }
                        });
                        if !s(m, "subject").is_empty() {
                            ui.add(
                                egui::Label::new(
                                    design::semibold(s(m, "subject"), 14.5_f32).color(colors.text),
                                )
                                .wrap(),
                            );
                        }
                        theme::message_body(ui, s(m, "text"));
                        ui.horizontal_wrapped(|ui| {
                            let origin = s(m, "work");
                            if self.view.selected.as_deref() != Some(origin) {
                                let known = models_at(&self.view.inspection, "works")
                                    .iter().any(|work| s(work, "id") == origin);
                                if ui.add_enabled(!self.busy && known, egui::Button::new(format!("Authoring task: {origin}"))).clicked() {
                                    self.open_task(origin.to_owned(), 0, None);
                                }
                            }
                            let has_citations = !models_at(m, "file_references").is_empty()
                                || !models_at(m, "history_references").is_empty();
                            if has_citations
                                && self.view.selected.as_deref() == Some(origin)
                                && ui.small_button("Inspect cited files").clicked()
                            {
                                let exported_reply = models_at(&self.view.result, "messages")
                                    .iter()
                                    .any(|reply| s(reply, "id") == id)
                                    || self
                                        .view
                                        .progress
                                        .as_ref()
                                        .and_then(|p| p.operator.as_deref())
                                        == Some(s(m, "recipient"));
                                if exported_reply {
                                    self.file_viewer.focus_citation(id.to_owned());
                                } else {
                                    self.file_viewer.workspace_mode();
                                }
                                self.tab = 1;
                            }
                        });
                        ui.collapsing("Message record & citations", |ui| {
                            json_view(ui, &json!({
                                "id":m["id"], "sender":m["sender"], "recipient":m["recipient"],
                                "work":m["work"], "thread_work":m["thread_work"],
                                "files":m["file_references"], "history":m["history_references"],
                                "invocation":m["invocation"], "accepted_epoch":m["accepted_epoch"],
                                "local_deposit_only":m["local_deposit_only"]
                            }));
                        });
                    });
                if highlighted && self.scroll_to_message {
                    response.response.scroll_to_me(Some(egui::Align::Center));
                    self.scroll_to_message = false;
                }
            });
            ui.add_space(4.0_f32);
        }
    }
    fn persona_label(&self, id: &str) -> String {
        if self
            .view
            .progress
            .as_ref()
            .and_then(|p| p.operator.as_deref())
            == Some(id)
        {
            return "You".into();
        }
        if let Some(label) = self.view.inspection["settings"]["persona_labels"][id].as_str() {
            return label.into();
        }
        for labels in [
            &self.view.conversation["persona_labels"],
            &self.view.result["message_sender_labels"],
            &self.view.session_detail["message_sender_labels"],
        ] {
            if let Some(label) = labels[id].as_str() {
                return label.to_owned();
            }
        }
        models_at(&self.view.inspection, "works")
            .iter()
            .flat_map(|w| models_at(w, "participants"))
            .find(|p| p["persona"] == id)
            .map(|p| s(p, "label").to_owned())
            .unwrap_or_else(|| id.to_owned())
    }
    fn files(&mut self, ui: &mut Ui, work: &str) {
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!self.busy && !self.file_picker.is_busy(), egui::Button::new("Export recorded files…")).on_hover_text("Export exact delivered files and eligible message citations with their source records").clicked() {
                self.picker(ui.ctx(), Folder::Export(work.into()), false);
            }
            if ui.button(if self.focus_files { "Restore panels" } else { "Expand viewer" }).clicked() {
                self.focus_files = !self.focus_files;
            }
        });
        let root = self.view.inspection["settings"]["working_directory"]
            .as_str()
            .unwrap_or("");
        if root.is_empty() {
            ui.label("This runtime has not supplied a working folder.");
            return;
        }
        let context = format!("{}:{work}:{root}", self.view.root.display());
        self.file_viewer.ui(
            ui,
            std::path::Path::new(root),
            &context,
            self.view.files.as_ref(),
        );
    }
    fn questions(&mut self, ui: &mut Ui, work: &str) {
        if self.view.questions.is_null() {
            if self.busy {
                ui.label("Loading question records…");
            } else {
                ui.label("Question records are unavailable in this inspection.");
                if ui.button("Retry question records").clicked() {
                    self.send(Action::Refresh);
                }
            }
            return;
        }
        let items = models_at(&self.view.questions["shared_questions"], "items").to_vec();
        if items.is_empty() {
            ui.label("There are no shared questions for this task.");
        }
        for item in items {
            let text = s(&item["question"], "text");
            if text.is_empty() {
                continue;
            }
            card_frame(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let p = theme::palette(ui);
                ui.label(
                    design::semibold(self.persona_label(s(&item, "owner")), 14.5_f32)
                        .color(p.text),
                );
                document::message_markdown(ui, text);
                for reply in models_at(&item, "replies") {
                    ui.add_space(6.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(1.0_f32, p.hairline))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(design::caption("Reply", p.muted));
                            document::message_markdown(ui, s(&reply["input"], "text"));
                            let basis = s(&reply["input"], "basis");
                            if !basis.is_empty() {
                                ui.add_space(4.0_f32);
                                ui.label(design::caption("Basis", p.muted));
                                document::message_markdown(ui, basis);
                            }
                        });
                }
                for conclusion in models_at(&item, "conclusions") {
                    ui.collapsing("Owner's conclusion", |ui| {
                        json_view(ui, conclusion);
                    });
                }
                ui.add_space(4.0_f32);
                if ui
                    .add_enabled(
                        !self.busy && !self.view.read_only,
                        egui::Button::new("Answer question"),
                    )
                    .clicked()
                {
                    self.dialog = Some(Dialog::Answer {
                        work: work.to_owned(),
                        question: item.clone(),
                    });
                    self.text.clear();
                    self.basis.clear();
                }
            });
            ui.add_space(6.0_f32);
        }
        for delivery in models_at(&self.view.questions, "answer_delivery") {
            ui.collapsing("Answer delivery", |ui| {
                json_view(ui, delivery);
            });
        }
    }
    fn activity(&mut self, ui: &mut Ui, work: &Value) {
        if self.view.result["work_id"].as_str() != Some(s(work, "id")) {
            if self.busy {
                ui.label("Loading activity records…");
            } else {
                ui.label("Activity records are unavailable in this inspection.");
                if ui.button("Retry activity records").clicked() {
                    self.send(Action::Refresh);
                }
            }
            return;
        }
        if let Some(steps) = self.view.inspection["settings"]["steps"].as_u64() {
            ui.label(format!(
                "{} in this runtime",
                counted(steps, "recorded call attempt", "recorded call attempts")
            ));
            ui.add_space(4.0_f32);
        }
        for (index, a) in models_at(&self.view.result, "persona_activity")
            .iter()
            .enumerate()
        {
            card_frame(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let p = theme::palette(ui);
                let judgment = &a["judgment"];
                let label = match s(judgment, "kind") {
                    "ongoing" => "Continuing",
                    "blocked" => "Reports a blocker",
                    "individual_sufficient" => "Judges their contribution sufficient",
                    "shared_sufficient" => "Judges the shared result sufficient",
                    "closed" => "Reports work closed",
                    _ => "Recorded work update",
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::semibold(s(a, "label"), 14.5_f32).color(p.text));
                    ui.label(RichText::new(label).small().color(p.muted));
                });
                document::message_markdown(ui, s(judgment, "reason"));
                if a["origin"]["mandate_revision"] != a["current_mandate_revision"] {
                    ui.label(
                        RichText::new(
                            "This account was recorded before the current task amendment.",
                        )
                        .small()
                        .color(p.muted),
                    );
                }
                egui::CollapsingHeader::new("Attribution and input time")
                    .id_salt(("activity-origin", s(work, "id"), index))
                    .show(ui, |ui| {
                        json_view(ui, &a["origin"]);
                    });
            });
            ui.add_space(6.0_f32);
        }
        if self
            .view
            .progress
            .as_ref()
            .and_then(|p| p.session.as_ref())
            .is_some_and(|session| work["id"] == session.work)
            && !self.view.session_status.is_null()
        {
            let outcome = &self.view.session_status["terminal"]["outcome"];
            if !outcome.is_null() {
                ui.label(format!(
                    "Session: {}",
                    if outcome["kind"] == "failed" {
                        s(outcome, "code").replace('_', " ")
                    } else {
                        outcome["stop"]
                            .as_str()
                            .unwrap_or("returned")
                            .replace('_', " ")
                    }
                ));
                if let Some(failure) = outcome["driver_failure"].as_str() {
                    ui.label(format!("Recorded failure: {}", failure.replace('_', " ")));
                }
            }
            ui.collapsing("Session outcome", |ui| {
                json_view(ui, &self.view.session_status);
            });
        }
        ui.collapsing("Task and participant status", |ui| {
            json_view(ui, work);
        });
        if !self.view.result["requester_feedback"].is_null() {
            ui.collapsing("Feedback and responses", |ui| {
                json_view(ui, &self.view.result["requester_feedback"]);
            });
        }
        ui.collapsing("Result evidence", |ui| {
            let v = Value::Object(self.view.result.as_object().into_iter().flatten()
                .filter(|(key, _)| !matches!(key.as_str(), "local_deliveries" | "messages"))
                .map(|(key, value)| (key.clone(), value.clone())).collect());
            json_view(ui, &v);
        });
    }
    fn sessions(&mut self, ui: &mut Ui, work: &str) {
        let sessions: Vec<_> = self
            .view
            .progress
            .as_ref()
            .map(|p| {
                p.session_history
                    .iter()
                    .chain(p.session.iter())
                    .filter(|s| s.work == work)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if sessions.is_empty() {
            ui.label("No saved sessions for this task yet.");
            return;
        }
        ui.label(format!(
            "{} saved session{} for this task",
            sessions.len(),
            if sessions.len() == 1 { "" } else { "s" }
        ));
        ui.label("Select a session to see its recorded outcome and replies.");
        for (i, session) in sessions.iter().enumerate().rev() {
            let label = format!("Session {}", i + 1);
            if ui
                .add_enabled(
                    !self.busy,
                    egui::Button::new(label)
                        .selected(self.view.selected_session.as_deref() == Some(&session.id)),
                )
                .on_hover_text(&session.id)
                .clicked()
            {
                self.send(Action::SelectSession(session.id.clone()));
            }
        }
        if self.view.selected_session.is_none() {
            return;
        }
        ui.separator();
        let detail = self.view.session_detail.clone();
        let status = &detail["session"];
        match s(status, "status") {
            "finished" => {
                let outcome = &status["terminal"]["outcome"];
                let stop = if outcome["kind"] == "failed" {
                    s(outcome, "code")
                } else {
                    outcome["stop"].as_str().unwrap_or("returned")
                };
                ui.label(
                    design::semibold(
                        format!("Recorded outcome: {}", stop.replace('_', " ")),
                        14.5_f32,
                    )
                    .color(theme::palette(ui).text),
                );
                if let (Some(before), Some(after)) = (
                    status["claim"]["steps_before"].as_u64(),
                    outcome["steps_after"].as_u64(),
                ) {
                    ui.label(format!(
                        "{} in this session",
                        counted(
                            after.saturating_sub(before),
                            "call attempt",
                            "call attempts"
                        )
                    ));
                }
            }
            "outcome_unrecorded" => {
                ui.label("The final outcome has not been recorded. This session may still be running or may have been interrupted.");
            }
            "not_recorded" => {
                ui.label("This saved session request has no execution record.");
            }
            _ => {}
        }
        let messages = models_at(&detail, "messages");
        if messages.is_empty() {
            ui.label("No replies are available for this session.");
        }
        self.messages(ui, messages);
        ui.collapsing("Session record", |ui| {
            json_view(ui, status);
        });
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let title = match &dialog {
            Dialog::Task => "Start a task",
            Dialog::Feedback { .. } => "Give feedback",
            Dialog::Answer { .. } => "Answer question",
            Dialog::Amend(_) => "Amend task",
            Dialog::Account => "Account",
            Dialog::OpenWorkspace => "Open workspace",
        };
        let scrim_id = egui::Id::new("legacy-dialog-scrim");
        let win_id = egui::Id::new(("legacy-dialog", title));
        let _scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );
        let dark = ctx.style().visuals.dark_mode;
        let pal = theme::Palette::new(dark);
        let viewport = ctx.content_rect().shrink(14.0_f32);
        let max_w = (viewport.width() - 24.0_f32).clamp(280.0_f32, 660.0_f32);
        let max_h = (viewport.height() - 24.0_f32).clamp(220.0_f32, 660.0_f32);
        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(14))
            .shadow(pal.elevated_shadow());

        let win_resp = egui::Window::new(title)
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .frame(modal_frame)
            .constrain_to(viewport)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(max_w)
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.set_width(max_w);
                if design::sheet_header_bar(ui, title, None, true) {
                    open = false;
                }
                let p = theme::palette(ui);
                let mut primary_label: Option<&'static str> = None;
                let mut primary_enabled = false;
                let mut cancel_label = "Cancel";
                egui::ScrollArea::vertical()
                    .id_salt(("legacy-dialog-scroll", title))
                    .max_height((max_h - 110.0_f32).max(120.0_f32))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        self.banner(ui);
                        match &dialog {
                            Dialog::Task => {
                                field(
                                    ui,
                                    "What would you like your personas to work on?",
                                    &mut self.text,
                                    true,
                                );
                                ui.add_space(4.0_f32);
                                ui.label(
                                    RichText::new(
                                        "Starting runs the selected models using your account.",
                                    )
                                    .size(12.0_f32)
                                    .color(p.muted),
                                );
                                primary_label = Some("Start task");
                                primary_enabled = !self.busy && !self.text.trim().is_empty();
                            }
                            Dialog::Feedback {
                                work,
                                participants,
                                items,
                            } => {
                                ui.label(RichText::new(format!("Task: {work}")).color(p.muted));
                                let previous_persona = self.feedback_persona.clone();
                                egui::ComboBox::from_label("Persona")
                                    .selected_text(self.persona_label(&self.feedback_persona))
                                    .show_ui(ui, |ui| {
                                        for person in participants {
                                            ui.selectable_value(
                                                &mut self.feedback_persona,
                                                s(person, "persona").into(),
                                                s(person, "label"),
                                            );
                                        }
                                    });
                                if previous_persona != self.feedback_persona {
                                    self.replaced.clear();
                                }
                                field(ui, "Your feedback", &mut self.text, true);
                                ui.collapsing("Replace earlier feedback", |ui| {
                                    ui.label(
                                        RichText::new(
                                            "Select only directions this feedback explicitly replaces.",
                                        )
                                        .size(12.0_f32)
                                        .color(p.muted),
                                    );
                                    for item in items
                                        .iter()
                                        .filter(|i| i["persona"] == self.feedback_persona)
                                    {
                                        let key = s(item, "observation").to_owned();
                                        if key.is_empty() {
                                            continue;
                                        }
                                        let mut selected = self.replaced.contains(&key);
                                        if ui
                                            .checkbox(
                                                &mut selected,
                                                format!("{}: {}", key, s(item, "feedback_text")),
                                            )
                                            .changed()
                                        {
                                            self.replaced.retain(|k| k != &key);
                                            if selected {
                                                self.replaced.push(key);
                                            }
                                        }
                                    }
                                });
                                primary_label = Some("Save feedback");
                                primary_enabled = !self.busy
                                    && !self.text.trim().is_empty()
                                    && !self.feedback_persona.is_empty();
                            }
                            Dialog::Answer { work, question: q } => {
                                ui.label(RichText::new(format!("Task: {work}")).color(p.muted));
                                egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(egui::Stroke::new(1.0_f32, p.hairline))
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        document::message_markdown(ui, s(&q["question"], "text"));
                                    });
                                field(ui, "Your answer", &mut self.text, true);
                                field(
                                    ui,
                                    "Basis (for example, your preference or observation)",
                                    &mut self.basis,
                                    true,
                                );
                                primary_label = Some("Save answer");
                                primary_enabled = !self.busy
                                    && !self.text.trim().is_empty()
                                    && !self.basis.trim().is_empty();
                            }
                            Dialog::Amend(work) => {
                                ui.label(RichText::new(format!("Task: {work}")).color(p.muted));
                                if self.view.amendment["work"].as_str() != Some(work.as_str()) {
                                    if self.busy {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                                            design::inline_calm_spinner(ui, 14.0_f32, p.accent);
                                            ui.label(
                                                RichText::new("Loading task details…")
                                                    .color(p.muted),
                                            );
                                        });
                                    } else if ui.button("Retry amendment snapshot").clicked() {
                                        self.send(Action::AmendSnapshot(work.clone()));
                                    }
                                } else {
                                    field(ui, "Revised complete task", &mut self.text, true);
                                    ui.add_space(4.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "The original task and earlier results are retained. Participants receive an invitation to consider the amended task.",
                                            )
                                            .size(12.0_f32)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.collapsing("Full scope (advanced)", |ui| {
                                        ui.label(
                                            RichText::new(
                                                "Custom outcomes, review terms, and other scope fields remain editable here.",
                                            )
                                            .size(12.0_f32)
                                            .color(p.muted),
                                        );
                                        ui.add(
                                            egui::TextEdit::multiline(&mut self.amend_scope)
                                                .code_editor()
                                                .desired_rows(12)
                                                .desired_width(f32::INFINITY),
                                        );
                                    });
                                    primary_label = Some("Save amendment");
                                    primary_enabled = !self.busy && !self.text.trim().is_empty();
                                }
                            }
                            Dialog::Account => {
                                self.account(ui);
                                cancel_label = "Close";
                            }
                            Dialog::OpenWorkspace => {
                                ui.label(
                                    RichText::new(
                                        "Choose the progress folder containing your saved workspace.",
                                    )
                                    .size(12.5_f32)
                                    .color(p.muted),
                                );
                                self.locations(ui);
                                primary_label = Some("Open workspace");
                                primary_enabled = !self.busy && !self.progress.is_empty();
                            }
                        }
                    });

                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                let mut primary_clicked = false;
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        if let Some(label) = primary_label {
                            if ui
                                .add_enabled_ui(primary_enabled, |ui| theme::primary_btn(ui, label))
                                .inner
                                .clicked()
                            {
                                primary_clicked = true;
                            }
                        }
                        if theme::ghost_btn(ui, cancel_label).clicked() {
                            done = true;
                        }
                    });
                });
                if primary_clicked {
                    match &dialog {
                        Dialog::Task => {
                            self.send(Action::NewTask {
                                text: self.text.clone(),
                                optional: false,
                            });
                            done = true;
                        }
                        Dialog::Feedback { work, .. } => {
                            self.send(Action::Feedback {
                                work: work.clone(),
                                persona: self.feedback_persona.clone(),
                                text: self.text.clone(),
                                supersedes: self.replaced.clone(),
                            });
                            done = true;
                        }
                        Dialog::Answer { work, question: q } => {
                            self.send(Action::Answer {
                                work: work.clone(),
                                question: q.clone(),
                                text: self.text.clone(),
                                basis: self.basis.clone(),
                            });
                            done = true;
                        }
                        Dialog::Amend(_) => match journal::decode(self.amend_scope.as_bytes()) {
                            Ok(mut scope) => {
                                let old = s(&scope, "request").to_owned();
                                if scope["outcomes"]
                                    == json!({"result":{"description":old,"criterion":old,"required_reviews":[]}})
                                {
                                    scope["outcomes"]["result"]["description"] =
                                        self.text.clone().into();
                                    scope["outcomes"]["result"]["criterion"] =
                                        self.text.clone().into();
                                }
                                scope["request"] = self.text.clone().into();
                                self.send(Action::Amend {
                                    snapshot: self.view.amendment.clone(),
                                    scope,
                                });
                                done = true;
                            }
                            Err(e) => self.error = Some(e),
                        },
                        Dialog::OpenWorkspace => {
                            self.open();
                            done = true;
                        }
                        Dialog::Account => {}
                    }
                }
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
        if !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && !ctx.wants_keyboard_input()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            open = false;
        }
        if open && !done {
            self.dialog = Some(dialog);
        }
    }
    fn settings(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            return;
        }
        let mut open = true;
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let scrim_id = egui::Id::new("legacy-settings-scrim");
        let win_id = egui::Id::new("legacy-settings");
        let _scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );
        let dark = ctx.style().visuals.dark_mode;
        let pal = theme::Palette::new(dark);
        let viewport = ctx.content_rect().shrink(14.0_f32);
        let max_w = (viewport.width() - 24.0_f32).clamp(300.0_f32, 680.0_f32);
        let max_h = (viewport.height() - 24.0_f32).clamp(240.0_f32, 720.0_f32);
        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(14))
            .shadow(pal.elevated_shadow());

        let win_resp = egui::Window::new("Settings")
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .frame(modal_frame)
            .constrain_to(viewport)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(max_w)
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.set_width(max_w);
                if design::sheet_header_bar(ui, "Settings", None, true) {
                    open = false;
                }
                let p = theme::palette(ui);
                egui::ScrollArea::vertical()
                    .id_salt("legacy-settings-scroll")
                    .max_height((max_h - 110.0_f32).max(140.0_f32))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        self.banner(ui);
                        theme::header(ui, Icon::Settings, "Interface", "");
                        let mut is_dark = matches!(self.preferences.appearance, Appearance::Dark);
                        let mut changed = ui.checkbox(&mut is_dark, "Dark appearance").changed();
                        ui.horizontal_wrapped(|ui| {
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.preferences.zoom,
                                        theme::MIN_ZOOM..=theme::MAX_ZOOM,
                                    )
                                    .text("Text & interface scale")
                                    .fixed_decimals(2),
                                )
                                .changed();
                            if ui.button("Reset scale").clicked() {
                                self.preferences.zoom = 1.0_f32;
                                changed = true;
                            }
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Enlarges text, controls, and panels together. This setting is saved for this workspace.",
                                )
                                .size(12.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        if changed {
                            self.preferences.appearance = if is_dark {
                                Appearance::Dark
                            } else {
                                Appearance::Light
                            };
                            self.apply_style(ctx);
                            let _ = self
                                .tx
                                .send(Input::Action(Action::Preferences(self.preferences.clone())));
                        }
                        ui.checkbox(&mut self.show_session_strip, "Show session history panel");
                        ui.separator();
                        self.provider_settings(ui, true);
                        ui.separator();
                        self.locations(ui);
                        if ui
                            .add_enabled(
                                !self.busy && self.view.running.is_none() && !self.view.login,
                                egui::Button::new("Open selected progress folder"),
                            )
                            .clicked()
                        {
                            self.open();
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "The terminal interface uses the same saved progress. Close this window before opening it there.",
                                )
                                .size(12.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::ghost_btn(ui, "Close").clicked() {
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
                Some(pal.accent),
                pal,
                dark,
            );
        }
        if !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && !ctx.wants_keyboard_input()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            open = false;
        }
        self.show_preferences = open;
    }

    fn edit_provider(&mut self, provider: ApiProvider) {
        self.provider_editor = provider;
        self.provider_key.clear();
        let selection = self.view.provider_defaults.get(&provider).cloned().unwrap_or_default();
        self.provider_model = selection.model;
        self.provider_effort = if selection.effort.is_empty() { "default".into() } else { selection.effort };
        self.provider_max = selection.max_output_tokens.map(|n| n.to_string()).unwrap_or_default();
        self.provider_manual = true;
    }
    fn provider_settings(&mut self, ui: &mut Ui, show_selector: bool) {
        let p = theme::palette(ui);
        let mut editor = self.provider_editor;
        if show_selector {
            theme::header(ui, Icon::Settings, "Providers", "");
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Configure API keys and model defaults for this workspace. Assign providers in persona setup.",
                    )
                    .size(12.0_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            egui::ComboBox::from_id_salt("provider-settings")
                .selected_text(editor.label())
                .show_ui(ui, |ui| {
                    for provider in ApiProvider::ALL {
                        let saved = self.view.configured_providers.contains(&provider);
                        ui.selectable_value(
                            &mut editor,
                            provider,
                            format!("{}{}", provider.label(), if saved { " · key saved" } else { "" }),
                        );
                    }
                });
            if editor != self.provider_editor {
                self.edit_provider(editor);
            }
        }
        ui.label(
            RichText::new(format!("Endpoint: {}", editor.mode().endpoint()))
                .monospace()
                .size(11.5_f32)
                .color(p.muted),
        );
        let configured = self.view.configured_providers.contains(&editor);
        ui.label(if configured {
            "API key saved. Enter a key below to replace it."
        } else {
            "API key"
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.provider_key)
                .password(true)
                .hint_text(if configured {
                    "Leave empty to keep saved key"
                } else {
                    "Paste provider API key"
                })
                .desired_width(f32::INFINITY),
        );
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Stored in a private file in this progress folder (not encrypted). Keys are excluded from persona profiles and run records.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
        let empty = Value::Null;
        let catalog = self.view.provider_catalogs.get(&editor).unwrap_or(&empty);
        model_picker(
            ui,
            "provider-default",
            catalog,
            &mut self.provider_model,
            &mut self.provider_effort,
            &mut self.provider_manual,
        );
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Use ‘default’ to let the provider choose reasoning effort. A listed model may still reject unsupported options.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
        if editor == ApiProvider::Anthropic {
            field(ui, "Max output tokens (required by Anthropic)", &mut self.provider_max, false);
            if let Some(max) = models(catalog)
                .iter()
                .find(|m| m["slug"] == self.provider_model)
                .and_then(|m| m["max_output_tokens"].as_u64())
            {
                if ui.button(format!("Use provider-advertised maximum: {max}")).clicked() {
                    self.provider_max = max.to_string();
                }
            }
        }
        let editable =
            !self.busy && self.view.running.is_none() && !self.view.read_only && !self.view.login;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(editable && (configured || !self.provider_key.is_empty()), |ui| {
                    theme::primary_btn(ui, "Save provider settings")
                })
                .inner
                .clicked()
            {
                let max = if editor == ApiProvider::Anthropic {
                    self.provider_max.parse::<u64>().ok().filter(|n| *n > 0)
                } else {
                    None
                };
                if editor == ApiProvider::Anthropic && max.is_none() {
                    self.error =
                        Some("Enter a positive max output token value required by Anthropic.".into());
                } else {
                    let selection = Selection {
                        model: self.provider_model.clone(),
                        effort: self.provider_effort.clone(),
                        max_output_tokens: max,
                    };
                    if self.view.api_provider == Some(editor) {
                        self.model = selection.model.clone();
                        self.effort = selection.effort.clone();
                    }
                    let key = std::mem::take(&mut self.provider_key);
                    self.send(Action::SaveProvider {
                        provider: editor,
                        key,
                        selection,
                    });
                }
            }
            if ui
                .add_enabled(
                    editable && configured && !self.view.loading_models,
                    egui::Button::new("Check connection / load models"),
                )
                .clicked()
            {
                self.send(Action::CheckProvider(editor));
            }
            if ui
                .add_enabled(editable && configured, egui::Button::new("Remove saved key"))
                .clicked()
            {
                self.send(Action::RemoveProvider(editor));
            }
        });
        if self.view.loading_models {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                design::inline_calm_spinner(ui, 14.0_f32, p.accent);
                ui.label(RichText::new("Loading models…").size(12.0_f32).color(p.muted));
            });
        }
        if let Some(status) = self.view.provider_status.get(&editor) {
            ui.label(RichText::new(status).size(12.5_f32).color(p.muted));
        }
        if self.view.ready {
            ui.separator();
            ui.label(
                design::semibold("Apply a connection to existing personas", 14.5_f32)
                    .color(p.text),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Saved keys and defaults take effect on existing personas only when applied here. Work and persona history are retained. No inference starts.",
                    )
                    .size(12.0_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            if self.view.pending_provider_change {
                if ui
                    .add_enabled(editable, egui::Button::new("Finish saved provider change"))
                    .clicked()
                {
                    self.send(Action::FinishProviderChange);
                }
            } else {
                ui.checkbox(
                    &mut self.preserve_provider_models,
                    "Keep each persona's current model",
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "When keeping models, the selected provider must support their exact model IDs. Otherwise every persona uses the model and effort shown above.",
                        )
                        .size(12.0_f32)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_enabled_ui(self.preserve_provider_models, |ui| {
                    ui.label("Reasoning effort for retained models");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.preserved_provider_effort)
                            .hint_text("Leave empty to keep each persona's current effort")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "An entered effort applies to all existing personas when keeping their models, including Codex sign-in. The provider must support it for each model (e.g. high).",
                            )
                            .size(12.0_f32)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                });
                let effort_override = (!self.preserved_provider_effort.trim().is_empty())
                    .then(|| self.preserved_provider_effort.trim().to_owned());
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            editable && configured && self.provider_key.is_empty(),
                            egui::Button::new(format!("Apply {} connection", editor.label())),
                        )
                        .clicked()
                    {
                        let max = if editor == ApiProvider::Anthropic {
                            self.provider_max.parse::<u64>().ok().filter(|n| *n > 0)
                        } else {
                            None
                        };
                        self.send(Action::ApplyProvider {
                            provider: Some(editor),
                            selection: Selection {
                                model: self.provider_model.clone(),
                                effort: self.provider_effort.clone(),
                                max_output_tokens: max,
                            },
                            preserve_models: self.preserve_provider_models,
                            effort_override: self
                                .preserve_provider_models
                                .then(|| effort_override.clone())
                                .flatten(),
                        });
                    }
                    if ui
                        .add_enabled(
                            editable && self.view.codex.is_some(),
                            egui::Button::new("Use Codex sign-in · keep persona models"),
                        )
                        .clicked()
                    {
                        self.send(Action::ApplyProvider {
                            provider: None,
                            selection: Selection::default(),
                            preserve_models: true,
                            effort_override,
                        });
                    }
                });
            }
        }
    }


}
impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.file_viewer.destroy();
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _timing = super::timings::frame(ctx, _frame);
        if let Some(size) = self.restore_window_size.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }
        self.events(ctx);
        if self.tab != 1 || !self.view.ready || self.choose_progress {
            self.file_viewer.deactivate(ctx);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.closing {
                self.closing = true;
                if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
                    self.preferences.width = rect.width();
                    self.preferences.height = rect.height();
                }
                if self.view.progress.is_some() {
                    let _ = self
                        .tx
                        .send(Input::Action(Action::Preferences(self.preferences.clone())));
                }
                self.send(Action::Close);
            }
        }
        self.top(ctx);
        self.status_bar(ctx);
        if self.choose_progress {
            self.library_sidebar(ctx);
            self.workspace_details(ctx);
        }
        if self.view.ready && !self.choose_progress {
            if self.tab == 6 {
                self.persona_roster(ctx);
            } else if self.tab != 1 || !self.focus_files {
                self.sidebar(ctx);
                if self.tab != 5 && ctx.available_rect().width() > 800.0_f32 {
                    self.people(ctx);
                }
            }
        }
        let colors = theme::Palette::new(ctx.style().visuals.dark_mode);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.canvas).inner_margin(
                if self.view.ready && !self.choose_progress {
                    0
                } else {
                    10
                },
            ))
            .show(ctx, |ui| {
                if self.choose_progress {
                    self.workspaces(ui);
                } else if self.view.ready {
                    self.workspace(ui);
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(900.0_f32));
                        if self.view.progress.is_none() {
                            self.startup(ui);
                        } else {
                            self.setup(ui);
                        }
                    });
                }
            });
        self.people_popup(ctx);
        self.dialogs(ctx);
        self.settings(ctx);
        if self.closing && !self.allow_close {
            let scrim_id = egui::Id::new("closing-operation-scrim");
            let win_id = egui::Id::new("closing-operation");
            let _scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
            ctx.set_sublayer(
                egui::LayerId::new(egui::Order::Foreground, scrim_id),
                egui::LayerId::new(egui::Order::Foreground, win_id),
            );
            let dark = ctx.style().visuals.dark_mode;
            let pal = theme::Palette::new(dark);
            let modal_frame = egui::Frame::new()
                .fill(pal.panel)
                .stroke(egui::Stroke::new(1.0_f32, pal.border))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(14))
                .shadow(pal.elevated_shadow());
            let win_resp = egui::Window::new("Finishing current operation")
                .id(win_id)
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_frame)
                .collapsible(false)
                .resizable(false)
                .constrain_to(ctx.content_rect().shrink(14.0_f32))
                .anchor(egui::Align2::CENTER_CENTER, [0.0_f32, 0.0_f32])
                .show(ctx, |ui| {
                    if design::sheet_header_bar(ui, "Finishing current operation", None, false) {
                        self.closing = false;
                        self.send(Action::CancelClose);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        design::inline_calm_spinner(ui, 14.0_f32, theme::palette(ui).accent);
                        ui.label(
                            "Pausing work and waiting for its recorded outcome before closing.",
                        );
                    });
                    self.banner(ui);
                    ui.add_space(8.0_f32);
                    design::divider_h(ui);
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            if !self.busy && theme::primary_btn(ui, "Retry closing").clicked() {
                                self.send(Action::Close);
                            }
                            if theme::ghost_btn(ui, "Cancel closing").clicked() {
                                self.closing = false;
                                self.send(Action::CancelClose);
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
                    Some(pal.accent),
                    pal,
                    dark,
                );
            }
        }
        // Backend, picker and preview completions request their own frames.
        // Waiting for them alone does not change the visible window.
    }
}
fn field(ui: &mut Ui, label: &str, text: &mut String, multi: bool) {
    let label = ui.label(label);
    if multi {
        ui.add(
            egui::TextEdit::multiline(text)
                .desired_width(f32::INFINITY)
                .desired_rows(4),
        )
        .labelled_by(label.id);
    } else {
        ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY))
            .labelled_by(label.id);
    }
}
fn models(v: &Value) -> &[Value] {
    models_at(v, "models")
}
fn call_in_progress(person: &Value) -> bool {
    attempt_in_progress(&person["active_invocation"])
}
fn attempt_in_progress(attempt: &Value) -> bool {
    matches!(s(attempt, "status"), "prepared" | "dispatched_unresolved" | "complete_response_unadopted")
}
fn participant_status(person: &Value) -> String {
    match s(&person["active_invocation"], "status") {
        "failed_attempt" => "Call failed".into(),
        "complete_response_rejected" => "Response rejected".into(),
        "uncertain" => "Outcome uncertain".into(),
        _ if call_in_progress(person) => "Working".into(),
        _ if attempt_in_progress(&person["other_work_attempt"]) => "Working elsewhere".into(),
        _ if !models_at(person, "other_work_host_commands").is_empty() => "Tool result pending elsewhere".into(),
        _ if !models_at(person, "pending_host_commands").is_empty() => "Tool result pending".into(),
        _ if person["resume_candidate"] == true && person["permit"] == false
            && person["ordinary_continuation"] == false
            && matches!(s(person, "continuation"), "immediate" | "wait" | "reconsider_at") =>
                "Needs resume".into(),
        _ if person["permit"] == true && person["eligible_candidate"] == true
            && matches!(s(person, "continuation"), "persona_stop" | "persona_pause") =>
                "Ready to reconsider".into(),
        _ => theme::continuation_label(s(person, "continuation")).into(),
    }
}
fn models_at<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn short(text: &str, max: usize) -> String {
    super::document::truncate_words(text, max)
}
fn card_frame(ui: &Ui) -> egui::Frame {
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
}
fn json_view(ui: &mut Ui, v: &Value) {
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.field)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::both()
                .max_height(320.0_f32)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    super::document::code(ui, &text, "json");
                });
        });
}
fn model_picker(
    ui: &mut Ui,
    id: &str,
    catalog: &Value,
    model: &mut String,
    effort: &mut String,
    manual: &mut bool,
) {
    ui.push_id(id,|ui|{
        let choices=models(catalog);
        if choices.is_empty(){ui.label("No model list is available yet. Refresh after connecting, or enter a model manually.");}
        ui.checkbox(manual,"Enter model manually");
        if *manual{field(ui,"Model name",model,false);field(ui,"Reasoning effort",effort,false);return}
        let before=model.clone();
        let combo_w = (ui.available_width() - 80.0_f32).clamp(120.0_f32, 360.0_f32);
        egui::ComboBox::from_label("Model")
            .selected_text(
                choices
                    .iter()
                    .find(|m| m["slug"] == *model)
                    .map(|m| s(m, "display_name"))
                    .unwrap_or(model),
            )
            .width(combo_w)
            .show_ui(ui, |ui| {
            for m in choices {
                let desc = document::excerpt(s(m, "description"), 280);
                let resp = ui.selectable_value(model, s(m, "slug").into(), s(m, "display_name"));
                if !desc.is_empty() {
                    resp.on_hover_text(desc);
                }
            }
        });
        if let Some(m) = choices.iter().find(|m| m["slug"] == *model) {
            if *model != before || effort.is_empty() {
                *effort = m["default_effort"].as_str().unwrap_or("medium").into();
            }
            let desc = document::excerpt(s(m, "description"), 280);
            if !desc.is_empty() {
                ui.add(egui::Label::new(RichText::new(desc).small().weak()).wrap());
            }
            let efforts = models_at(m, "efforts");
            egui::ComboBox::from_label("Reasoning").selected_text(effort.clone()).show_ui(ui, |ui| {
                if efforts.is_empty() {
                    for label in ["default", "none", "low", "medium", "high", "xhigh", "max", "ultra"] {
                        ui.selectable_value(effort, label.into(), label);
                    }
                } else {
                    for e in efforts {
                        let e_desc = document::excerpt(s(e, "description"), 200);
                        let resp = ui.selectable_value(effort, s(e, "label").into(), s(e, "label"));
                        if !e_desc.is_empty() {
                            resp.on_hover_text(e_desc);
                        }
                    }
                }
            });
            if efforts.is_empty(){ui.label(RichText::new("Reasoning suggestions; this catalogue does not advertise supported levels.").small());}
        }
    });
}
