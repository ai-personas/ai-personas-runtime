use super::*;
use crate::desktop::{
    colab_ui::ColabPanel,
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
    Colab,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceRouteKind {
    Empty,
    Uniform(AccessMode),
    Mixed,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsFilePick {
    OpenRouterKey,
    PlatformKey,
    BackupArchive,
}

struct RecalledSettings {
    platform_key_file: Option<String>,
    openrouter_key_file: Option<String>,
    local_cfg: Option<ai_personas::local_llm::WorkspaceLocalLlmConfig>,
    colab_cfg: Option<ai_personas::colab_cli::WorkspaceColabConfig>,
    codex_model_effort: Option<(String, String)>,
    platform_model_effort: Option<(String, String)>,
    openrouter_model_effort: Option<(String, String)>,
}

pub(super) struct SettingsBodyOutcome {
    pub immediate_command: Option<Command>,
    pub primary_label: Option<String>,
    pub primary_enabled: bool,
    pub primary_hover: Option<String>,
    pub primary_disabled_hover: Option<String>,
    pub colab_action_required: Option<String>,
    pub backup_path: Option<std::path::PathBuf>,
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
            ai_personas::platform::home_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join(".local/state")
        })
        .join("ai-personas/keys/openrouter.key")
}

fn is_local_model_slug(model: &str) -> bool {
    model.trim().starts_with("hf/")
}

fn non_cloud_source_label(people: &[Value], include_hf_hint: bool) -> &'static str {
    let any_colab = people.iter().any(|p| {
        parse_access_mode(&p["body"]["provider"]["mode"]) == Some(AccessMode::ColabCli)
    });
    let any_non_colab_local = people.iter().any(|p| {
        let mode = parse_access_mode(&p["body"]["provider"]["mode"]);
        mode == Some(AccessMode::LocalLlm)
            || (mode != Some(AccessMode::ColabCli)
                && is_local_model_slug(s(&p["body"]["provider"], "model")))
    });
    match (any_colab, any_non_colab_local) {
        (true, true) => "Local LLM / Google Colab",
        (true, false) => "Google Colab",
        _ if include_hf_hint => "Local LLM (hf/…)",
        _ => "Local LLM",
    }
}

fn valid_identifier(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn spawn_file_dialog(
    ctx: &egui::Context,
    title: &'static str,
    save_name: Option<&'static str>,
) -> std::sync::mpsc::Receiver<Option<std::path::PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake_ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut picker = rfd::FileDialog::new().set_title(title);
        let chosen = if let Some(name) = save_name {
            picker = picker.set_file_name(name);
            picker.save_file()
        } else {
            picker.pick_file()
        };
        let _ = tx.send(chosen);
        wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    rx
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
    pending_apply_after_local_llm: bool,
    workspace_local_model: Option<String>,
    colab: ColabPanel,
    colab_active: bool,
    colab_edited: bool,
    pending_apply_after_colab: bool,
    workspace_colab_model: Option<String>,
    codex_switch_model: String,
    codex_switch_effort: String,
    platform_switch_model: String,
    platform_switch_effort: String,
    openrouter_switch_model: String,
    openrouter_switch_effort: String,
    switch_fields_edited: bool,
    key_file_root: Option<std::path::PathBuf>,
    key_file_rx: Option<std::sync::mpsc::Receiver<RecalledSettings>>,
    file_picker: Option<(
        SettingsFilePick,
        std::sync::mpsc::Receiver<Option<std::path::PathBuf>>,
    )>,
    picked_backup: Option<std::path::PathBuf>,
    key_save_rx: Option<
        std::sync::mpsc::Receiver<(
            Result<std::path::PathBuf, String>,
            Option<PendingConnectionOverride>,
        )>,
    >,
    persona_count_pill: (usize, String),
    edit_persona_id: String,
    edit_model: String,
    edit_effort: String,
    edit_reason: String,
    local_error: Option<String>,
}

impl Drop for Form {
    fn drop(&mut self) {
        self.pending_apply_after_local_llm = false;
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
        self.pending_apply_after_colab = false;
        if self.colab.is_starting() {
            self.colab.cancel_start();
        }
    }
}

impl Form {
    pub(in crate::desktop::neural) fn is_pulling_local_llm(&self) -> bool {
        self.local_llm.busy_pulling
    }

