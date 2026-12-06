//! Shared Persona Studio UI component for Local LLM provider setup:
//! auto-detected hardware profile (GPU/CPU + unexposed host GPU notices),
//! Hugging Face GGUF catalog with live Hub search, community-benchmark &
//! locally measured tok/s provenance, Suggested Best model highlight,
//! external loopback server support (Ollama/LM Studio/vLLM), automatic pull &
//! server startup with progress & cancellation, and 1-click persona API
//! permission controls.
use super::theme;
use ai_personas::local_llm::{
    self, ExecutionFit, LocalHardwareProfile, LocalModelSpec, LocalServerStatus,
    ManagedServerState, PullProgress, RankedLocalModel, WorkspaceLocalLlmConfig,
    DEFAULT_LOCAL_LLM_PORT,
};
use eframe::egui::{self, Color32, RichText, Stroke, Ui};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortMode {
    Recommended,
    FastestTokS,
    HighestQuality,
    Smallest,
}

enum WorkerMsg {
    HardwareRefreshed(LocalHardwareProfile),
    Probed(LocalServerStatus),
    SearchFinished(String, Result<Vec<LocalModelSpec>, String>),
    PullUpdate(PullProgress),
    StartFinished(Result<ManagedServerState, String>),
    StopFinished(Result<bool, String>),
}

pub(crate) struct LocalLlmPanel {
    pub hw: LocalHardwareProfile,
    pub ranked: Vec<RankedLocalModel>,
    pub extra_models: Vec<LocalModelSpec>,
    pub server_status: Option<LocalServerStatus>,
    pub selected_model_id: String,
    pub selected_hf_repo: Option<String>,
    pub selected_hf_file: Option<String>,
    pub endpoint_base: String,
    pub allow_persona_api: bool,
    pub allowed_personas_csv: String,
    pub known_personas: Vec<(String, String)>,
    pub user_edited: bool,
    pub search_query: String,
    pub sort_mode: SortMode,
    pub runnable_only: bool,
    pub busy_pulling: bool,
    pub busy_searching: bool,
    pub progress: Option<PullProgress>,
    pub notice: Option<String>,
    pub error: Option<String>,
    busy_refreshing_hw: bool,
    allow_too_large_override: bool,
    last_search_query: String,
    last_search_ids: BTreeSet<String>,
    probed_once: bool,
    cancel: Arc<AtomicBool>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl Drop for LocalLlmPanel {
    fn drop(&mut self) {
        self.cancel_pull();
    }
}

impl LocalLlmPanel {
    pub fn new() -> Self {
        let hw = LocalHardwareProfile::detect_cached();
        let saved = local_llm::load_live_server_state();
        let endpoint_base = saved
            .as_ref()
            .map(|s| s.endpoint_base.clone())
            .unwrap_or_else(|| local_llm::default_endpoint_base(DEFAULT_LOCAL_LLM_PORT));

        let mut extra_models = Vec::new();
        let mut ranked = local_llm::rank_models_for_hardware(
            &hw,
            &extra_models,
            saved.as_ref().map(|s| s.model_id.as_str()),
        );
        if let Some(live) = saved.as_ref() {
            if !live.hf_repo.trim().is_empty()
                && !live.hf_file.trim().is_empty()
                && !ranked.iter().any(|m| m.spec.model_id == live.model_id)
            {
                extra_models.push(LocalModelSpec::custom_hf(
                    Some(&live.model_id),
                    &live.hf_repo,
                    &live.hf_file,
                    "Currently running managed local model",
                ));
                ranked = local_llm::rank_models_for_hardware(
                    &hw,
                    &extra_models,
                    Some(live.model_id.as_str()),
                );
            }
        }

        let default_pick = saved
            .as_ref()
            .and_then(|s| ranked.iter().find(|m| m.spec.model_id == s.model_id))
            .or_else(|| ranked.iter().find(|m| m.is_suggested_best))
            .or_else(|| ranked.first());
        let (selected_model_id, selected_hf_repo, selected_hf_file) = match default_pick {
            Some(m) => (
                m.spec.model_id.clone(),
                Some(m.spec.hf_repo.clone()),
                Some(m.spec.hf_file.clone()),
            ),
            None => match saved.as_ref() {
                Some(live) => (
                    live.model_id.clone(),
                    (!live.hf_repo.trim().is_empty()).then(|| live.hf_repo.clone()),
                    (!live.hf_file.trim().is_empty()).then(|| live.hf_file.clone()),
                ),
                None => (String::new(), None, None),
            },
        };
        let (tx, rx) = mpsc::channel();
        Self {
            hw,
            ranked,
            extra_models,
            server_status: None,
            selected_model_id,
            selected_hf_repo,
            selected_hf_file,
            endpoint_base,
            allow_persona_api: true,
            allowed_personas_csv: String::new(),
            known_personas: Vec::new(),
            user_edited: false,
            search_query: String::new(),
            sort_mode: SortMode::Recommended,
            runnable_only: false,
            busy_pulling: false,
            busy_searching: false,
            progress: None,
            notice: None,
            error: None,
            busy_refreshing_hw: false,
            allow_too_large_override: false,
            last_search_query: String::new(),
            last_search_ids: BTreeSet::new(),
            probed_once: false,
            cancel: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
        }
    }

    #[allow(dead_code)]
    pub fn set_known_personas(&mut self, personas: Vec<(String, String)>) {
        let mut seen = BTreeSet::new();
        let mut cleaned = Vec::with_capacity(personas.len());
        for (id, label) in personas {
            let norm_id = id.trim().to_ascii_lowercase();
            if norm_id.is_empty() || !seen.insert(norm_id.clone()) {
                continue;
            }
            let display = label.trim();
            let display = if display.is_empty() {
                norm_id.clone()
            } else {
                display.to_owned()
            };
            cleaned.push((norm_id, display));
        }
        self.known_personas = cleaned;
    }

