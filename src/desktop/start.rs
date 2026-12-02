//! New desktop workspaces use the same initialization and task interface as the CLI.
use super::{design, file_desk, helpers, journal, neural, theme};
mod library;
mod restore;
use ai_personas::{
    auth,
    neural::{cli, store::Store},
    provider::Cancellation,
};
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::{io::Write, path::PathBuf, sync::mpsc};

#[derive(Clone)]
struct PersonaDraft {
    name: String,
    profile: String,
}

enum Update {
    Opened(Result<PathBuf, String>),
    Models(Result<Value, String>),
    Account(Result<Value, String>),
    LoginEvent(Value),
}

pub struct App {
    gl: Option<std::sync::Arc<eframe::glow::Context>>,
    workspace: Option<neural::App>,
    tx: mpsc::Sender<Update>,
    rx: mpsc::Receiver<Update>,
    busy: bool,
    cancellable: bool,
    error: Option<String>,
    account: Value,
    login_event: Value,
    cancellation: Cancellation,
    state_root: String,
    working_directory: String,
    existing_root: String,
    operator: String,
    saved: Vec<SavedWorkspace>,
    library_read: Option<mpsc::Receiver<Vec<SavedWorkspace>>>,
    codex: journal::CodexPaths,
    models: Value,
    model: String,
    effort: String,
    provider_file: String,
    provider_route: usize,
    platform_key: String,
    personas: Vec<PersonaDraft>,
    create_mode: bool,
    library_dark: bool,
    open_path: bool,
    restore_desk: Option<restore::Form>,
    library_filter: String,
}

fn base_directory(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(fallback)
        })
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    let p = theme::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        let title = ui.label(RichText::new(label).size(13.0).strong().color(p.text));
        ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY))
            .labelled_by(title.id);
    });
}

fn path_field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    hint: &str,
    button_label: &str,
    folder: bool,
) {
    let p = theme::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        let title = ui.label(RichText::new(label).size(13.0).strong().color(p.text));
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(button_label).clicked() {
                let picker = rfd::FileDialog::new().set_title(label);
                if let Some(path) = if folder {
                    picker.pick_folder()
                } else {
                    picker.pick_file()
                } {
                    *value = path.display().to_string();
                }
            }
            let width = ui.available_width().max(1.0);
            let size = egui::vec2(width, ui.spacing().interact_size.y);
            ui.add_sized(size, egui::TextEdit::singleline(value).hint_text(hint))
                .labelled_by(title.id);
        });
    });
}

fn onboarding_card(
    ui: &mut egui::Ui,
    step: &str,
    title: &str,
    subtitle: &str,
    badge: Option<(&str, Color32)>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let p = theme::palette(ui);
    let accent_ink = p.ink(p.accent);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(20, 18))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(design::caption(step, accent_ink));
                if let Some((badge_text, badge_color)) = badge {
                    design::action_at_right(ui, |ui| {
                        theme::badge(ui, badge_text, badge_color);
                    });
                }
            });
            ui.add_space(2.0);
            ui.label(design::display(title, 28.0).color(p.text));
            if !subtitle.is_empty() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(13.5).color(p.muted)).wrap(),
                );
            }
            ui.add_space(10.0);
            let rule = ui.available_rect_before_wrap();
            ui.painter().hline(
                rule.x_range(),
                rule.top(),
                egui::Stroke::new(1.0_f32, p.panel.lerp_to_gamma(p.border, 0.7)),
            );
            ui.add_space(12.0);
            contents(ui);
        });
}

fn recent_directory() -> PathBuf {
    base_directory("XDG_STATE_HOME", ".local/state").join("ai-personas/recent-workspaces")
}