    pub(in crate::desktop::neural) fn cancel_local_llm_pull(&mut self) {
        self.pending_apply_after_local_llm = false;
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
    }

    pub(in crate::desktop::neural) fn poll_local_llm_if_pulling(&mut self, ctx: &egui::Context) {
        if self.local_llm.busy_pulling {
            let _ = self.local_llm.poll(ctx);
        }
    }

    pub(in crate::desktop::neural) fn is_starting_colab(&self) -> bool {
        self.colab.is_starting()
    }

    pub(in crate::desktop::neural) fn is_stopping_colab(&self) -> bool {
        self.colab.is_stopping()
    }

    pub(super) fn has_colab_action_required(&self) -> bool {
        self.choice == Some(Choice::Colab) && self.colab.action_required_summary().is_some()
    }

    pub(in crate::desktop::neural) fn cancel_colab_start(&mut self) {
        self.pending_apply_after_colab = false;
        if self.colab.is_starting() {
            self.colab.cancel_start();
        }
    }

    pub(in crate::desktop::neural) fn poll_colab_if_starting(&mut self, ctx: &egui::Context) {
        if self.colab.is_starting() {
            let _ = self.colab.poll(ctx);
        }
    }

    pub(in crate::desktop::neural) fn poll_colab_if_stopping(&mut self, ctx: &egui::Context) {
        if self.colab.is_stopping() {
            let _ = self.colab.poll(ctx);
        }
    }

    pub(super) fn is_clean(&self) -> bool {
        !self.local_llm.busy_pulling
            && !self.pending_apply_after_local_llm
            && !self.colab.is_busy()
            && !self.pending_apply_after_colab
            && self.key_save_rx.is_none()
            && self.file_picker.is_none()
            && !self.key_file_edited
            && !self.openrouter_key_file_edited
            && self.openrouter_key_input.trim().is_empty()
            && !self.local_llm_edited
            && !self.colab_edited
            && !self.switch_fields_edited
            && self.edit_reason.trim().is_empty()
    }

    pub(super) fn is_picking_backup(&self) -> bool {
        self.file_picker
            .as_ref()
            .is_some_and(|(kind, _)| *kind == SettingsFilePick::BackupArchive)
    }

    pub(super) fn pick_backup_archive(&mut self, ctx: &egui::Context) {
        if self.file_picker.is_none() {
            self.file_picker = Some((
                SettingsFilePick::BackupArchive,
                spawn_file_dialog(
                    ctx,
                    "Save workspace archive",
                    Some("personas-workspace.sqlite"),
                ),
            ));
        }
    }