    pub fn apply_workspace_config(
        &mut self,
        cfg: &WorkspaceLocalLlmConfig,
        active_model: Option<&str>,
    ) {
        let endpoint = cfg.endpoint_base.trim();
        self.endpoint_base = if endpoint.is_empty() {
            local_llm::default_endpoint_base(DEFAULT_LOCAL_LLM_PORT)
        } else {
            endpoint.to_owned()
        };
        self.allow_persona_api = cfg.allow_persona_api;
        self.allowed_personas_csv = normalize_personas_slice(&cfg.allowed_personas).join(", ");

        let active_trimmed = active_model.map(str::trim).filter(|s| !s.is_empty());
        let cfg_repo = cfg
            .hf_repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let cfg_file = cfg
            .hf_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match cfg_repo {
            None => {
                // External/custom loopback endpoint — never keep default HF catalog provenance.
                self.selected_hf_repo = None;
                self.selected_hf_file = None;
                self.selected_model_id = active_trimmed.unwrap_or("").to_owned();
            }
            Some(repo) => {
                let matched = self
                    .ranked
                    .iter()
                    .find(|m| {
                        active_trimmed.is_some_and(|id| m.spec.model_id == id)
                            && m.spec.hf_repo.eq_ignore_ascii_case(repo)
                            && cfg_file.is_none_or(|f| m.spec.hf_file == f)
                    })
                    .or_else(|| {
                        self.ranked.iter().find(|m| {
                            m.spec.hf_repo.eq_ignore_ascii_case(repo)
                                && cfg_file.is_none_or(|f| m.spec.hf_file == f)
                        })
                    })
                    .map(|m| m.spec.clone());

                if let Some(spec) = matched {
                    self.selected_model_id = spec.model_id;
                    self.selected_hf_repo = Some(spec.hf_repo);
                    self.selected_hf_file = Some(spec.hf_file);
                } else {
                    self.selected_hf_repo = Some(repo.to_owned());
                    self.selected_hf_file = cfg_file.map(ToOwned::to_owned);
                    self.selected_model_id = if let Some(id) = active_trimmed {
                        id.to_owned()
                    } else if let Some(file) = cfg_file {
                        LocalModelSpec::custom_hf(None, repo, file, "Configured Hugging Face GGUF")
                            .model_id
                    } else {
                        format!("hf/{repo}:GGUF")
                    };
                }
            }
        }
        self.allow_too_large_override = false;
        self.server_status = None;
        self.probed_once = false;
    }

    pub fn allowed_personas_vec(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for raw in self.allowed_personas_csv.split(',') {
            let clean = raw.trim().to_ascii_lowercase();
            if !clean.is_empty() && seen.insert(clean.clone()) {
                out.push(clean);
            }
        }
        out
    }

    fn toggle_allowed_persona(&mut self, persona_id: &str) {
        let target = persona_id.trim().to_ascii_lowercase();
        if target.is_empty() {
            return;
        }
        let mut list: Vec<String> = self
            .allowed_personas_vec()
            .into_iter()
            .filter(|id| id != "*")
            .collect();
        if let Some(pos) = list.iter().position(|id| id == &target) {
            list.remove(pos);
        } else {
            list.push(target);
        }
        self.allowed_personas_csv = list.join(", ");
        self.user_edited = true;
    }

    pub fn selected_spec(&self) -> Option<LocalModelSpec> {
        if let Some(m) = self
            .ranked
            .iter()
            .find(|m| m.spec.model_id == self.selected_model_id)
        {
            return Some(m.spec.clone());
        }
        if let (Some(repo), Some(file)) = (&self.selected_hf_repo, &self.selected_hf_file) {
            return Some(LocalModelSpec::custom_hf(
                Some(&self.selected_model_id),
                repo,
                file,
                "Selected Hugging Face GGUF",
            ));
        }
        None
    }

    pub fn is_selected_running(&self) -> bool {
        let selected = self.selected_model_id.trim();
        if selected.is_empty() {
            return false;
        }
        self.server_status.as_ref().is_some_and(|st| {
            st.healthy
                && (st.active_model.as_deref() == Some(selected)
                    || st.served_models.iter().any(|m| m == selected))
        })
    }

    pub fn rebuild_ranked(&mut self) {
        let active = self
            .server_status
            .as_ref()
            .filter(|s| s.healthy)
            .and_then(|s| s.active_model.as_deref());
        self.ranked = local_llm::rank_models_for_hardware(&self.hw, &self.extra_models, active);
    }

    pub fn select_model(&mut self, spec: &LocalModelSpec) {
        self.selected_model_id = spec.model_id.clone();
        self.selected_hf_repo = Some(spec.hf_repo.clone());
        self.selected_hf_file = Some(spec.hf_file.clone());
        self.allow_too_large_override = false;
    }

    fn select_model_from_user(&mut self, spec: &LocalModelSpec) {
        self.select_model(spec);
        self.user_edited = true;
    }

    fn select_external_model_from_user(&mut self, model_id: String) {
        self.selected_model_id = model_id;
        self.selected_hf_repo = None;
        self.selected_hf_file = None;
        self.allow_too_large_override = false;
        self.user_edited = true;
    }

    fn is_non_managed_endpoint(&self) -> bool {
        let Ok(norm) = local_llm::normalize_loopback_endpoint_base(&self.endpoint_base) else {
            return false;
        };
        if let Some(st) = &self.server_status {
            if st.managed {
                return false;
            }
            if st.healthy && !st.managed {
                return true;
            }
        }
        if let Some(live) = local_llm::load_live_server_state() {
            if local_llm::endpoint_matches_managed(&live, &norm) {
                return false;
            }
        }
        let Ok(parsed) = url::Url::parse(&norm) else {
            return false;
        };
        let port = parsed.port_or_known_default().unwrap_or(DEFAULT_LOCAL_LLM_PORT);
        let path = parsed.path().trim_end_matches('/');
        port != DEFAULT_LOCAL_LLM_PORT || path != "/v1"
    }

    fn on_endpoint_edited(&mut self) {
        self.user_edited = true;
        self.server_status = None;
        if self.is_non_managed_endpoint() {
            let had_hf = self.selected_hf_repo.is_some() || self.selected_hf_file.is_some();
            self.selected_hf_repo = None;
            self.selected_hf_file = None;
            if had_hf && self.selected_model_id.trim().starts_with("hf/") {
                self.selected_model_id.clear();
            }
            self.allow_too_large_override = false;
        }
    }

    pub fn trigger_hw_refresh(&mut self, ctx: &egui::Context) {
        if !self.busy_refreshing_hw {
            self.busy_refreshing_hw = true;
            let tx = self.tx.clone();
            let ctx_hw = ctx.clone();
            std::thread::spawn(move || {
                let hw = LocalHardwareProfile::detect();
                let _ = tx.send(WorkerMsg::HardwareRefreshed(hw));
                ctx_hw.request_repaint();
            });
        }
        self.trigger_probe(ctx);
    }