fn remember_workspace(root: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::{ffi::OsStrExt,fs::DirBuilderExt};
    let directory=recent_directory();
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&directory)?;
    let path=root.canonicalize()?;
    let id=ai_personas::store::sha256_bytes(path.as_os_str().as_bytes());
    let mut file=tempfile::NamedTempFile::new_in(&directory)?;
    serde_json::to_writer(file.as_file_mut(),&path)?;
    file.persist(directory.join(format!("{id}.json")))?;
    Ok(())
}

struct SavedWorkspace {
    path: PathBuf,
    opened: Option<std::time::SystemTime>,
    editable: bool,
    people: Vec<(String, String)>,
}

fn read_library(ctx: &egui::Context) -> mpsc::Receiver<Vec<SavedWorkspace>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(saved_workspaces());
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    rx
}

fn saved_people(path: &std::path::Path) -> rusqlite::Result<Vec<(String, String)>> {
    let database = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    database.busy_timeout(std::time::Duration::from_millis(80))?;
    let mut query = database.prepare(
        "SELECT h.id, COALESCE(NULLIF(json_extract(CAST(o.bytes AS TEXT),'$.label'),''),h.id)
         FROM heads h JOIN objects o ON o.digest=h.digest WHERE h.kind='persona'
         ORDER BY 2 COLLATE NOCASE, h.id",
    )?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

fn saved_workspaces() -> Vec<SavedWorkspace> {
    let base=base_directory("XDG_STATE_HOME",".local/state").join("ai-personas/editable-workspaces");
    let mut paths=std::collections::BTreeMap::new();
    for root in std::fs::read_dir(base).into_iter().flatten().flatten().map(|entry|entry.path()).chain(journal::candidates()) {
        if root.join("neural.sqlite").is_file() || root.join("progress.json").is_file() {
            let modified=std::fs::metadata(&root).and_then(|m|m.modified()).ok();
            paths.insert(std::fs::canonicalize(&root).unwrap_or(root),(modified,None));
        }
    }
    for entry in std::fs::read_dir(recent_directory()).into_iter().flatten().flatten() {
        if entry.path().extension().is_none_or(|ext|ext!="json") {continue;}
        let Some(path)=std::fs::read(entry.path()).ok().and_then(|b|serde_json::from_slice::<PathBuf>(&b).ok()) else {continue;};
        if path.join("neural.sqlite").is_file() {
            let opened = entry.metadata().and_then(|m|m.modified()).ok();
            paths.insert(path,(opened,opened));
        }
    }
    let mut items:Vec<_>=paths.into_iter().collect();
    items.sort_by_key(|(_,modified)|std::cmp::Reverse(*modified));
    items.into_iter().map(|(path, (_, opened))| {
        let database = path.join("neural.sqlite");
        let editable = database.is_file();
        let people = if editable { saved_people(&database).unwrap_or_default() } else { Vec::new() };
        SavedWorkspace { path, opened, editable, people }
    }).collect()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, requested: Option<PathBuf>, operator: String) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        egui_extras::install_image_loaders(ctx);
        theme::apply(ctx, true, 1.0);
        let (tx, rx) = mpsc::channel();
        let base = base_directory("XDG_STATE_HOME", ".local/state")
            .join("ai-personas/editable-workspaces");
        let name = journal::id("workspace");
        let library_read = Some(read_library(ctx));
        let codex = helpers::codex(None).unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            journal::CodexPaths {
                executable: String::new(),
                host_home: home.clone(),
                codex_home: std::env::var("CODEX_HOME")
                    .unwrap_or_else(|_| format!("{home}/.codex")),
            }
        });
        let existing=requested.as_ref().filter(|p|p.join("neural.sqlite").is_file()).cloned();
        let state_root = requested.clone().filter(|_|existing.is_none())
            .unwrap_or_else(|| base.join(name.as_deref().unwrap_or("new-workspace")));
        let working = base_directory("XDG_DATA_HOME", ".local/share")
            .join("ai-personas/workspaces")
            .join(name.as_deref().unwrap_or("new-workspace"));
        let mut app=Self {
            gl: cc.gl.clone(),
            workspace: None,
            tx,
            rx,
            busy: false,
            operator,
            cancellable: false,
            error: name.err(),
            account: Value::Null,
            login_event: Value::Null,
            cancellation: Cancellation::default(),
            state_root: state_root.to_string_lossy().into_owned(),
            working_directory: working.to_string_lossy().into_owned(),
            existing_root: requested
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            saved: Vec::new(),
            library_read,
            codex,
            models: Value::Null,
            model: String::new(),
            effort: "low".into(),
            provider_file: String::new(),
            provider_route: 0,
            platform_key: String::new(),
            personas: vec![PersonaDraft {
                name: "Persona 1".into(),
                profile: String::new(),
            }],
            library_filter: String::new(),
            library_dark: true,
            open_path: false,
            restore_desk: None,
            create_mode: requested.is_some() && existing.is_none(),
        };
        if let Some(root)=existing {app.open(ctx,root);}
        app
    }

    fn open(&mut self, ctx: &egui::Context, root: PathBuf) {
        if !root.join("neural.sqlite").is_file() && root.join("progress.json").is_file() {
            let opened = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .arg("--progress")
                    .arg(root)
                    .spawn()
            });
            if let Err(error) = opened {
                self.error = Some(error.to_string());
            }
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = Store::open(&root)
                .and_then(|mut store| {
                    store.status()?;
                    Ok(store.root)
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(Update::Opened(result));
            ctx.request_repaint();
        });
    }

    fn account_action(&mut self, ctx: &egui::Context, login: Option<bool>) {
        self.busy = true;
        self.cancellable = true;
        self.error = None;
        self.login_event = Value::Null;
        self.cancellation = Cancellation::default();
        let cancel = self.cancellation.clone();
        let c = self.codex.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = auth::codex_account(
                c.executable.as_ref(),
                c.host_home.as_ref(),
                c.codex_home.as_ref(),
                login,
                cancel,
                |event| {
                    let _ = tx.send(Update::LoginEvent(event));
                    ctx.request_repaint();
                },
            )
            .map_err(|e| format!("Account connection: {e:?}"));
            let _ = tx.send(Update::Account(result));
            ctx.request_repaint();
        });
    }

    fn load_models(&mut self, ctx: &egui::Context) {
        self.busy = true;
        self.cancellable = true;
        self.error = None;
        self.cancellation = Cancellation::default();
        let cancel = self.cancellation.clone();
        let c = self.codex.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = auth::catalogue_codex_cancellable(
                c.executable.as_ref(),
                c.host_home.as_ref(),
                c.codex_home.as_ref(),
                cancel,
            )
            .map_err(|e| format!("Model discovery: {e:?}"))
            .and_then(|models| serde_json::to_value(models).map_err(|e| e.to_string()));
            let _ = tx.send(Update::Models(result));
            ctx.request_repaint();
        });
    }

    fn create(&mut self, ctx: &egui::Context) {
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let operator = self.operator.trim().to_owned();
        let root = journal::expand(&PathBuf::from(&self.state_root));
        let directory = journal::expand(&PathBuf::from(&self.working_directory));
        let seeds = json!({"personas":self.personas.iter().enumerate().map(|(i,p)| {
            json!({"id":format!("persona-{}",i+1),"label":p.name,"seed":p.profile})
        }).collect::<Vec<_>>()});
        let c = self.codex.clone();
        let model = self.model.clone();
        let effort = self.effort.clone();
        let platform_key_file =
            (self.provider_route == 1).then(|| journal::expand(&PathBuf::from(&self.platform_key)));
        let provider = (self.provider_route == 2)
            .then(|| journal::expand(&PathBuf::from(&self.provider_file)));
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<PathBuf, String> {
                if root.exists()
                    && std::fs::read_dir(&root)
                        .map_err(|e| e.to_string())?
                        .next()
                        .is_some()
                {
                    return Err(
                        "Choose an empty saved-progress folder, or open its existing workspace."
                            .into(),
                    );
                }
                std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
                let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
                serde_json::to_writer(file.as_file_mut(), &seeds).map_err(|e| e.to_string())?;
                file.flush().map_err(|e| e.to_string())?;
                let codex = provider.is_none() && platform_key_file.is_none();
                let choose_model = provider.is_none();
                let command = cli::Command::Init {
                    seeds: file.path().into(),
                    working_directory: directory,
                    provider_config: provider,
                    platform_key_file,
                    codex_executable: codex.then(|| PathBuf::from(c.executable)),
                    host_home: codex.then(|| PathBuf::from(c.host_home)),
                    codex_home: codex.then(|| PathBuf::from(c.codex_home)),
                    model: choose_model.then_some(model),
                    effort: choose_model.then_some(effort),
                };
                tokio::runtime::Runtime::new()
                    .map_err(|e| e.to_string())?
                    .block_on(cli::execute(&root, &operator, command))
                    .map_err(|e| e.to_string())?;
                root.canonicalize().map_err(|e| e.to_string())
            })();
            let _ = tx.send(Update::Opened(result));
            ctx.request_repaint();
        });
    }

    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::LoginEvent(value) => self.login_event = value,
                Update::Opened(result) => {
                    self.busy = false;
                    match result {
                        Ok(root) => {
                            self.restore_desk = None;
                            let _=remember_workspace(&root);
                            self.workspace = Some(neural::App::new(ctx, root, self.gl.as_ref(), self.operator.clone()))
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::Models(result) => {
                    self.busy = false;
                    match result {
                        Ok(value) => self.models = value,
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::Account(result) => {
                    self.busy = false;
                    self.login_event = Value::Null;
                    match result {
                        Ok(value) => self.account = value,
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
    }

    fn setup(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if ui.available_width() >= 860.0 {
            let gap = ui.spacing().item_spacing.x;
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 22.0;
                ui.columns(2, |columns| {
                    columns[0].spacing_mut().item_spacing.x = gap;
                    columns[1].spacing_mut().item_spacing.x = gap;
                    self.setup_people(&mut columns[0]);
                    self.setup_connection(&mut columns[1], ctx);
                    columns[1].add_space(16.0);
                    self.setup_workspace(&mut columns[1], ctx);
                });
            });
        } else {
            self.setup_people(ui);
            ui.add_space(16.0);
            self.setup_connection(ui, ctx);
            ui.add_space(16.0);
            self.setup_workspace(ui, ctx);
        }
    }

    fn setup_people(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let count_badge = format!(
            "{} {}",
            self.personas.len(),
            if self.personas.len() == 1 {
                "persona"
            } else {
                "personas"
            }
        );
        let badge_color = if self.personas.is_empty() {
            theme::ACCENT
        } else {
            p.accent
        };
        onboarding_card(
            ui,
            "01 · Ensemble",
            "Starting ensemble",
            "Name the author credit and seed the initial personas for this workspace.",
            Some((count_badge.as_str(), badge_color)),
            |ui| self.setup_people_body(ui),
        );
    }

    fn setup_people_body(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        field(ui, "Your name on these profiles", &mut self.operator);
        if self.operator.trim().is_empty() {
            ui.label(
                RichText::new("Required to attribute starting profiles.")
                    .size(12.0)
                    .color(p.ink(theme::ACCENT)),
            );
        } else {
            ui.label(
                RichText::new("Recorded as the author of each starting profile.")
                    .size(12.0)
                    .color(p.muted),
            );
        }
        ui.add_space(10.0);
        let mut remove = None;
        for (i, persona) in self.personas.iter_mut().enumerate() {
            let color = neural::persona_color(&format!("persona-{}", i + 1));
            let ink = p.ink(color);
            ui.push_id(i, |ui| {
                let card = egui::Frame::new()
                    .fill(p.panel.lerp_to_gamma(color, if dark { 0.085 } else { 0.055 }))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        p.border.lerp_to_gamma(color, if dark { 0.34 } else { 0.28 }),
                    ))
                    .corner_radius(9)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 14,
                        top: 13,
                        bottom: 13,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (mark, _) = ui
                                .allocate_exact_size(egui::Vec2::splat(52.0), egui::Sense::hover());
                            design::persona_mark(ui, mark, &persona.name, color);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("PERSONA {}", i + 1))
                                            .monospace()
                                            .size(11.0)
                                            .strong()
                                            .color(ink),
                                    );
                                    design::action_at_right(ui, |ui| {
                                        if ui.small_button("Remove").clicked() {
                                            remove = Some(i);
                                        }
                                    });
                                });
                                ui.add_space(2.0);
                                field(ui, "Persona name", &mut persona.name);
                            });
                        });
                        ui.add_space(8.0);
                        let char_label = ui
                            .horizontal(|ui| {
                                let label = ui.label(
                                    RichText::new("Starting character")
                                        .size(13.0)
                                        .strong()
                                        .color(p.text),
                                );
                                design::action_at_right(ui, |ui| {
                                    let trimmed_len = persona.profile.trim().chars().count();
                                    if trimmed_len == 0 {
                                        ui.label(
                                            RichText::new("Required")
                                                .size(11.5)
                                                .color(p.ink(theme::ACCENT)),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new(format!("{trimmed_len} chars"))
                                                .size(11.5)
                                                .color(p.muted),
                                        );
                                    }
                                });
                                label
                            })
                            .inner;
                        ui.add_space(2.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut persona.profile)
                                .desired_rows(4)
                                .desired_width(f32::INFINITY)
                                .hint_text(
                                    "Describe their traits, voice and tendencies, including OCEAN or VAD if useful.",
                                ),
                        )
                        .labelled_by(char_label.id);
                    });
                let rect = card.response.rect;
                if rect.height() > 22.0 {
                    let bar = egui::Rect::from_min_max(
                        egui::Pos2::new(rect.left() + 1.0, rect.top() + 9.0),
                        egui::Pos2::new(rect.left() + 4.0, rect.bottom() - 9.0),
                    );
                    ui.painter().rect_filled(bar, 2, ink);
                }
            });
            ui.add_space(8.0);
        }
        if let Some(i) = remove {
            self.personas.remove(i);
        }
        if self.personas.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("Add at least one persona to initialize this workspace.")
                            .size(13.0)
                            .color(p.ink(theme::ACCENT)),
                    );
                });
            ui.add_space(8.0);
        }
        if ui.button("+  Add persona").clicked() {
            self.personas.push(PersonaDraft {
                name: format!("Persona {}", self.personas.len() + 1),
                profile: String::new(),
            });
        }
    }

    fn setup_connection(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let route_ready = match self.provider_route {
            1 => {
                !self.platform_key.trim().is_empty()
                    && !self.model.trim().is_empty()
                    && !self.effort.trim().is_empty()
            }
            2 => !self.provider_file.trim().is_empty(),
            _ => {
                !self.model.trim().is_empty()
                    && !self.effort.trim().is_empty()
                    && !self.codex.executable.trim().is_empty()
            }
        };
        let badge = if self.provider_route == 0 && self.account["connected"] == true && route_ready {
            ("Connected", theme::GREEN)
        } else if route_ready {
            ("Configured", theme::GREEN)
        } else if self.provider_route == 0 && self.account["connected"] == true {
            ("Choose model", theme::ACCENT)
        } else {
            ("Setup needed", theme::ACCENT)
        };
        onboarding_card(
            ui,
            "02 · Connection",
            "Model connection",
            "Select how personas authenticate and reach a reasoning model.",
            Some(badge),
            |ui| self.setup_connection_body(ui, ctx),
        );
    }

    fn setup_connection_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        egui::Frame::new()
            .fill(p.field)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.provider_route, 0, "Codex account");
                    ui.selectable_value(&mut self.provider_route, 1, "OpenAI API key");
                    ui.selectable_value(&mut self.provider_route, 2, "Configuration file");
                });
            });
        ui.add_space(10.0);
        if self.provider_route == 1 {
            path_field(
                ui,
                "Private key file",
                &mut self.platform_key,
                "Path to private key or credential file",
                "Choose key file…",
                false,
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Use a private text file containing your key or an existing Studio credential file.",
                    )
                    .size(12.5)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            if ui.available_width() >= 340.0 {
                let gap = ui.spacing().item_spacing.x;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.columns(2, |cols| {
                        cols[0].spacing_mut().item_spacing.x = gap;
                        cols[1].spacing_mut().item_spacing.x = gap;
                        field(&mut cols[0], "Model", &mut self.model);
                        field(&mut cols[1], "Reasoning effort", &mut self.effort);
                    });
                });
            } else {
                field(ui, "Model", &mut self.model);
                ui.add_space(6.0);
                field(ui, "Reasoning effort", &mut self.effort);
            }
        } else if self.provider_route == 2 {
            path_field(
                ui,
                "Provider configuration file",
                &mut self.provider_file,
                "Path to provider configuration file",
                "Choose file…",
                false,
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Uses that file's model, reasoning and credential references from this process's environment.",
                    )
                    .size(12.5)
                    .color(p.muted),
                )
                .wrap(),
            );
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Use your Codex account connection. Persona reasoning calls the provider directly.",
                    )
                    .size(13.0)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Check account").clicked() {
                    self.account_action(ctx, None);
                }
                if ui.button("Sign in").clicked() {
                    self.account_action(ctx, Some(false));
                }
                if ui.button("Device sign-in").clicked() {
                    self.account_action(ctx, Some(true));
                }
                if ui.button("Load models").clicked() {
                    self.load_models(ctx);
                }
            });
            if !self.account.is_null() {
                ui.add_space(8.0);
                let connected = self.account["connected"] == true;
                let tint = if connected {
                    theme::GREEN
                } else {
                    theme::ACCENT
                };
                let tint_ink = p.ink(tint);
                egui::Frame::new()
                    .fill(p.panel.lerp_to_gamma(tint, if dark { 0.14 } else { 0.09 }))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if dark {
                            tint.gamma_multiply(0.42)
                        } else {
                            tint_ink.gamma_multiply(0.28)
                        },
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if connected {
                            ui.horizontal_wrapped(|ui| {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(8.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 4.0, tint_ink);
                                ui.label(
                                    RichText::new(format!(
                                        "Connected: {}",
                                        self.account["email"]
                                            .as_str()
                                            .unwrap_or("Codex account")
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(p.text),
                                );
                                if let Some(plan) = self.account["plan"]
                                    .as_str()
                                    .filter(|s| !s.trim().is_empty())
                                {
                                    theme::badge(ui, plan, theme::GREEN);
                                }
                            });
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Sign in with a ChatGPT account to use this connection.",
                                    )
                                    .size(13.0)
                                    .color(tint_ink),
                                )
                                .wrap(),
                            );
                        }
                    });
            }
            if let Some(models) = self.models["models"].as_array() {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Model").size(12.5).strong().color(p.text));
                        egui::ComboBox::from_id_salt("new-model")
                            .selected_text(if self.model.is_empty() {
                                "Choose a model"
                            } else {
                                &self.model
                            })
                            .show_ui(ui, |ui| {
                                for choice in models {
                                    if let Some(slug) = choice["slug"].as_str() {
                                        if ui
                                            .selectable_value(
                                                &mut self.model,
                                                slug.into(),
                                                choice["display_name"].as_str().unwrap_or(slug),
                                            )
                                            .changed()
                                        {
                                            self.effort = choice["default_effort"]
                                                .as_str()
                                                .unwrap_or("")
                                                .into();
                                        }
                                    }
                                }
                            });
                    });
                    if let Some(choice) = models.iter().find(|m| m["slug"] == self.model) {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Reasoning effort")
                                    .size(12.5)
                                    .strong()
                                    .color(p.text),
                            );
                            egui::ComboBox::from_id_salt("new-effort")
                                .selected_text(if self.effort.is_empty() {
                                    "Choose effort"
                                } else {
                                    &self.effort
                                })
                                .show_ui(ui, |ui| {
                                    for effort in choice["efforts"].as_array().into_iter().flatten()
                                    {
                                        if let Some(label) = effort["label"].as_str() {
                                            ui.selectable_value(
                                                &mut self.effort,
                                                label.into(),
                                                label,
                                            );
                                        }
                                    }
                                });
                        });
                    }
                });
            }
            if !self.model.is_empty() {
                ui.add_space(8.0);
                let effort_label = if self.effort.trim().is_empty() {
                    "effort unset"
                } else {
                    self.effort.trim()
                };
                egui::Frame::new()
                    .fill(p.header)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("ACTIVE MODEL")
                                    .monospace()
                                    .size(10.5)
                                    .color(p.ink(p.accent)),
                            );
                            ui.label(
                                RichText::new(format!("{}  ·  {} reasoning", self.model, effort_label))
                                    .size(13.0)
                                    .strong()
                                    .color(p.text),
                            );
                        });
                    });
            }
            ui.add_space(6.0);
            ui.collapsing("Connection and manual model settings", |ui| {
                ui.add_space(4.0);
                field(ui, "Codex executable", &mut self.codex.executable);
                ui.add_space(4.0);
                field(ui, "Account home", &mut self.codex.host_home);
                ui.add_space(4.0);
                field(ui, "Codex home", &mut self.codex.codex_home);
                ui.add_space(4.0);
                field(ui, "Model", &mut self.model);
                ui.add_space(4.0);
                field(ui, "Reasoning effort", &mut self.effort);
            });
        }
    }

    fn setup_workspace(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ui);
        let mut missing: Vec<&'static str> = Vec::new();
        if self.operator.trim().is_empty() {
            missing.push("your author name");
        }
        if self.personas.is_empty() {
            missing.push("at least one persona");
        } else {
            if self.personas.iter().any(|persona| persona.name.trim().is_empty()) {
                missing.push("every persona's name");
            }
            if self
                .personas
                .iter()
                .any(|persona| persona.profile.trim().is_empty())
            {
                missing.push("every persona's starting character");
            }
        }
        match self.provider_route {
            1 => {
                if self.platform_key.trim().is_empty() {
                    missing.push("private key file");
                }
                if self.model.trim().is_empty() || self.effort.trim().is_empty() {
                    missing.push("model and reasoning effort");
                }
            }
            2 => {
                if self.provider_file.trim().is_empty() {
                    missing.push("provider configuration file");
                }
            }
            _ => {
                if self.codex.executable.trim().is_empty() {
                    missing.push("Codex executable");
                }
                if self.model.trim().is_empty() || self.effort.trim().is_empty() {
                    missing.push("model and reasoning effort");
                }
            }
        }
        if self.working_directory.trim().is_empty() {
            missing.push("working folder");
        }
        if self.state_root.trim().is_empty() {
            missing.push("saved-progress folder");
        }
        let badge = if missing.is_empty() {
            ("Ready to create", theme::GREEN)
        } else {
            ("Incomplete", p.muted)
        };
        onboarding_card(
            ui,
            "03 · Workspace",
            "Workspace locations",
            "Choose the project folder and where saved workspace state is stored.",
            Some(badge),
            |ui| self.setup_workspace_body(ui, ctx, &missing),
        );
    }

    fn setup_workspace_body(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        missing: &[&'static str],
    ) {
        let p = theme::palette(ui);
        path_field(
            ui,
            "Working folder",
            &mut self.working_directory,
            "Folder containing project files",
            "Browse…",
            true,
        );
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Choose the folder containing the files this group can import. Deliveries can be exported from the studio.",
                )
                .size(12.5)
                .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.collapsing("Saved progress location", |ui| {
            ui.add_space(4.0);
            path_field(
                ui,
                "New saved-progress folder",
                &mut self.state_root,
                "Empty folder for saved workspace state",
                "Browse…",
                true,
            );
        });
        ui.add_space(12.0);
        let rule = ui.available_rect_before_wrap();
        ui.painter().hline(
            rule.x_range(),
            rule.top(),
            egui::Stroke::new(1.0_f32, p.panel.lerp_to_gamma(p.border, 0.7)),
        );
        ui.add_space(12.0);
        let valid = missing.is_empty();
        if !valid {
            egui::Frame::new()
                .fill(p.field)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Still needed: {}.", missing.join(", ")))
                                .size(12.5)
                                .color(p.ink(theme::ACCENT)),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(10.0);
        }
        let mut create_clicked = false;
        ui.scope(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(16.0, 8.0);
            create_clicked = ui
                .add_enabled(valid, theme::primary("Create workspace"))
                .clicked();
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Creating a workspace makes no reasoning calls. Add a task and start work when ready.",
                )
                .size(12.5)
                .color(p.muted),
            )
            .wrap(),
        );
        if create_clicked {
            self.create(ctx);
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(workspace) = &mut self.workspace {
            workspace.on_exit(gl);
        }
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.drain(ctx);
        if let Some(reader) = &self.library_read {
            match reader.try_recv() {
                Ok(saved) => { self.saved = saved; self.library_read = None; }
                Err(mpsc::TryRecvError::Disconnected) => self.library_read = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(workspace) = &mut self.workspace {
            workspace.update(ctx, frame);
            if workspace.show_library {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title("Persona Studio".into()));
                workspace.on_exit(self.gl.as_deref());
                self.workspace=None;
                self.library_read=Some(read_library(ctx));
                self.create_mode=false;
                self.error=None;
                theme::apply(ctx, self.library_dark, 1.0);
            }
            return;
        }
        self.library(ctx);
    }
}

