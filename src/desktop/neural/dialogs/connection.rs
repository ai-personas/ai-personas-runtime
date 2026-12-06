use super::*;
use crate::desktop::{
    helpers,
    journal::{self, CodexPaths},
};
use ai_personas::neural::runner::AuthRoute;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Codex,
    Platform,
    OpenRouter,
}

pub(in crate::desktop::neural) struct Form {
    choice: Choice,
    codex: CodexPaths,
    key_file: String,
    key_file_edited: bool,
    openrouter_key_file: String,
    openrouter_key_file_edited: bool,
    openrouter_key_input: String,
    key_file_root: Option<std::path::PathBuf>,
    key_file_rx: Option<std::sync::mpsc::Receiver<(Option<String>, Option<String>)>>,
    persona_count_pill: (usize, String),
    edit_persona_id: String,
    edit_model: String,
    edit_effort: String,
    edit_reason: String,
    local_error: Option<String>,
}

impl Form {
    pub(super) fn new(app: &App) -> Self {
        let people = app.records("personas");
        let openrouter = !people.is_empty()
            && people
                .iter()
                .all(|p| p["body"]["provider"]["mode"] == "open_router_api_key");
        let platform = !people.is_empty()
            && people
                .iter()
                .all(|p| p["body"]["provider"]["mode"] == "platform_api_key");
        let codex = helpers::codex(None).unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            CodexPaths {
                executable: String::new(),
                codex_home: std::env::var("CODEX_HOME")
                    .unwrap_or_else(|_| format!("{home}/.codex")),
                host_home: home,
            }
        });
        Self {
            choice: if openrouter {
                Choice::OpenRouter
            } else if platform {
                Choice::Platform
            } else {
                Choice::Codex
            },
            codex,
            key_file: String::new(),
            key_file_edited: false,
            openrouter_key_file: String::new(),
            openrouter_key_file_edited: false,
            openrouter_key_input: String::new(),
            key_file_root: Some(app.root.clone()),
            key_file_rx: None,
            persona_count_pill: (0, String::new()),
            edit_persona_id: String::new(),
            edit_model: String::new(),
            edit_effort: String::new(),
            edit_reason: String::new(),
            local_error: None,
        }
    }

    fn poll_key_file(&mut self, ctx: &egui::Context) {
        if let Some(root) = self.key_file_root.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            self.key_file_rx = Some(rx);
            std::thread::spawn(move || {
                // Only recall the paths explicitly selected in this workspace; do not
                // open keys, inspect the environment or discover other accounts.
                let db = data::open(&root).ok();
                let query_field = |field: &str| -> Option<String> {
                    let db = db.as_ref()?;
                    db.query_row(
                        &format!(
                            "SELECT json_extract(CAST(o.bytes AS TEXT),'$.{field}')
                                FROM versions v JOIN objects o ON o.digest=v.digest WHERE v.kind='config' AND v.id='runtime'
                                AND json_type(CAST(o.bytes AS TEXT),'$.{field}')='text' ORDER BY v.revision DESC LIMIT 1"
                        ),
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
                };
                let _ = tx.send((
                    query_field("platform_key_file"),
                    query_field("openrouter_key_file"),
                ));
                ctx.request_repaint();
            });
        }
        let loaded = self.key_file_rx.as_ref().map(|rx| rx.try_recv());
        match loaded {
            Some(Ok((platform_path, openrouter_path))) => {
                if !self.key_file_edited {
                    if let Some(path) = platform_path {
                        self.key_file = path;
                    }
                }
                if !self.openrouter_key_file_edited {
                    if let Some(path) = openrouter_path {
                        self.openrouter_key_file = path;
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
        let personas_len = app.records("personas").len();
        if personas_len > 0 && self.persona_count_pill.0 != personas_len {
            self.persona_count_pill = (
                personas_len,
                counted(personas_len as u64, "persona", "personas"),
            );
        }
        let count_pill = (personas_len > 0).then_some(self.persona_count_pill.1.as_str());
        modal_plate(ui, Some(TEAL), |ui| {
            let wf = (!app.work.is_empty()).then_some(app.work.as_str());
            let personas = app.records("personas");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.label(design::caption("Model connection · current ensemble", palette.muted));
                if let Some(pill) = count_pill {
                    modal_pill(ui, pill, TEAL);
                }
            });
            ui.add_space(5.0_f32);
            if personas.is_empty() {
                ui.label(
                    RichText::new("No personas configured yet.")
                        .size(theme::SMALL_TEXT)
                        .color(palette.muted),
                );
            }
            for (idx, person) in personas.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(4.0_f32);
                }
                let p = &person["body"];
                let id = s(p, "id");
                let label = s(p, "label");
                let settings = &p["provider"];
                let model = s(settings, "model");
                let effort = s(settings, "effort");
                let route = provider_route_label(settings).unwrap_or("Configured provider");
                let hue = persona_color(id);
                let ink = palette.ink(hue);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    let (mark, _) = ui.allocate_exact_size(
                        egui::Vec2::splat(20.0_f32),
                        egui::Sense::hover(),
                    );
                    app.paint_persona_sigil(ui, mark, id, wf);
                    ui.label(RichText::new(label).strong().color(ink));
                    if !model.is_empty() {
                        modal_pill(ui, model, TEAL);
                    }
                    if !effort.is_empty() {
                        modal_pill(ui, effort, palette.amber);
                    }
                    ui.label(
                        RichText::new(route)
                            .size(11.5_f32)
                            .color(palette.muted),
                    );
                });
            }
        });
        if app.running
            || matches!(
                app.runner_observation,
                ai_personas::neural::live::RunnerObservation::Observed { .. }
            )
        {
            ui.add_space(6.0_f32);
            modal_plate(ui, Some(palette.amber), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Finish the current run to change connections.")
                            .size(theme::SMALL_TEXT)
                            .color(palette.muted),
                    );
                    app.finish_run_button(ui);
                });
            });
            return None;
        }
        ui.add_space(6.0_f32);
        let ready = app.can_start_run();
        let editable = !app.busy;
        let mut command = None;
        if let Some(err) = &self.local_error {
            ui.label(RichText::new(err).size(11.5_f32).color(palette.ink(theme::CORAL)));
            ui.add_space(4.0_f32);
        }
        modal_plate(ui, None, |ui| {
            ui.label(design::caption("Connection for future calls", palette.muted));
            ui.add_space(4.0_f32);
            ui.add_enabled_ui(editable, |ui| {
                design::segmented_tabs(
                    ui,
                    "connection-auth-choice",
                    &mut self.choice,
                    &[
                        (Choice::Codex, "Codex login", None),
                        (Choice::Platform, "OpenAI API key", None),
                        (Choice::OpenRouter, "OpenRouter", None),
                    ],
                    None,
                );
            });
            ui.add_space(4.0_f32);
            command = match self.choice {
                Choice::OpenRouter => {
                    ui.label(
                        RichText::new(
                            "Paste an OpenRouter API key (saved privately with 0600 permissions) or select a private key file.",
                        )
                        .size(11.5_f32)
                        .color(palette.muted),
                    );
                    let key_lbl = ui.label("OpenRouter API key (optional paste)");
                    ui.add_enabled(
                        editable,
                        egui::TextEdit::singleline(&mut self.openrouter_key_input)
                            .password(true)
                            .hint_text("sk-or-v1-…")
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(key_lbl.id);
                    ui.add_space(4.0_f32);
                    let label = ui.label("Private key file");
                    let hint = if self.key_file_rx.is_some() {
                        "Loading saved key file path…"
                    } else {
                        "~/.local/state/ai-personas/keys/openrouter.key"
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(editable, egui::Button::new("Choose file…"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Choose OpenRouter key file")
                                    .pick_file()
                                {
                                    self.openrouter_key_file = path.display().to_string();
                                    self.openrouter_key_file_edited = true;
                                }
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            editable,
                                            egui::TextEdit::singleline(
                                                &mut self.openrouter_key_file,
                                            )
                                            .hint_text(hint)
                                            .desired_width(ui.available_width().max(80.0_f32)),
                                        )
                                        .labelled_by(label.id)
                                        .changed()
                                    {
                                        self.openrouter_key_file_edited = true;
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(6.0_f32);
                    let has_input = !self.openrouter_key_input.trim().is_empty()
                        || !self.openrouter_key_file.trim().is_empty();
                    if ui
                        .add_enabled_ui(ready && has_input, |ui| {
                            theme::primary_btn(ui, "Use OpenRouter").on_hover_text(
                                "Save this OpenRouter connection for the ensemble. Each persona keeps its model and effort.",
                            )
                        })
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        let target_path = if !self.openrouter_key_file.trim().is_empty() {
                            journal::expand(std::path::Path::new(self.openrouter_key_file.trim()))
                        } else {
                            let home = std::env::var("HOME").unwrap_or_default();
                            std::path::PathBuf::from(home)
                                .join(".local/state/ai-personas/keys/openrouter.key")
                        };
                        if !self.openrouter_key_input.trim().is_empty() {
                            match ai_personas::neural::platform_key::save_private_key(
                                &target_path,
                                self.openrouter_key_input.trim(),
                            ) {
                                Ok(saved) => {
                                    self.openrouter_key_input.clear();
                                    self.openrouter_key_file = saved.display().to_string();
                                    Some(Command::ConnectOpenRouter {
                                        openrouter_key_file: saved,
                                    })
                                }
                                Err(err) => {
                                    self.local_error = Some(err.to_string());
                                    None
                                }
                            }
                        } else {
                            Some(Command::ConnectOpenRouter {
                                openrouter_key_file: target_path,
                            })
                        }
                    } else {
                        None
                    }
                }
                Choice::Platform => {
                    ui.label(
                        RichText::new("Choose a private key file or a saved Studio credential file.")
                            .size(11.5_f32)
                            .color(palette.muted),
                    );
                    let label = ui.label("Private key file");
                    let hint = if self.key_file_rx.is_some() {
                        "Loading saved key file path…"
                    } else {
                        "Path to key file"
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(editable, egui::Button::new("Choose file…"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Choose OpenAI key file")
                                    .pick_file()
                                {
                                    self.key_file = path.display().to_string();
                                    self.key_file_edited = true;
                                }
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            editable,
                                            egui::TextEdit::singleline(&mut self.key_file)
                                                .hint_text(hint)
                                                .desired_width(ui.available_width().max(80.0_f32)),
                                        )
                                        .labelled_by(label.id)
                                        .changed()
                                    {
                                        self.key_file_edited = true;
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(6.0_f32);
                    ui.add_enabled_ui(ready && !self.key_file.trim().is_empty(), |ui| {
                        theme::primary_btn(ui, "Use key file").on_hover_text(
                            "Save this connection for the ensemble. Each persona keeps its model and effort.",
                        )
                    })
                    .inner
                    .clicked()
                    .then(|| Command::ConnectPlatform {
                        platform_key_file: journal::expand(std::path::Path::new(
                            self.key_file.trim(),
                        )),
                    })
                }
                Choice::Codex => {
                    ui.label(
                        RichText::new("Use your signed-in Codex account for authentication.")
                            .size(11.5_f32)
                            .color(palette.muted),
                    );
                    let c = &mut self.codex;
                    ui.collapsing("Codex account location", |ui| {
                        for (label, path) in [
                            ("Executable", &mut c.executable),
                            ("Account home", &mut c.host_home),
                            ("Codex home", &mut c.codex_home),
                        ] {
                            let lbl = ui.label(label);
                            ui.add_enabled(
                                editable,
                                egui::TextEdit::singleline(path).desired_width(f32::INFINITY),
                            )
                            .labelled_by(lbl.id);
                        }
                    });
                    let complete = [&c.executable, &c.host_home, &c.codex_home]
                        .iter()
                        .all(|s| !s.trim().is_empty());
                    ui.add_space(6.0_f32);
                    ui.add_enabled_ui(ready && complete, |ui| {
                        theme::primary_btn(ui, "Use Codex login").on_hover_text(
                            "Save this connection for the ensemble. Each persona keeps its model and effort.",
                        )
                    })
                    .inner
                    .clicked()
                    .then(|| {
                        Command::ConnectCodex(AuthRoute {
                            codex_executable: c.executable.trim().into(),
                            host_home: c.host_home.trim().into(),
                            codex_home: c.codex_home.trim().into(),
                        })
                    })
                }
            };
        });
        if command.is_none() {
            let personas = app.records("personas");
            if !personas.is_empty() {
                ui.add_space(6.0_f32);
                modal_plate(ui, None, |ui| {
                    ui.label(design::caption("Change persona model", palette.muted));
                    ui.add_space(4.0_f32);
                    if self.edit_persona_id.is_empty() {
                        if let Some(first) = personas.first() {
                            self.edit_persona_id = s(&first["body"], "id").to_owned();
                            self.edit_model = s(&first["body"]["provider"], "model").to_owned();
                            self.edit_effort = s(&first["body"]["provider"], "effort").to_owned();
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        let selected_label = personas
                            .iter()
                            .find(|p| s(&p["body"], "id") == self.edit_persona_id)
                            .map(|p| s(&p["body"], "label"))
                            .unwrap_or(self.edit_persona_id.as_str());
                        egui::ComboBox::from_id_salt("settings-edit-persona")
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                for person in personas {
                                    let pid = s(&person["body"], "id");
                                    let plabel = s(&person["body"], "label");
                                    if ui
                                        .selectable_value(
                                            &mut self.edit_persona_id,
                                            pid.to_owned(),
                                            plabel,
                                        )
                                        .changed()
                                    {
                                        self.edit_model =
                                            s(&person["body"]["provider"], "model").to_owned();
                                        self.edit_effort =
                                            s(&person["body"]["provider"], "effort").to_owned();
                                    }
                                }
                            });
                        ui.add_enabled(
                            editable,
                            egui::TextEdit::singleline(&mut self.edit_model)
                                .hint_text("Model slug")
                                .desired_width(220.0_f32),
                        );
                        ui.add_enabled(
                            editable,
                            egui::TextEdit::singleline(&mut self.edit_effort)
                                .hint_text("effort")
                                .desired_width(72.0_f32),
                        );
                    });
                    ui.add_space(4.0_f32);
                    ui.add_enabled(
                        editable,
                        egui::TextEdit::singleline(&mut self.edit_reason)
                            .hint_text("Reason for model update (optional)")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0_f32);
                    let can_save = ready
                        && !self.edit_persona_id.trim().is_empty()
                        && !self.edit_model.trim().is_empty()
                        && !self.edit_effort.trim().is_empty();
                    if ui
                        .add_enabled_ui(can_save, |ui| theme::primary_btn(ui, "Update model"))
                        .inner
                        .clicked()
                    {
                        let reason = if self.edit_reason.trim().is_empty() {
                            "Operator updated model selection in Studio settings".to_owned()
                        } else {
                            self.edit_reason.trim().to_owned()
                        };
                        command = Some(Command::Configure {
                            persona: self.edit_persona_id.trim().to_owned(),
                            model: Some(self.edit_model.trim().to_owned()),
                            effort: Some(self.edit_effort.trim().to_owned()),
                            expected: None,
                            reason,
                        });
                    }
                });
            }
        }
        command
    }
}