    pub fn trigger_probe(&mut self, ctx: &egui::Context) {
        self.probed_once = true;
        let endpoint = self.endpoint_base.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let status = local_llm::probe_server_blocking(&endpoint);
            let _ = tx.send(WorkerMsg::Probed(status));
            ctx.request_repaint();
        });
    }

    pub fn trigger_hf_search(&mut self, ctx: &egui::Context) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.busy_searching = true;
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let query_for_msg = query.clone();
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|rt| {
                    rt.block_on(async move {
                        let cleaned = strip_hf_prefix(&query);
                        if cleaned.contains('/') && !cleaned.contains(char::is_whitespace) {
                            local_llm::inspect_huggingface_repo(cleaned).await
                        } else {
                            local_llm::search_huggingface_gguf(&query, 8).await
                        }
                    })
                });
            let _ = tx.send(WorkerMsg::SearchFinished(query_for_msg, result));
            ctx.request_repaint();
        });
    }

    pub fn trigger_pull_and_start(&mut self, ctx: &egui::Context) {
        let Some(spec) = self.selected_spec() else {
            self.error = Some(
                "Select a Hugging Face GGUF model from the list first (or connect to an external loopback server)."
                    .into(),
            );
            return;
        };
        if let Some(ranked_item) = self
            .ranked
            .iter()
            .find(|m| m.spec.model_id == spec.model_id)
        {
            if ranked_item.estimate.fit == ExecutionFit::TooLarge && !self.allow_too_large_override
            {
                self.error = Some(format!(
                    "Cannot start {}: {} Enable the memory override checkbox below if you really want to attempt loading it.",
                    spec.display_name, ranked_item.estimate.fit_note
                ));
                return;
            }
        }
        let port = local_llm::normalize_loopback_endpoint_base(&self.endpoint_base)
            .ok()
            .and_then(|norm| url::Url::parse(&norm).ok())
            .and_then(|u| u.port())
            .unwrap_or(DEFAULT_LOCAL_LLM_PORT);
        self.busy_pulling = true;
        self.error = None;
        self.notice = None;
        self.progress = Some(PullProgress {
            phase: "starting".into(),
            message: format!("Preparing {}…", spec.display_name),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bytes_per_sec: 0.0,
        });
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let hw = self.hw.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|rt| {
                    let tx_prog = tx.clone();
                    let ctx_prog = ctx.clone();
                    rt.block_on(local_llm::ensure_model_running(
                        &spec,
                        &hw,
                        port,
                        &move |prog| {
                            let _ = tx_prog.send(WorkerMsg::PullUpdate(prog));
                            ctx_prog.request_repaint();
                        },
                        Some(cancel),
                    ))
                });
            let _ = tx.send(WorkerMsg::StartFinished(result));
            ctx.request_repaint();
        });
    }

    pub fn trigger_stop(&mut self, ctx: &egui::Context) {
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = local_llm::stop_managed_server();
            let _ = tx.send(WorkerMsg::StopFinished(res));
            ctx.request_repaint();
        });
    }

    pub fn cancel_pull(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if self.busy_pulling {
            if let Some(prog) = self.progress.as_mut() {
                prog.phase = "cancelling".into();
                prog.message = "Cancelling…".into();
            } else {
                self.progress = Some(PullProgress {
                    phase: "cancelling".into(),
                    message: "Cancelling…".into(),
                    downloaded_bytes: 0,
                    total_bytes: None,
                    speed_bytes_per_sec: 0.0,
                });
            }
            self.notice = Some("Cancelling…".into());
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        if !self.probed_once {
            self.trigger_probe(ctx);
        }
        let mut selection_changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::HardwareRefreshed(hw) => {
                    self.busy_refreshing_hw = false;
                    self.hw = hw;
                    self.rebuild_ranked();
                    self.notice = Some(format!(
                        "Hardware profile refreshed ({}).",
                        self.hw.accelerator.short_tag()
                    ));
                }
                WorkerMsg::Probed(status) => {
                    if status.healthy
                        && !status.managed
                        && !self.user_edited
                        && self.selected_model_id.trim().is_empty()
                    {
                        if let Some(first) = status
                            .served_models
                            .first()
                            .or(status.active_model.as_ref())
                        {
                            self.selected_model_id = first.clone();
                            self.selected_hf_repo = None;
                            self.selected_hf_file = None;
                            selection_changed = true;
                        }
                    }
                    self.server_status = Some(status);
                    self.rebuild_ranked();
                }
                WorkerMsg::SearchFinished(searched_query, res) => {
                    self.busy_searching = false;
                    match res {
                        Ok(found) => {
                            let count = found.len();
                            self.last_search_query = searched_query;
                            self.last_search_ids =
                                found.iter().map(|s| s.model_id.clone()).collect();
                            for item in found {
                                if !self
                                    .extra_models
                                    .iter()
                                    .any(|e| e.model_id == item.model_id)
                                {
                                    self.extra_models.push(item);
                                }
                            }
                            self.rebuild_ranked();
                            self.notice = Some(if count == 0 {
                                "No single-file GGUF models matched that Hugging Face query.".into()
                            } else {
                                format!(
                                    "Added {count} Hugging Face GGUF option(s) ranked for your hardware."
                                )
                            });
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                WorkerMsg::PullUpdate(prog) => {
                    if !self.cancel.load(Ordering::Acquire) {
                        self.progress = Some(prog);
                    }
                }
                WorkerMsg::StartFinished(res) => {
                    self.busy_pulling = false;
                    match res {
                        Ok(state) => {
                            self.endpoint_base = state.endpoint_base.clone();
                            self.selected_model_id = state.model_id.clone();
                            self.selected_hf_repo =
                                (!state.hf_repo.trim().is_empty()).then(|| state.hf_repo.clone());
                            self.selected_hf_file =
                                (!state.hf_file.trim().is_empty()).then(|| state.hf_file.clone());
                            self.allow_too_large_override = false;
                            self.progress = None;
                            self.error = None;
                            self.notice = Some(format!(
                                "Running {} on {} ({}, {}K ctx)",
                                state.model_id,
                                state.endpoint_base,
                                state.accelerator,
                                state.ctx_size / 1024
                            ));
                            selection_changed = true;
                            self.trigger_probe(ctx);
                        }
                        Err(e) => {
                            self.progress = None;
                            if self.cancel.load(Ordering::Acquire)
                                && e.to_ascii_lowercase().contains("cancel")
                            {
                                self.notice = Some("Cancelled Local LLM pull / startup.".into());
                                self.error = None;
                            } else {
                                self.error = Some(e);
                            }
                        }
                    }
                }
                WorkerMsg::StopFinished(res) => {
                    match res {
                        Ok(true) => self.notice = Some("Stopped managed local LLM server.".into()),
                        Ok(false) => {
                            self.notice = Some("No managed local LLM server was running.".into())
                        }
                        Err(e) => self.error = Some(e),
                    }
                    self.trigger_probe(ctx);
                }
            }
        }
        selection_changed
    }

    /// Render the Local LLM setup panel. Returns `true` if `selected_model_id` changed.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        editable: bool,
        max_list_height: f32,
    ) -> bool {
        let mut changed = self.poll(ctx);
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        // 1. Hardware Profile, Community Benchmark Baseline & Live Server Status Banner
        let baseline_est = self
            .ranked
            .iter()
            .find(|m| m.is_suggested_best)
            .or_else(|| self.ranked.iter().find(|m| m.estimate.fit.runnable()))
            .map(|m| m.estimate.clone());

        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    let accel_tone = if self.hw.has_gpu() {
                        p.green
                    } else {
                        p.teal
                    };
                    pill(ui, self.hw.accelerator.short_tag(), accel_tone, dark, p);
                    ui.add(
                        egui::Label::new(
                            RichText::new(self.hw.summary_line())
                                .size(11.5)
                                .strong()
                                .color(p.text),
                        )
                        .wrap(),
                    );
                });

                if let Some(est) = &baseline_est {
                    if !est.matched_profile.is_empty() {
                        ui.add_space(3.0);
                        let src_suffix = if est.benchmark_source.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", est.benchmark_source)
                        };
                        let baseline_text = format!(
                            "Throughput baseline: {}{src_suffix}",
                            est.matched_profile
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(baseline_text).size(10.5).color(p.muted),
                            )
                            .wrap(),
                        )
                        .on_hover_text(
                            "Token/s predictions come from published community llama-bench measurements for your detected hardware — no local benchmarking required. Once you run a model, locally measured tok/s replaces the estimate automatically.",
                        );
                    }
                }

                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    let (status_label, status_tone, is_external, detail) = match &self.server_status
                    {
                        Some(st) if st.healthy => {
                            ("SERVER RUNNING", p.green, !st.managed, st.detail.as_str())
                        }
                        Some(st) => ("SERVER STOPPED", p.amber, false, st.detail.as_str()),
                        None => ("CHECKING…", p.teal, false, "Probing loopback server…"),
                    };
                    pill(ui, status_label, status_tone, dark, p);
                    if is_external {
                        pill(ui, "EXTERNAL", p.teal, dark, p);
                    }
                    ui.add(
                        egui::Label::new(RichText::new(detail).size(11.0).color(p.muted)).wrap(),
                    );
                    let refresh_lbl = if self.busy_refreshing_hw {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    };
                    if ui
                        .add_enabled(
                            editable && !self.busy_pulling && !self.busy_refreshing_hw,
                            egui::Button::new(refresh_lbl)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(
                            "Re-detect local CPU/GPU hardware in the background and re-probe the loopback server.",
                        )
                        .clicked()
                    {
                        self.trigger_hw_refresh(ctx);
                    }
                    if self
                        .server_status
                        .as_ref()
                        .is_some_and(|s| s.managed && s.healthy)
                        && ui
                            .add_enabled(
                                editable && !self.busy_pulling,
                                egui::Button::new("Stop server")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        self.trigger_stop(ctx);
                    }
                });
            });

        // 1b. Prominent Unexposed Host GPU / CPU Fallback Notice
        if self.hw.gpu_access_hint.is_some() || !self.hw.unexposed_host_gpus.is_empty() {
            ui.add_space(6.0);
            let banner_fill = p
                .panel
                .lerp_to_gamma(p.amber, if dark { 0.16 } else { 0.10 });
            egui::Frame::new()
                .fill(banner_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        let tag = if !self.hw.unexposed_host_gpus.is_empty() {
                            "HOST GPU NOT EXPOSED"
                        } else {
                            "CPU FALLBACK"
                        };
                        pill(ui, tag, p.amber, dark, p);
                        if !self.hw.unexposed_host_gpus.is_empty() {
                            let names = self
                                .hw
                                .unexposed_host_gpus
                                .iter()
                                .map(|g| {
                                    if g.vram_gb > 0.0 {
                                        format!("{} ({:.0} GB)", g.name, g.vram_gb)
                                    } else {
                                        g.name.clone()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "Detected on host: {names} — running in CPU mode"
                                    ))
                                    .size(11.5)
                                    .strong()
                                    .color(p.text),
                                )
                                .wrap(),
                            );
                        }
                    });
                    if let Some(hint) = &self.hw.gpu_access_hint {
                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(RichText::new(hint).size(11.0).color(p.text)).wrap(),
                        );
                    }
                });
        }

        // 1c. Live External Loopback Server Picker (Ollama / LM Studio / vLLM)
        let external_live = self
            .server_status
            .as_ref()
            .filter(|st| st.healthy && !st.managed)
            .cloned();
        if let Some(ext) = external_live {
            ui.add_space(6.0);
            let ext_fill = p
                .panel
                .lerp_to_gamma(p.teal, if dark { 0.11 } else { 0.06 });
            egui::Frame::new()
                .fill(ext_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.teal)))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        pill(ui, "EXTERNAL SERVER", p.teal, dark, p);
                        ui.label(
                            RichText::new(&ext.endpoint_base)
                                .monospace()
                                .size(11.5)
                                .strong()
                                .color(p.text),
                        );
                        if !ext.served_models.is_empty() {
                            let count_lbl = if ext.served_models.len() == 1 {
                                "1 served model".to_owned()
                            } else {
                                format!("{} served models", ext.served_models.len())
                            };
                            ui.label(RichText::new(count_lbl).size(11.0).color(p.muted));
                        }
                    });
                    if !ext.served_models.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Served models (click to select):")
                                .size(11.0)
                                .color(p.muted),
                        );
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                            for served_id in &ext.served_models {
                                let active = self.selected_model_id == *served_id
                                    && self.selected_hf_repo.is_none();
                                if toggle_chip(ui, served_id, active, editable, p.teal, p)
                                    .on_hover_text(format!(
                                        "Use served model '{served_id}' on {}",
                                        ext.endpoint_base
                                    ))
                                    .clicked()
                                {
                                    self.select_external_model_from_user(served_id.clone());
                                    changed = true;
                                }
                            }
                        });
                    }
                    ui.add_space(5.0);
                    let custom_w = (ui.available_width() - 125.0).clamp(140.0, 280.0);
                    let mut custom_id = if self.selected_hf_repo.is_none() {
                        self.selected_model_id.clone()
                    } else {
                        String::new()
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        ui.label(
                            RichText::new("Custom model ID:")
                                .size(11.0)
                                .color(p.muted),
                        );
                        if ui
                            .add_enabled(
                                editable,
                                egui::TextEdit::singleline(&mut custom_id)
                                    .hint_text("e.g. qwen3:8b or llama3.2:latest")
                                    .desired_width(custom_w),
                            )
                            .changed()
                        {
                            self.select_external_model_from_user(custom_id);
                            changed = true;
                        }
                    });
                });
        }

        // 2. Suggested Best Model Callout
        if let Some(best) = self.ranked.iter().find(|m| m.is_suggested_best).cloned() {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(
                    p.panel
                        .lerp_to_gamma(p.green, if dark { 0.12 } else { 0.07 }),
                )
                .stroke(Stroke::new(1.0_f32, p.border_for(p.green)))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        pill(ui, "SUGGESTED BEST", p.green, dark, p);
                        ui.label(
                            RichText::new(&best.spec.display_name)
                                .size(12.5)
                                .strong()
                                .color(p.text),
                        );
                        let (tok_text, tok_tone) = if let Some(m) = best.measured_decode_tok_s {
                            (format!("{m:.1} tok/s · Measured locally"), p.green)
                        } else {
                            (
                                format!("~{:.1} tok/s", best.estimate.estimated_decode_tok_s),
                                p.teal,
                            )
                        };
                        let tooltip = benchmark_tooltip(&best);
                        pill(ui, &tok_text, tok_tone, dark, p).on_hover_text(&tooltip);
                        if self.selected_model_id != best.spec.model_id
                            && ui
                                .add_enabled(
                                    editable,
                                    egui::Button::new("Select best")
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        {
                            self.select_model_from_user(&best.spec);
                            changed = true;
                        }
                    });
                    ui.add_space(3.0);
                    let provenance = provenance_inline(&best);
                    let meta = format!(
                        "{:.2} GB · {} · {}K ctx · {provenance}",
                        best.spec.size_gb(),
                        best.estimate.fit.label(),
                        best.estimate.recommended_ctx_size / 1024
                    );
                    ui.add(
                        egui::Label::new(RichText::new(meta).size(11.0).color(p.muted)).wrap(),
                    )
                    .on_hover_text(benchmark_tooltip(&best));
                });
        }

        // 3. Hugging Face Search & Sort Controls
        ui.add_space(6.0);
        let search_w = (ui.available_width() - 165.0).clamp(140.0, 280.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            let search_resp = ui.add_enabled(
                editable && !self.busy_searching,
                egui::TextEdit::singleline(&mut self.search_query)
                    .hint_text("Filter or HF query / owner/repo / URL")
                    .desired_width(search_w),
            );
            if search_resp.changed() && self.search_query.trim() != self.last_search_query {
                self.last_search_ids.clear();
            }
            let enter_pressed =
                search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let has_query = !self.search_query.trim().is_empty();
            if (enter_pressed
                || ui
                    .add_enabled(
                        editable && !self.busy_searching && has_query,
                        egui::Button::new(if self.busy_searching {
                            "Searching HF…"
                        } else {
                            "Search HF Hub"
                        })
                        .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked())
                && has_query
            {
                self.trigger_hf_search(ctx);
            }
            if has_query
                && ui
                    .add_enabled(
                        editable && !self.busy_searching,
                        egui::Button::new("Clear").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.search_query.clear();
                self.last_search_query.clear();
                self.last_search_ids.clear();
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            ui.selectable_value(&mut self.sort_mode, SortMode::Recommended, "Recommended");
            ui.selectable_value(&mut self.sort_mode, SortMode::FastestTokS, "Best tok/s");
            ui.selectable_value(&mut self.sort_mode, SortMode::HighestQuality, "Quality");
            ui.selectable_value(&mut self.sort_mode, SortMode::Smallest, "Smallest");
            ui.checkbox(&mut self.runnable_only, "Runnable only");
        });

        // 4. Hardware-Ranked Hugging Face Model List
        ui.add_space(5.0);
        let tokens = search_tokens(&self.search_query);
        let match_live_search_ids = !self.last_search_ids.is_empty()
            && self.search_query.trim() == self.last_search_query;
        let mut indices: Vec<usize> = self
            .ranked
            .iter()
            .enumerate()
            .filter(|(_, m)| !self.runnable_only || m.estimate.fit.runnable())
            .filter(|(_, m)| {
                tokens.is_empty()
                    || (match_live_search_ids && self.last_search_ids.contains(&m.spec.model_id))
                    || model_matches_tokens(&m.spec, &tokens)
            })
            .map(|(i, _)| i)
            .collect();
        match self.sort_mode {
            SortMode::Recommended => {}
            SortMode::FastestTokS => {
                indices.sort_by(|&a, &b| {
                    self.ranked[b]
                        .estimate
                        .fit
                        .runnable()
                        .cmp(&self.ranked[a].estimate.fit.runnable())
                        .then_with(|| {
                            self.ranked[b]
                                .effective_tok_s()
                                .partial_cmp(&self.ranked[a].effective_tok_s())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                });
            }
            SortMode::HighestQuality => {
                indices.sort_by(|&a, &b| {
                    self.ranked[b]
                        .estimate
                        .fit
                        .runnable()
                        .cmp(&self.ranked[a].estimate.fit.runnable())
                        .then_with(|| {
                            self.ranked[b]
                                .spec
                                .quality_tier
                                .cmp(&self.ranked[a].spec.quality_tier)
                        })
                        .then_with(|| {
                            self.ranked[b]
                                .spec
                                .total_params_b
                                .partial_cmp(&self.ranked[a].spec.total_params_b)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                });
            }
            SortMode::Smallest => {
                indices.sort_by(|&a, &b| {
                    self.ranked[a]
                        .spec
                        .size_bytes
                        .cmp(&self.ranked[b].spec.size_bytes)
                });
            }
        }

        let mut picked_spec: Option<LocalModelSpec> = None;
        let capped_height = max_list_height.clamp(220.0, 340.0);
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt(ui.id().with("local-llm-model-scroll"))
                    .min_scrolled_height(capped_height)
                    .max_height(capped_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if indices.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "No local models match filter. Click 'Search HF Hub' to query Hugging Face live.",
                                    )
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                        }
                        for idx in indices {
                            let m = &self.ranked[idx];
                            let selected = self.selected_model_id == m.spec.model_id;
                            let runnable = m.estimate.fit.runnable();
                            let base_fill = if selected {
                                p.panel
                                    .lerp_to_gamma(p.teal, if dark { 0.20 } else { 0.12 })
                            } else {
                                Color32::TRANSPARENT
                            };
                            let base_stroke = if selected {
                                Stroke::new(1.0_f32, p.border_for(p.teal))
                            } else {
                                Stroke::new(0.75_f32, p.hairline)
                            };

                            ui.push_id(&m.spec.model_id, |ui| {
                                let mut prepared = egui::Frame::new()
                                    .fill(base_fill)
                                    .stroke(base_stroke)
                                    .corner_radius(5)
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .begin(ui);
                                {
                                    let ui = &mut prepared.content_ui;
                                    ui.set_min_width(ui.available_width());
                                    ui.style_mut().interaction.selectable_labels = false;

                                    // Line 1: selection marker, model name, badges, fit, tok/s pill (all wrapping cleanly)
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 3.0);
                                        let marker = if selected { "●" } else { "○" };
                                        ui.label(
                                            RichText::new(marker)
                                                .strong()
                                                .color(if selected {
                                                    p.ink(p.teal)
                                                } else {
                                                    p.muted
                                                }),
                                        );
                                        ui.label(
                                            RichText::new(&m.spec.display_name)
                                                .size(12.0)
                                                .strong()
                                                .color(if runnable { p.text } else { p.muted }),
                                        );
                                        if let Some(badge_txt) = &m.badge {
                                            let tone = if m.is_suggested_best {
                                                p.green
                                            } else if badge_txt.contains("QUALITY") {
                                                p.purple
                                            } else {
                                                p.teal
                                            };
                                            pill(ui, badge_txt, tone, dark, p);
                                        }
                                        if m.running {
                                            pill(ui, "RUNNING", p.green, dark, p);
                                        } else if m.downloaded {
                                            pill(ui, "DOWNLOADED", p.teal, dark, p);
                                        }
                                        let fit_tone = match m.estimate.fit {
                                            ExecutionFit::GpuOptimal => p.green,
                                            ExecutionFit::CpuOptimal => p.teal,
                                            ExecutionFit::GpuPartial | ExecutionFit::CpuTight => {
                                                p.amber
                                            }
                                            ExecutionFit::TooLarge => p.coral,
                                        };
                                        pill(ui, m.estimate.fit.label(), fit_tone, dark, p);
                                        if runnable {
                                            let (tps_lbl, tps_tone) =
                                                if let Some(meas) = m.measured_decode_tok_s {
                                                    (
                                                        format!("{meas:.1} tok/s · Measured"),
                                                        p.green,
                                                    )
                                                } else {
                                                    (
                                                        format!(
                                                            "~{:.1} tok/s",
                                                            m.estimate.estimated_decode_tok_s
                                                        ),
                                                        p.teal,
                                                    )
                                                };
                                            pill(ui, &tps_lbl, tps_tone, dark, p)
                                                .on_hover_text(benchmark_tooltip(m));
                                        }
                                    });

                                    // Line 2: compact technical metadata + benchmark provenance (or red TooLarge note)
                                    ui.add_space(2.0);
                                    let params = if m.spec.is_moe() {
                                        format!(
                                            "{:.1}B ({:.1}B active MoE)",
                                            m.spec.total_params_b, m.spec.active_params_b
                                        )
                                    } else {
                                        format!("{:.1}B", m.spec.total_params_b)
                                    };
                                    let mut detail_line = format!(
                                        "{} · {} · {} · {:.2} GB · {}K ctx · {}",
                                        m.spec.hf_repo,
                                        m.spec.quant,
                                        params,
                                        m.spec.size_gb(),
                                        m.estimate.recommended_ctx_size / 1024,
                                        m.estimate.fit_note
                                    );
                                    if runnable {
                                        let prov = provenance_inline(m);
                                        if !prov.is_empty() {
                                            detail_line.push_str(" · ");
                                            detail_line.push_str(&prov);
                                        }
                                    }
                                    let detail_color = if m.estimate.fit == ExecutionFit::TooLarge {
                                        p.ink(p.coral)
                                    } else {
                                        p.muted
                                    };
                                    let detail_resp = ui.add(
                                        egui::Label::new(
                                            RichText::new(detail_line)
                                                .size(10.5)
                                                .color(detail_color),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                    if runnable {
                                        detail_resp.on_hover_text(benchmark_tooltip(m));
                                    }
                                }

                                let row_resp = prepared.allocate_space(ui);
                                let mut interact = row_resp.interact(egui::Sense::click());
                                if editable {
                                    interact = interact.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if !selected
                                        && (interact.hovered()
                                            || ui.rect_contains_pointer(row_resp.rect))
                                    {
                                        prepared.frame.fill = p.hover;
                                        prepared.frame.stroke = Stroke::new(
                                            1.0_f32,
                                            p.border.lerp_to_gamma(p.muted, 0.45_f32),
                                        );
                                    }
                                }
                                prepared.paint(ui);

                                if editable && interact.clicked() {
                                    picked_spec = Some(m.spec.clone());
                                }
                            });
                            ui.add_space(3.0);
                        }
                    });
            });
        if let Some(spec) = picked_spec {
            self.select_model_from_user(&spec);
            changed = true;
        }

        // 5. Explicit TooLarge Warning + Pull & Start Action Row + Live Progress Bar
        let selected_too_large_note = self
            .ranked
            .iter()
            .find(|m| m.spec.model_id == self.selected_model_id)
            .filter(|m| m.estimate.fit == ExecutionFit::TooLarge)
            .map(|m| m.estimate.fit_note.clone());

        if let Some(note) = &selected_too_large_note {
            ui.add_space(6.0);
            let warn_fill = p
                .panel
                .lerp_to_gamma(p.coral, if dark { 0.16 } else { 0.09 });
            egui::Frame::new()
                .fill(warn_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.coral)))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        pill(ui, "TOO LARGE FOR HARDWARE", p.coral, dark, p);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{note}. Loading this model will likely fail or heavily swap."
                                ))
                                .size(11.0)
                                .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(3.0);
                    ui.add_enabled(
                        editable && !self.busy_pulling,
                        egui::Checkbox::new(
                            &mut self.allow_too_large_override,
                            "Override memory check and enable Pull & Start anyway",
                        ),
                    );
                });
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
            let already_running = self.is_selected_running();
            let has_hf_spec = self.selected_spec().is_some();
            let blocked_too_large =
                selected_too_large_note.is_some() && !self.allow_too_large_override;
            let btn_label = if self.busy_pulling {
                if self.cancel.load(Ordering::Acquire) {
                    "Cancelling…"
                } else {
                    "Pulling & starting…"
                }
            } else if already_running {
                "Running selected model ✓"
            } else {
                "Pull & Start Local LLM"
            };
            let pull_enabled = editable
                && !self.busy_pulling
                && !self.selected_model_id.trim().is_empty()
                && !already_running
                && has_hf_spec
                && !blocked_too_large;
            let hover_hint = if blocked_too_large {
                "Disabled because the selected model exceeds this machine's available memory/VRAM. Pick a runnable model or check the override box above."
            } else if !has_hf_spec {
                "External loopback model selected — managed Pull & Start applies to Hugging Face GGUF models."
            } else {
                "Automatically installs llama-server (GPU if available, else CPU), pulls the selected GGUF from Hugging Face, and starts serving on loopback."
            };
            let btn_resp = ui
                .add_enabled(
                    pull_enabled,
                    egui::Button::new(RichText::new(btn_label).strong())
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text(hover_hint);
            let btn_resp = if pull_enabled {
                btn_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                btn_resp
            };
            if btn_resp.clicked() {
                self.trigger_pull_and_start(ctx);
            }
            if self.busy_pulling
                && ui
                    .add_enabled(
                        !self.cancel.load(Ordering::Acquire),
                        egui::Button::new("Cancel").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.cancel_pull();
            }
            let selected_display = if self.selected_model_id.trim().is_empty() {
                "(none)".to_owned()
            } else {
                self.selected_model_id.clone()
            };
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Selected: {selected_display}"))
                        .monospace()
                        .size(11.0)
                        .color(p.muted),
                )
                .wrap(),
            );
        });

        if let Some(prog) = &self.progress {
            ui.add_space(4.0);
            if let Some(pct) = prog.pct() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.add(
                        egui::ProgressBar::new(pct)
                            .text(&prog.message)
                            .animate(false),
                    );
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.add(
                        egui::Label::new(RichText::new(&prog.message).size(11.5).color(p.text))
                            .wrap(),
                    );
                });
            }
        }
        if let Some(notice) = &self.notice {
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    RichText::new(notice)
                        .size(11.5)
                        .color(p.ink(p.green)),
                )
                .wrap(),
            );
        }
        if let Some(err) = &self.error {
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    RichText::new(err)
                        .size(11.5)
                        .color(p.ink(p.coral)),
                )
                .wrap(),
            );
        }

        // 6. Explicit Persona API Permission Policy (with 1-Click Chips)
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if ui
                    .add_enabled(
                        editable,
                        egui::Checkbox::new(
                            &mut self.allow_persona_api,
                            "Allow personas to use this Local LLM API",
                        ),
                    )
                    .changed()
                {
                    self.user_edited = true;
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "When allowed, permitted personas run inference on this local server and their workspace scripts receive AI_PERSONAS_LOCAL_LLM_URL / OPENAI_BASE_URL. When disabled, local LLM API access is blocked.",
                        )
                        .size(11.0)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                if self.allow_persona_api {
                    ui.add_space(6.0);
                    let current_allowed = self.allowed_personas_vec();
                    let all_selected =
                        current_allowed.is_empty() || current_allowed.iter().any(|id| id == "*");

                    let mut clicked_all = false;
                    let mut toggled_persona: Option<String> = None;

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                        if toggle_chip(ui, "All personas", all_selected, editable, p.green, p)
                            .on_hover_text("Permit every persona in this workspace to access the Local LLM API.")
                            .clicked()
                        {
                            clicked_all = true;
                        }
                        for (id, label) in &self.known_personas {
                            let active =
                                !all_selected && current_allowed.iter().any(|a| a == id);
                            if toggle_chip(ui, label, active, editable, p.teal, p)
                                .on_hover_text(format!(
                                    "Toggle Local LLM API access for {label} ({id})"
                                ))
                                .clicked()
                            {
                                toggled_persona = Some(id.clone());
                            }
                        }
                        for custom_id in &current_allowed {
                            if custom_id == "*"
                                || self.known_personas.iter().any(|(id, _)| id == custom_id)
                            {
                                continue;
                            }
                            if toggle_chip(
                                ui,
                                &format!("{custom_id} ×"),
                                true,
                                editable,
                                p.teal,
                                p,
                            )
                            .on_hover_text(format!("Remove '{custom_id}' from allowlist"))
                            .clicked()
                            {
                                toggled_persona = Some(custom_id.clone());
                            }
                        }
                    });

                    if clicked_all {
                        self.allowed_personas_csv.clear();
                        self.user_edited = true;
                    } else if let Some(pid) = toggled_persona {
                        self.toggle_allowed_persona(&pid);
                    }

                    ui.add_space(5.0);
                    let allowlist_w = (ui.available_width() - 16.0).clamp(140.0, 280.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        ui.label(
                            RichText::new("Allowed persona IDs (optional, blank = all):")
                                .size(11.0)
                                .color(p.muted),
                        );
                        let csv_resp = ui.add_enabled(
                            editable,
                            egui::TextEdit::singleline(&mut self.allowed_personas_csv)
                                .hint_text("e.g. solis, veritas (blank = all)")
                                .desired_width(allowlist_w),
                        );
                        if csv_resp.changed() {
                            self.user_edited = true;
                        }
                        if csv_resp.lost_focus() {
                            self.allowed_personas_csv = self.allowed_personas_vec().join(", ");
                        }
                    });
                }
            });

        // 7. Advanced Local Endpoint Override (custom port / Ollama / LM Studio / vLLM)
        ui.add_space(5.0);
        ui.collapsing(
            "Advanced local endpoint (custom port / Ollama / LM Studio / vLLM)",
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                    ui.label(RichText::new("Presets:").size(11.0).color(p.muted));
                    for (label, url) in [
                        ("Managed (:18080)", "http://127.0.0.1:18080/v1"),
                        ("Ollama (:11434)", "http://127.0.0.1:11434/v1"),
                        ("LM Studio (:1234)", "http://127.0.0.1:1234/v1"),
                        ("vLLM (:8000)", "http://127.0.0.1:8000/v1"),
                    ] {
                        let active = self.endpoint_base.trim().eq_ignore_ascii_case(url);
                        if toggle_chip(ui, label, active, editable && !self.busy_pulling, p.teal, p)
                            .clicked()
                        {
                            self.endpoint_base = url.to_owned();
                            self.on_endpoint_edited();
                            self.trigger_probe(ctx);
                            changed = true;
                        }
                    }
                });

                ui.add_space(5.0);
                let url_w = (ui.available_width() - 150.0).clamp(140.0, 280.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    ui.label(RichText::new("Loopback base URL").size(11.5).color(p.muted));
                    let url_resp = ui.add_enabled(
                        editable && !self.busy_pulling,
                        egui::TextEdit::singleline(&mut self.endpoint_base)
                            .hint_text("http://127.0.0.1:18080/v1")
                            .desired_width(url_w),
                    );
                    if url_resp.changed() {
                        self.on_endpoint_edited();
                        changed = true;
                    }
                    let enter =
                        url_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if enter
                        || ui
                            .add_enabled(
                                editable && !self.busy_pulling,
                                egui::Button::new("Probe")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        self.trigger_probe(ctx);
                    }
                });

                if let Err(err) =
                    local_llm::normalize_loopback_endpoint_base(&self.endpoint_base)
                {
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err).size(11.0).color(p.ink(p.coral)),
                        )
                        .wrap(),
                    );
                }

                // When targeting a non-managed endpoint that isn't live yet, still let users enter a model ID.
                let ext_card_visible = self
                    .server_status
                    .as_ref()
                    .is_some_and(|st| st.healthy && !st.managed);
                if !ext_card_visible && self.is_non_managed_endpoint() {
                    ui.add_space(5.0);
                    let model_w = (ui.available_width() - 140.0).clamp(140.0, 280.0);
                    let mut ext_model = if self.selected_hf_repo.is_none() {
                        self.selected_model_id.clone()
                    } else {
                        String::new()
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        ui.label(RichText::new("External model ID").size(11.5).color(p.muted));
                        if ui
                            .add_enabled(
                                editable,
                                egui::TextEdit::singleline(&mut ext_model)
                                    .hint_text("e.g. qwen3:8b or llama3.2:latest")
                                    .desired_width(model_w),
                            )
                            .changed()
                        {
                            self.select_external_model_from_user(ext_model);
                            changed = true;
                        }
                    });
                }

                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Must remain on loopback (127.0.0.1 or localhost). Existing llama-server, Ollama, LM Studio, or vLLM endpoints on localhost also work here.",
                        )
                        .size(10.5)
                        .color(p.muted),
                    )
                    .wrap(),
                );
            },
        );

        changed
    }
}

