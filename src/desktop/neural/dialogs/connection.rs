use super::*;
use crate::desktop::{
    helpers,
    journal::{self, CodexPaths},
    local_llm_ui::LocalLlmPanel,
};
use ai_personas::{neural::runner::AuthRoute, provider::AccessMode};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Codex,
    Platform,
    OpenRouter,
    LocalLlm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceRouteKind {
    Empty,
    Uniform(AccessMode),
    Mixed,
    Unknown,
}

struct RecalledSettings {
    platform_key_file: Option<String>,
    openrouter_key_file: Option<String>,
    local_cfg: Option<ai_personas::local_llm::WorkspaceLocalLlmConfig>,
    codex_model_effort: Option<(String, String)>,
    platform_model_effort: Option<(String, String)>,
    openrouter_model_effort: Option<(String, String)>,
}

fn parse_access_mode(value: &Value) -> Option<AccessMode> {
    serde_json::from_value::<AccessMode>(value.clone()).ok()
}

fn detect_workspace_route(people: &[Value]) -> WorkspaceRouteKind {
    if people.is_empty() {
        return WorkspaceRouteKind::Empty;
    }
    let mut first: Option<AccessMode> = None;
    for person in people {
        let Some(mode) = parse_access_mode(&person["body"]["provider"]["mode"]) else {
            return WorkspaceRouteKind::Unknown;
        };
        match first {
            None => first = Some(mode),
            Some(prev) if prev == mode => {}
            Some(prev) => {
                let both_codex = matches!(prev, AccessMode::ChatgptOAuth | AccessMode::SiwcOAuth)
                    && matches!(mode, AccessMode::ChatgptOAuth | AccessMode::SiwcOAuth);
                if !both_codex {
                    return WorkspaceRouteKind::Mixed;
                }
            }
        }
    }
    match first {
        Some(mode) => WorkspaceRouteKind::Uniform(mode),
        None => WorkspaceRouteKind::Unknown,
    }
}

fn default_openrouter_key_path() -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join(".local/state")
        })
        .join("ai-personas/keys/openrouter.key")
}

fn is_local_model_slug(model: &str) -> bool {
    model.trim().starts_with("hf/")
}