    pub(super) fn new(app: &App) -> Self {
        let people = app.records("personas");
        let route_kind = detect_workspace_route(people);
        let local_llm_active = route_kind == WorkspaceRouteKind::Uniform(AccessMode::LocalLlm);
        let colab_active = route_kind == WorkspaceRouteKind::Uniform(AccessMode::ColabCli);
        let any_local = people.iter().any(|p| {
            matches!(
                parse_access_mode(&p["body"]["provider"]["mode"]),
                Some(AccessMode::LocalLlm | AccessMode::ColabCli)
            ) || is_local_model_slug(s(&p["body"]["provider"], "model"))
        });
        let choice = match route_kind {
            WorkspaceRouteKind::Uniform(AccessMode::LocalLlm) => Some(Choice::LocalLlm),
            WorkspaceRouteKind::Uniform(AccessMode::ColabCli) => Some(Choice::Colab),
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
            let home_path = ai_personas::platform::home_dir();
            let home = home_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let codex_home = std::env::var("CODEX_HOME").unwrap_or_else(|_| {
                home_path
                    .as_ref()
                    .map(|p| p.join(".codex").to_string_lossy().into_owned())
                    .unwrap_or_else(|| ".codex".to_owned())
            });
            CodexPaths {
                executable: String::new(),
                codex_home,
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
            local_llm.selected_model_id = active_model.clone();
            local_llm.selected_hf_repo = None;
            local_llm.selected_hf_file = None;
        }
        let mut colab = ColabPanel::new();
        let workspace_colab_model = colab_active
            .then(|| {
                people
                    .first()
                    .and_then(|p| p["body"]["provider"]["model"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .flatten();
        if let Some(active_model) = &workspace_colab_model {
            colab.set_selected_model_fallback(active_model);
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
            pending_apply_after_local_llm: false,
            workspace_local_model,
            colab,
            colab_active,
            colab_edited: false,
            pending_apply_after_colab: false,
            workspace_colab_model,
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
            file_picker: None,
            picked_backup: None,
            key_save_rx: None,
            persona_count_pill: (0, String::new()),
            edit_persona_id: String::new(),
            edit_model: String::new(),
            edit_effort: String::new(),
            edit_reason: String::new(),
            local_error: None,
        }
    }

    fn poll_async(&mut self, ctx: &egui::Context, app: &mut App) -> Option<Command> {
        self.poll_key_file(ctx);
        if let Some((kind, rx)) = &self.file_picker {
            match rx.try_recv() {
                Ok(chosen) => {
                    let kind = *kind;
                    self.file_picker = None;
                    if let Some(path) = chosen {
                        match kind {
                            SettingsFilePick::OpenRouterKey => {
                                self.openrouter_key_file = path.display().to_string();
                                self.openrouter_key_file_edited = true;
                            }
                            SettingsFilePick::PlatformKey => {
                                self.key_file = path.display().to_string();
                                self.key_file_edited = true;
                            }
                            SettingsFilePick::BackupArchive => {
                                self.picked_backup = Some(path);
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.file_picker = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.key_save_rx {
            match rx.try_recv() {
                Ok((res, next_override)) => {
                    self.key_save_rx = None;
                    match res {
                        Ok(saved) => {
                            self.openrouter_key_input.clear();
                            self.openrouter_key_file = saved.display().to_string();
                            app.pending_connection_override = next_override;
                            return Some(Command::ConnectOpenRouter {
                                openrouter_key_file: saved,
                            });
                        }
                        Err(err) => {
                            self.local_error = Some(err);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.key_save_rx = None;
                    self.local_error = Some("Saving private key stopped unexpectedly.".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.choice != Some(Choice::LocalLlm) {
            let _ = self.local_llm.poll(ctx);
        }
        if self.choice != Some(Choice::Colab)
            && (self.colab.is_busy() || self.pending_apply_after_colab)
        {
            let _ = self.colab.poll(ctx);
        }
        if self.pending_apply_after_local_llm && !self.local_llm.busy_pulling {
            self.pending_apply_after_local_llm = false;
            if self.choice == Some(Choice::LocalLlm)
                && self.local_llm.error.is_none()
                && self.local_llm.is_selected_running()
            {
                let endpoint_trimmed = self.local_llm.endpoint_base.trim();
                self.local_error = None;
                app.pending_connection_override = None;
                return Some(Command::ConnectLocalLlm {
                    endpoint: (!endpoint_trimmed.is_empty()).then(|| endpoint_trimmed.to_owned()),
                    model: Some(self.local_llm.selected_model_id.trim().to_owned()),
                    hf_repo: self.local_llm.selected_hf_repo.clone(),
                    hf_file: self.local_llm.selected_hf_file.clone(),
                    auto_start: false,
                });
            }
        }
        if self.pending_apply_after_colab && !self.colab.is_starting() {
            self.pending_apply_after_colab = false;
            if self.choice == Some(Choice::Colab)
                && !self.colab.has_error()
                && self.colab.is_selected_running()
            {
                self.local_error = None;
                app.pending_connection_override = None;
                return Some(self.build_connect_colab_command(false));
            }
        }
        None
    }

    fn build_connect_colab_command(&self, auto_start: bool) -> Command {
        let endpoint_trimmed = self.colab.endpoint_base();
        let (gpu, tpu) = match self.colab.accelerator().cli_flag_pair() {
            Some(("--gpu", v)) => (Some(v.to_owned()), None),
            Some(("--tpu", v)) => (None, Some(v.to_owned())),
            _ => (Some("cpu".to_owned()), None),
        };
        let model = self.colab.selected_model_id();
        Command::ConnectColab {
            endpoint: (!endpoint_trimmed.is_empty()).then(|| endpoint_trimmed.to_owned()),
            model: (!model.is_empty()).then(|| model.to_owned()),
            gpu,
            tpu,
            high_mem: self.colab.high_mem(),
            engine: Some(self.colab.engine().as_str().to_owned()),
            auth_mode: Some(self.colab.auth_mode().cli_value().to_owned()),
            session: Some(
                self.colab
                    .session_name()
                    .unwrap_or(ai_personas::colab_cli::DEFAULT_COLAB_SESSION_NAME)
                    .to_owned(),
            ),
            colab_bin: Some(self.colab.colab_binary_raw().trim().to_owned()),
            hf_repo: self.colab.hf_repo().map(str::to_owned),
            hf_file: self.colab.hf_file().map(str::to_owned),
            auto_start,
            auto_stop_on_exit: Some(self.colab.auto_stop_on_exit()),
        }
    }

    fn poll_key_file(&mut self, ctx: &egui::Context) {
        if let Some(root) = self.key_file_root.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            self.key_file_rx = Some(rx);
            std::thread::spawn(move || {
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
                let colab_cfg = db.as_ref().and_then(|db| {
                    let raw: String = db
                        .query_row(
                            "SELECT json_extract(CAST(o.bytes AS TEXT),'$.colab_cli')
                                FROM heads h JOIN objects o ON o.digest=h.digest
                                WHERE h.kind='config' AND h.id='runtime'
                                AND json_type(CAST(o.bytes AS TEXT),'$.colab_cli')='object'",
                            [],
                            |r| r.get(0),
                        )
                        .ok()?;
                    serde_json::from_str::<ai_personas::colab_cli::WorkspaceColabConfig>(&raw).ok()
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
                    colab_cfg,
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
                    }
                }
                if self.colab_active && !self.colab_edited {
                    if let Some(cfg) = recalled.colab_cfg {
                        let active_model = self.workspace_colab_model.clone();
                        self.colab
                            .apply_workspace_config(&cfg, active_model.as_deref());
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

    pub(super) fn submit_primary(&mut self, ctx: &egui::Context, app: &mut App) -> Option<Command> {
        let personas_snapshot = app.records("personas");
        let any_local_llm = personas_snapshot.iter().any(|p| {
            matches!(
                parse_access_mode(&p["body"]["provider"]["mode"]),
                Some(AccessMode::LocalLlm | AccessMode::ColabCli)
            ) || is_local_model_slug(s(&p["body"]["provider"], "model"))
        });
        let current_non_cloud_label = non_cloud_source_label(personas_snapshot, false);
        let any_default_effort = personas_snapshot
            .iter()
            .any(|p| s(&p["body"]["provider"], "effort").trim() == "default");
        let persona_ids: Vec<String> = personas_snapshot
            .iter()
            .map(|p| s(&p["body"], "id").to_owned())
            .filter(|id| !id.is_empty())
            .collect();

        match self.choice {
            None => None,
            Some(Choice::LocalLlm) => {
                let endpoint_trimmed = self.local_llm.endpoint_base.trim();
                if ai_personas::local_llm::normalize_loopback_endpoint_base(endpoint_trimmed)
                    .is_err()
                {
                    return None;
                }
                let will_auto_start = !self.local_llm.is_selected_running()
                    && self.local_llm.selected_hf_repo.is_some();
                if will_auto_start {
                    self.local_error = None;
                    self.pending_apply_after_local_llm = true;
                    self.local_llm.trigger_pull_and_start(ctx);
                    return None;
                }
                self.local_error = None;
                app.pending_connection_override = None;
                Some(Command::ConnectLocalLlm {
                    endpoint: (!endpoint_trimmed.is_empty()).then(|| endpoint_trimmed.to_owned()),
                    model: Some(self.local_llm.selected_model_id.trim().to_owned()),
                    hf_repo: self.local_llm.selected_hf_repo.clone(),
                    hf_file: self.local_llm.selected_hf_file.clone(),
                    auto_start: false,
                })
            }
            Some(Choice::Colab) => {
                if self.colab.is_stopping() {
                    return None;
                }
                let endpoint_trimmed = self.colab.endpoint_base();
                if ai_personas::colab_cli::normalize_colab_endpoint_base(endpoint_trimmed).is_err()
                {
                    return None;
                }
                if !self.colab.is_selected_running() {
                    self.local_error = None;
                    self.pending_apply_after_colab = true;
                    self.colab.trigger_start(ctx);
                    return None;
                }
                self.local_error = None;
                app.pending_connection_override = None;
                Some(self.build_connect_colab_command(false))
            }
            Some(Choice::OpenRouter) => {
                if self.key_save_rx.is_some() {
                    return None;
                }
                self.local_error = None;
                let target_path = if !self.openrouter_key_file.trim().is_empty() {
                    journal::expand(std::path::Path::new(self.openrouter_key_file.trim()))
                } else {
                    default_openrouter_key_path()
                };
                let next_override = any_local_llm.then(|| PendingConnectionOverride {
                    personas: persona_ids,
                    model: Some(self.openrouter_switch_model.trim().to_owned()),
                    effort: Some(self.openrouter_switch_effort.trim().to_owned()),
                    reason: format!(
                        "Operator switched workspace from {current_non_cloud_label} to OpenRouter in Studio settings"
                    ),
                });
                let raw_key = self.openrouter_key_input.trim().to_owned();
                if !raw_key.is_empty() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let wake_ctx = ctx.clone();
                    self.key_save_rx = Some(rx);
                    std::thread::spawn(move || {
                        let res = ai_personas::neural::platform_key::save_private_key(
                            &target_path,
                            &raw_key,
                        )
                        .map_err(|e| e.to_string());
                        let _ = tx.send((res, next_override));
                        wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
                    });
                    None
                } else {
                    app.pending_connection_override = next_override;
                    Some(Command::ConnectOpenRouter {
                        openrouter_key_file: target_path,
                    })
                }
            }
            Some(Choice::Platform) => {
                self.local_error = None;
                app.pending_connection_override = any_local_llm.then(|| PendingConnectionOverride {
                    personas: persona_ids,
                    model: Some(self.platform_switch_model.trim().to_owned()),
                    effort: Some(self.platform_switch_effort.trim().to_owned()),
                    reason: format!(
                        "Operator switched workspace from {current_non_cloud_label} to OpenAI API key in Studio settings"
                    ),
                });
                Some(Command::ConnectPlatform {
                    platform_key_file: journal::expand(std::path::Path::new(self.key_file.trim())),
                })
            }
            Some(Choice::Codex) => {
                let needs_codex_transition = any_local_llm || any_default_effort;
                self.local_error = None;
                app.pending_connection_override = needs_codex_transition.then(|| {
                    let model_trimmed = self.codex_switch_model.trim();
                    PendingConnectionOverride {
                        personas: persona_ids,
                        model: (!model_trimmed.is_empty()).then(|| model_trimmed.to_owned()),
                        effort: Some(self.codex_switch_effort.trim().to_owned()),
                        reason: "Operator switched workspace to Codex login in Studio settings"
                            .to_owned(),
                    }
                });
                Some(Command::ConnectCodex(AuthRoute {
                    codex_executable: journal::expand(std::path::Path::new(
                        self.codex.executable.trim(),
                    )),
                    host_home: journal::expand(std::path::Path::new(self.codex.host_home.trim())),
                    codex_home: journal::expand(std::path::Path::new(self.codex.codex_home.trim())),
                }))
            }
        }
    }

    pub(super) fn show_body(&mut self, ui: &mut Ui, app: &mut App) -> SettingsBodyOutcome {
        let ctx = ui.ctx().clone();
        let async_cmd = self.poll_async(&ctx, app);
        let backup_path = self.picked_backup.take();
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
                ui.label(design::caption(
                    "Model connection · current ensemble",
                    palette.muted,
                ));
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
                    if !effort.is_empty()
                        && !(matches!(
                            parse_access_mode(&settings["mode"]),
                            Some(AccessMode::LocalLlm | AccessMode::ColabCli)
                        ) && effort == "default")
                    {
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
            return SettingsBodyOutcome {
                immediate_command: async_cmd,
                primary_label: None,
                primary_enabled: false,
                primary_hover: None,
                primary_disabled_hover: None,
                colab_action_required: None,
                backup_path,
            };
        }
        ui.add_space(6.0_f32);
        let ready =
            app.can_start_run() && self.key_save_rx.is_none() && !self.colab.is_stopping();
        let editable = !app.busy && self.key_save_rx.is_none();
        let personas_snapshot = app.records("personas");
        let workspace_route = detect_workspace_route(personas_snapshot);
        let any_local_llm = personas_snapshot.iter().any(|p| {
            matches!(
                parse_access_mode(&p["body"]["provider"]["mode"]),
                Some(AccessMode::LocalLlm | AccessMode::ColabCli)
            ) || is_local_model_slug(s(&p["body"]["provider"], "model"))
        });
        let current_non_cloud_label = non_cloud_source_label(personas_snapshot, true);
        let any_default_effort = personas_snapshot
            .iter()
            .any(|p| s(&p["body"]["provider"], "effort").trim() == "default");
        if any_local_llm && self.codex_switch_model.trim().is_empty() && !self.switch_fields_edited
        {
            self.codex_switch_model = "gpt-5.4".into();
        }

        let mut immediate_command = async_cmd;
        let mut primary_label: Option<String> = None;
        let mut primary_enabled = false;
        let mut primary_hover: Option<String> = None;
        let mut primary_disabled_hover: Option<String> = None;
        let mut colab_action_required: Option<String> = None;

        if self.key_save_rx.is_some() {
            ui.horizontal(|ui| {
                design::inline_calm_spinner(ui, 13.0_f32, palette.accent);
                ui.label(
                    RichText::new("Saving private OpenRouter key…")
                        .size(11.5_f32)
                        .color(palette.muted),
                );
            });
            ui.add_space(4.0_f32);
        }
        if let Some(err) = &self.local_error {
            modal_notice(ui, theme::CORAL, err);
            ui.add_space(4.0_f32);
        }

        modal_plate(ui, None, |ui| {
            ui.label(design::caption(
                "Connection for future calls",
                palette.muted,
            ));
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
                            (Some(Choice::Colab), "Google Colab", None),
                        ],
                        None,
                    )
                })
                .inner;
            if tab_changed && self.choice != prev_choice {
                self.local_error = None;
                self.pending_apply_after_local_llm = false;
                self.pending_apply_after_colab = false;
                if prev_choice == Some(Choice::LocalLlm) && self.local_llm.busy_pulling {
                    self.local_llm.cancel_pull();
                }
                if prev_choice == Some(Choice::Colab) && self.colab.is_starting() {
                    self.colab.cancel_start();
                }
            }
            ui.add_space(4.0_f32);
            match self.choice {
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
                }
                Some(Choice::LocalLlm) => {
                    let snapshot_before = (!self.local_llm_edited).then(|| {
                        (
                            self.local_llm.selected_model_id.clone(),
                            self.local_llm.selected_hf_repo.clone(),
                            self.local_llm.selected_hf_file.clone(),
                            self.local_llm.endpoint_base.clone(),
                        )
                    });
                    // Inline without nested ScrollArea and without duplicate standalone CTA;
                    // Settings uses the ONE unified primary CTA pinned in the modal footer.
                    let selection_changed = self.local_llm.show(ui, &ctx, editable, None, false);
                    if let Some(before) = snapshot_before {
                        if selection_changed
                            || before.0 != self.local_llm.selected_model_id
                            || before.1 != self.local_llm.selected_hf_repo
                            || before.2 != self.local_llm.selected_hf_file
                            || before.3 != self.local_llm.endpoint_base
                        {
                            self.local_llm_edited = true;
                        }
                    }
                    let endpoint_ok = ai_personas::local_llm::normalize_loopback_endpoint_base(
                        self.local_llm.endpoint_base.trim(),
                    )
                    .is_ok();
                    let has_model = !self.local_llm.selected_model_id.trim().is_empty();
                    let will_auto_start = !self.local_llm.is_selected_running()
                        && self.local_llm.selected_hf_repo.is_some();
                    primary_label = Some(
                        if self.local_llm.busy_pulling {
                            "Pulling & starting…"
                        } else if will_auto_start {
                            "Pull, Start & Use Local LLM"
                        } else {
                            "Save & Use Local LLM"
                        }
                        .to_owned(),
                    );
                    primary_enabled =
                        ready && has_model && endpoint_ok && !self.local_llm.busy_pulling;
                    primary_hover = Some(
                        if will_auto_start {
                            "Pull the selected Hugging Face GGUF (with cancellable live progress), start llama-server on loopback, and connect this workspace."
                        } else {
                            "Save this loopback Local LLM endpoint and model selection for this workspace."
                        }
                        .to_owned(),
                    );
                }
                Some(Choice::Colab) => {
                    let _ = self.colab.show(ui, &ctx, editable, None, false);
                    if self.colab.is_user_edited() {
                        self.colab_edited = true;
                    }
                    let endpoint_ok = ai_personas::colab_cli::normalize_colab_endpoint_base(
                        self.colab.endpoint_base(),
                    )
                    .is_ok();
                    let has_model = !self.colab.selected_model_id().is_empty();
                    let auth_ok = self.colab.is_selected_running() || self.colab.is_signed_in();
                    let will_auto_start = !self.colab.is_selected_running();
                    colab_action_required = self.colab.action_required_summary();
                    let action_needed = colab_action_required.is_some() || self.colab.has_error();
                    primary_label = Some(
                        if self.colab.is_starting() {
                            "Provisioning Colab…"
                        } else if will_auto_start {
                            "Start & Use Google Colab"
                        } else {
                            "Save & Use Google Colab"
                        }
                        .to_owned(),
                    );
                    primary_enabled = ready
                        && has_model
                        && endpoint_ok
                        && auth_ok
                        && !action_needed
                        && !self.colab.is_starting()
                        && !self.colab.is_stopping();
                    primary_hover = Some(if will_auto_start {
                        "Provision the selected Google Colab GPU/TPU runtime, boot the inference server over a loopback bridge, and connect this workspace."
                            .to_owned()
                    } else {
                        "Save this Google Colab CLI endpoint, accelerator, and model selection for this workspace."
                            .to_owned()
                    });
                    primary_disabled_hover = if self.colab.is_starting() {
                        Some("Google Colab runtime provisioning is still in progress.".to_owned())
                    } else if self.colab.is_stopping() {
                        Some("Google Colab VM release is still in progress.".to_owned())
                    } else if let Some(action) = colab_action_required.as_ref() {
                        Some(action.clone())
                    } else if self.colab.has_error() {
                        Some("Resolve the Google Colab error above before connecting.".to_owned())
                    } else if !self.colab.auth_probed() && !self.colab.is_selected_running() {
                        Some("Checking Google Colab CLI authentication status...".to_owned())
                    } else if !auth_ok {
                        Some(
                            "Complete Google Colab setup above before provisioning or connecting a Colab runtime."
                                .to_owned(),
                        )
                    } else if !has_model {
                        Some(
                            "Select or enter a Google Colab model above before connecting."
                                .to_owned(),
                        )
                    } else if !endpoint_ok {
                        Some("Enter a valid loopback Google Colab endpoint URL above.".to_owned())
                    } else if !ready && !app.busy {
                        Some("Waiting for current workspace action to complete...".to_owned())
                    } else {
                        None
                    };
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
                    let picking = self
                        .file_picker
                        .as_ref()
                        .is_some_and(|(k, _)| *k == SettingsFilePick::OpenRouterKey);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    editable && self.file_picker.is_none(),
                                    egui::Button::new(if picking {
                                        "Choosing…"
                                    } else {
                                        "Choose file…"
                                    }),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.file_picker = Some((
                                    SettingsFilePick::OpenRouterKey,
                                    spawn_file_dialog(&ctx, "Choose OpenRouter key file", None),
                                ));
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
                        let banner = format!(
                            "This workspace currently uses {current_non_cloud_label}. Switching to OpenRouter will update all personas to the OpenRouter model slug and effort below."
                        );
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            &banner,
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
                    let has_input = !self.openrouter_key_input.trim().is_empty()
                        || !self.openrouter_key_file.trim().is_empty();
                    primary_label = Some("Use OpenRouter".to_owned());
                    primary_enabled = ready && has_input && transition_ok;
                    primary_hover = Some(
                        if any_local_llm {
                            "Save this OpenRouter connection and update personas to the selected OpenRouter model and effort."
                        } else {
                            "Save this OpenRouter connection for the ensemble. Each persona keeps its model and effort."
                        }
                        .to_owned(),
                    );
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
                    let picking = self
                        .file_picker
                        .as_ref()
                        .is_some_and(|(k, _)| *k == SettingsFilePick::PlatformKey);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    editable && self.file_picker.is_none(),
                                    egui::Button::new(if picking {
                                        "Choosing…"
                                    } else {
                                        "Choose file…"
                                    }),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.file_picker = Some((
                                    SettingsFilePick::PlatformKey,
                                    spawn_file_dialog(&ctx, "Choose OpenAI key file", None),
                                ));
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
                        let banner = format!(
                            "This workspace currently uses {current_non_cloud_label}. Switching to OpenAI API key will update all personas to the OpenAI model and reasoning effort below."
                        );
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            &banner,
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
                    primary_label = Some("Use key file".to_owned());
                    primary_enabled = ready && !self.key_file.trim().is_empty() && transition_ok;
                    primary_hover = Some(
                        if any_local_llm {
                            "Save this OpenAI API key connection and update personas to the selected OpenAI model and reasoning effort."
                        } else {
                            "Save this connection for the ensemble. Each persona keeps its model and effort."
                        }
                        .to_owned(),
                    );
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
                            format!(
                                "This workspace currently uses {current_non_cloud_label} (with 'default' effort). Codex login requires a cloud model and explicit reasoning effort (low, medium, high, or xhigh). Switching will update all personas below."
                            )
                        } else {
                            "One or more personas currently use 'default' reasoning effort, which Codex login does not accept. Switching will update their reasoning effort (and optional model) below.".to_owned()
                        };
                        Self::show_cloud_transition_fields(
                            ui,
                            palette,
                            editable,
                            &banner,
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
                    primary_label = Some("Use Codex login".to_owned());
                    primary_enabled = ready && complete && transition_ok;
                    primary_hover = Some(
                        if needs_codex_transition {
                            "Save this Codex connection and update personas to the selected cloud model and reasoning effort."
                        } else {
                            "Save this connection for the ensemble. Each persona keeps its model and effort."
                        }
                        .to_owned(),
                    );
                }
            }
        });

        if immediate_command.is_none() && self.choice != Some(Choice::LocalLlm) {
            let personas = app.records("personas");
            if !personas.is_empty() {
                ui.add_space(6.0_f32);
                let colab_busy_transition = self.colab.is_starting() || self.colab.is_stopping();
                let persona_editable = editable && !colab_busy_transition;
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
                            .unwrap_or(self.edit_persona_id.as_str())
                            .to_owned();
                        ui.add_enabled_ui(persona_editable, |ui| {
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
                        });
                        ui.add_enabled(
                            persona_editable,
                            egui::TextEdit::singleline(&mut self.edit_model)
                                .hint_text(if self.choice == Some(Choice::Colab) {
                                    "Colab model ID (e.g. Qwen/Qwen2.5-7B-Instruct)"
                                } else {
                                    "Model slug"
                                })
                                .desired_width(220.0_f32),
                        );
                        if self.choice == Some(Choice::Colab) {
                            let colab_models = self.colab.selectable_models();
                            if !colab_models.is_empty() {
                                ui.add_enabled_ui(persona_editable, |ui| {
                                    egui::ComboBox::from_id_salt("settings-edit-colab-model")
                                        .selected_text("Pick Colab model")
                                        .width(150.0_f32)
                                        .show_ui(ui, |ui| {
                                            for slug in &colab_models {
                                                if ui
                                                    .selectable_value(
                                                        &mut self.edit_model,
                                                        slug.clone(),
                                                        slug.as_str(),
                                                    )
                                                    .changed()
                                                    && self.edit_effort.trim().is_empty()
                                                {
                                                    self.edit_effort = "default".to_owned();
                                                }
                                            }
                                        });
                                });
                            }
                        }
                        ui.add_enabled(
                            persona_editable,
                            egui::TextEdit::singleline(&mut self.edit_effort)
                                .hint_text("effort")
                                .desired_width(72.0_f32),
                        );
                    });
                    ui.add_space(4.0_f32);
                    ui.add_enabled(
                        persona_editable,
                        egui::TextEdit::singleline(&mut self.edit_reason)
                            .hint_text("Reason for model update (optional)")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0_f32);
                    let can_save = ready
                        && !colab_busy_transition
                        && !self.edit_persona_id.trim().is_empty()
                        && !self.edit_model.trim().is_empty()
                        && !self.edit_effort.trim().is_empty();
                    if ui
                        .add_enabled_ui(can_save, |ui| {
                            theme::tinted_btn(ui, "Update persona model", palette.teal)
                        })
                        .inner
                        .clicked()
                    {
                        self.local_error = None;
                        let reason = if self.edit_reason.trim().is_empty() {
                            "Operator updated model selection in Studio settings".to_owned()
                        } else {
                            self.edit_reason.trim().to_owned()
                        };
                        immediate_command = Some(Command::Configure {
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
        SettingsBodyOutcome {
            immediate_command,
            primary_label,
            primary_enabled,
            primary_hover,
            primary_disabled_hover,
            colab_action_required,
            backup_path,
        }
    }
}