fn normalize_personas_slice(list: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let clean = entry.trim().to_ascii_lowercase();
        if !clean.is_empty() && seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    out
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn strip_hf_prefix(raw: &str) -> &str {
    let mut s = raw.trim();
    for prefix in [
        "https://huggingface.co/",
        "http://huggingface.co/",
        "huggingface.co/",
        "hf/",
    ] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(s, prefix) {
            s = rest;
        }
    }
    if let Some((head, _)) = s.split_once(['?', '#']) {
        s = head;
    }
    for marker in ["/tree/", "/blob/", "/resolve/"] {
        if let Some(idx) = s.to_ascii_lowercase().find(marker) {
            s = &s[..idx];
        }
    }
    s.trim_matches('/')
}

fn search_tokens(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in query.split_whitespace() {
        let cleaned = strip_hf_prefix(raw).to_ascii_lowercase();
        if !cleaned.is_empty() {
            tokens.push(cleaned);
        }
    }
    tokens
}

fn model_matches_tokens(spec: &LocalModelSpec, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return true;
    }
    let display = spec.display_name.to_ascii_lowercase();
    let model_id = spec.model_id.to_ascii_lowercase();
    let hf_repo = spec.hf_repo.to_ascii_lowercase();
    let hf_file = spec.hf_file.to_ascii_lowercase();
    let quant = spec.quant.to_ascii_lowercase();
    let notes = spec.notes.to_ascii_lowercase();

    tokens.iter().all(|tok| {
        display.contains(tok)
            || model_id.contains(tok)
            || hf_repo.contains(tok)
            || hf_file.contains(tok)
            || quant.contains(tok)
            || notes.contains(tok)
    })
}