impl App {
    fn connection_status(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        if let Some(error) = &self.error {
            let err_hue = Color32::from_rgb(237, 133, 130);
            let err_ink = p.ink(err_hue);
            egui::Frame::new()
                .fill(p.panel.lerp_to_gamma(err_hue, if dark { 0.14 } else { 0.09 }))
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if dark {
                        err_hue.gamma_multiply(0.45)
                    } else {
                        err_ink.gamma_multiply(0.30)
                    },
                ))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(error.as_str()).size(13.5).color(err_ink),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(8.0);
        }
        let login_url = ["url", "auth_url", "verification_url"]
            .into_iter()
            .find_map(|key| self.login_event[key].as_str())
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned);
        let login_code = self.login_event["user_code"]
            .as_str()
            .or(self.login_event["code"].as_str())
            .map(str::to_owned);
        if self.busy || login_url.is_some() || login_code.is_some() {
            egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if self.busy {
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Working…").strong().color(p.text));
                            if self.cancellable && ui.button("Cancel connection").clicked() {
                                self.cancellation.cancel();
                            }
                        });
                    }
                    if let Some(url) = &login_url {
                        ui.hyperlink_to("Open sign-in", url.as_str());
                    }
                    if let Some(code) = &login_code {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Code:").size(13.0).color(p.muted));
                            ui.label(
                                RichText::new(code.as_str())
                                    .monospace()
                                    .strong()
                                    .size(14.0)
                                    .color(p.ink(p.accent)),
                            );
                        });
                    }
                });
            ui.add_space(8.0);
        }
    }
}
