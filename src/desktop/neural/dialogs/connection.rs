use super::*;
use crate::desktop::{helpers, journal::{self, CodexPaths}};
use ai_personas::neural::runner::AuthRoute;

#[derive(PartialEq)]
enum Choice { Codex, Platform }

pub(in crate::desktop::neural) struct Form {
    choice: Choice,
    codex: CodexPaths,
    key_file: String,
    key_file_edited: bool,
    key_file_root: Option<std::path::PathBuf>,
    key_file_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
}

impl Form {
    pub(super) fn new(app: &App) -> Self {
        let people = app.records("personas");
        let platform = !people.is_empty() && people.iter().all(|p| p["body"]["provider"]["mode"] == "platform_api_key");
        let codex = helpers::codex(None).unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            CodexPaths {
                executable: String::new(),
                codex_home: std::env::var("CODEX_HOME").unwrap_or_else(|_| format!("{home}/.codex")),
                host_home: home,
            }
        });
        Self {
            choice: if platform { Choice::Platform } else { Choice::Codex },
            codex,
            key_file: String::new(),
            key_file_edited: false,
            key_file_root: Some(app.root.clone()),
            key_file_rx: None,
        }
    }

    fn poll_key_file(&mut self, ctx: &egui::Context) {
        if let Some(root) = self.key_file_root.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            self.key_file_rx = Some(rx);
            std::thread::spawn(move || {
                // Only recall the path explicitly selected in this workspace; do not
                // open the key, inspect the environment or discover other accounts.
                let key_file = ai_personas::neural::store::open_inspection(&root)
                    .ok()
                    .and_then(|db| {
                        db.query_row(
                            "SELECT json_extract(CAST(o.bytes AS TEXT),'$.platform_key_file')
                                FROM versions v JOIN objects o ON o.digest=v.digest WHERE v.kind='config' AND v.id='runtime'
                                AND json_type(CAST(o.bytes AS TEXT),'$.platform_key_file')='text' ORDER BY v.revision DESC LIMIT 1",
                            [],
                            |r| r.get::<_, String>(0),
                        )
                        .ok()
                    });
                let _ = tx.send(key_file);
                ctx.request_repaint();
            });
        }
        let loaded = self.key_file_rx.as_ref().map(|rx| rx.try_recv());
        match loaded {
            Some(Ok(path)) => {
                if !self.key_file_edited {
                    if let Some(path) = path {
                        self.key_file = path;
                    }
                }
                self.key_file_rx = None;
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.key_file_rx = None;
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => {}
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, app: &mut App) -> Option<Command> {
        self.poll_key_file(ui.ctx());
        let palette = theme::palette(ui);
        ui.strong("Model connection");
        egui::Frame::new()
            .fill(palette.field)
            .stroke(Stroke::new(0.85_f32, palette.border))
            .corner_radius(6)
            .inner_margin(9)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(design::caption("Current ensemble", palette.muted));
                ui.add_space(4.0_f32);
                let dark = ui.visuals().dark_mode;
                let wf = (!app.work.is_empty()).then_some(app.work.as_str());
                let personas = app.records("personas").to_vec();
                for (idx, person) in personas.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(3.0_f32);
                    }
                    let p = &person["body"];
                    let id = s(p, "id");
                    let label = s(p, "label");
                    let settings = &p["provider"];
                    let model = s(settings, "model");
                    let effort = s(settings, "effort");
                    let route = match s(settings, "mode") {
                        "chatgpt_oauth" => "ChatGPT OAuth",
                        "siwc_oauth" => "OpenAI OAuth",
                        "platform_api_key" => "OpenAI API key",
                        _ => "Configured provider",
                    };
                    let hue = persona_color(id);
                    let ink = palette.ink(hue);
                    ui.horizontal_wrapped(|ui| {
                        let (mark, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(18.0_f32),
                            egui::Sense::hover(),
                        );
                        app.paint_persona_sigil(ui, mark, id, wf);
                        ui.label(RichText::new(label).strong().color(ink));
                        for (text, tone) in [(model, TEAL), (effort, palette.amber)] {
                            if text.is_empty() {
                                continue;
                            }
                            let pill_ink = palette.ink(tone);
                            egui::Frame::new()
                                .fill(pill_ink.gamma_multiply(if dark {
                                    0.10_f32
                                } else {
                                    0.09_f32
                                }))
                                .stroke(Stroke::new(0.75_f32, pill_ink.gamma_multiply(0.35_f32)))
                                .inner_margin(egui::Margin::symmetric(5, 1))
                                .corner_radius(4)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(text)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(pill_ink),
                                    );
                                });
                        }
                        ui.label(
                            RichText::new(route)
                                .size(11.5_f32)
                                .color(palette.muted),
                        );
                    });
                }
            });
        if app.running || matches!(app.runner_observation, ai_personas::neural::live::RunnerObservation::Observed { .. }) {
            ui.horizontal_wrapped(|ui| {
                ui.small("Finish the current run to change connections.");
                app.finish_run_button(ui);
            });
            return None;
        }
        ui.add_space(4.0_f32);
        ui.label(design::caption("Connection for future calls", palette.muted));
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.choice, Choice::Codex, "Codex login");
            ui.selectable_value(&mut self.choice, Choice::Platform, "OpenAI API key");
        });
        let ready = app.can_start_run();
        match self.choice {
            Choice::Platform => {
                ui.small("Choose a private key file or a saved Studio credential file.");
                let label = ui.label("Private key file");
                let hint = if self.key_file_rx.is_some() {
                    "Loading saved key file path…"
                } else {
                    "Path to key file"
                };
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.key_file)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id)
                    .changed()
                {
                    self.key_file_edited = true;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Choose file…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().set_title("Choose OpenAI key file").pick_file() {
                            self.key_file = path.display().to_string();
                            self.key_file_edited = true;
                        }
                    }
                    ui.add_enabled(ready && !self.key_file.trim().is_empty(), theme::primary("Use key file"))
                        .on_hover_text("Save this connection for the ensemble. Each persona keeps its model and effort.")
                        .clicked().then(|| Command::ConnectPlatform {
                            platform_key_file: journal::expand(std::path::Path::new(self.key_file.trim())),
                        })
                }).inner
            }
            Choice::Codex => {
                ui.small("Use your signed-in Codex account for authentication.");
                let c = &mut self.codex;
                ui.collapsing("Codex account location", |ui| {
                    for (label, path) in [("Executable", &mut c.executable), ("Account home", &mut c.host_home), ("Codex home", &mut c.codex_home)] {
                        ui.label(label);
                        ui.add(egui::TextEdit::singleline(path).desired_width(f32::INFINITY));
                    }
                });
                let complete = [&c.executable, &c.host_home, &c.codex_home].iter().all(|s| !s.trim().is_empty());
                ui.add_enabled(ready && complete, theme::primary("Use Codex login"))
                    .on_hover_text("Save this connection for the ensemble. Each persona keeps its model and effort.")
                    .clicked().then(|| Command::ConnectCodex(AuthRoute {
                        codex_executable: c.executable.trim().into(),
                        host_home: c.host_home.trim().into(),
                        codex_home: c.codex_home.trim().into(),
                    }))
            }
        }
    }
}