fn short_profile_label(profile: &str) -> String {
    let trimmed = profile.trim();
    const MAX_CHARS: usize = 46;
    if trimmed.chars().count() <= MAX_CHARS {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(MAX_CHARS - 1).collect();
        out.push('…');
        out
    }
}

fn provenance_inline(m: &RankedLocalModel) -> String {
    if m.measured_decode_tok_s.is_some() {
        "Measured locally".to_owned()
    } else if !m.estimate.matched_profile.is_empty() {
        format!(
            "community benchmark ({})",
            short_profile_label(&m.estimate.matched_profile)
        )
    } else if !m.estimate.confidence.is_empty() {
        m.estimate.confidence.clone()
    } else {
        String::new()
    }
}

fn benchmark_tooltip(m: &RankedLocalModel) -> String {
    let mut lines = Vec::new();
    if let Some(meas) = m.measured_decode_tok_s {
        lines.push(format!("Measured locally: {meas:.1} tok/s decode"));
        lines.push(format!(
            "Community baseline: ~{:.1} tok/s decode · ~{:.0} tok/s prefill",
            m.estimate.estimated_decode_tok_s, m.estimate.estimated_prefill_tok_s
        ));
    } else {
        lines.push(format!(
            "Estimated throughput: ~{:.1} tok/s decode · ~{:.0} tok/s prefill",
            m.estimate.estimated_decode_tok_s, m.estimate.estimated_prefill_tok_s
        ));
    }
    if !m.estimate.matched_profile.is_empty() {
        lines.push(format!("Matched profile: {}", m.estimate.matched_profile));
    }
    if !m.estimate.benchmark_source.is_empty() {
        lines.push(format!("Source: {}", m.estimate.benchmark_source));
    }
    if !m.estimate.confidence.is_empty() {
        lines.push(format!("Confidence: {}", m.estimate.confidence));
    }
    if !m.spec.notes.trim().is_empty() {
        lines.push(String::new());
        lines.push(m.spec.notes.trim().to_owned());
    }
    lines.join("\n")
}