fn valid_identifier(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(in crate::desktop::neural) struct Form {
    choice: Option<Choice>,
    codex: CodexPaths,
    key_file: String,
    key_file_edited: bool,
    openrouter_key_file: String,
    openrouter_key_file_edited: bool,
    openrouter_key_input: String,
    local_llm: LocalLlmPanel,
    local_llm_active: bool,
    local_llm_edited: bool,
    workspace_local_model: Option<String>,
    codex_switch_model: String,
    codex_switch_effort: String,
    platform_switch_model: String,
    platform_switch_effort: String,
    openrouter_switch_model: String,
    openrouter_switch_effort: String,
    switch_fields_edited: bool,
    key_file_root: Option<std::path::PathBuf>,
    key_file_rx: Option<std::sync::mpsc::Receiver<RecalledSettings>>,
    persona_count_pill: (usize, String),
    edit_persona_id: String,
    edit_model: String,
    edit_effort: String,
    edit_reason: String,
    local_error: Option<String>,
}

impl Drop for Form {
    fn drop(&mut self) {
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
    }
}

impl Form {
    pub(in crate::desktop::neural) fn is_pulling_local_llm(&self) -> bool {
        self.local_llm.busy_pulling
    }

    pub(in crate::desktop::neural) fn cancel_local_llm_pull(&mut self) {
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
    }

    pub(in crate::desktop::neural) fn poll_local_llm_if_pulling(&mut self, ctx: &egui::Context) {
        if self.local_llm.busy_pulling {
            let _ = self.local_llm.poll(ctx);
        }
    }

    pub(super) fn new(app: &App) -> Self {
        let people = app.records("personas");
        let route_kind = detect_workspace_route(people);
        let local_llm_active = route_kind == WorkspaceRouteKind::Uniform(AccessMode::LocalLlm);
        let any_local = people.iter().any(|p| {
            parse_access_mode(&p["body"]["provider"]["mode"]) == Some(AccessMode::LocalLlm)
                || is_local_model_slug(s(&p["body"]["provider"], "model"))
        });
        let choice = match route_kind {
            WorkspaceRouteKind::Uniform(AccessMode::LocalLlm) => Some(Choice::LocalLlm),
            WorkspaceRouteKind::Uniform(AccessMode::OpenRouterApiKey) => Some(Choice::OpenRouter),
            WorkspaceRouteKind::Uniform(AccessMode::PlatformApiKey) => Some(Choice::Platform),
            WorkspaceRouteKind::Uniform(AccessMode::ChatgptOAuth | AccessMode::SiwcOAuth) => {
                Some(Choice::Codex)
            }
            WorkspaceRouteKind::Uniform(
                AccessMode::AnthropicApiKey | AccessMode::OpenCodeApiKey,
            )
            | WorkspaceRouteKind::Mixed
            | WorkspaceRouteKind::Unknown
            | WorkspaceRouteKind::Empty => None,
        };
        let codex = helpers::codex(None).unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            CodexPaths {
                executable: String::new(),
                codex_home: std::env::var("CODEX_HOME")
                    .unwrap_or_else(|_| format!("{home}/.codex")),
                host_home: home,
            }
        });
        let mut local_llm = LocalLlmPanel::new();
        let workspace_local_model = local_llm_active
            .then(|| {
                people
                    .first()
                    .and_then(|p| p["body"]["provider"]["model"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .flatten();
        if let Some(active_model) = &workspace_local_model {
            if let Some(matched) = local_llm
                .ranked
                .iter()
                .find(|m| m.spec.model_id == *active_model)
                .map(|m| m.spec.clone())
            {
                local_llm.select_model(&matched);
            } else {
                local_llm.selected_model_id = active_model.clone();
                local_llm.selected_hf_repo = None;
                local_llm.selected_hf_file = None;
            }
        }
        Self {
            choice,
            codex,
            key_file: String::new(),
            key_file_edited: false,
            openrouter_key_file: String::new(),
            openrouter_key_file_edited: false,
            openrouter_key_input: String::new(),
            local_llm,
            local_llm_active,
            local_llm_edited: false,
            workspace_local_model,
            codex_switch_model: if any_local {
                "gpt-5.4".into()
            } else {
                String::new()
            },
            codex_switch_effort: "high".into(),
            platform_switch_model: "gpt-5.4".into(),
            platform_switch_effort: "high".into(),
            openrouter_switch_model: "openai/gpt-4o-mini".into(),
            openrouter_switch_effort: "default".into(),
            switch_fields_edited: false,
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
                // Read ONLY the current workspace runtime config from `heads` so stale
                // historical Local LLM configs from prior switches do not resurrect.
                let local_cfg = db.as_ref().and_then(|db| {
                    let raw: String = db
                        .query_row(
                            "SELECT json_extract(CAST(o.bytes AS TEXT),'$.local_llm')
                                FROM heads h JOIN objects o ON o.digest=h.digest
                                WHERE h.kind='config' AND h.id='runtime'
                                AND json_type(CAST(o.bytes AS TEXT),'$.local_llm')='object'",
                            [],
                            |r| r.get(0),
                        )
                        .ok()?;
                    serde_json::from_str::<ai_personas::local_llm::WorkspaceLocalLlmConfig>(&raw)
                        .ok()
                });
                let mut codex_model_effort: Option<(String, String)> = None;
                let mut platform_model_effort: Option<(String, String)> = None;
                let mut openrouter_model_effort: Option<(String, String)> = None;
                if let Some(db) = db.as_ref() {
                    if let Ok(mut stmt) = db.prepare(
                        "SELECT json_extract(CAST(o.bytes AS TEXT),'$.provider.mode'),
                                json_extract(CAST(o.bytes AS TEXT),'$.provider.model'),
                                json_extract(CAST(o.bytes AS TEXT),'$.provider.effort')
                         FROM versions v JOIN objects o ON o.digest=v.digest
                         WHERE v.kind='persona'
                         ORDER BY v.created DESC, v.revision DESC LIMIT 48",
                    ) {
                        if let Ok(rows) = stmt.query_map([], |r| {
                            Ok((
                                r.get::<_, Option<String>>(0)?,
                                r.get::<_, Option<String>>(1)?,
                                r.get::<_, Option<String>>(2)?,
                            ))
                        }) {
                            for row in rows.flatten() {
                                let (Some(mode_str), Some(model), Some(effort)) = row else {
                                    continue;
                                };
                                let Some(mode) = parse_access_mode(&Value::String(mode_str)) else {
                                    continue;
                                };
                                if !valid_identifier(&model)
                                    || is_local_model_slug(&model)
                                    || !valid_identifier(&effort)
                                {
                                    continue;
                                }
                                match mode {
                                    AccessMode::ChatgptOAuth | AccessMode::SiwcOAuth
                                        if effort != "default" && codex_model_effort.is_none() =>
                                    {
                                        codex_model_effort = Some((model, effort));
                                    }
                                    AccessMode::PlatformApiKey
                                        if platform_model_effort.is_none() =>
                                    {
                                        platform_model_effort = Some((model, effort));
                                    }
                                    AccessMode::OpenRouterApiKey
                                        if openrouter_model_effort.is_none() =>
                                    {
                                        openrouter_model_effort = Some((model, effort));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                let _ = tx.send(RecalledSettings {
                    platform_key_file: query_field("platform_key_file"),
                    openrouter_key_file: query_field("openrouter_key_file"),
                    local_cfg,
                    codex_model_effort,
                    platform_model_effort,
                    openrouter_model_effort,
                });
                ctx.request_repaint();
            });
        }
        let loaded = self.key_file_rx.as_ref().map(|rx| rx.try_recv());
        match loaded {
            Some(Ok(recalled)) => {
                if !self.key_file_edited {
                    if let Some(path) = recalled.platform_key_file {
                        self.key_file = path;
                    }
                }
                if !self.openrouter_key_file_edited {
                    if let Some(path) = recalled.openrouter_key_file {
                        self.openrouter_key_file = path;
                    }
                }
                if self.local_llm_active && !self.local_llm_edited {
                    if let Some(cfg) = recalled.local_cfg {
                        let active_model = self.workspace_local_model.clone();
                        self.local_llm
                            .apply_workspace_config(&cfg, active_model.as_deref());
                        if cfg.hf_repo.is_none() || cfg.hf_file.is_none() {
                            if let Some(matched) = active_model.as_deref().and_then(|id| {
                                self.local_llm
                                    .ranked
                                    .iter()
                                    .find(|m| m.spec.model_id == id)
                                    .map(|m| m.spec.clone())
                            }) {
                                self.local_llm.select_model(&matched);
                            } else {
                                self.local_llm.selected_hf_repo = cfg.hf_repo.clone();
                                self.local_llm.selected_hf_file = cfg.hf_file.clone();
                            }
                        } else if active_model.is_none() {
                            if let (Some(repo), Some(file)) = (&cfg.hf_repo, &cfg.hf_file) {
                                if let Some(matched) = self
                                    .local_llm
                                    .ranked
                                    .iter()
                                    .find(|m| &m.spec.hf_repo == repo && &m.spec.hf_file == file)
                                    .map(|m| m.spec.clone())
                                {
                                    self.local_llm.select_model(&matched);
                                } else {
                                    self.local_llm.selected_model_id = format!("hf/{repo}:GGUF");
                                }
                            }
                        }
                    }
                }
                if !self.switch_fields_edited {
                    if let Some((m, e)) = recalled.codex_model_effort {
                        if !self.codex_switch_model.is_empty() {
                            self.codex_switch_model = m;
                        }
                        self.codex_switch_effort = e;
                    }
                    if let Some((m, e)) = recalled.platform_model_effort {
                        self.platform_switch_model = m;
                        self.platform_switch_effort = e;
                    }
                    if let Some((m, e)) = recalled.openrouter_model_effort {
                        self.openrouter_switch_model = m;
                        self.openrouter_switch_effort = e;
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

    #[allow(clippy::too_many_arguments)]
    fn show_cloud_transition_fields(
        ui: &mut Ui,
        palette: theme::Palette,
        editable: bool,
        banner: &str,
        model: &mut String,
        model_hint: &str,
        model_required: bool,
        effort: &mut String,
        effort_choices: &[&str],
        disallow_default_effort: bool,
        edited: &mut bool,
    ) -> bool {
        ui.add_space(4.0_f32);
        modal_notice(ui, palette.amber, banner);
        ui.add_space(5.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let model_lbl = ui.label(if model_required {
                "Cloud model"
            } else {
                "Model override (optional)"
            });
            if ui
                .add_enabled(
                    editable,
                    egui::TextEdit::singleline(model)
                        .hint_text(model_hint)
                        .desired_width(210.0_f32),
                )
                .labelled_by(model_lbl.id)
                .changed()
            {
                *edited = true;
            }
            let effort_lbl = ui.label("Effort");
            if ui
                .add_enabled(
                    editable,
                    egui::TextEdit::singleline(effort)
                        .hint_text(if disallow_default_effort {
                            "high"
                        } else {
                            "default"
                        })
                        .desired_width(76.0_f32),
                )
                .labelled_by(effort_lbl.id)
                .changed()
            {
                *edited = true;
            }
        });
        ui.add_space(3.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            ui.label(
                RichText::new("Quick effort:")
                    .size(11.0_f32)
                    .color(palette.muted),
            );
            for &level in effort_choices {
                if ui
                    .add_enabled(
                        editable,
                        egui::Button::selectable(effort.trim() == level, level),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    *effort = level.to_owned();
                    *edited = true;
                }
            }
        });
        let model_ok = if model_required {
            valid_identifier(model) && !is_local_model_slug(model)
        } else {
            model.trim().is_empty() || (valid_identifier(model) && !is_local_model_slug(model))
        };
        let effort_ok = valid_identifier(effort)
            && (!disallow_default_effort || effort.trim() != "default");
        if !model_ok {
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new("Enter a valid non-local cloud model slug (not hf/…).")
                    .size(11.0_f32)
                    .color(palette.ink(theme::CORAL)),
            );
        }
        if !effort_ok {
            ui.add_space(3.0_f32);
            let msg = if disallow_default_effort {
                "Codex login requires an explicit reasoning effort (low, medium, high, or xhigh)."
            } else {
                "Enter a valid reasoning effort."
            };
            ui.label(
                RichText::new(msg)
                    .size(11.0_f32)
                    .color(palette.ink(theme::CORAL)),
            );
        }
        model_ok && effort_ok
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
        let personas_snapshot = app.records("personas");
        let workspace_route = detect_workspace_route(personas_snapshot);
        let any_local_llm = personas_snapshot.iter().any(|p| {
            parse_access_mode(&p["body"]["provider"]["mode"]) == Some(AccessMode::LocalLlm)
                || is_local_model_slug(s(&p["body"]["provider"], "model"))
        });
        let any_default_effort = personas_snapshot
            .iter()
            .any(|p| s(&p["body"]["provider"], "effort").trim() == "default");
        let persona_ids: Vec<String> = personas_snapshot
            .iter()
            .map(|p| s(&p["body"], "id").to_owned())
            .filter(|id| !id.is_empty())
            .collect();
        let known_personas: Vec<(String, String)> = personas_snapshot
            .iter()
            .filter_map(|p| {
                let id = s(&p["body"], "id").trim();
                if id.is_empty() {
                    return None;
                }
                let label = s(&p["body"], "label").trim();
                Some((
                    id.to_owned(),
                    if label.is_empty() {
                        id.to_owned()
                    } else {
                        label.to_owned()
                    },
                ))
            })
            .collect();
        if any_local_llm && self.codex_switch_model.trim().is_empty() && !self.switch_fields_edited
        {
            self.codex_switch_model = "gpt-5.4".into();
        }
        let mut command = None;
        if let Some(err) = &self.local_error {
            ui.label(RichText::new(err).size(11.5_f32).color(palette.ink(theme::CORAL)));
            ui.add_space(4.0_f32);
        }
        modal_plate(ui, None, |ui| {
            ui.label(design::caption("Connection for future calls", palette.muted));
            ui.add_space(4.0_f32);
            let prev_choice = self.choice;
            let tab_changed = ui
                .add_enabled_ui(editable, |ui| {
                    design::segmented_tabs(
                        ui,
                        "connection-auth-choice",
                        &mut self.choice,
                        &[
                            (Some(Choice::Codex), "Codex login", None),
                            (Some(Choice::Platform), "OpenAI API key", None),
                            (Some(Choice::OpenRouter), "OpenRouter", None),
                            (Some(Choice::LocalLlm), "Local LLM", None),
                        ],
                        None,
                    )
                })
                .inner;
            if tab_changed && self.choice != prev_choice {
                self.local_error = None;
                if prev_choice == Some(Choice::LocalLlm) && self.local_llm.busy_pulling {
                    self.local_llm.cancel_pull();
                }
            }
            if self.choice != Some(Choice::LocalLlm) && self.local_llm.busy_pulling {
                let _ = self.local_llm.poll(ui.ctx());
            }
            ui.add_space(4.0_f32);
            command = match self.choice {
                None => {
                    let summary = match workspace_route {
                        WorkspaceRouteKind::Uniform(AccessMode::AnthropicApiKey) => {
                            "This workspace currently uses Anthropic API credentials. Select a connection tab above if you want to switch the ensemble to another provider."
                        }
                        WorkspaceRouteKind::Uniform(AccessMode::OpenCodeApiKey) => {
                            "This workspace currently uses OpenCode API credentials. Select a connection tab above if you want to switch the ensemble to another provider."
                        }
                        WorkspaceRouteKind::Mixed => {
                            "Personas in this workspace currently use mixed provider routes. Select a connection tab above to unify future calls on one provider."
                        }
                        _ => "Select a connection tab above to configure future calls for this ensemble.",
                    };
                    ui.label(
                        RichText::new(summary)
                            .size(11.5_f32)
                            .color(palette.muted),
                    );
                    None
                }
                Some(Choice::LocalLlm) => {
                    let ctx = ui.ctx().clone();
                    self.local_llm.set_known_personas(known_personas.clone());
                    let snapshot_before = (!self.local_llm_edited).then(|| {
                        (
                            self.local_llm.selected_model_id.clone(),
                            self.local_llm.selected_hf_repo.clone(),
                            self.local_llm.selected_hf_file.clone(),
                            self.local_llm.endpoint_base.clone(),
                            self.local_llm.allow_persona_api,
                            self.local_llm.allowed_personas_csv.clone(),
                        )
                    });
                    let selection_changed = self.local_llm.show(ui, &ctx, editable, 260.0_f32);
                    if let Some(before) = snapshot_before {
                        if selection_changed
                            || before.0 != self.local_llm.selected_model_id
                            || before.1 != self.local_llm.selected_hf_repo
                            || before.2 != self.local_llm.selected_hf_file
                            || before.3 != self.local_llm.endpoint_base
                            || before.4 != self.local_llm.allow_persona_api
                            || before.5 != self.local_llm.allowed_personas_csv
                        {
                            self.local_llm_edited = true;
                        }
                    }
                    ui.add_space(6.0_f32);
                    let endpoint_trimmed = self.local_llm.endpoint_base.trim();
                    let endpoint_validation =
                        ai_personas::local_llm::normalize_loopback_endpoint_base(endpoint_trimmed);
                    if let Err(err) = &endpoint_validation {
                        ui.label(
                            RichText::new(err)
                                .size(11.5_f32)
                                .color(palette.ink(theme::CORAL)),
                        );
                        ui.add_space(4.0_f32);
                    }
                    let has_model = !self.local_llm.selected_model_id.trim().is_empty();
                    let can_apply = ready
                        && has_model
                        && endpoint_validation.is_ok()
                        && !self.local_llm.busy_pulling;
                    let will_auto_start = !self.local_llm.is_selected_running()
                        && self.local_llm.selected_hf_repo.is_some();
                    let apply_label = if will_auto_start {
                        "Pull, Start & Use Local LLM"
                    } else {
                        "Save & Use Local LLM"
                    };
                    let apply_hover = if will_auto_start {
                        "Connect this workspace to the selected local Hugging Face model (auto-pulling and starting llama-server if needed; use 'Pull & Start Local LLM' above for live download progress and Cancel) and apply the persona API permission policy."
                    } else {
                        "Save this loopback Local LLM endpoint, model selection, and persona API permission policy for this workspace."
                    };
                    if ui
                        .add_enabled_ui(can_apply, |ui| {
                            theme::primary_btn(ui, apply_label).on_hover_text(apply_hover)
                        })
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        app.pending_connection_override = None;
                        Some(Command::ConnectLocalLlm {
                            endpoint: (!endpoint_trimmed.is_empty())
                                .then(|| endpoint_trimmed.to_owned()),
                            model: Some(self.local_llm.selected_model_id.trim().to_owned()),
                            hf_repo: self.local_llm.selected_hf_repo.clone(),
                            hf_file: self.local_llm.selected_hf_file.clone(),
                            allow_persona_api: self.local_llm.allow_persona_api,
                            allowed_personas: self.local_llm.allowed_personas_vec(),
                            auto_start: will_auto_start,
                        })
                    } else {
                        None
                    }
                }
                Some(Choice::OpenRouter) => {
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
                    let transition_ok = if any_local_llm {
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            "This workspace currently uses Local LLM (hf/…). Switching to OpenRouter will update all personas to the OpenRouter model slug and effort below.",
                            &mut self.openrouter_switch_model,
                            "e.g. openai/gpt-4o-mini",
                            true,
                            &mut self.openrouter_switch_effort,
                            &["default", "low", "medium", "high"],
                            false,
                            &mut self.switch_fields_edited,
                        )
                    } else {
                        true
                    };
                    ui.add_space(6.0_f32);
                    let has_input = !self.openrouter_key_input.trim().is_empty()
                        || !self.openrouter_key_file.trim().is_empty();
                    let hover = if any_local_llm {
                        "Save this OpenRouter connection and update personas to the selected OpenRouter model and effort."
                    } else {
                        "Save this OpenRouter connection for the ensemble. Each persona keeps its model and effort."
                    };
                    if ui
                        .add_enabled_ui(ready && has_input && transition_ok, |ui| {
                            theme::primary_btn(ui, "Use OpenRouter").on_hover_text(hover)
                        })
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        let target_path = if !self.openrouter_key_file.trim().is_empty() {
                            journal::expand(std::path::Path::new(self.openrouter_key_file.trim()))
                        } else {
                            default_openrouter_key_path()
                        };
                        let next_override = any_local_llm.then(|| PendingConnectionOverride {
                            personas: persona_ids.clone(),
                            model: Some(self.openrouter_switch_model.trim().to_owned()),
                            effort: Some(self.openrouter_switch_effort.trim().to_owned()),
                            reason: "Operator switched workspace from Local LLM to OpenRouter in Studio settings"
                                .to_owned(),
                        });
                        if !self.openrouter_key_input.trim().is_empty() {
                            match ai_personas::neural::platform_key::save_private_key(
                                &target_path,
                                self.openrouter_key_input.trim(),
                            ) {
                                Ok(saved) => {
                                    self.openrouter_key_input.clear();
                                    self.openrouter_key_file = saved.display().to_string();
                                    app.pending_connection_override = next_override;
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
                            app.pending_connection_override = next_override;
                            Some(Command::ConnectOpenRouter {
                                openrouter_key_file: target_path,
                            })
                        }
                    } else {
                        None
                    }
                }
                Some(Choice::Platform) => {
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
                    let transition_ok = if any_local_llm {
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            "This workspace currently uses Local LLM (hf/…). Switching to OpenAI API key will update all personas to the OpenAI model and reasoning effort below.",
                            &mut self.platform_switch_model,
                            "e.g. gpt-5.4",
                            true,
                            &mut self.platform_switch_effort,
                            &["low", "medium", "high", "xhigh"],
                            false,
                            &mut self.switch_fields_edited,
                        )
                    } else {
                        true
                    };
                    ui.add_space(6.0_f32);
                    let hover = if any_local_llm {
                        "Save this OpenAI API key connection and update personas to the selected OpenAI model and reasoning effort."
                    } else {
                        "Save this connection for the ensemble. Each persona keeps its model and effort."
                    };
                    if ui
                        .add_enabled_ui(
                            ready && !self.key_file.trim().is_empty() && transition_ok,
                            |ui| theme::primary_btn(ui, "Use key file").on_hover_text(hover),
                        )
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        app.pending_connection_override = any_local_llm.then(|| {
                            PendingConnectionOverride {
                                personas: persona_ids.clone(),
                                model: Some(self.platform_switch_model.trim().to_owned()),
                                effort: Some(self.platform_switch_effort.trim().to_owned()),
                                reason: "Operator switched workspace from Local LLM to OpenAI API key in Studio settings"
                                    .to_owned(),
                            }
                        });
                        Some(Command::ConnectPlatform {
                            platform_key_file: journal::expand(std::path::Path::new(
                                self.key_file.trim(),
                            )),
                        })
                    } else {
                        None
                    }
                }
                Some(Choice::Codex) => {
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
                    let needs_codex_transition = any_local_llm || any_default_effort;
                    let transition_ok = if needs_codex_transition {
                        let banner = if any_local_llm {
                            "This workspace currently uses Local LLM (hf/… with 'default' effort). Codex login requires a cloud model and explicit reasoning effort (low, medium, high, or xhigh). Switching will update all personas below."
                        } else {
                            "One or more personas currently use 'default' reasoning effort, which Codex login does not accept. Switching will update their reasoning effort (and optional model) below."
                        };
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            banner,
                            &mut self.codex_switch_model,
                            "e.g. gpt-5.4",
                            any_local_llm,
                            &mut self.codex_switch_effort,
                            &["low", "medium", "high", "xhigh"],
                            true,
                            &mut self.switch_fields_edited,
                        )
                    } else {
                        true
                    };
                    let complete = [
                        &self.codex.executable,
                        &self.codex.host_home,
                        &self.codex.codex_home,
                    ]
                    .iter()
                    .all(|s| !s.trim().is_empty());
                    ui.add_space(6.0_f32);
                    let hover = if needs_codex_transition {
                        "Save this Codex connection and update personas to the selected cloud model and reasoning effort."
                    } else {
                        "Save this connection for the ensemble. Each persona keeps its model and effort."
                    };
                    if ui
                        .add_enabled_ui(ready && complete && transition_ok, |ui| {
                            theme::primary_btn(ui, "Use Codex login").on_hover_text(hover)
                        })
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        app.pending_connection_override = needs_codex_transition.then(|| {
                            let model_trimmed = self.codex_switch_model.trim();
                            PendingConnectionOverride {
                                personas: persona_ids.clone(),
                                model: (!model_trimmed.is_empty())
                                    .then(|| model_trimmed.to_owned()),
                                effort: Some(self.codex_switch_effort.trim().to_owned()),
                                reason: "Operator switched workspace to Codex login in Studio settings"
                                    .to_owned(),
                            }
                        });
                        Some(Command::ConnectCodex(AuthRoute {
                            codex_executable: journal::expand(std::path::Path::new(
                                self.codex.executable.trim(),
                            )),
                            host_home: journal::expand(std::path::Path::new(
                                self.codex.host_home.trim(),
                            )),
                            codex_home: journal::expand(std::path::Path::new(
                                self.codex.codex_home.trim(),
                            )),
                        }))
                    } else {
                        None
                    }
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
                        self.local_error = None;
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