/// High-contrast, opaque WCAG AA badge pill that never wraps mid-text.
fn pill(
    ui: &mut Ui,
    text: &str,
    tone: Color32,
    dark: bool,
    p: theme::Palette,
) -> egui::Response {
    let fill = p
        .panel
        .lerp_to_gamma(tone, if dark { 0.24 } else { 0.15 });
    let ink = p.ink_on(tone, fill);
    let border = p
        .border
        .lerp_to_gamma(ink, if dark { 0.45 } else { 0.38 });
    let rich = RichText::new(text)
        .monospace()
        .size(10.0)
        .strong()
        .color(ink);
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(4);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let desired = galley.size() + frame.total_margin().sum();
    ui.allocate_ui_with_layout(
        desired,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            frame.show(ui, |ui| {
                ui.add(
                    egui::Label::new(galley)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                );
            });
        },
    )
    .response
}

/// High-contrast opaque 1-click toggle chip (for known personas, served models, and presets).
fn toggle_chip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    enabled: bool,
    tone: Color32,
    p: theme::Palette,
) -> egui::Response {
    let fill = if selected {
        p.panel
            .lerp_to_gamma(tone, if p.dark { 0.28 } else { 0.18 })
    } else {
        p.header
    };
    let ink = if selected {
        p.ink_on(tone, fill)
    } else {
        p.text
    };
    let border = if selected {
        p.border
            .lerp_to_gamma(ink, if p.dark { 0.55 } else { 0.45 })
    } else {
        p.border
    };
    let btn = egui::Button::new(RichText::new(label).size(11.0).strong().color(ink))
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(5)
        .wrap_mode(egui::TextWrapMode::Extend);
    let resp = ui.add_enabled(enabled, btn);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}
