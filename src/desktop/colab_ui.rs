//! Shared Persona Studio UI component for Google Colab CLI provider setup:
//! asynchronous Colab CLI & Google OAuth2/ADC authentication + live Compute Units
//! telemetry, GPU/TPU/CPU hardware & serving-engine selector, live SSH tunnel /
//! kernel-proxy status strip, accelerator-ranked Hugging Face GGUF & TPU/vLLM
//! model picker with live HF Hub search, 4-stage live provisioning stepper,
//! structured Colab error diagnostics, and collapsible advanced runtime settings.
use super::{design, theme};
use ai_personas::{
    colab_cli::{
        self,
        accelerators::{
            self, ColabAccelerator, ColabAuthMode, ColabPresetModel, ColabServingEngine,
        },
        cli_bridge::{
            self, ColabAuthStatus, ColabLoginPrompt, ColabLoginSession, ColabSessionEntry,
            ColabUsageInfo,
        },
        runtime::{
            self, ColabProgress, ColabServerStatus, ColabStartRequest, ColabStopOutcome,
            ManagedColabState,
        },
        WorkspaceColabConfig, DEFAULT_COLAB_CLI_PORT, DEFAULT_COLAB_SESSION_NAME,
    },
    local_llm::{self, ExecutionFit, LocalModelSpec, RankedLocalModel},
};
use eframe::egui::{self, Align, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
};

const MAX_EXTRA_MODELS: usize = 32;
const GCLOUD_ADC_LOGIN_CMD: &str = "gcloud auth application-default login --scopes=openid,https://www.googleapis.com/auth/cloud-platform,https://www.googleapis.com/auth/userinfo.email,https://www.googleapis.com/auth/colaboratory";
const PIP_INSTALL_COLAB_CMD: &str = "pip install google-colab-cli";
const UV_INSTALL_URL: &str = "https://docs.astral.sh/uv/getting-started/installation/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortMode {
    Recommended,
    FastestTokS,
    HighestQuality,
    Smallest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HardwareChoice {
    accelerator: ColabAccelerator,
    high_mem: bool,
    label: &'static str,
}

const HARDWARE_CHOICES: [HardwareChoice; 9] = [
    HardwareChoice {
        accelerator: ColabAccelerator::T4,
        high_mem: false,
        label: "T4 (16G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::L4,
        high_mem: false,
        label: "L4 (24G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::G4,
        high_mem: false,
        label: "G4 (96G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::A100,
        high_mem: false,
        label: "A100 (40G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::A100,
        high_mem: true,
        label: "A100 (80G High-RAM)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::H100,
        high_mem: false,
        label: "H100 (80G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::TpuV5e1,
        high_mem: false,
        label: "TPU v5e-1 (16G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::TpuV6e1,
        high_mem: false,
        label: "TPU v6e-1 (31G)",
    },
    HardwareChoice {
        accelerator: ColabAccelerator::Cpu,
        high_mem: false,
        label: "CPU",
    },
];

enum LoginWorkerCmd {
    SubmitCode(String),
    Cancel,
}

enum WorkerMsg {
    AuthRefreshed {
        seq: u64,
        auth: ColabAuthStatus,
        usage: Option<ColabUsageInfo>,
        sessions: Vec<ColabSessionEntry>,
        detected_binary: Option<PathBuf>,
    },
    Probed {
        seq: u64,
        status: ColabServerStatus,
        live_state: Option<ManagedColabState>,
    },
    CliInstalled(Result<PathBuf, String>),
    LoginPromptReady {
        seq: u64,
        prompt: ColabLoginPrompt,
    },
    LoginPromptFailed {
        seq: u64,
        error: String,
    },
    LoginFinished {
        seq: u64,
        result: Result<ColabAuthStatus, String>,
    },
    SearchFinished(String, Result<Vec<LocalModelSpec>, String>),
    StartProgress(ColabProgress),
    StartFinished(Result<ManagedColabState, String>),
    StopFinished(Result<ColabStopOutcome, String>),
}

pub struct ColabPanel {
    auth_status: Option<ColabAuthStatus>,
    usage_info: Option<ColabUsageInfo>,
    sessions: Vec<ColabSessionEntry>,
    detected_binary: Option<PathBuf>,
    server_status: Option<ColabServerStatus>,
    cached_live_state: Option<ManagedColabState>,

    accelerator: ColabAccelerator,
    high_mem: bool,
    engine: ColabServingEngine,
    auth_mode: ColabAuthMode,
    endpoint_base: String,
    session_name: String,
    colab_binary: String,
    auto_stop_on_exit: bool,

    selected_model_id: String,
    selected_hf_repo: Option<String>,
    selected_hf_file: Option<String>,
    custom_model_input: String,
    hf_token_input: String,
    session_hf_token_set: bool,

    curated_presets: Vec<ColabPresetModel>,
    ranked: Vec<RankedLocalModel>,
    extra_models: Vec<LocalModelSpec>,
    search_query: String,
    last_search_query: String,
    last_search_ids: BTreeSet<String>,
    sort_mode: SortMode,
    runnable_only: bool,

    login_prompt: Option<ColabLoginPrompt>,
    login_code_input: String,
    login_cmd_tx: Option<Sender<LoginWorkerCmd>>,
    busy_login_start: bool,
    busy_login_submit: bool,

    busy_auth: bool,
    busy_installing: bool,
    busy_searching: bool,
    busy_starting: bool,
    busy_stopping: bool,

    progress: Option<ColabProgress>,
    notice: Option<String>,
    error: Option<String>,

    hydrate_started: bool,
    auth_needs_refresh: bool,
    probed_once: bool,
    workspace_cfg_applied: bool,
    user_edited: bool,
    auth_seq: u64,
    probe_seq: u64,
    in_flight_probe: bool,
    pending_probe: bool,
    login_seq: u64,

    cancel: Arc<AtomicBool>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl Drop for ColabPanel {
    fn drop(&mut self) {
        self.cancel_start();
        self.cancel_login();
    }
}

impl ColabPanel {
    /// Zero-subprocess constructor: never blocks startup on CLI or HTTP probes.
    /// Reads local `session.json` (<0.2ms) so Frame 1 immediately displays any live
    /// Colab instance; loopback health, auth, Compute Units, and remote sessions
    /// hydrate asynchronously on the first `poll(ctx)` call.
    pub fn new() -> Self {
        let live_state = runtime::load_live_colab_state();
        let (
            accelerator,
            high_mem,
            engine,
            auth_mode,
            endpoint_base,
            session_name,
            auto_stop_on_exit,
        ) = if let Some(live) = live_state.as_ref() {
            (
                live.accelerator,
                live.high_mem && live.accelerator.supports_high_mem(),
                live.engine,
                live.auth_mode,
                live.endpoint_base.clone(),
                live.colab_session_name.clone(),
                live.auto_stop_on_exit,
            )
        } else {
            (
                ColabAccelerator::default(),
                false,
                ColabServingEngine::Auto,
                ColabAuthMode::OAuth2,
                runtime::default_endpoint_base(DEFAULT_COLAB_CLI_PORT),
                DEFAULT_COLAB_SESSION_NAME.to_owned(),
                true,
            )
        };
        let curated_presets = accelerators::curated_tpu_vllm_models();
        let ranked = accelerators::rank_models_for_colab_with_running(
            accelerator,
            high_mem,
            &[],
            live_state.as_ref().map(|s| s.model_id.as_str()),
        );
        let (tx, rx) = mpsc::channel();
        let mut panel = Self {
            auth_status: None,
            usage_info: None,
            sessions: Vec::new(),
            detected_binary: None,
            server_status: None,
            cached_live_state: live_state.clone(),
            accelerator,
            high_mem,
            engine,
            auth_mode,
            endpoint_base,
            session_name,
            colab_binary: String::new(),
            auto_stop_on_exit,
            selected_model_id: String::new(),
            selected_hf_repo: None,
            selected_hf_file: None,
            custom_model_input: String::new(),
            hf_token_input: String::new(),
            session_hf_token_set: false,
            curated_presets,
            ranked,
            extra_models: Vec::new(),
            search_query: String::new(),
            last_search_query: String::new(),
            last_search_ids: BTreeSet::new(),
            sort_mode: SortMode::Recommended,
            runnable_only: false,
            login_prompt: None,
            login_code_input: String::new(),
            login_cmd_tx: None,
            busy_login_start: false,
            busy_login_submit: false,
            busy_auth: false,
            busy_installing: false,
            busy_searching: false,
            busy_starting: false,
            busy_stopping: false,
            progress: None,
            notice: None,
            error: None,
            hydrate_started: false,
            auth_needs_refresh: false,
            probed_once: false,
            workspace_cfg_applied: false,
            user_edited: false,
            auth_seq: 0,
            probe_seq: 0,
            in_flight_probe: false,
            pending_probe: false,
            login_seq: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
        };
        if let Some(live) = live_state {
            panel.ensure_live_model_in_extra_models(&live);
            panel.rebuild_ranked();
            if !live.model_id.trim().is_empty() {
                panel.select_served_model(live.model_id, false);
            } else {
                panel.pick_default_model_for_accelerator();
            }
        } else {
            panel.pick_default_model_for_accelerator();
        }
        panel
    }

    fn ensure_live_model_in_extra_models(&mut self, live: &ManagedColabState) {
        let repo_trimmed = live.hf_repo.trim();
        if !repo_trimmed.is_empty() && local_llm::validate_hf_repo(repo_trimmed).is_ok() {
            if let Some(hf_file) = live
                .hf_file
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty())
            {
                if !self
                    .extra_models
                    .iter()
                    .any(|e| e.model_id == live.model_id)
                {
                    self.extra_models.push(LocalModelSpec::custom_hf(
                        Some(&live.model_id),
                        repo_trimmed,
                        hf_file,
                        "Currently running managed Colab model",
                    ));
                    self.cap_extra_models();
                }
            }
        }
    }

    pub fn apply_workspace_config(
        &mut self,
        cfg: &WorkspaceColabConfig,
        active_model: Option<&str>,
    ) {
        self.workspace_cfg_applied = true;
        if let Some(live) = runtime::load_live_colab_state() {
            self.cached_live_state = Some(live);
        }
        let endpoint = cfg.endpoint_base.trim();
        self.endpoint_base = if endpoint.is_empty() {
            runtime::default_endpoint_base(DEFAULT_COLAB_CLI_PORT)
        } else {
            endpoint.to_owned()
        };
        self.accelerator = cfg.accelerator;
        self.high_mem = cfg.high_mem && cfg.accelerator.supports_high_mem();
        self.engine = if cfg.engine.supports_accelerator(self.accelerator) {
            cfg.engine
        } else {
            ColabServingEngine::Auto
        };
        self.auth_mode = cfg.auth_mode;
        self.session_name = cfg.effective_session_name().to_owned();
        self.colab_binary = cfg
            .colab_binary
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        self.auto_stop_on_exit = cfg.auto_stop_on_exit;

        let active_trimmed = active_model.map(str::trim).filter(|s| !s.is_empty());
        if let Some(live) = self.cached_live_state.clone() {
            let endpoint_matches = runtime::endpoint_matches_managed(&live, &self.endpoint_base);
            let matches_requested = live.requested_accelerator == Some(cfg.accelerator);
            let matches_model = active_trimmed
                .is_some_and(|m| m.eq_ignore_ascii_case(live.model_id.trim()))
                || cfg
                    .hf_repo
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|r| !r.is_empty() && live.hf_repo.eq_ignore_ascii_case(r));
            if endpoint_matches
                && (matches_requested || matches_model || live.accelerator == cfg.accelerator)
            {
                self.ensure_live_model_in_extra_models(&live);
            }
        }

        self.rebuild_ranked();

        let cfg_repo = cfg
            .hf_repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && local_llm::validate_hf_repo(s).is_ok());
        let cfg_file = cfg
            .hf_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match cfg_repo {
            None => {
                self.selected_hf_repo = None;
                self.selected_hf_file = None;
                self.selected_model_id = active_trimmed.unwrap_or("").to_owned();
                self.custom_model_input = self.selected_model_id.clone();
            }
            Some(repo) => {
                let matched_preset = self
                    .curated_presets
                    .iter()
                    .find(|m| {
                        active_trimmed.is_some_and(|id| m.model_id == id)
                            && m.hf_repo.eq_ignore_ascii_case(repo)
                            && cfg_file == m.hf_file.as_deref()
                    })
                    .or_else(|| {
                        self.curated_presets.iter().find(|m| {
                            m.hf_repo.eq_ignore_ascii_case(repo)
                                && cfg_file == m.hf_file.as_deref()
                        })
                    })
                    .cloned();

                if let Some(preset) = matched_preset {
                    self.selected_model_id = preset.model_id;
                    self.selected_hf_repo = Some(preset.hf_repo);
                    self.selected_hf_file = preset.hf_file;
                    self.custom_model_input.clear();
                } else {
                    let matched_gguf = self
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

                    if let Some(spec) = matched_gguf {
                        self.selected_model_id = spec.model_id;
                        self.selected_hf_repo = Some(spec.hf_repo);
                        self.selected_hf_file = Some(spec.hf_file);
                        self.custom_model_input.clear();
                    } else if let Some(file) = cfg_file {
                        let spec = LocalModelSpec::custom_hf(
                            active_trimmed,
                            repo,
                            file,
                            "Configured Colab Hugging Face GGUF",
                        );
                        self.selected_model_id = spec.model_id.clone();
                        self.selected_hf_repo = Some(repo.to_owned());
                        self.selected_hf_file = Some(file.to_owned());
                        self.custom_model_input.clear();
                        if !self
                            .extra_models
                            .iter()
                            .any(|e| e.model_id == spec.model_id)
                        {
                            self.extra_models.push(spec);
                            self.cap_extra_models();
                            self.rebuild_ranked();
                        }
                    } else {
                        self.selected_hf_repo = Some(repo.to_owned());
                        self.selected_hf_file = None;
                        self.selected_model_id = active_trimmed.unwrap_or(repo).to_owned();
                        self.custom_model_input = self.selected_model_id.clone();
                    }
                }
            }
        }

        self.server_status = None;
        self.probed_once = false;
        self.probe_seq = self.probe_seq.wrapping_add(1);
        if self.hydrate_started {
            self.auth_needs_refresh = true;
            self.auth_seq = self.auth_seq.wrapping_add(1);
        }
    }

    fn managed_state_matches_target(
        &self,
        ms: &ManagedColabState,
        hf_repo: Option<&str>,
        hf_file: Option<&str>,
    ) -> bool {
        let desired_high_mem = self.high_mem && self.accelerator.supports_high_mem();
        let desired_session = self.session_name().unwrap_or(DEFAULT_COLAB_SESSION_NAME);
        ms.accelerator == self.accelerator
            && ms.high_mem == desired_high_mem
            && (self.engine == ColabServingEngine::Auto || ms.engine == self.engine)
            && ms.auth_mode == self.auth_mode
            && ms.colab_session_name == desired_session
            && hf_repo.is_none_or(|r| ms.hf_repo.eq_ignore_ascii_case(r))
            && hf_file.is_none_or(|f| {
                ms.hf_file
                    .as_deref()
                    .is_some_and(|sf| sf.eq_ignore_ascii_case(f))
            })
    }

    pub fn is_selected_running(&self) -> bool {
        let selected = self.selected_model_id.trim();
        if selected.is_empty() {
            return false;
        }
        self.server_status.as_ref().is_some_and(|st| {
            let is_ollama = self.engine == ColabServingEngine::Ollama
                || st
                    .managed_state
                    .as_ref()
                    .is_some_and(|ms| ms.engine == ColabServingEngine::Ollama);
            let model_matches = st.healthy
                && (st
                    .active_model
                    .as_deref()
                    .is_some_and(|m| model_id_matches_served(m, selected, is_ollama))
                    || st
                        .served_models
                        .iter()
                        .any(|m| model_id_matches_served(m, selected, is_ollama)));
            if !model_matches {
                return false;
            }
            if st.managed {
                if let Some(ms) = st.managed_state.as_ref() {
                    return self.managed_state_matches_target(ms, self.hf_repo(), self.hf_file());
                }
            }
            true
        })
    }

    pub fn is_busy(&self) -> bool {
        self.busy_starting
            || self.busy_stopping
            || self.busy_installing
            || self.busy_login_start
            || self.busy_login_submit
            || self.busy_searching
    }

    pub fn is_starting(&self) -> bool {
        self.busy_starting
    }

    pub fn is_stopping(&self) -> bool {
        self.busy_stopping
    }

    pub fn is_user_edited(&self) -> bool {
        self.user_edited
    }

    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    /// Short title describing any user action currently required by the Google Colab
    /// provider (error recovery, missing CLI, sign-in, locked keyring, missing OAuth scopes,
    /// unsupported FP8 on T4/CPU, gated HF model without HF_TOKEN, or oversized model).
    pub fn action_required_summary(&self) -> Option<String> {
        if self.is_selected_running() && self.error.is_none() {
            return None;
        }
        if let Some(err) = self.error.as_deref() {
            return Some(diagnose_colab_error(err).0.to_owned());
        }
        match &self.auth_status {
            Some(ColabAuthStatus::CliMissing { .. }) => {
                Some("Install Google Colab CLI".to_owned())
            }
            Some(ColabAuthStatus::SignedOut {
                auth_mode: ColabAuthMode::Adc,
                ..
            }) => Some("Run gcloud ADC login for Google Colab".to_owned()),
            Some(ColabAuthStatus::SignedOut { .. }) => {
                Some("Sign in to Google Colab".to_owned())
            }
            Some(ColabAuthStatus::ScopeIncomplete { .. }) => {
                Some("Re-authorize Google Colab scopes".to_owned())
            }
            Some(ColabAuthStatus::Error { detail, .. }) => {
                Some(diagnose_colab_error(detail).0.to_owned())
            }
            Some(ColabAuthStatus::SignedIn { .. })
                if !self.is_selected_running() && !self.busy_starting =>
            {
                if self.selected_model_is_unsupported_fp8() {
                    let accel_name = if self.accelerator.is_cpu() {
                        "CPU"
                    } else {
                        "T4"
                    };
                    Some(format!(
                        "FP8 model is unsupported on {accel_name} — pick BF16/GGUF or L4/TPU"
                    ))
                } else if self.selected_model_needs_hf_token() {
                    Some("HF_TOKEN & license acceptance required for selected model".to_owned())
                } else if self.selected_model_exceeds_memory() {
                    Some("Selected model exceeds accelerator memory — pick smaller model".to_owned())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn has_action_required(&self) -> bool {
        self.action_required_summary().is_some()
    }

    pub fn is_signed_in(&self) -> bool {
        self.auth_status
            .as_ref()
            .is_some_and(ColabAuthStatus::is_signed_in)
    }

    pub fn auth_probed(&self) -> bool {
        self.auth_status.is_some()
    }

    /// True while initial hydration or an auth / loopback-bridge probe is still
    /// in-flight (or queued to run), preventing premature Start clicks before
    /// auth and active session discovery resolve.
    pub fn is_probing(&self) -> bool {
        !self.hydrate_started
            || self.busy_auth
            || self.auth_needs_refresh
            || self.auth_status.is_none()
            || self.in_flight_probe
            || self.pending_probe
            || !self.probed_once
    }

    fn active_managed_state(&self) -> Option<&ManagedColabState> {
        self.server_status
            .as_ref()
            .filter(|st| st.healthy)
            .and_then(|st| st.managed_state.as_ref())
            .or(self.cached_live_state.as_ref())
    }

    pub fn running_instance_label(&self) -> Option<String> {
        self.active_managed_state()
            .or(self.cached_live_state.as_ref())
            .map(|ms| ms.accelerator.short_label(ms.high_mem).to_owned())
    }

    pub fn is_live_bridge_ready(&self) -> bool {
        self.server_status.as_ref().is_some_and(|s| s.healthy)
            || self.cached_live_state.is_some()
    }

    fn running_model_matches_selection(&self, ms: &ManagedColabState) -> bool {
        let selected = self.selected_model_id.trim();
        if selected.is_empty() {
            return false;
        }
        let is_ollama =
            self.engine == ColabServingEngine::Ollama || ms.engine == ColabServingEngine::Ollama;
        let model_id_ok = model_id_matches_served(&ms.model_id, selected, is_ollama)
            || self.server_status.as_ref().is_some_and(|st| {
                st.active_model
                    .as_deref()
                    .is_some_and(|m| model_id_matches_served(m, selected, is_ollama))
                    || st
                        .served_models
                        .iter()
                        .any(|m| model_id_matches_served(m, selected, is_ollama))
            });
        let hf_ok = self
            .hf_repo()
            .is_none_or(|r| ms.hf_repo.eq_ignore_ascii_case(r))
            && self.hf_file().is_none_or(|f| {
                ms.hf_file
                    .as_deref()
                    .is_some_and(|sf| sf.eq_ignore_ascii_case(f))
            });
        model_id_ok && hf_ok
    }

    fn running_selector_differs_strict(&self) -> bool {
        if let Some(ms) = self.active_managed_state() {
            let desired_high_mem = self.high_mem && self.accelerator.supports_high_mem();
            let hw_same = ms.accelerator == self.accelerator && ms.high_mem == desired_high_mem;
            return !hw_same || !self.running_model_matches_selection(ms);
        }
        if let Some(st) = self.server_status.as_ref().filter(|s| s.healthy) {
            let selected = self.selected_model_id.trim();
            if selected.is_empty() {
                return true;
            }
            let is_ollama = self.engine == ColabServingEngine::Ollama;
            let model_same = st
                .active_model
                .as_deref()
                .is_some_and(|m| model_id_matches_served(m, selected, is_ollama))
                || st
                    .served_models
                    .iter()
                    .any(|m| model_id_matches_served(m, selected, is_ollama));
            return !model_same;
        }
        false
    }

    pub fn running_differs_from_selection(&self) -> bool {
        if !self.is_live_bridge_ready() {
            return false;
        }
        if let Some(ms) = self.active_managed_state() {
            let desired_high_mem = self.high_mem && self.accelerator.supports_high_mem();
            let hw_direct_match =
                ms.accelerator == self.accelerator && ms.high_mem == desired_high_mem;
            let hw_fallback_match = ms.requested_accelerator == Some(self.accelerator)
                && ms.requested_high_mem.unwrap_or(false) == desired_high_mem;
            let hw_matches = hw_direct_match || hw_fallback_match;
            return !hw_matches || !self.running_model_matches_selection(ms);
        }
        self.running_selector_differs_strict()
    }

    fn apply_running_instance_to_selection(&mut self) -> bool {
        if let Some(ms) = self.active_managed_state().cloned() {
            self.accelerator = ms.accelerator;
            self.high_mem = ms.high_mem && ms.accelerator.supports_high_mem();
            self.engine = ms.engine;
            self.auth_mode = ms.auth_mode;
            self.endpoint_base = ms.endpoint_base.clone();
            self.session_name = ms.colab_session_name.clone();
            self.auto_stop_on_exit = ms.auto_stop_on_exit;
            self.ensure_live_model_in_extra_models(&ms);
            self.rebuild_ranked();
            if !ms.model_id.trim().is_empty() {
                self.select_served_model(ms.model_id, true);
            } else {
                self.user_edited = true;
            }
            return true;
        }
        if let Some(active_model) = self
            .server_status
            .as_ref()
            .filter(|st| st.healthy)
            .and_then(|st| {
                st.active_model
                    .as_deref()
                    .or_else(|| st.served_models.first().map(String::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
        {
            self.select_served_model(active_model, true);
            return true;
        }
        false
    }

    fn selected_model_is_gguf(&self) -> bool {
        self.selected_hf_file
            .as_deref()
            .is_some_and(|f| f.trim().to_ascii_lowercase().ends_with(".gguf"))
            || self
                .selected_model_id
                .to_ascii_lowercase()
                .contains("gguf")
    }

    /// Resolve the live hourly Compute Unit burn rate `(cu_per_hour, is_live)` for the
    /// currently active Colab runtime (or probed account usage), matching `ColabUsageSummary`.
    pub fn active_cu_rate(&self) -> Option<(f64, bool)> {
        if let Some(usage) = self.usage_info.as_ref() {
            if usage.consumption_rate_hourly.is_finite() && usage.consumption_rate_hourly > 0.0 {
                return Some((usage.consumption_rate_hourly, true));
            }
        }
        if let Some(ms) = self.active_managed_state() {
            if let Some(rate) = ms.cu_rate_hourly.filter(|r| r.is_finite() && *r > 0.0) {
                return Some((rate, ms.cu_rate_is_live));
            }
            let ref_rate = ms.accelerator.ref_cu_per_hour(ms.high_mem);
            if ref_rate.is_finite() && ref_rate > 0.0 {
                return Some((ref_rate, false));
            }
        }
        None
    }

    /// Resolve the hourly Compute Unit rate `(cu_per_hour, is_live)` for the currently
    /// selected accelerator configuration.
    pub fn selected_cu_rate(&self) -> (f64, bool) {
        self.effective_cu_rate_per_hour(self.accelerator, self.high_mem)
    }

    /// Summarize any active accelerator fallback or runtime fallback note on the live
    /// Colab session so dialogs can surface the assigned accelerator cleanly.
    pub fn active_fallback_summary(&self) -> Option<String> {
        let ms = self.active_managed_state()?;
        let active_hw = ms.accelerator.short_label(ms.high_mem);
        let requested_hw = ms
            .requested_accelerator
            .filter(|&ra| ra != ms.accelerator || ms.requested_high_mem.unwrap_or(false) != ms.high_mem)
            .map(|ra| ra.short_label(ms.requested_high_mem.unwrap_or(false)));
        let note = ms
            .fallback_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (requested_hw, note) {
            (Some(req), Some(n)) => Some(format!("Active {active_hw} (fell back from {req}): {n}")),
            (Some(req), None) => Some(format!("Active {active_hw} (fell back from {req})")),
            (None, Some(n)) => Some(format!("Active {active_hw}: {n}")),
            (None, None) => None,
        }
    }

    /// Resolve the effective hourly Compute Unit burn rate `(cu_per_hour, is_live)`
    /// for `(accelerator, high_mem)`, preferring the live observed burn rate for an
    /// active matching Colab session over the static reference rate.
    fn effective_cu_rate_per_hour(
        &self,
        accelerator: ColabAccelerator,
        high_mem: bool,
    ) -> (f64, bool) {
        let eff_high_mem = high_mem && accelerator.supports_high_mem();
        let active_ms = self.active_managed_state();
        let ms_matches = active_ms
            .is_some_and(|ms| ms.accelerator == accelerator && ms.high_mem == eff_high_mem);
        let single_session_matches = self.sessions.len() == 1
            && parse_session_accelerator(&self.sessions[0])
                .is_some_and(|(a, hm)| a == accelerator && hm == eff_high_mem);

        if ms_matches || single_session_matches {
            if let Some(usage) = self.usage_info.as_ref() {
                if usage.active_assignments <= 1
                    && usage.consumption_rate_hourly.is_finite()
                    && usage.consumption_rate_hourly > 0.0
                {
                    return (usage.consumption_rate_hourly, true);
                }
            }
            if let Some(ms) = active_ms.filter(|_| ms_matches) {
                if ms.cu_rate_is_live {
                    if let Some(rate) = ms.cu_rate_hourly.filter(|r| r.is_finite() && *r > 0.0) {
                        return (rate, true);
                    }
                }
            }
        }
        (accelerator.ref_cu_per_hour(eff_high_mem), false)
    }

    fn observed_vram_gb_for(
        &self,
        accelerator: ColabAccelerator,
        high_mem: bool,
    ) -> Option<f64> {
        let eff_high_mem = high_mem && accelerator.supports_high_mem();
        self.active_managed_state()
            .filter(|ms| ms.accelerator == accelerator && ms.high_mem == eff_high_mem)
            .and_then(|ms| ms.remote_vram_gb)
            .filter(|v| v.is_finite() && *v > 0.5)
    }

    pub fn cli_missing(&self) -> bool {
        matches!(self.auth_status, Some(ColabAuthStatus::CliMissing { .. }))
    }

    pub fn selected_model_id(&self) -> &str {
        self.selected_model_id.trim()
    }

    pub fn endpoint_base(&self) -> &str {
        self.endpoint_base.trim()
    }

    pub fn accelerator(&self) -> ColabAccelerator {
        self.accelerator
    }

    pub fn high_mem(&self) -> bool {
        self.high_mem
    }

    pub fn engine(&self) -> ColabServingEngine {
        self.engine
    }

    pub fn auth_mode(&self) -> ColabAuthMode {
        self.auth_mode
    }

    pub fn session_name(&self) -> Option<&str> {
        let s = self.session_name.trim();
        (!s.is_empty()).then_some(s)
    }

    pub fn colab_binary(&self) -> Option<&str> {
        let s = self.colab_binary.trim();
        (!s.is_empty()).then_some(s)
    }

    pub fn colab_binary_raw(&self) -> &str {
        self.colab_binary.as_str()
    }

    pub fn hf_repo(&self) -> Option<&str> {
        self.selected_hf_repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn hf_file(&self) -> Option<&str> {
        self.selected_hf_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn auto_stop_on_exit(&self) -> bool {
        self.auto_stop_on_exit
    }

    pub fn set_selected_model_fallback(&mut self, model_id: &str) {
        let trimmed = model_id.trim();
        if !trimmed.is_empty() {
            self.selected_model_id = trimmed.to_owned();
            self.selected_hf_repo = None;
            self.selected_hf_file = None;
            self.custom_model_input = trimmed.to_owned();
        }
    }

    pub fn reset_probe(&mut self) {
        self.server_status = None;
        self.probed_once = false;
        self.probe_seq = self.probe_seq.wrapping_add(1);
    }

    pub fn selectable_models(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut push = |id: &str| {
            let trimmed = id.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                out.push(trimmed.to_owned());
            }
        };

        if let Some(st) = self.server_status.as_ref().filter(|s| s.healthy) {
            if let Some(active) = st.active_model.as_deref() {
                push(active);
            }
            for served in &st.served_models {
                push(served);
            }
        }
        push(&self.selected_model_id);
        for preset in self.compatible_presets() {
            push(&preset.model_id);
        }
        for m in &self.ranked {
            if m.estimate.fit.runnable() {
                push(&m.spec.model_id);
            }
        }
        for m in &self.ranked {
            if !m.estimate.fit.runnable() {
                push(&m.spec.model_id);
            }
        }
        out
    }

    fn compatible_presets(&self) -> Vec<&ColabPresetModel> {
        self.curated_presets
            .iter()
            .filter(|p| accelerators::preset_compatible_with_accelerator(p, self.accelerator))
            .collect()
    }

    fn resolved_engine(&self) -> ColabServingEngine {
        let has_gguf = self.selected_hf_file.is_some()
            || accelerators::looks_like_gguf_selector(&self.selected_model_id)
            || self
                .hf_repo()
                .is_some_and(accelerators::looks_like_gguf_selector);
        self.engine
            .resolve(self.accelerator, has_gguf, &self.selected_model_id)
    }

    fn selected_preset(&self) -> Option<&ColabPresetModel> {
        let sel = self.selected_model_id.trim();
        if sel.is_empty() {
            return None;
        }
        self.curated_presets.iter().find(|p| p.model_id == sel)
    }

    fn selected_model_quant(&self) -> Option<&str> {
        let sel = self.selected_model_id.trim();
        if let Some(p) = self.curated_presets.iter().find(|p| p.model_id == sel) {
            return Some(p.quant.as_str());
        }
        if let Some(m) = self.ranked.iter().find(|m| m.spec.model_id == sel) {
            return Some(m.spec.quant.as_str());
        }
        None
    }

    fn selected_model_is_unsupported_fp8(&self) -> bool {
        if self.accelerator.supports_fp8() {
            return false;
        }
        let sel = self.selected_model_id.trim();
        if sel.is_empty() {
            return false;
        }
        let quant = self.selected_model_quant();
        accelerators::model_looks_fp8(sel, quant)
            || self
                .hf_repo()
                .is_some_and(|r| accelerators::model_looks_fp8(r, quant))
    }

    fn selected_model_is_likely_gated(&self) -> bool {
        let sel = self.selected_model_id.trim();
        if sel.is_empty() {
            return false;
        }
        let notes = self.selected_preset().map(|p| p.notes.as_str()).or_else(|| {
            self.ranked
                .iter()
                .find(|m| m.spec.model_id == sel)
                .map(|m| m.spec.notes.as_str())
        });
        accelerators::model_looks_likely_gated(sel, notes)
            || self
                .hf_repo()
                .is_some_and(|r| accelerators::model_looks_likely_gated(r, notes))
    }

    fn selected_model_needs_hf_token(&self) -> bool {
        self.selected_model_is_likely_gated() && !runtime::has_effective_hf_token()
    }

    fn selected_memory_budget(&self) -> (&'static str, f64) {
        let resolved = self.resolved_engine();
        if self.accelerator.is_cpu() {
            let usable_ram = (self.accelerator.system_ram_gb(self.high_mem) - 1.8).max(4.0);
            ("Usable Host RAM", usable_ram)
        } else if self.accelerator.is_tpu() && resolved == ColabServingEngine::LlamaServer {
            let usable_ram = (self.accelerator.system_ram_gb(self.high_mem) - 1.8).max(4.0);
            ("Usable Host RAM", usable_ram)
        } else if self.accelerator.is_tpu() {
            ("TPU HBM", self.accelerator.accelerator_memory_gb(self.high_mem))
        } else {
            let sel = self.selected_model_id.trim();
            if !sel.is_empty()
                && self.ranked.iter().any(|m| {
                    m.spec.model_id == sel && m.estimate.fit == ExecutionFit::GpuPartial
                })
            {
                let usable_ram = (self.accelerator.system_ram_gb(self.high_mem) - 1.8).max(4.0);
                (
                    "GPU VRAM + RAM",
                    self.accelerator.accelerator_memory_gb(self.high_mem) + usable_ram,
                )
            } else {
                ("GPU VRAM", self.accelerator.accelerator_memory_gb(self.high_mem))
            }
        }
    }

    fn selected_model_exceeds_memory(&self) -> bool {
        let sel = self.selected_model_id.trim();
        if !sel.is_empty() {
            if let Some(m) = self.ranked.iter().find(|m| m.spec.model_id == sel) {
                return !m.estimate.fit.runnable();
            }
        }
        let req_gb = self.selected_required_memory_gb();
        if req_gb <= 0.0 {
            return false;
        }
        if self.accelerator.is_cpu() {
            let usable_ram = (self.accelerator.system_ram_gb(self.high_mem) - 1.8).max(4.0);
            return req_gb > usable_ram;
        }
        let (_, mem_cap) = self.selected_memory_budget();
        mem_cap > 0.5 && req_gb > mem_cap + 0.5
    }

    fn is_known_catalog_model(&self, model_id: &str) -> bool {
        let trimmed = model_id.trim();
        !trimmed.is_empty()
            && (self.curated_presets.iter().any(|p| p.model_id == trimmed)
                || self.ranked.iter().any(|m| m.spec.model_id == trimmed))
    }

    fn apply_hf_token_action(&mut self, action: HfTokenAction) -> bool {
        match action {
            HfTokenAction::None => false,
            HfTokenAction::Apply(tok) => {
                if tok.is_empty() {
                    return false;
                }
                runtime::set_session_hf_token(Some(tok));
                self.session_hf_token_set = true;
                self.hf_token_input.clear();
                self.notice = Some(
                    "Applied HF_TOKEN for this Studio session (stored in memory only).".into(),
                );
                true
            }
            HfTokenAction::Clear => {
                runtime::set_session_hf_token(None);
                self.session_hf_token_set = false;
                self.hf_token_input.clear();
                self.notice = Some(if runtime::has_effective_hf_token() {
                    "Cleared session HF_TOKEN (environment HF_TOKEN remains active).".into()
                } else {
                    "Cleared session HF_TOKEN.".into()
                });
                true
            }
        }
    }

    fn rebuild_ranked(&mut self) {
        let eff_high_mem = self.high_mem && self.accelerator.supports_high_mem();
        let running_model_id = self
            .cached_live_state
            .as_ref()
            .filter(|s| s.accelerator == self.accelerator && s.high_mem == eff_high_mem)
            .map(|s| s.model_id.as_str());
        self.ranked = accelerators::rank_models_for_colab_with_running(
            self.accelerator,
            self.high_mem,
            &self.extra_models,
            running_model_id,
        );
    }

    fn pick_default_model_for_accelerator(&mut self) {
        if self.accelerator.is_tpu() {
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                ColabServingEngine::VllmTpu,
            ) {
                self.selected_model_id = preset.model_id;
                self.selected_hf_repo = Some(preset.hf_repo);
                self.selected_hf_file = preset.hf_file;
                self.custom_model_input.clear();
                return;
            }
        } else if self.accelerator.is_gpu() && self.engine == ColabServingEngine::Vllm {
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                ColabServingEngine::Vllm,
            ) {
                self.selected_model_id = preset.model_id;
                self.selected_hf_repo = Some(preset.hf_repo);
                self.selected_hf_file = preset.hf_file;
                self.custom_model_input.clear();
                return;
            }
        }
        let pick = self
            .ranked
            .iter()
            .find(|m| m.is_suggested_best)
            .or_else(|| self.ranked.iter().find(|m| m.estimate.fit.runnable()))
            .or_else(|| self.ranked.first())
            .map(|m| m.spec.clone());
        if let Some(spec) = pick {
            self.selected_model_id = spec.model_id;
            self.selected_hf_repo = Some(spec.hf_repo);
            self.selected_hf_file = Some(spec.hf_file);
            self.custom_model_input.clear();
        }
    }

    fn pick_open_model_for_accelerator(&mut self) {
        let resolved = self.resolved_engine();
        let prefer_preset = matches!(
            resolved,
            ColabServingEngine::Vllm | ColabServingEngine::VllmTpu
        ) || (self.accelerator.is_tpu()
            && self.engine != ColabServingEngine::LlamaServer);
        if prefer_preset {
            let preset_engine = if self.engine == ColabServingEngine::Auto {
                ColabServingEngine::Auto
            } else {
                resolved
            };
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                preset_engine,
            ) {
                self.select_preset(&preset, true);
                return;
            }
        }
        if let Some(spec) = self
            .ranked
            .iter()
            .filter(|m| {
                m.estimate.fit.runnable()
                    && !accelerators::model_looks_likely_gated(
                        &m.spec.model_id,
                        Some(&m.spec.notes),
                    )
                    && !accelerators::model_looks_likely_gated(
                        &m.spec.hf_repo,
                        Some(&m.spec.notes),
                    )
            })
            .find(|m| m.is_suggested_best)
            .or_else(|| {
                self.ranked.iter().find(|m| {
                    m.estimate.fit.runnable()
                        && !accelerators::model_looks_likely_gated(
                            &m.spec.model_id,
                            Some(&m.spec.notes),
                        )
                        && !accelerators::model_looks_likely_gated(
                            &m.spec.hf_repo,
                            Some(&m.spec.notes),
                        )
                })
            })
            .map(|m| m.spec.clone())
        {
            self.select_gguf_spec(&spec, true);
            return;
        }
        self.pick_default_model_for_accelerator();
        self.user_edited = true;
    }

    fn pick_fitting_model_for_accelerator(&mut self) {
        let resolved = self.resolved_engine();
        let use_preset = matches!(
            resolved,
            ColabServingEngine::Vllm | ColabServingEngine::VllmTpu
        ) || (self.accelerator.is_tpu()
            && self.engine != ColabServingEngine::LlamaServer);
        if use_preset {
            let preset_engine = if self.engine == ColabServingEngine::Auto {
                ColabServingEngine::Auto
            } else {
                resolved
            };
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                preset_engine,
            ) {
                self.select_preset(&preset, true);
                return;
            }
            if self.accelerator.is_tpu() {
                let mem = self.accelerator.accelerator_memory_gb(self.high_mem);
                if let Some(preset) = self
                    .curated_presets
                    .iter()
                    .filter(|pr| {
                        accelerators::preset_compatible_with_accelerator(pr, self.accelerator)
                            && pr.min_memory_gb <= mem + 0.5
                    })
                    .min_by(|a, b| a.min_memory_gb.total_cmp(&b.min_memory_gb))
                    .cloned()
                {
                    self.select_preset(&preset, true);
                    return;
                }
            }
        }
        if let Some(spec) = self
            .ranked
            .iter()
            .find(|m| m.is_suggested_best && m.estimate.fit.runnable())
            .or_else(|| self.ranked.iter().find(|m| m.estimate.fit.runnable()))
            .map(|m| m.spec.clone())
        {
            self.select_gguf_spec(&spec, true);
        } else {
            self.pick_default_model_for_accelerator();
            self.user_edited = true;
        }
    }

    fn pick_smaller_runnable_model(&mut self) {
        self.runnable_only = true;
        self.sort_mode = SortMode::Smallest;
        let current_sel = self.selected_model_id.trim().to_owned();
        let current_req = self.selected_required_memory_gb();
        let on_tpu_vllm =
            self.accelerator.is_tpu() && self.engine != ColabServingEngine::LlamaServer;

        if on_tpu_vllm {
            let mem = self.accelerator.accelerator_memory_gb(self.high_mem);
            let smaller_tpu = self
                .curated_presets
                .iter()
                .filter(|pr| {
                    accelerators::preset_compatible_with_accelerator(pr, self.accelerator)
                        && pr.min_memory_gb <= mem + 0.5
                        && pr.model_id != current_sel
                        && (current_req <= 0.1 || pr.min_memory_gb < current_req)
                })
                .min_by(|a, b| {
                    let a_gated =
                        accelerators::model_looks_likely_gated(&a.model_id, Some(&a.notes));
                    let b_gated =
                        accelerators::model_looks_likely_gated(&b.model_id, Some(&b.notes));
                    a_gated
                        .cmp(&b_gated)
                        .then_with(|| a.min_memory_gb.total_cmp(&b.min_memory_gb))
                })
                .cloned();
            if let Some(preset) = smaller_tpu {
                self.select_preset(&preset, true);
                return;
            }
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                ColabServingEngine::VllmTpu,
            )
            .filter(|pr| {
                pr.model_id != current_sel
                    && (current_req <= 0.1 || pr.min_memory_gb < current_req)
            }) {
                self.select_preset(&preset, true);
                return;
            }
        }

        if let Some(small) = self
            .ranked
            .iter()
            .filter(|m| {
                m.estimate.fit.runnable()
                    && m.spec.model_id != current_sel
                    && (current_req <= 0.1 || m.estimate.required_memory_gb < current_req)
            })
            .min_by(|a, b| a.spec.size_gb().total_cmp(&b.spec.size_gb()))
            .map(|m| m.spec.clone())
        {
            self.select_gguf_spec(&small, true);
            if on_tpu_vllm {
                self.notice = Some(format!(
                    "Already on the smallest curated TPU preset; switched to smallest runnable GGUF ({}) on TPU host RAM.",
                    small.display_name
                ));
            }
        } else if on_tpu_vllm {
            self.notice = Some(
                "Already on the smallest curated TPU preset. Enter a smaller custom Hugging Face model ID or switch to a larger Colab accelerator."
                    .into(),
            );
        } else {
            self.notice = Some(
                "Already on the smallest runnable model in the catalog. Enter a smaller custom model ID or switch to a larger Colab accelerator."
                    .into(),
            );
        }
    }

    fn select_gguf_spec(&mut self, spec: &LocalModelSpec, from_user: bool) {
        self.selected_model_id = spec.model_id.clone();
        self.selected_hf_repo = Some(spec.hf_repo.clone());
        self.selected_hf_file = Some(spec.hf_file.clone());
        self.custom_model_input.clear();
        if matches!(
            self.engine,
            ColabServingEngine::Vllm | ColabServingEngine::VllmTpu | ColabServingEngine::Ollama
        ) {
            self.engine = ColabServingEngine::Auto;
        }
        if from_user {
            self.user_edited = true;
        }
    }

    fn select_preset(&mut self, preset: &ColabPresetModel, from_user: bool) {
        self.selected_model_id = preset.model_id.clone();
        self.selected_hf_repo = Some(preset.hf_repo.clone());
        self.selected_hf_file = preset.hf_file.clone();
        self.custom_model_input.clear();
        if self.engine != ColabServingEngine::Auto
            && (!self.engine.supports_accelerator(self.accelerator)
                || self.engine == ColabServingEngine::Ollama
                || (self.engine == ColabServingEngine::LlamaServer && preset.hf_file.is_none()))
        {
            self.engine = ColabServingEngine::Auto;
        }
        if from_user {
            self.user_edited = true;
        }
    }

    fn select_served_model(&mut self, model_id: String, from_user: bool) {
        if let Some(live) = self
            .cached_live_state
            .as_ref()
            .filter(|s| s.model_id == model_id)
        {
            let valid_repo = Some(live.hf_repo.trim())
                .filter(|r| !r.is_empty() && local_llm::validate_hf_repo(r).is_ok())
                .map(ToOwned::to_owned);
            self.selected_hf_file = valid_repo.as_ref().and_then(|_| {
                live.hf_file
                    .as_deref()
                    .map(str::trim)
                    .filter(|f| !f.is_empty())
                    .map(ToOwned::to_owned)
            });
            self.selected_hf_repo = valid_repo;
        } else {
            self.selected_hf_repo = None;
            self.selected_hf_file = None;
        }
        self.selected_model_id = model_id;
        if self.is_known_catalog_model(&self.selected_model_id) {
            self.custom_model_input.clear();
        } else {
            self.custom_model_input = self.selected_model_id.clone();
        }
        if from_user {
            self.user_edited = true;
        }
    }

    fn select_custom_model(&mut self, raw: String) {
        self.custom_model_input = raw.clone();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.selected_model_id.clear();
            self.selected_hf_repo = None;
            self.selected_hf_file = None;
            self.user_edited = true;
            return;
        }

        let stripped_url = strip_hf_prefix(trimmed);
        let (repo_candidate, quant_opt) =
            local_llm::catalog::parse_hf_selector_quant(stripped_url);
        let valid_hf_repo = local_llm::validate_hf_repo(repo_candidate).is_ok();

        if valid_hf_repo {
            let repo_clean = repo_candidate.to_owned();
            let selector_is_gguf = accelerators::looks_like_gguf_selector(stripped_url);
            let normalized_id = match quant_opt {
                Some(q) => format!("{repo_clean}:{q}"),
                None if selector_is_gguf && !accelerators::looks_like_gguf_selector(&repo_clean) => {
                    format!("{repo_clean}:GGUF")
                }
                None => repo_clean.clone(),
            };
            let is_gguf = quant_opt.is_some()
                || selector_is_gguf
                || accelerators::looks_like_gguf_selector(&normalized_id)
                || accelerators::looks_like_gguf_selector(&repo_clean);

            self.selected_model_id = normalized_id;
            self.selected_hf_repo = Some(repo_clean);
            self.selected_hf_file = None;

            if is_gguf {
                if matches!(
                    self.engine,
                    ColabServingEngine::Vllm
                        | ColabServingEngine::VllmTpu
                        | ColabServingEngine::Ollama
                ) {
                    self.engine = ColabServingEngine::Auto;
                }
            } else if matches!(
                self.engine,
                ColabServingEngine::LlamaServer | ColabServingEngine::Ollama
            ) || (self.engine != ColabServingEngine::Auto
                && !self.engine.supports_accelerator(self.accelerator))
            {
                self.engine = ColabServingEngine::Auto;
            }
        } else if accelerators::looks_like_ollama_tag(trimmed) {
            let normalized = if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "ollama:")
            {
                let tag = rest.trim();
                if tag.is_empty() {
                    trimmed.to_owned()
                } else {
                    format!("ollama:{tag}")
                }
            } else {
                trimmed.to_owned()
            };
            self.selected_model_id = normalized;
            self.selected_hf_repo = None;
            self.selected_hf_file = None;

            if matches!(
                self.engine,
                ColabServingEngine::LlamaServer
                    | ColabServingEngine::Vllm
                    | ColabServingEngine::VllmTpu
            ) {
                self.engine = ColabServingEngine::Auto;
            }
        } else {
            self.selected_model_id = trimmed.to_owned();
            self.selected_hf_repo = None;
            self.selected_hf_file = None;
            if accelerators::looks_like_gguf_selector(trimmed)
                && matches!(
                    self.engine,
                    ColabServingEngine::Vllm
                        | ColabServingEngine::VllmTpu
                        | ColabServingEngine::Ollama
                )
            {
                self.engine = ColabServingEngine::Auto;
            }
        }
        self.user_edited = true;
    }

    fn on_accelerator_changed(&mut self, accel: ColabAccelerator, high_mem: bool) {
        self.accelerator = accel;
        self.high_mem = high_mem && accel.supports_high_mem();
        if !self.engine.supports_accelerator(self.accelerator) {
            self.engine = ColabServingEngine::Auto;
        }
        self.user_edited = true;
        self.rebuild_ranked();
        let has_custom_input = !self.custom_model_input.trim().is_empty();
        if self.accelerator.is_tpu() {
            let mem = self.accelerator.accelerator_memory_gb(self.high_mem);
            let current_ok = if self.engine == ColabServingEngine::LlamaServer {
                self.selected_hf_file.is_some() || has_custom_input
            } else {
                self.curated_presets.iter().any(|p| {
                    accelerators::preset_compatible_with_accelerator(p, self.accelerator)
                        && p.min_memory_gb <= mem + 0.5
                        && p.model_id == self.selected_model_id
                }) || has_custom_input
            };
            if !current_ok {
                if self.engine == ColabServingEngine::LlamaServer {
                    if let Some(spec) = self
                        .ranked
                        .iter()
                        .find(|m| m.is_suggested_best)
                        .or_else(|| self.ranked.iter().find(|m| m.estimate.fit.runnable()))
                        .or_else(|| self.ranked.first())
                        .map(|m| m.spec.clone())
                    {
                        self.selected_model_id = spec.model_id;
                        self.selected_hf_repo = Some(spec.hf_repo);
                        self.selected_hf_file = Some(spec.hf_file);
                    }
                } else {
                    self.pick_default_model_for_accelerator();
                }
            }
        } else if self.accelerator.is_cpu() {
            let is_curated_preset = self
                .curated_presets
                .iter()
                .any(|p| p.model_id == self.selected_model_id);
            if self.selected_hf_file.is_none() && is_curated_preset && !has_custom_input {
                self.pick_default_model_for_accelerator();
            }
        } else if self.accelerator.is_gpu() {
            let is_unsupported_preset = self.curated_presets.iter().any(|p| {
                !accelerators::preset_compatible_with_accelerator(p, self.accelerator)
                    && p.model_id == self.selected_model_id
            });
            let llama_with_safetensors = self.engine == ColabServingEngine::LlamaServer
                && self.selected_hf_file.is_none()
                && self
                    .curated_presets
                    .iter()
                    .any(|p| p.model_id == self.selected_model_id);
            if (is_unsupported_preset || llama_with_safetensors) && !has_custom_input {
                self.pick_default_model_for_accelerator();
            }
        }
    }

    fn start_background_hydration(&mut self, ctx: &egui::Context) {
        if self.hydrate_started {
            return;
        }
        self.hydrate_started = true;
        self.in_flight_probe = true;
        self.pending_probe = false;
        self.busy_auth = true;
        self.probe_seq = self.probe_seq.wrapping_add(1);
        self.auth_seq = self.auth_seq.wrapping_add(1);
        let seq = self.probe_seq;
        let auth_seq = self.auth_seq;
        let requested_endpoint = self.endpoint_base.clone();
        let keep_endpoint = self.workspace_cfg_applied || self.user_edited;
        let auth_mode = self.auth_mode;
        let bin_override = self.colab_binary().map(str::to_owned);
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            // Phase 1 (<0.3s): fast local session.json + loopback bridge probe
            let live_state = runtime::load_live_colab_state();
            let probe_target = if keep_endpoint {
                requested_endpoint
            } else {
                live_state
                    .as_ref()
                    .map(|s| s.endpoint_base.clone())
                    .unwrap_or(requested_endpoint)
            };
            let status = runtime::probe_colab_server_blocking(&probe_target);
            let final_live = live_state.or_else(|| status.managed_state.clone());
            let effective_auth_mode = final_live
                .as_ref()
                .filter(|_| !keep_endpoint)
                .map(|s| s.auth_mode)
                .unwrap_or(auth_mode);
            let _ = tx.send(WorkerMsg::Probed {
                seq,
                status,
                live_state: final_live,
            });
            ctx.request_repaint();

            // Phase 2: slower Google Colab CLI auth, Compute Units usage & remote sessions
            let detected_binary = cli_bridge::find_colab_binary(bin_override.as_deref());
            let auth = cli_bridge::probe_auth(bin_override.as_deref(), effective_auth_mode);
            let (usage, sessions) = if auth.is_signed_in() {
                let u = cli_bridge::probe_usage(bin_override.as_deref(), effective_auth_mode).ok();
                let cfg_path = colab_cli::sessions_config_path();
                let s = cli_bridge::list_sessions(
                    bin_override.as_deref(),
                    effective_auth_mode,
                    cfg_path.as_deref(),
                )
                .unwrap_or_default();
                (u, s)
            } else {
                (None, Vec::new())
            };
            let _ = tx.send(WorkerMsg::AuthRefreshed {
                seq: auth_seq,
                auth,
                usage,
                sessions,
                detected_binary,
            });
            ctx.request_repaint();
        });
    }

    pub fn trigger_refresh_all(&mut self, ctx: &egui::Context) {
        self.trigger_auth_refresh(ctx);
        self.trigger_probe(ctx);
    }

    pub fn trigger_auth_refresh(&mut self, ctx: &egui::Context) {
        self.busy_auth = true;
        self.auth_seq = self.auth_seq.wrapping_add(1);
        let seq = self.auth_seq;
        let auth_mode = self.auth_mode;
        let bin_override = self.colab_binary().map(str::to_owned);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let detected_binary = cli_bridge::find_colab_binary(bin_override.as_deref());
            let auth = cli_bridge::probe_auth(bin_override.as_deref(), auth_mode);
            let (usage, sessions) = if auth.is_signed_in() {
                let u = cli_bridge::probe_usage(bin_override.as_deref(), auth_mode).ok();
                let cfg_path = colab_cli::sessions_config_path();
                let s = cli_bridge::list_sessions(
                    bin_override.as_deref(),
                    auth_mode,
                    cfg_path.as_deref(),
                )
                .unwrap_or_default();
                (u, s)
            } else {
                (None, Vec::new())
            };
            let _ = tx.send(WorkerMsg::AuthRefreshed {
                seq,
                auth,
                usage,
                sessions,
                detected_binary,
            });
            ctx.request_repaint();
        });
    }

    pub fn trigger_probe(&mut self, ctx: &egui::Context) {
        self.probed_once = true;
        self.probe_seq = self.probe_seq.wrapping_add(1);
        if self.in_flight_probe {
            self.pending_probe = true;
            return;
        }
        self.in_flight_probe = true;
        self.pending_probe = false;
        let seq = self.probe_seq;
        let endpoint = self.endpoint_base.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let live_state = runtime::load_live_colab_state();
            let status = runtime::probe_colab_server_blocking(&endpoint);
            let final_live = live_state.or_else(|| status.managed_state.clone());
            let _ = tx.send(WorkerMsg::Probed {
                seq,
                status,
                live_state: final_live,
            });
            ctx.request_repaint();
        });
    }

    fn trigger_install_cli(&mut self, ctx: &egui::Context) {
        if self.busy_installing {
            return;
        }
        self.busy_installing = true;
        self.error = None;
        self.notice = Some("Installing Google Colab CLI via uv…".into());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = cli_bridge::install_colab_cli_via_uv();
            let _ = tx.send(WorkerMsg::CliInstalled(res));
            ctx.request_repaint();
        });
    }

    fn current_cli_version(&self) -> Option<String> {
        match &self.auth_status {
            Some(
                ColabAuthStatus::SignedIn { cli_version, .. }
                | ColabAuthStatus::SignedOut { cli_version, .. }
                | ColabAuthStatus::ScopeIncomplete { cli_version, .. }
                | ColabAuthStatus::Error { cli_version, .. },
            ) => cli_version.clone(),
            _ => None,
        }
    }

    fn trigger_begin_login(&mut self, ctx: &egui::Context) {
        if self.busy_login_start || self.busy_login_submit {
            return;
        }
        let needs_logout = matches!(
            self.auth_status,
            Some(ColabAuthStatus::SignedIn { .. } | ColabAuthStatus::ScopeIncomplete { .. })
        );
        let cli_version = self.current_cli_version();
        self.cancel_login();
        let login_seq = self.login_seq;
        self.error = None;
        self.notice = None;
        self.login_code_input.clear();
        self.busy_login_start = true;
        if needs_logout {
            self.auth_seq = self.auth_seq.wrapping_add(1);
            self.busy_auth = false;
            self.auth_status = Some(ColabAuthStatus::SignedOut {
                auth_mode: ColabAuthMode::OAuth2,
                cli_version,
                oauth_url: None,
                hint: "Signing out and starting Google Colab sign-in…".into(),
            });
            self.usage_info = None;
            self.sessions.clear();
        }
        let (cmd_tx, cmd_rx) = mpsc::channel::<LoginWorkerCmd>();
        self.login_cmd_tx = Some(cmd_tx);
        let bin_override = self.colab_binary().map(str::to_owned);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let Some(colab_bin) = cli_bridge::find_colab_binary(bin_override.as_deref()) else {
                let _ = tx.send(WorkerMsg::LoginPromptFailed {
                    seq: login_seq,
                    error: "Google Colab CLI (`colab`) not found. Click 'Install Colab CLI' first."
                        .into(),
                });
                ctx.request_repaint();
                return;
            };
            if needs_logout {
                if let Err(err) = cli_bridge::logout(bin_override.as_deref()) {
                    let _ = tx.send(WorkerMsg::LoginPromptFailed {
                        seq: login_seq,
                        error: err,
                    });
                    ctx.request_repaint();
                    return;
                }
            }
            match ColabLoginSession::start(&colab_bin) {
                Ok((session, prompt)) => {
                    let _ = tx.send(WorkerMsg::LoginPromptReady {
                        seq: login_seq,
                        prompt,
                    });
                    ctx.request_repaint();
                    match cmd_rx.recv() {
                        Ok(LoginWorkerCmd::SubmitCode(code)) => {
                            let res = session.submit_code(&code);
                            let _ = tx.send(WorkerMsg::LoginFinished {
                                seq: login_seq,
                                result: res,
                            });
                            ctx.request_repaint();
                        }
                        Ok(LoginWorkerCmd::Cancel) | Err(_) => {
                            session.cancel();
                        }
                    }
                }
                Err(err) => {
                    let _ = tx.send(WorkerMsg::LoginPromptFailed {
                        seq: login_seq,
                        error: err,
                    });
                    ctx.request_repaint();
                }
            }
        });
    }

    fn trigger_submit_login_code(&mut self) {
        let code = self.login_code_input.trim().to_owned();
        if code.is_empty() {
            self.error = Some("Paste the Google authorization code from your browser first.".into());
            return;
        }
        self.login_code_input.clear();
        if let Some(cmd_tx) = self.login_cmd_tx.take() {
            self.busy_login_submit = true;
            self.error = None;
            let _ = cmd_tx.send(LoginWorkerCmd::SubmitCode(code));
        } else {
            self.error = Some("Sign-in session expired. Click 'Sign in' to start again.".into());
        }
    }

    fn cancel_login(&mut self) {
        let was_active = self.login_cmd_tx.is_some()
            || self.login_prompt.is_some()
            || self.busy_login_start
            || self.busy_login_submit;
        self.login_seq = self.login_seq.wrapping_add(1);
        if let Some(cmd_tx) = self.login_cmd_tx.take() {
            let _ = cmd_tx.send(LoginWorkerCmd::Cancel);
        }
        self.login_prompt = None;
        self.login_code_input.clear();
        self.busy_login_start = false;
        self.busy_login_submit = false;
        if was_active
            && matches!(
                self.auth_status,
                Some(
                    ColabAuthStatus::SignedIn { .. }
                        | ColabAuthStatus::ScopeIncomplete { .. }
                        | ColabAuthStatus::SignedOut { .. }
                )
            )
        {
            let cli_version = self.current_cli_version();
            self.auth_status = Some(ColabAuthStatus::SignedOut {
                auth_mode: self.auth_mode,
                cli_version,
                oauth_url: None,
                hint: "Google Colab sign-in was cancelled. Click 'Sign in' to authenticate."
                    .into(),
            });
            self.usage_info = None;
            self.sessions.clear();
        }
    }

    fn trigger_hf_search(&mut self, ctx: &egui::Context) {
        if self.busy_searching {
            return;
        }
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

    pub fn trigger_start(&mut self, ctx: &egui::Context) {
        if self.busy_starting || self.busy_stopping {
            return;
        }
        let norm_endpoint = match runtime::normalize_colab_endpoint_base(&self.endpoint_base) {
            Ok(norm) => norm,
            Err(err) => {
                self.error = Some(err);
                return;
            }
        };
        let model_id = self.selected_model_id.trim().to_owned();
        if model_id.is_empty() {
            self.error = Some("Select a model or enter a custom model ID first.".into());
            return;
        }
        let port = url::Url::parse(&norm_endpoint)
            .ok()
            .and_then(|u| u.port_or_known_default())
            .unwrap_or(DEFAULT_COLAB_CLI_PORT);
        let session_name = self
            .session_name()
            .unwrap_or(DEFAULT_COLAB_SESSION_NAME)
            .to_owned();

        let req = ColabStartRequest {
            model_id: model_id.clone(),
            hf_repo: self.hf_repo().map(str::to_owned),
            hf_file: self.hf_file().map(str::to_owned),
            accelerator: self.accelerator,
            high_mem: self.high_mem,
            engine: self.engine,
            auth_mode: self.auth_mode,
            session_name,
            colab_binary: self.colab_binary().map(str::to_owned),
            port,
            auto_stop_on_exit: self.auto_stop_on_exit,
        };

        self.busy_starting = true;
        self.error = None;
        self.notice = None;
        self.progress = Some(ColabProgress {
            stage: "auth".into(),
            message: format!(
                "Verifying Colab CLI & provisioning {} for {model_id}…",
                self.accelerator.short_label(self.high_mem)
            ),
            pct: Some(0.05_f32),
            detail: None,
        });
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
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
                    let res = rt.block_on(runtime::ensure_colab_running(
                        &req,
                        move |prog| {
                            let _ = tx_prog.send(WorkerMsg::StartProgress(prog));
                            ctx_prog.request_repaint();
                        },
                        cancel,
                    ));
                    rt.shutdown_timeout(std::time::Duration::from_secs(2));
                    res
                });
            let _ = tx.send(WorkerMsg::StartFinished(result));
            ctx.request_repaint();
        });
    }

    pub fn trigger_stop(&mut self, ctx: &egui::Context) {
        if self.busy_stopping {
            return;
        }
        self.busy_stopping = true;
        if !self
            .error
            .as_deref()
            .is_some_and(|e| classify_colab_error_kind(e) == ColabErrorKind::SessionLimit412)
        {
            self.error = None;
        }
        self.notice = Some("Stopping Colab session and releasing remote VM…".into());
        let sessions = self.sessions.clone();
        let auth_mode = self.auth_mode;
        let bin_override = self.colab_binary().map(str::to_owned);
        let fallback_session_name = self
            .session_name()
            .unwrap_or(DEFAULT_COLAB_SESSION_NAME)
            .to_owned();
        let has_active_assignments = self
            .usage_info
            .as_ref()
            .is_some_and(|u| u.active_assignments > 0);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = if runtime::load_colab_state().is_some() {
                runtime::stop_colab_session_detailed(true)
            } else {
                let mut seen = BTreeSet::new();
                let stoppable_names: Vec<String> = sessions
                    .iter()
                    .filter(|s| !s.is_orphan)
                    .map(|s| s.name.trim())
                    .filter(|n| !n.is_empty() && seen.insert((*n).to_owned()))
                    .map(ToOwned::to_owned)
                    .collect();
                if stoppable_names.is_empty() {
                    if sessions.is_empty() {
                        if has_active_assignments {
                            if let Some(cfg_path) = colab_cli::sessions_config_path() {
                                match cli_bridge::stop_session(
                                    bin_override.as_deref(),
                                    auth_mode,
                                    &cfg_path,
                                    &fallback_session_name,
                                ) {
                                    Ok(_) => Ok(ColabStopOutcome {
                                        stopped: true,
                                        remote_vm_stopped: true,
                                        message: format!(
                                            "Stopped remote Colab session '{fallback_session_name}'."
                                        ),
                                    }),
                                    Err(err) => {
                                        let low = err.to_ascii_lowercase();
                                        if low.contains("not found")
                                            || low.contains("no active")
                                            || low.contains("does not exist")
                                        {
                                            runtime::stop_colab_session_detailed(true)
                                        } else {
                                            Err(format!("{fallback_session_name}: {err}"))
                                        }
                                    }
                                }
                            } else {
                                runtime::stop_colab_session_detailed(true)
                            }
                        } else {
                            runtime::stop_colab_session_detailed(true)
                        }
                    } else {
                        Ok(ColabStopOutcome {
                            stopped: false,
                            remote_vm_stopped: false,
                            message: "Remote Colab runtime(s) are not tracked in local colab-sessions.json (orphan sessions). Release them from Google Colab (colab.research.google.com → Manage sessions).".into(),
                        })
                    }
                } else if let Some(cfg_path) = colab_cli::sessions_config_path() {
                    let mut stopped = Vec::new();
                    let mut errs = Vec::new();
                    for name in &stoppable_names {
                        match cli_bridge::stop_session(
                            bin_override.as_deref(),
                            auth_mode,
                            &cfg_path,
                            name,
                        ) {
                            Ok(_) => stopped.push(name.clone()),
                            Err(err) => errs.push(format!("{name}: {err}")),
                        }
                    }
                    if errs.is_empty() {
                        Ok(ColabStopOutcome {
                            stopped: !stopped.is_empty(),
                            remote_vm_stopped: !stopped.is_empty(),
                            message: format!(
                                "Stopped remote Colab session(s): {}.",
                                stopped.join(", ")
                            ),
                        })
                    } else if !stopped.is_empty() {
                        Err(format!(
                            "Stopped {}; failed to stop {}",
                            stopped.join(", "),
                            errs.join("; ")
                        ))
                    } else {
                        Err(errs.join("; "))
                    }
                } else {
                    Err("Could not locate local Colab sessions config path.".into())
                }
            };
            let _ = tx.send(WorkerMsg::StopFinished(res));
            ctx.request_repaint();
        });
    }

    pub fn cancel_start(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if self.busy_starting {
            if let Some(prog) = self.progress.as_mut() {
                prog.stage = "cancelling".into();
                prog.message = "Cancelling Colab provisioning…".into();
            } else {
                self.progress = Some(ColabProgress {
                    stage: "cancelling".into(),
                    message: "Cancelling Colab provisioning…".into(),
                    pct: None,
                    detail: None,
                });
            }
            self.notice = Some("Cancelling Colab provisioning…".into());
        }
    }

    fn cap_extra_models(&mut self) {
        if self.extra_models.len() <= MAX_EXTRA_MODELS {
            return;
        }
        let running_id = self
            .server_status
            .as_ref()
            .and_then(|s| s.active_model.clone())
            .or_else(|| self.cached_live_state.as_ref().map(|s| s.model_id.clone()));
        let selected_id = self.selected_model_id.clone();
        let last_ids = self.last_search_ids.clone();
        let mut idx = 0usize;
        while self.extra_models.len() > MAX_EXTRA_MODELS && idx < self.extra_models.len() {
            let id = &self.extra_models[idx].model_id;
            let pinned = id == &selected_id
                || running_id.as_deref() == Some(id.as_str())
                || last_ids.contains(id);
            if !pinned {
                self.extra_models.remove(idx);
            } else {
                idx += 1;
            }
        }
        if self.extra_models.len() > MAX_EXTRA_MODELS {
            let excess = self.extra_models.len() - MAX_EXTRA_MODELS;
            self.extra_models.drain(0..excess);
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        if !self.hydrate_started {
            self.start_background_hydration(ctx);
        } else {
            if self.auth_needs_refresh {
                self.auth_needs_refresh = false;
                self.trigger_auth_refresh(ctx);
            }
            if !self.probed_once && !self.in_flight_probe {
                self.trigger_probe(ctx);
            }
        }

        let mut selection_changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::AuthRefreshed {
                    seq,
                    auth,
                    usage,
                    sessions,
                    detected_binary,
                } => {
                    if seq != self.auth_seq {
                        continue;
                    }
                    self.busy_auth = false;
                    self.auth_status = Some(auth);
                    self.usage_info = usage;
                    self.sessions = sessions;
                    self.detected_binary = detected_binary;
                }
                WorkerMsg::Probed {
                    seq,
                    status,
                    live_state,
                } => {
                    self.in_flight_probe = false;
                    if seq != self.probe_seq {
                        continue;
                    }
                    self.probed_once = true;
                    let resolved_live = live_state.or_else(|| status.managed_state.clone());
                    if let Some(live) = resolved_live.as_ref() {
                        if !self.workspace_cfg_applied && !self.user_edited {
                            self.endpoint_base = live.endpoint_base.clone();
                            self.accelerator = live.accelerator;
                            self.high_mem =
                                live.high_mem && live.accelerator.supports_high_mem();
                            self.engine = live.engine;
                            self.auth_mode = live.auth_mode;
                            self.session_name = live.colab_session_name.clone();
                            self.auto_stop_on_exit = live.auto_stop_on_exit;
                        }
                        self.ensure_live_model_in_extra_models(live);
                    }
                    self.cached_live_state = resolved_live;
                    self.server_status = Some(status.clone());
                    self.rebuild_ranked();

                    if !self.user_edited {
                        if !self.workspace_cfg_applied {
                            if status.healthy {
                                if let Some(active) = status
                                    .active_model
                                    .as_ref()
                                    .or_else(|| status.served_models.first())
                                {
                                    let prev = self.selected_model_id.clone();
                                    self.select_served_model(active.clone(), false);
                                    if self.selected_model_id != prev {
                                        selection_changed = true;
                                    }
                                }
                            } else if self.selected_model_id.trim().is_empty() {
                                self.pick_default_model_for_accelerator();
                                selection_changed = true;
                            }
                        } else if status.healthy && self.selected_model_id.trim().is_empty() {
                            if let Some(first) = status
                                .active_model
                                .as_ref()
                                .or_else(|| status.served_models.first())
                            {
                                self.select_served_model(first.clone(), false);
                                selection_changed = true;
                            }
                        }
                    }
                }
                WorkerMsg::CliInstalled(res) => {
                    self.busy_installing = false;
                    match res {
                        Ok(path) => {
                            self.detected_binary = Some(path.clone());
                            self.error = None;
                            self.notice = Some(format!(
                                "Installed Google Colab CLI at {}",
                                path.display()
                            ));
                            self.trigger_auth_refresh(ctx);
                        }
                        Err(err) => {
                            self.notice = None;
                            self.error = Some(err);
                        }
                    }
                }
                WorkerMsg::LoginPromptReady { seq, prompt } => {
                    if seq != self.login_seq {
                        continue;
                    }
                    self.busy_login_start = false;
                    let cli_version = self.current_cli_version();
                    let oauth_url = (!prompt.oauth_url.trim().is_empty())
                        .then(|| prompt.oauth_url.clone());
                    self.auth_seq = self.auth_seq.wrapping_add(1);
                    self.busy_auth = false;
                    self.auth_status = Some(ColabAuthStatus::SignedOut {
                        auth_mode: ColabAuthMode::OAuth2,
                        cli_version,
                        oauth_url,
                        hint: "Open the Google authorization page and paste the code below to finish signing in."
                            .into(),
                    });
                    self.usage_info = None;
                    self.sessions.clear();
                    self.login_prompt = Some(prompt);
                }
                WorkerMsg::LoginPromptFailed { seq, error } => {
                    if seq != self.login_seq {
                        continue;
                    }
                    self.busy_login_start = false;
                    self.login_cmd_tx = None;
                    self.login_prompt = None;
                    self.error = Some(error);
                    self.trigger_auth_refresh(ctx);
                }
                WorkerMsg::LoginFinished { seq, result } => {
                    if seq != self.login_seq {
                        continue;
                    }
                    self.busy_login_submit = false;
                    self.login_cmd_tx = None;
                    self.login_prompt = None;
                    self.login_code_input.clear();
                    match result {
                        Ok(status) => {
                            let summary = status.summary();
                            self.auth_mode = ColabAuthMode::OAuth2;
                            match &status {
                                ColabAuthStatus::SignedIn { .. } => {
                                    self.error = None;
                                    self.notice =
                                        Some(format!("Google Colab sign-in complete: {summary}"));
                                }
                                ColabAuthStatus::ScopeIncomplete {
                                    missing_scopes,
                                    hint,
                                    ..
                                } => {
                                    self.notice = None;
                                    let missing = if missing_scopes.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" Missing scopes: {}.", missing_scopes.join(", "))
                                    };
                                    self.error = Some(format!(
                                        "Google Colab sign-in did not grant required OAuth scopes.{missing} {hint}"
                                    ));
                                }
                                ColabAuthStatus::SignedOut { hint, .. } => {
                                    self.notice = None;
                                    self.error = Some(format!(
                                        "Google Colab sign-in did not persist credentials (still signed out). {hint}"
                                    ));
                                }
                                ColabAuthStatus::Error { detail, .. } => {
                                    self.notice = None;
                                    self.error = Some(format!(
                                        "Google Colab sign-in could not verify credentials: {detail}"
                                    ));
                                }
                                ColabAuthStatus::CliMissing { install_hint } => {
                                    self.notice = None;
                                    self.error = Some(format!(
                                        "Google Colab CLI (`colab`) not found after sign-in. {install_hint}"
                                    ));
                                }
                            }
                            self.auth_status = Some(status);
                            self.trigger_auth_refresh(ctx);
                        }
                        Err(err) => {
                            self.notice = None;
                            self.error = Some(err);
                        }
                    }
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
                            self.cap_extra_models();
                            self.rebuild_ranked();
                            let cleaned_query = strip_hf_prefix(&self.last_search_query);
                            let cleaned_repo =
                                local_llm::catalog::parse_hf_selector_quant(cleaned_query).0;
                            let is_valid_repo = local_llm::validate_hf_repo(cleaned_repo).is_ok();
                            self.notice = Some(if count == 0
                                && is_valid_repo
                                && !self.accelerator.is_cpu()
                                && !accelerators::looks_like_gguf_selector(cleaned_query)
                            {
                                format!(
                                    "No GGUF files found in '{cleaned_repo}'. Use the button below to serve it via vLLM / TPU (safetensors)."
                                )
                            } else if count == 0 {
                                "No single-file GGUF models matched that Hugging Face query.".into()
                            } else {
                                format!(
                                    "Added {count} Hugging Face GGUF option(s) ranked for {}.",
                                    self.accelerator.short_label(self.high_mem)
                                )
                            });
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                WorkerMsg::StartProgress(prog) => {
                    if !self.cancel.load(Ordering::Acquire) {
                        self.progress = Some(prog);
                    }
                }
                WorkerMsg::StartFinished(res) => {
                    self.busy_starting = false;
                    match res {
                        Ok(state) => {
                            self.endpoint_base = state.endpoint_base.clone();
                            self.accelerator = state.accelerator;
                            self.high_mem = state.high_mem;
                            self.engine = state.engine;
                            self.auth_mode = state.auth_mode;
                            self.session_name = state.colab_session_name.clone();
                            self.auto_stop_on_exit = state.auto_stop_on_exit;
                            self.selected_model_id = state.model_id.clone();
                            let valid_repo = Some(state.hf_repo.trim())
                                .filter(|r| !r.is_empty() && local_llm::validate_hf_repo(r).is_ok())
                                .map(ToOwned::to_owned);
                            self.selected_hf_file = valid_repo.as_ref().and_then(|_| {
                                state
                                    .hf_file
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|f| !f.is_empty())
                                    .map(ToOwned::to_owned)
                            });
                            self.selected_hf_repo = valid_repo;
                            if self.is_known_catalog_model(&self.selected_model_id) {
                                self.custom_model_input.clear();
                            } else if self.custom_model_input.trim().is_empty() {
                                self.custom_model_input = self.selected_model_id.clone();
                            }
                            self.progress = None;
                            self.error = None;
                            let active_hw_lbl = state.accelerator.short_label(state.high_mem);
                            let base_notice = format!(
                                "Live on Colab {active_hw_lbl}: {} via {} (:{})",
                                state.model_id,
                                state.bridge_kind.label(),
                                state.port
                            );
                            let fallback_suffix = state
                                .fallback_note
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned)
                                .or_else(|| {
                                    state
                                        .requested_accelerator
                                        .filter(|&ra| {
                                            ra != state.accelerator
                                                || state.requested_high_mem.unwrap_or(false)
                                                    != state.high_mem
                                        })
                                        .map(|ra| {
                                            format!(
                                                "fell back from {}",
                                                ra.short_label(
                                                    state.requested_high_mem.unwrap_or(false)
                                                )
                                            )
                                        })
                                });
                            self.notice = Some(match fallback_suffix {
                                Some(fb) => format!("{base_notice} — {fb}"),
                                None => base_notice,
                            });
                            self.server_status = Some(ColabServerStatus {
                                endpoint_base: state.endpoint_base.clone(),
                                healthy: true,
                                managed: true,
                                active_model: Some(state.model_id.clone()),
                                served_models: vec![state.model_id.clone()],
                                managed_state: Some(state.clone()),
                                detail: format!(
                                    "{} live via {} on :{}",
                                    state.engine.label(),
                                    state.bridge_kind.label(),
                                    state.port
                                ),
                            });
                            self.cached_live_state = Some(state);
                            self.rebuild_ranked();
                            selection_changed = true;
                            self.trigger_refresh_all(ctx);
                        }
                        Err(e) => {
                            self.progress = None;
                            if self.cancel.load(Ordering::Acquire)
                                && e.to_ascii_lowercase().contains("cancel")
                            {
                                self.notice = Some("Cancelled Google Colab provisioning.".into());
                                self.error = None;
                            } else {
                                self.error = Some(e);
                            }
                            self.trigger_auth_refresh(ctx);
                        }
                    }
                }
                WorkerMsg::StopFinished(res) => {
                    self.busy_stopping = false;
                    match res {
                        Ok(outcome) => {
                            let had_412 = self.error.as_deref().is_some_and(|e| {
                                classify_colab_error_kind(e) == ColabErrorKind::SessionLimit412
                            });
                            if outcome.stopped {
                                self.cached_live_state = None;
                                self.server_status = None;
                                self.rebuild_ranked();
                                self.error = None;
                                self.notice = Some(if outcome.message.trim().is_empty() {
                                    "Stopped Colab session and released remote VM.".into()
                                } else {
                                    outcome.message
                                });
                            } else if had_412 {
                                self.notice = Some(if outcome.message.trim().is_empty() {
                                    "No Studio-managed Colab session was active to stop. Release unmanaged sessions via 'Manage sessions in Colab ↗'.".into()
                                } else {
                                    format!(
                                        "{} Release unmanaged sessions via 'Manage sessions in Colab ↗'.",
                                        outcome.message.trim()
                                    )
                                });
                            } else {
                                self.cached_live_state = None;
                                self.server_status = None;
                                self.rebuild_ranked();
                                self.error = None;
                                self.notice = Some(if outcome.message.trim().is_empty() {
                                    "No managed Google Colab session is currently active.".into()
                                } else {
                                    outcome.message
                                });
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                    self.trigger_refresh_all(ctx);
                }
            }
        }
        if !self.in_flight_probe
            && (std::mem::take(&mut self.pending_probe) || !self.probed_once)
        {
            self.trigger_probe(ctx);
        }
        selection_changed
    }

    /// Render the Google Colab CLI setup panel. Returns `true` if `selected_model_id`,
    /// hardware/engine, or endpoint selection changed.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        editable: bool,
        max_list_height: Option<f32>,
        standalone_cta: bool,
    ) -> bool {
        let mut changed = self.poll(ctx);
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let can_edit = editable && !self.busy_starting && !self.busy_stopping;

        // 0. Prominent Current Running Instance Card (Frame-1 instant from session.json / live probe)
        let showing_running_card = self.cached_live_state.is_some()
            || self.server_status.as_ref().is_some_and(|s| s.healthy);
        if showing_running_card {
            let live_cu_rate = self.active_cu_rate();
            let probing_bridge = !self.probed_once
                || self.in_flight_probe
                || self.pending_probe
                || self.server_status.is_none();
            let selector_differs = self.running_selector_differs_strict();
            let running_action = paint_running_instance_card(
                ui,
                RunningInstanceCard {
                    status: self.server_status.as_ref(),
                    live_state: self.cached_live_state.as_ref(),
                    usage_info: self.usage_info.as_ref(),
                    live_cu_rate,
                    endpoint_base: &self.endpoint_base,
                    probing_bridge,
                    busy_stopping: self.busy_stopping,
                    can_edit,
                    selector_differs,
                    auto_stop_on_exit: self.auto_stop_on_exit,
                },
                p,
                dark,
            );
            if running_action.stop_vm {
                self.trigger_stop(ctx);
            }
            if running_action.use_running && self.apply_running_instance_to_selection() {
                changed = true;
            }
            if running_action.copied_model {
                self.notice = Some("Copied running model ID to clipboard.".into());
            }
            ui.add_space(7.0_f32);
        }

        // 1. Colab CLI & Google Account Auth Card + Compute Units Telemetry
        let mut do_refresh_all = false;
        let mut do_install_cli = false;
        let mut do_begin_login = false;
        let mut do_submit_code = false;
        let mut do_cancel_login = false;
        let mut do_stop = false;
        let mut auth_mode_changed = false;
        let mut copied_adc_cmd = false;
        let mut low_cu_switch_t4 = false;
        let mut low_cu_switch_cpu = false;

        let auth_tone = match &self.auth_status {
            Some(ColabAuthStatus::SignedIn { .. }) => p.green,
            Some(ColabAuthStatus::CliMissing { .. } | ColabAuthStatus::Error { .. }) => p.coral,
            Some(ColabAuthStatus::SignedOut { .. } | ColabAuthStatus::ScopeIncomplete { .. }) => {
                p.amber
            }
            None => p.teal,
        };

        let auth_card = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(9)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                // Header row: emblem + auth pill + CU balance + right-pinned [Refresh] & [Auth: OAuth2|ADC]
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                    paint_colab_emblem(ui, auth_tone, p, dark);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                            ui.label(
                                design::semibold("Google Colab CLI", 13.0_f32).color(p.text),
                            );
                            match &self.auth_status {
                                Some(ColabAuthStatus::SignedIn { email, .. }) => {
                                    let lbl = match email.as_deref().filter(|e| !e.is_empty()) {
                                        Some(e) => format!("SIGNED IN ({e})"),
                                        None => "SIGNED IN".to_owned(),
                                    };
                                    design::pill_tag(ui, &lbl, p.green, true, true);
                                }
                                Some(ColabAuthStatus::SignedOut { .. }) => {
                                    design::pill_tag(ui, "SIGN IN REQUIRED", p.amber, true, true);
                                }
                                Some(ColabAuthStatus::CliMissing { .. }) => {
                                    design::pill_tag(ui, "CLI NOT FOUND", p.coral, true, true);
                                }
                                Some(ColabAuthStatus::ScopeIncomplete { .. }) => {
                                    design::pill_tag(ui, "SCOPE INCOMPLETE", p.amber, true, true);
                                }
                                Some(ColabAuthStatus::Error { .. }) => {
                                    design::pill_tag(ui, "AUTH ERROR", p.coral, true, true);
                                }
                                None => {
                                    design::pill_tag(ui, "CHECKING AUTH…", p.teal, true, false);
                                }
                            }
                            if let Some(usage) = &self.usage_info {
                                let bal = usage.balance_compute_units;
                                let active_n = usage.active_assignments;
                                let (rate, rate_is_live, rate_has_active) =
                                    if usage.consumption_rate_hourly.is_finite()
                                        && usage.consumption_rate_hourly > 0.0
                                    {
                                        (usage.consumption_rate_hourly, true, true)
                                    } else if let Some((ms_rate, ms_live)) = self.active_cu_rate() {
                                        (ms_rate, ms_live, true)
                                    } else {
                                        (0.0, false, false)
                                    };
                                let cu_text = if rate_has_active && rate_is_live {
                                    format!("{bal:.1} CU · {rate:.2} CU/hr live")
                                } else if rate_has_active {
                                    format!("{bal:.1} CU · ~{rate:.2} CU/hr ref")
                                } else {
                                    format!("{bal:.1} CU · 0.00 CU/hr")
                                };
                                let cu_tone = if bal < 5.0 {
                                    p.coral
                                } else if bal < 25.0 {
                                    p.amber
                                } else {
                                    p.teal
                                };
                                design::pill_tag(ui, &cu_text, cu_tone, true, false).on_hover_ui(
                                    move |ui| {
                                        let tp = theme::palette(ui);
                                        ui.set_max_width(310.0_f32);
                                        ui.label(
                                            design::semibold(
                                                "Google Colab Compute Units",
                                                12.0_f32,
                                            )
                                            .color(tp.text),
                                        );
                                        let rate_desc = if rate_has_active {
                                            format_cu_rate_label(rate, rate_is_live)
                                        } else {
                                            "0.00 CU/hr (idle)".to_owned()
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "Live balance: {bal:.2} CU · Burn: {rate_desc}"
                                            ))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(tp.muted),
                                        );
                                        if rate > 0.01 && bal > 0.0 {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Est. remaining at current burn: ~{:.1} hr",
                                                    bal / rate
                                                ))
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(tp.muted),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(format!(
                                                "Active Colab assignments: {active_n}"
                                            ))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(tp.muted),
                                        );
                                    },
                                );
                            } else if let Some(ms) = self.active_managed_state() {
                                let bal_opt = ms.cu_balance_snapshot.filter(|b| b.is_finite());
                                let rate_opt = self.active_cu_rate();
                                if bal_opt.is_some() || rate_opt.is_some() {
                                    let cu_text = match (bal_opt, rate_opt) {
                                        (Some(bal), Some((r, live))) => {
                                            format!("{bal:.1} CU · {}", format_cu_rate_label(r, live))
                                        }
                                        (None, Some((r, live))) => format_cu_rate_label(r, live),
                                        (Some(bal), None) => format!("{bal:.1} CU"),
                                        (None, None) => String::new(),
                                    };
                                    let cu_tone = match bal_opt {
                                        Some(bal) if bal < 5.0 => p.coral,
                                        Some(bal) if bal < 25.0 => p.amber,
                                        _ => p.teal,
                                    };
                                    design::pill_tag(ui, &cu_text, cu_tone, true, false)
                                        .on_hover_text(
                                            "Compute Unit rate from active Colab runtime state (refreshing live usage…).",
                                        );
                                }
                            }
                            if self.busy_auth
                                || self.busy_installing
                                || self.busy_login_start
                                || self.in_flight_probe
                                || self.pending_probe
                                || !self.probed_once
                            {
                                design::inline_calm_spinner(ui, 12.0_f32, auth_tone);
                            }
                        });

                        let subtitle = match &self.auth_status {
                            Some(ColabAuthStatus::SignedIn {
                                cli_version,
                                expires_in_min,
                                ..
                            }) => {
                                let mut parts = Vec::new();
                                if let Some(v) = cli_version.as_deref().filter(|s| !s.is_empty()) {
                                    parts.push(format!("colab {v}"));
                                }
                                if let Some(mins) = expires_in_min {
                                    parts.push(format!("token valid ~{mins}m"));
                                }
                                if !self.sessions.is_empty() {
                                    let n = self.sessions.len();
                                    parts.push(format!(
                                        "{n} remote {}",
                                        if n == 1 { "session" } else { "sessions" }
                                    ));
                                }
                                if parts.is_empty() {
                                    "Authenticated with Google Colab CLI.".to_owned()
                                } else {
                                    parts.join(" · ")
                                }
                            }
                            Some(ColabAuthStatus::SignedOut { hint, .. }) => hint.clone(),
                            Some(ColabAuthStatus::CliMissing { install_hint }) => {
                                install_hint.clone()
                            }
                            Some(ColabAuthStatus::ScopeIncomplete {
                                missing_scopes,
                                hint,
                                ..
                            }) => {
                                if missing_scopes.is_empty() {
                                    hint.clone()
                                } else {
                                    format!(
                                        "{hint} (missing: {})",
                                        missing_scopes.join(", ")
                                    )
                                }
                            }
                            Some(ColabAuthStatus::Error { detail, .. }) => detail.clone(),
                            None => {
                                "Probing local `colab` CLI, Google account auth, and Compute Units…"
                                    .to_owned()
                            }
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(subtitle).size(11.0_f32).color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                });

                ui.add_space(7.0_f32);
                // Action row: [Sign in] / [Install Colab CLI] + [Auth: OAuth2 | ADC] + [Refresh]
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if self.cli_missing() {
                        let lbl = if self.busy_installing {
                            "Installing Colab CLI…"
                        } else {
                            "Install Colab CLI"
                        };
                        if ui
                            .add_enabled_ui(can_edit && !self.busy_installing, |ui| {
                                theme::tinted_btn(ui, lbl, p.accent)
                            })
                            .inner
                            .on_hover_text("Install official Google Colab CLI via `uv tool install`")
                            .clicked()
                        {
                            do_install_cli = true;
                        }
                    } else if self.auth_mode == ColabAuthMode::OAuth2 {
                        let sign_in_lbl = if self.busy_login_start {
                            "Starting sign-in…"
                        } else if self.is_signed_in() {
                            "Re-sign in"
                        } else {
                            "Sign in"
                        };
                        let sign_tone = if self.is_signed_in() {
                            p.teal
                        } else {
                            p.green
                        };
                        if ui
                            .add_enabled_ui(
                                can_edit && !self.busy_login_start && !self.busy_login_submit,
                                |ui| theme::tinted_btn(ui, sign_in_lbl, sign_tone),
                            )
                            .inner
                            .on_hover_text(
                                "Start Google Colab CLI OAuth2 sign-in flow and paste the Google authorization code below.",
                            )
                            .clicked()
                        {
                            do_begin_login = true;
                        }
                    } else if !self.is_signed_in() {
                        if theme::ghost_btn(ui, "Copy gcloud ADC cmd")
                            .on_hover_text(
                                "Copy the `gcloud auth application-default login` command with the required Google Colab scopes.",
                            )
                            .clicked()
                        {
                            ui.ctx().copy_text(GCLOUD_ADC_LOGIN_CMD.to_owned());
                            copied_adc_cmd = true;
                        }
                    }

                    // Auth mode toggle: [Auth: OAuth2 | ADC]
                    ui.label(RichText::new("Auth:").size(11.0_f32).color(p.muted));
                    let prev_mode = self.auth_mode;
                    ui.add_enabled_ui(
                        can_edit
                            && !self.busy_auth
                            && !self.busy_login_start
                            && !self.busy_login_submit,
                        |ui| {
                            design::segmented_tabs(
                                ui,
                                "colab-auth-mode-tabs",
                                &mut self.auth_mode,
                                &[
                                    (ColabAuthMode::OAuth2, "OAuth2", None),
                                    (ColabAuthMode::Adc, "ADC", None),
                                ],
                                Some(p.teal),
                            );
                        },
                    );
                    if self.auth_mode != prev_mode {
                        auth_mode_changed = true;
                    }

                    let refresh_lbl = if self.busy_auth {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    };
                    if ui
                        .add_enabled_ui(can_edit && !self.busy_auth, |ui| {
                            theme::ghost_btn(ui, refresh_lbl)
                        })
                        .inner
                        .on_hover_text(
                            "Re-check Colab CLI auth, Compute Units balance, active remote sessions, and local bridge status.",
                        )
                        .clicked()
                    {
                        do_refresh_all = true;
                    }
                });

                // Interactive OAuth code-paste drawer when `ColabLoginSession` is awaiting code
                if let Some(prompt) = self.login_prompt.clone() {
                    ui.add_space(7.0_f32);
                    egui::Frame::new()
                        .fill(p.wash(p.teal))
                        .stroke(Stroke::new(1.0_f32, p.border_for(p.teal)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                design::pill_tag(ui, "GOOGLE SIGN-IN", p.teal, true, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&prompt.instructions)
                                            .size(11.5_f32)
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            });
                            if !prompt.oauth_url.trim().is_empty() {
                                ui.add_space(4.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                                    ui.hyperlink_to(
                                        "Open Google authorization page ↗",
                                        prompt.oauth_url.as_str(),
                                    );
                                    if theme::ghost_btn(ui, "Copy URL").clicked() {
                                        ui.ctx().copy_text(prompt.oauth_url.clone());
                                    }
                                });
                            }
                            ui.add_space(6.0_f32);
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    if ui
                                        .add_enabled_ui(!self.busy_login_submit, |ui| {
                                            theme::ghost_btn(ui, "Cancel")
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        do_cancel_login = true;
                                    }
                                    let submit_lbl = if self.busy_login_submit {
                                        "Verifying…"
                                    } else {
                                        "Submit code"
                                    };
                                    let has_code = !self.login_code_input.trim().is_empty();
                                    if ui
                                        .add_enabled_ui(
                                            !self.busy_login_submit && has_code,
                                            |ui| theme::tinted_btn(ui, submit_lbl, p.green),
                                        )
                                        .inner
                                        .clicked()
                                    {
                                        do_submit_code = true;
                                    }
                                    if self.busy_login_submit {
                                        design::inline_calm_spinner(ui, 12.0_f32, p.green);
                                    }
                                    let code_w = ui.available_width().max(100.0_f32);
                                    let resp = ui.add_enabled(
                                        !self.busy_login_submit,
                                        egui::TextEdit::singleline(&mut self.login_code_input)
                                            .password(true)
                                            .hint_text("Paste Google authorization code…")
                                            .desired_width(code_w),
                                    );
                                    if resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        && has_code
                                        && !self.busy_login_submit
                                    {
                                        do_submit_code = true;
                                    }
                                });
                            });
                        });
                }

                // Proactive Low Compute Units alert when signed-in balance is low for a paid accelerator
                let is_paid_accel = self.accelerator.is_tpu()
                    || (self.high_mem && self.accelerator.supports_high_mem())
                    || matches!(
                        self.accelerator,
                        ColabAccelerator::L4
                            | ColabAccelerator::G4
                            | ColabAccelerator::A100
                            | ColabAccelerator::H100
                    );
                if let Some(usage) = &self.usage_info {
                    let (accel_cu_hr, accel_cu_live) =
                        self.effective_cu_rate_per_hour(self.accelerator, self.high_mem);
                    let accel_rate_lbl = format_cu_rate_label(accel_cu_hr, accel_cu_live);
                    let low_cu_threshold = 2.0_f64.max(accel_cu_hr * 0.5);
                    if self.is_signed_in()
                        && is_paid_accel
                        && usage.balance_compute_units < low_cu_threshold
                    {
                        ui.add_space(7.0_f32);
                        let low_cu_fill = p.wash(p.coral);
                        let low_cu_resp = egui::Frame::new()
                            .fill(low_cu_fill)
                            .stroke(Stroke::new(1.0_f32, p.border_for(p.coral)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 7,
                                bottom: 7,
                            })
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    design::pill_tag(ui, "LOW COMPUTE UNITS", p.coral, true, true);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "Remaining Colab balance is {:.2} CU ({} uses {accel_rate_lbl}). Add Compute Units or switch to T4 / CPU.",
                                                usage.balance_compute_units,
                                                self.accelerator.short_label(self.high_mem),
                                            ))
                                            .size(11.0_f32)
                                            .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    if theme::tinted_btn(ui, "Add Compute Units ↗", p.coral)
                                        .clicked()
                                    {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                                            "https://colab.research.google.com/signup",
                                        ));
                                    }
                                    if (self.accelerator != ColabAccelerator::T4 || self.high_mem)
                                        && ui
                                            .add_enabled_ui(can_edit, |ui| {
                                                theme::tinted_btn(ui, "Switch to T4 (16G)", p.green)
                                            })
                                            .inner
                                            .clicked()
                                    {
                                        low_cu_switch_t4 = true;
                                    }
                                    if (self.accelerator != ColabAccelerator::Cpu || self.high_mem)
                                        && ui
                                            .add_enabled_ui(can_edit, |ui| {
                                                theme::ghost_btn(ui, "Switch to CPU")
                                            })
                                            .inner
                                            .clicked()
                                    {
                                        low_cu_switch_cpu = true;
                                    }
                                });
                            })
                            .response;
                        paint_left_accent_spine(
                            ui,
                            low_cu_resp.rect,
                            p.ink_on(p.coral, low_cu_fill),
                        );
                    }
                }

                // Bottom Session Status Strip inside the auth card (omitted when the dedicated
                // Current Running Instance card above is already showing live runtime details).
                if !showing_running_card {
                    ui.add_space(7.0_f32);
                    design::divider_h(ui);
                    ui.add_space(6.0_f32);
                    let live_cu_rate = self.active_cu_rate();
                    let probing_bridge = !self.probed_once
                        || self.in_flight_probe
                        || self.pending_probe
                        || self.server_status.is_none();
                    if paint_session_status_strip(
                        ui,
                        SessionStatusStrip {
                            status: self.server_status.as_ref(),
                            live_state: self.cached_live_state.as_ref(),
                            sessions: &self.sessions,
                            endpoint_base: &self.endpoint_base,
                            live_cu_rate,
                            probing_bridge,
                            busy_starting: self.busy_starting,
                            busy_stopping: self.busy_stopping,
                            auto_stop_on_exit: self.auto_stop_on_exit,
                            can_edit,
                        },
                        p,
                    ) {
                        do_stop = true;
                    }
                }
            })
            .response;
        design::specimen_card_chrome(
            ui.painter(),
            auth_card.rect,
            9.0_f32,
            Some(auth_tone),
            p,
            dark,
        );

        if copied_adc_cmd {
            self.notice =
                Some("Copied `gcloud auth application-default login` command to clipboard.".into());
        }
        if low_cu_switch_t4 {
            self.on_accelerator_changed(ColabAccelerator::T4, false);
            changed = true;
        } else if low_cu_switch_cpu {
            self.on_accelerator_changed(ColabAccelerator::Cpu, false);
            changed = true;
        }
        if do_stop {
            self.trigger_stop(ctx);
        }
        if do_install_cli {
            self.trigger_install_cli(ctx);
        }
        if do_begin_login {
            self.trigger_begin_login(ctx);
        }
        if do_submit_code {
            self.trigger_submit_login_code();
        }
        if do_cancel_login {
            self.cancel_login();
            self.trigger_auth_refresh(ctx);
        }
        if auth_mode_changed {
            if self.auth_mode != ColabAuthMode::OAuth2 {
                self.cancel_login();
            }
            self.user_edited = true;
            changed = true;
            self.trigger_auth_refresh(ctx);
        } else if do_refresh_all {
            self.trigger_refresh_all(ctx);
        }

        let endpoint_ok = runtime::normalize_colab_endpoint_base(&self.endpoint_base).is_ok();

        // 1a. Proactive Locked-Keyring Recovery Card directly below Auth Card (even before Start)
        if let Some(ColabAuthStatus::Error { detail, .. }) = self.auth_status.clone() {
            let err_already_keyring = self
                .error
                .as_deref()
                .is_some_and(is_keyring_locked_detail);
            if is_keyring_locked_detail(&detail) && !err_already_keyring {
                let mut keyring_switch_adc = false;
                let mut keyring_copy_adc = false;
                let mut keyring_retry = false;
                ui.add_space(7.0_f32);
                let kr_fill = p.wash(p.coral);
                let kr_resp = egui::Frame::new()
                    .fill(kr_fill)
                    .stroke(Stroke::new(1.0_f32, p.border_for(p.coral)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 13,
                        right: 11,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                            design::pill_tag(ui, "ACTION REQUIRED", p.coral, true, true);
                            ui.label(
                                design::semibold(
                                    "OS keyring is locked — unlock or switch to ADC",
                                    12.5_f32,
                                )
                                .color(p.text),
                            );
                        });
                        ui.add_space(3.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "Unlock your system keyring so `colab` can access OAuth2 credentials, or switch to Google Cloud ADC below.\n{detail}"
                                ))
                                .size(11.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                            if self.auth_mode != ColabAuthMode::Adc
                                && ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to ADC", p.teal)
                                    })
                                    .inner
                                    .clicked()
                            {
                                keyring_switch_adc = true;
                            }
                            if theme::tinted_btn(ui, "Copy gcloud ADC cmd", p.amber)
                                .on_hover_text(
                                    "Copy the `gcloud auth application-default login` command with required Colab scopes.",
                                )
                                .clicked()
                            {
                                ui.ctx().copy_text(GCLOUD_ADC_LOGIN_CMD.to_owned());
                                keyring_copy_adc = true;
                            }
                            if ui
                                .add_enabled_ui(can_edit && !self.busy_auth, |ui| {
                                    theme::ghost_btn(ui, "Retry")
                                })
                                .inner
                                .clicked()
                            {
                                keyring_retry = true;
                            }
                        });
                    })
                    .response;
                paint_left_accent_spine(ui, kr_resp.rect, p.ink_on(p.coral, kr_fill));
                if keyring_switch_adc {
                    self.auth_mode = ColabAuthMode::Adc;
                    self.cancel_login();
                    self.error = None;
                    self.notice = Some(
                        "Switched Google Colab auth to ADC. Checking gcloud credentials…".into(),
                    );
                    self.user_edited = true;
                    self.trigger_auth_refresh(ctx);
                    changed = true;
                } else if keyring_copy_adc {
                    self.notice = Some(
                        "Copied `gcloud auth application-default login` command to clipboard."
                            .into(),
                    );
                } else if keyring_retry {
                    self.error = None;
                    self.trigger_auth_refresh(ctx);
                }
            }
        }

        // 1b. Always-visible Action-Required Error Recovery Card directly below Auth Card
        //     so any issue requiring user action (ToS, 503, 412, auth, keyring, HF license, OOM)
        //     is immediately visible with one-click recovery buttons without scrolling down.
        if self.show_error_recovery_card(ui, ctx, can_edit, endpoint_ok, p, "colab-err-top") {
            changed = true;
        }

        // 1c. Visible Active Colab VM Banners:
        //     - Managed session active on Google while local bridge is disconnected
        //       (e.g. after a bridge failure or Studio restart) -> fast reconnect or stop VM
        //     - Unmanaged (orphan) active Colab VM -> adopt or manage in Colab
        let live_endpoint_id = self
            .server_status
            .as_ref()
            .filter(|st| st.healthy && st.managed)
            .and_then(|st| st.managed_state.as_ref())
            .or_else(|| {
                self.cached_live_state
                    .as_ref()
                    .filter(|_| self.server_status.as_ref().is_some_and(|st| st.healthy))
            })
            .and_then(|ms| ms.colab_endpoint_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let managed_disconnected_sessions: Vec<ColabSessionEntry> =
            if self.cached_live_state.is_none()
                && !self.busy_starting
                && !self
                    .server_status
                    .as_ref()
                    .is_some_and(|st| st.healthy && st.managed)
            {
                self.sessions
                    .iter()
                    .filter(|s| {
                        if s.is_orphan || !session_entry_is_active(s) {
                            return false;
                        }
                        if let Some(live_ep) = live_endpoint_id.as_deref() {
                            if !s.endpoint.trim().is_empty() && s.endpoint.trim() == live_ep {
                                return false;
                            }
                        }
                        true
                    })
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
        if !managed_disconnected_sessions.is_empty() {
            let mut reconnect_target: Option<Option<(ColabAccelerator, bool)>> = None;
            let mut stop_disconnected_vm = false;
            let live_cu = self
                .usage_info
                .as_ref()
                .map(|u| u.consumption_rate_hourly)
                .filter(|r| r.is_finite() && *r > 0.0);
            ui.add_space(7.0_f32);
            let disc_fill = p.wash(p.amber);
            let disc_resp = egui::Frame::new()
                .fill(disc_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                .corner_radius(8)
                .inner_margin(egui::Margin {
                    left: 13,
                    right: 11,
                    top: 8,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (idx, sess) in managed_disconnected_sessions.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(5.0_f32);
                            design::divider_h(ui);
                            ui.add_space(5.0_f32);
                        }
                        let parsed = parse_session_accelerator(sess);
                        let desc = format_session_hardware_desc(sess);
                        let sess_name = sess.name.trim();
                        let sess_prefix = if sess_name.is_empty() {
                            "Managed Colab VM".to_owned()
                        } else {
                            format!("Session '{sess_name}'")
                        };
                        let cu_note = if let Some(rate) = live_cu {
                            format!(" · {rate:.2} CU/hr")
                        } else if let Some((accel, high_mem)) = parsed {
                            let ref_rate = accel.ref_cu_per_hour(high_mem);
                            if ref_rate.is_finite() && ref_rate > 0.0 {
                                format!(" · ~{ref_rate:.2} CU/hr")
                            } else {
                                String::new()
                            }
                        } else {
                            String::new()
                        };
                        ui.push_id(("colab-disconnected", idx, &sess.name, &sess.endpoint), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                design::pill_tag(
                                    ui,
                                    "ACTIVE COLAB VM · BRIDGE DISCONNECTED",
                                    p.amber,
                                    true,
                                    true,
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "{sess_prefix} is still running on {desc}{cu_note} without a live local bridge. Reconnect fast to the warm server or stop the VM to end Compute Unit burn."
                                        ))
                                        .size(11.0_f32)
                                        .color(p.text),
                                    )
                                    .wrap(),
                                );
                                let reconnect_enabled = can_edit
                                    && !self.is_probing()
                                    && !self.busy_stopping
                                    && self.is_signed_in()
                                    && endpoint_ok;
                                if ui
                                    .add_enabled_ui(reconnect_enabled, |ui| {
                                        theme::tinted_btn(ui, "Reconnect Bridge (fast)", p.blue)
                                    })
                                    .inner
                                    .on_hover_text(
                                        "Fast-reattach the local loopback bridge to your warm remote Colab VM (~10s, without re-downloading the model).",
                                    )
                                    .clicked()
                                {
                                    reconnect_target = Some(parsed);
                                }
                                if ui
                                    .add_enabled_ui(can_edit && !self.busy_stopping, |ui| {
                                        theme::tinted_btn(ui, "Stop VM", p.coral)
                                    })
                                    .inner
                                    .on_hover_text(
                                        "Stop the active remote Colab VM immediately to end Compute Unit burn.",
                                    )
                                    .clicked()
                                {
                                    stop_disconnected_vm = true;
                                }
                            });
                        });
                    }
                })
                .response;
            paint_left_accent_spine(ui, disc_resp.rect, p.ink_on(p.amber, disc_fill));
            if stop_disconnected_vm {
                self.trigger_stop(ctx);
            } else if let Some(target) = reconnect_target {
                self.error = None;
                if let Some((accel, high_mem)) = target {
                    if self.accelerator != accel
                        || (accel.supports_high_mem() && self.high_mem != high_mem)
                    {
                        self.on_accelerator_changed(accel, high_mem);
                        changed = true;
                    }
                }
                if self.selected_model_id.trim().is_empty()
                    || self.selected_model_exceeds_memory()
                    || self.selected_model_is_unsupported_fp8()
                {
                    self.pick_default_model_for_accelerator();
                    if self.engine == ColabServingEngine::Ollama
                        || (self.engine == ColabServingEngine::LlamaServer
                            && self.selected_hf_file.is_none())
                    {
                        self.engine = ColabServingEngine::Auto;
                    }
                    changed = true;
                }
                if !self.selected_model_id.trim().is_empty()
                    && endpoint_ok
                    && self.is_signed_in()
                {
                    self.trigger_start(ctx);
                }
            }
        }
        let orphan_sessions: Vec<ColabSessionEntry> = self
            .sessions
            .iter()
            .filter(|s| {
                if !s.is_orphan || !session_entry_is_active(s) {
                    return false;
                }
                if let Some(live_ep) = live_endpoint_id.as_deref() {
                    if !s.endpoint.trim().is_empty() && s.endpoint.trim() == live_ep {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        if !orphan_sessions.is_empty() {
            let mut adopt_target: Option<(ColabAccelerator, bool)> = None;
            ui.add_space(7.0_f32);
            let orphan_fill = p.wash(p.amber);
            let orphan_resp = egui::Frame::new()
                .fill(orphan_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                .corner_radius(8)
                .inner_margin(egui::Margin {
                    left: 13,
                    right: 11,
                    top: 8,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (idx, orphan) in orphan_sessions.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(5.0_f32);
                            design::divider_h(ui);
                            ui.add_space(5.0_f32);
                        }
                        let parsed = parse_session_accelerator(orphan);
                        let desc = format_session_hardware_desc(orphan);
                        ui.push_id(("colab-orphan", idx, &orphan.endpoint), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                design::pill_tag(ui, "ORPHAN COLAB VM", p.amber, true, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "Active unmanaged Colab runtime detected: {desc}. Adopt it in Persona Studio or release it in Colab to prevent idle Compute Unit burn."
                                        ))
                                        .size(11.0_f32)
                                        .color(p.text),
                                    )
                                    .wrap(),
                                );
                                if let Some((accel, high_mem)) = parsed {
                                    let adopt_enabled = can_edit
                                        && !self.is_probing()
                                        && self.is_signed_in()
                                        && endpoint_ok;
                                    if ui
                                        .add_enabled_ui(adopt_enabled, |ui| {
                                            theme::tinted_btn(ui, "Adopt & Use", p.blue)
                                        })
                                        .inner
                                        .on_hover_ui(move |ui| {
                                            let tp = theme::palette(ui);
                                            ui.set_max_width(280.0_f32);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "Switch hardware to {} and adopt this active Colab runtime.",
                                                        accel.short_label(high_mem)
                                                    ))
                                                    .size(12.0_f32)
                                                    .color(tp.text),
                                                )
                                                .wrap(),
                                            );
                                        })
                                        .clicked()
                                    {
                                        adopt_target = Some((accel, high_mem));
                                    }
                                }
                                if theme::ghost_btn(ui, "Manage sessions in Colab ↗")
                                    .on_hover_text(
                                        "Open Google Colab to inspect or terminate unmanaged remote runtimes.",
                                    )
                                    .clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                                        "https://colab.research.google.com/",
                                    ));
                                }
                            });
                        });
                    }
                })
                .response;
            paint_left_accent_spine(ui, orphan_resp.rect, p.ink_on(p.amber, orphan_fill));
            if let Some((accel, high_mem)) = adopt_target {
                self.error = None;
                self.on_accelerator_changed(accel, high_mem);
                if self.selected_model_id.trim().is_empty()
                    || self.selected_model_exceeds_memory()
                    || self.selected_model_is_unsupported_fp8()
                {
                    self.pick_default_model_for_accelerator();
                    if self.engine == ColabServingEngine::Ollama
                        || (self.engine == ColabServingEngine::LlamaServer
                            && self.selected_hf_file.is_none())
                    {
                        self.engine = ColabServingEngine::Auto;
                    }
                }
                changed = true;
                if self.selected_model_needs_hf_token() {
                    self.notice = Some(format!(
                        "Switched hardware to {} for the active Colab runtime. Paste HF_TOKEN or switch to an open model below before starting.",
                        self.accelerator.short_label(self.high_mem)
                    ));
                } else if !self.selected_model_id.trim().is_empty()
                    && endpoint_ok
                    && self.is_signed_in()
                {
                    self.trigger_start(ctx);
                }
            }
        }

        // 2. GPU / TPU / CPU Hardware Selector + Serving Engine Selector
        ui.add_space(7.0_f32);
        let accel_tone = if self.accelerator.is_tpu() {
            p.purple
        } else if self.accelerator.is_gpu() {
            p.green
        } else {
            p.teal
        };
        let mut hw_switch_vm_clicked = false;
        let hw_card = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(9)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let selected_obs_vram = self.observed_vram_gb_for(self.accelerator, self.high_mem);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                    ui.label(design::caption("Colab Hardware Accelerator", p.muted));
                    let ram_gb = self.accelerator.system_ram_gb(self.high_mem);
                    let (cu_hr, cu_is_live) =
                        self.effective_cu_rate_per_hour(self.accelerator, self.high_mem);
                    let rate_str = format_cu_rate_label(cu_hr, cu_is_live);
                    let mem_summary = colab_accel_memory_summary(
                        self.accelerator,
                        self.high_mem,
                        selected_obs_vram,
                    );
                    let mem_note = if mem_summary.is_empty() {
                        format!("{} GB RAM · {rate_str}", fmt_gb(ram_gb))
                    } else {
                        format!("{mem_summary} · {} GB RAM · {rate_str}", fmt_gb(ram_gb))
                    };
                    ui.label(
                        RichText::new(mem_note)
                            .monospace()
                            .size(10.5_f32)
                            .color(p.ink(accel_tone)),
                    );
                    if !standalone_cta
                        && !self.is_selected_running()
                        && !self.selected_model_id.trim().is_empty()
                        && self.is_signed_in()
                        && endpoint_ok
                        && !self.busy_starting
                        && !self.busy_stopping
                        && !self.is_probing()
                    {
                        let hw_lbl = self.accelerator.short_label(self.high_mem);
                        let btn_lbl = if self.cached_live_state.is_some()
                            || self.server_status.as_ref().is_some_and(|s| s.healthy)
                        {
                            format!("Switch VM to {hw_lbl}")
                        } else {
                            format!("Start {hw_lbl} VM")
                        };
                        if ui
                            .add_enabled_ui(can_edit, |ui| {
                                theme::tinted_btn(ui, &btn_lbl, p.accent)
                            })
                            .inner
                            .on_hover_text(
                                "Start or switch the Google Colab VM & model directly (independent of workspace persona state).",
                            )
                            .clicked()
                        {
                            hw_switch_vm_clicked = true;
                        }
                    }
                });

                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 5.0_f32);
                    for choice in HARDWARE_CHOICES {
                        let active = self.accelerator == choice.accelerator
                            && (choice.accelerator != ColabAccelerator::A100
                                || self.high_mem == choice.high_mem);
                        let tone = if choice.accelerator.is_tpu() {
                            p.purple
                        } else if choice.accelerator.is_gpu() {
                            p.green
                        } else {
                            p.teal
                        };
                        let choice_obs_vram =
                            self.observed_vram_gb_for(choice.accelerator, choice.high_mem);
                        let (choice_rate, choice_rate_live) =
                            self.effective_cu_rate_per_hour(choice.accelerator, choice.high_mem);
                        if toggle_chip(ui, choice.label, active, can_edit, tone, p)
                            .on_hover_ui(move |ui| {
                                let tp = theme::palette(ui);
                                ui.set_max_width(340.0_f32);
                                let title = if choice.accelerator == ColabAccelerator::T4 {
                                    if choice.high_mem {
                                        "NVIDIA T4 GPU (16 GB GPU · 15 GB usable VRAM · High-RAM 51 GB)"
                                    } else {
                                        "NVIDIA T4 GPU (16 GB GPU · 15 GB usable VRAM · 12.7 GB RAM)"
                                    }
                                } else {
                                    choice.accelerator.display_label(choice.high_mem)
                                };
                                ui.label(design::semibold(title, 12.0_f32).color(tp.text));
                                let ram = choice.accelerator.system_ram_gb(choice.high_mem);
                                let rate_str = format_cu_rate_label(choice_rate, choice_rate_live);
                                let mem_summary = colab_accel_memory_summary(
                                    choice.accelerator,
                                    choice.high_mem,
                                    choice_obs_vram,
                                );
                                let spec_line = if mem_summary.is_empty() {
                                    format!("{} GB host RAM · {rate_str}", fmt_gb(ram))
                                } else {
                                    format!(
                                        "{mem_summary} · {} GB host RAM · {rate_str}",
                                        fmt_gb(ram)
                                    )
                                };
                                ui.label(
                                    RichText::new(spec_line)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(tp.muted),
                                );
                                ui.label(
                                    RichText::new(
                                        choice.accelerator.capability_tier(choice.high_mem),
                                    )
                                    .size(11.0_f32)
                                    .color(tp.muted),
                                );
                            })
                            .clicked()
                        {
                            self.on_accelerator_changed(choice.accelerator, choice.high_mem);
                            changed = true;
                        }
                    }
                    if self.accelerator.supports_high_mem()
                        && self.accelerator != ColabAccelerator::A100
                    {
                        if toggle_chip(
                            ui,
                            if self.high_mem {
                                "✓ High-RAM"
                            } else {
                                "High-RAM"
                            },
                            self.high_mem,
                            can_edit,
                            p.amber,
                            p,
                        )
                        .on_hover_text("Request High-RAM Colab runtime shape for this accelerator")
                        .clicked()
                        {
                            self.high_mem = !self.high_mem;
                            self.user_edited = true;
                            self.rebuild_ranked();
                            changed = true;
                        }
                    }
                });

                // Honest TPU + GGUF compatibility & capacity callout right below the hardware grid
                if self.accelerator.is_tpu() {
                    ui.add_space(7.0_f32);
                    if self.selected_model_is_gguf() {
                        let mut tpu_switch_l4 = false;
                        let mut tpu_pick_safetensors = false;
                        let tpu_fill = p.wash(p.amber);
                        let tpu_resp = egui::Frame::new()
                            .fill(tpu_fill)
                            .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 7,
                                bottom: 7,
                            })
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    design::pill_tag(ui, "TPU + GGUF", p.amber, true, true);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "TPU + GGUF mismatch: Google Cloud TPUs only accelerate safetensors via vLLM-TPU — GGUF models fall back to slow CPU on TPU VMs. Google Colab TPU capacity is heavily limited (frequently times out or returns 503), whereas L4 24GB allocates in ~3s.",
                                            )
                                            .size(11.0_f32)
                                            .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Switch to L4 24GB", p.green)
                                        })
                                        .inner
                                        .on_hover_text(
                                            "Switch accelerator to NVIDIA L4 24GB for fast CUDA acceleration of GGUF models.",
                                        )
                                        .clicked()
                                    {
                                        tpu_switch_l4 = true;
                                    }
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(
                                                ui,
                                                "Pick TPU safetensors model",
                                                p.purple,
                                            )
                                        })
                                        .inner
                                        .on_hover_text(
                                            "Select a curated safetensors model accelerated natively via vLLM-TPU.",
                                        )
                                        .clicked()
                                    {
                                        tpu_pick_safetensors = true;
                                    }
                                });
                            })
                            .response;
                        paint_left_accent_spine(ui, tpu_resp.rect, p.ink_on(p.amber, tpu_fill));
                        if tpu_switch_l4 {
                            self.on_accelerator_changed(ColabAccelerator::L4, false);
                            changed = true;
                        } else if tpu_pick_safetensors {
                            if let Some(preset) = accelerators::default_preset_for_accelerator(
                                self.accelerator,
                                self.high_mem,
                                ColabServingEngine::VllmTpu,
                            )
                            .or_else(|| {
                                self.curated_presets
                                    .iter()
                                    .find(|pr| {
                                        pr.hf_file.is_none()
                                            && accelerators::preset_compatible_with_accelerator(
                                                pr,
                                                self.accelerator,
                                            )
                                    })
                                    .cloned()
                            }) {
                                self.select_preset(&preset, true);
                                changed = true;
                            }
                        }
                    } else {
                        let info_fill = p.wash(p.teal);
                        let info_resp = egui::Frame::new()
                            .fill(info_fill)
                            .stroke(Stroke::new(1.0_f32, p.border_for(p.teal)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 6,
                                bottom: 6,
                            })
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                    design::pill_tag(ui, "TPU NOTE", p.teal, true, false);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Google Colab TPU capacity is heavily limited and frequently times out or returns 503. Studio probes TPU for 45s (20s if recently unavailable) and automatically falls back to GPU (L4 24GB allocates in ~3s).",
                                            )
                                            .size(11.0_f32)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                            })
                            .response;
                        paint_left_accent_spine(ui, info_resp.rect, p.ink_on(p.teal, info_fill));
                    }
                }

                ui.add_space(8.0_f32);
                let resolved_engine = self.resolved_engine();
                let current_accel = self.accelerator;
                let current_high_mem = self.high_mem;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                    ui.label(
                        design::semibold("Serving engine:", 11.5_f32).color(p.muted),
                    );
                    for eng in ColabServingEngine::ALL {
                        let supported = eng.supports_accelerator(current_accel);
                        let active = self.engine == eng;
                        let eng_resp = toggle_chip(
                            ui,
                            engine_chip_label(eng),
                            active,
                            can_edit && supported,
                            p.teal,
                            p,
                        )
                        .on_hover_ui(move |ui| {
                            let tp = theme::palette(ui);
                            ui.set_max_width(280.0_f32);
                            let msg = if supported {
                                format!(
                                    "Use {} on {}",
                                    eng.label(),
                                    current_accel.short_label(current_high_mem)
                                )
                            } else {
                                format!(
                                    "{} is not supported on {}",
                                    eng.label(),
                                    current_accel.short_label(current_high_mem)
                                )
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(msg).size(12.0_f32).color(tp.text),
                                )
                                .wrap(),
                            );
                        });
                        if eng_resp.clicked() && supported {
                            self.engine = eng;
                            let has_custom = !self.custom_model_input.trim().is_empty();
                            if !has_custom {
                                if eng == ColabServingEngine::LlamaServer
                                    && self.selected_hf_file.is_none()
                                {
                                    if let Some(spec) = self
                                        .ranked
                                        .iter()
                                        .find(|m| m.is_suggested_best)
                                        .or_else(|| {
                                            self.ranked.iter().find(|m| m.estimate.fit.runnable())
                                        })
                                        .or_else(|| self.ranked.first())
                                        .map(|m| m.spec.clone())
                                    {
                                        self.selected_model_id = spec.model_id;
                                        self.selected_hf_repo = Some(spec.hf_repo);
                                        self.selected_hf_file = Some(spec.hf_file);
                                    }
                                } else if eng == ColabServingEngine::VllmTpu
                                    && self.selected_hf_file.is_some()
                                {
                                    if let Some(preset) =
                                        accelerators::default_preset_for_accelerator(
                                            self.accelerator,
                                            self.high_mem,
                                            ColabServingEngine::VllmTpu,
                                        )
                                    {
                                        self.selected_model_id = preset.model_id;
                                        self.selected_hf_repo = Some(preset.hf_repo);
                                        self.selected_hf_file = preset.hf_file;
                                    }
                                } else if eng == ColabServingEngine::Vllm
                                    && self.selected_hf_file.is_some()
                                {
                                    if let Some(preset) =
                                        accelerators::default_preset_for_accelerator(
                                            self.accelerator,
                                            self.high_mem,
                                            ColabServingEngine::Vllm,
                                        )
                                    {
                                        self.selected_model_id = preset.model_id;
                                        self.selected_hf_repo = Some(preset.hf_repo);
                                        self.selected_hf_file = preset.hf_file;
                                    }
                                }
                            }
                            self.user_edited = true;
                            changed = true;
                        }
                    }
                    if self.engine == ColabServingEngine::Auto {
                        ui.label(
                            RichText::new(format!("→ {}", resolved_engine.label()))
                                .monospace()
                                .size(10.5_f32)
                                .color(p.muted),
                        );
                    }
                });

                // 2-Track Truthful Accelerator VRAM/HBM & Stacked Host RAM Readiness Meter
                {
                    let resolved_after = self.resolved_engine();
                    let sel_id = self.selected_model_id.trim();
                    let sel_preset = self.selected_preset();
                    let sel_ranked = (!sel_id.is_empty())
                        .then(|| self.ranked.iter().find(|m| m.spec.model_id == sel_id))
                        .flatten();
                    ui.add_space(7.0_f32);
                    paint_colab_memory_readiness_meter(
                        ui,
                        self.accelerator,
                        self.high_mem,
                        selected_obs_vram,
                        resolved_after,
                        sel_preset,
                        sel_ranked,
                        accel_tone,
                        p,
                        dark,
                    );
                }

                // Proactive FP8-on-T4 / CPU incompatibility banner
                if !self.is_selected_running()
                    && !self.busy_starting
                    && self.selected_model_is_unsupported_fp8()
                {
                    let mut fp8_switch_bf16 = false;
                    let mut fp8_switch_l4 = false;
                    let fp8_msg = if self.accelerator.is_cpu() {
                        "FP8 models are not supported on Colab CPU. Switch to an open GGUF/BF16 model or move to an Ada+ GPU (L4, H100, G4) or Cloud TPU."
                    } else {
                        "NVIDIA T4 (Turing sm_75) does not support native FP8 models. Pick an open BF16/GGUF model or switch to L4 (24G) / TPU."
                    };
                    ui.add_space(7.0_f32);
                    let fp8_fill = p.wash(p.coral);
                    let fp8_resp = egui::Frame::new()
                        .fill(fp8_fill)
                        .stroke(Stroke::new(1.0_f32, p.border_for(p.coral)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin {
                            left: 13,
                            right: 10,
                            top: 7,
                            bottom: 7,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                design::pill_tag(ui, "FP8 UNSUPPORTED", p.coral, true, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(fp8_msg).size(11.0_f32).color(p.text),
                                    )
                                    .wrap(),
                                );
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to open BF16 model", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    fp8_switch_bf16 = true;
                                }
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to L4 (24G)", p.green)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    fp8_switch_l4 = true;
                                }
                            });
                        })
                        .response;
                    paint_left_accent_spine(ui, fp8_resp.rect, p.ink_on(p.coral, fp8_fill));
                    if fp8_switch_bf16 {
                        if let Some(preset) = accelerators::default_preset_for_accelerator(
                            self.accelerator,
                            self.high_mem,
                            ColabServingEngine::Auto,
                        ) {
                            self.select_preset(&preset, true);
                        } else {
                            self.pick_default_model_for_accelerator();
                            self.user_edited = true;
                        }
                        changed = true;
                    } else if fp8_switch_l4 {
                        self.on_accelerator_changed(ColabAccelerator::L4, false);
                        changed = true;
                    }
                }

                // Proactive Model-Too-Large memory warning banner
                if !self.is_selected_running()
                    && !self.busy_starting
                    && self.selected_model_exceeds_memory()
                {
                    let mut pick_fitting = false;
                    let selected_req_gb = self.selected_required_memory_gb();
                    let (mem_label, mem_cap) = self.selected_memory_budget();
                    let accel_lbl = self.accelerator.short_label(self.high_mem);
                    let mem_msg = if let Some(fit_note) = self
                        .ranked
                        .iter()
                        .find(|m| m.spec.model_id == self.selected_model_id.trim())
                        .filter(|m| !m.estimate.fit.runnable() && !m.estimate.fit_note.is_empty())
                        .map(|m| m.estimate.fit_note.as_str())
                    {
                        format!(
                            "Selected model exceeds {accel_lbl} memory: {fit_note}. Pick a smaller model or upgrade your Colab hardware."
                        )
                    } else {
                        let budget_desc = if mem_label == "GPU VRAM" {
                            colab_accel_memory_summary(
                                self.accelerator,
                                self.high_mem,
                                self.observed_vram_gb_for(self.accelerator, self.high_mem),
                            )
                        } else {
                            format!("{} GB {mem_label}", fmt_gb(mem_cap))
                        };
                        format!(
                            "Selected model requires ~{selected_req_gb:.1} GB, exceeding {accel_lbl} ({budget_desc}). Pick a smaller model or upgrade your Colab hardware."
                        )
                    };
                    ui.add_space(7.0_f32);
                    let mem_fill = p.wash(p.coral);
                    let mem_resp = egui::Frame::new()
                        .fill(mem_fill)
                        .stroke(Stroke::new(1.0_f32, p.border_for(p.coral)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin {
                            left: 13,
                            right: 10,
                            top: 7,
                            bottom: 7,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                design::pill_tag(ui, "MODEL TOO LARGE", p.coral, true, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(mem_msg)
                                            .size(11.0_f32)
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Pick fitting model", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    pick_fitting = true;
                                }
                            });
                        })
                        .response;
                    paint_left_accent_spine(ui, mem_resp.rect, p.ink_on(p.coral, mem_fill));
                    if pick_fitting {
                        self.pick_fitting_model_for_accelerator();
                        changed = true;
                    }
                }

                // Proactive Terms & Conditions reminder for paid GPUs / Cloud TPUs / High-RAM
                let requires_paid_tos = self.accelerator.is_tpu()
                    || (self.high_mem && self.accelerator.supports_high_mem())
                    || matches!(
                        self.accelerator,
                        ColabAccelerator::L4
                            | ColabAccelerator::G4
                            | ColabAccelerator::A100
                            | ColabAccelerator::H100
                    );
                if self.is_signed_in() && requires_paid_tos && !self.is_selected_running() {
                    let acct = match &self.auth_status {
                        Some(ColabAuthStatus::SignedIn { email: Some(e), .. })
                            if !e.trim().is_empty() =>
                        {
                            format!(" ({e})")
                        }
                        _ => String::new(),
                    };
                    ui.add_space(7.0_f32);
                    let tos_fill = p.wash(p.amber);
                    let tos_resp = egui::Frame::new()
                        .fill(tos_fill)
                        .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin {
                            left: 13,
                            right: 10,
                            top: 7,
                            bottom: 7,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                design::pill_tag(ui, "TERMS & CONDITIONS", p.amber, true, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "First-time paid GPU/TPU use on this Google account{acct} requires accepting Google Colab Terms of Service once in a browser (if you connect a TPU/GPU notebook there, Studio auto-attaches on Start)."
                                        ))
                                        .size(11.0_f32)
                                        .color(p.text),
                                    )
                                    .wrap(),
                                );
                                if theme::tinted_btn(ui, "Accept Terms in Colab ↗", p.amber)
                                    .on_hover_text(
                                        "Open https://colab.research.google.com/ in your browser to accept Google Colab Terms of Service.",
                                    )
                                    .clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                                        "https://colab.research.google.com/",
                                    ));
                                }
                            });
                        })
                        .response;
                    paint_left_accent_spine(ui, tos_resp.rect, p.ink_on(p.amber, tos_fill));
                }

                // Proactive gated Hugging Face model license / HF_TOKEN alert (presets + custom repos)
                if !self.is_selected_running()
                    && !self.busy_starting
                    && self.selected_model_is_likely_gated()
                {
                    let has_hf_token = runtime::has_effective_hf_token();
                    if !has_hf_token {
                        let model_display = self
                            .selected_preset()
                            .map(|pr| pr.display_name.clone())
                            .unwrap_or_else(|| self.selected_model_id.trim().to_owned());
                        let hf_url = self
                            .hf_repo()
                            .map(|r| format!("https://huggingface.co/{r}"))
                            .or_else(|| {
                                let sel = self.selected_model_id.trim();
                                let cleaned = local_llm::catalog::parse_hf_selector_quant(
                                    strip_hf_prefix(sel),
                                )
                                .0;
                                local_llm::validate_hf_repo(cleaned)
                                    .ok()
                                    .map(|()| format!("https://huggingface.co/{cleaned}"))
                            })
                            .unwrap_or_else(|| "https://huggingface.co/settings/tokens".to_owned());
                        let mut switch_to_open_model = false;
                        let mut hf_token_action = HfTokenAction::None;
                        ui.add_space(6.0_f32);
                        let gate_fill = p.wash(p.amber);
                        let gate_resp = egui::Frame::new()
                            .fill(gate_fill)
                            .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 7,
                                bottom: 7,
                            })
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    design::pill_tag(
                                        ui,
                                        "HF LICENSE / TOKEN REQUIRED",
                                        p.amber,
                                        true,
                                        true,
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{model_display} is likely a gated Hugging Face model and HF_TOKEN is not set. Accept its license on Hugging Face and paste a token below, or switch to an open-access model."
                                            ))
                                            .size(11.0_f32)
                                            .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    if theme::tinted_btn(
                                        ui,
                                        "Open model on Hugging Face ↗",
                                        p.amber,
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(hf_url));
                                    }
                                    if can_edit
                                        && theme::ghost_btn(ui, "Switch to open model").clicked()
                                    {
                                        switch_to_open_model = true;
                                    }
                                });
                                ui.add_space(5.0_f32);
                                ui.push_id("colab-proactive-hf-token", |ui| {
                                    let session_hf_token_set = self.session_hf_token_set;
                                    hf_token_action = paint_hf_token_input_row(
                                        ui,
                                        &mut self.hf_token_input,
                                        session_hf_token_set,
                                        can_edit,
                                        p,
                                    );
                                });
                            })
                            .response;
                        paint_left_accent_spine(ui, gate_resp.rect, p.ink_on(p.amber, gate_fill));
                        if self.apply_hf_token_action(hf_token_action) {
                            changed = true;
                        }
                        if switch_to_open_model {
                            self.pick_open_model_for_accelerator();
                            changed = true;
                        }
                    } else {
                        let mut clear_token = false;
                        let from_env_only =
                            !self.session_hf_token_set && runtime::has_effective_hf_token();
                        ui.add_space(6.0_f32);
                        egui::Frame::new()
                            .fill(p.wash(p.green))
                            .stroke(Stroke::new(1.0_f32, p.border_for(p.green)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                    design::pill_tag(ui, "HF TOKEN ACTIVE", p.green, true, true);
                                    ui.label(
                                        RichText::new(if from_env_only {
                                            "HF_TOKEN active (from env) — unset in your shell environment to remove."
                                        } else {
                                            "Hugging Face token is configured for gated model access."
                                        })
                                        .size(11.0_f32)
                                        .color(p.text),
                                    );
                                    if !from_env_only
                                        && can_edit
                                        && theme::ghost_btn(ui, "Clear").clicked()
                                    {
                                        clear_token = true;
                                    }
                                });
                            });
                        if clear_token && self.apply_hf_token_action(HfTokenAction::Clear) {
                            changed = true;
                        }
                    }
                }
            })
            .response;
        design::specimen_card_chrome(
            ui.painter(),
            hw_card.rect,
            9.0_f32,
            Some(accel_tone),
            p,
            dark,
        );
        if hw_switch_vm_clicked {
            self.trigger_start(ctx);
        }

        // 3. Live Served Models Chips (when bridge is healthy and reports served models)
        let live_served: Vec<String> = self
            .server_status
            .as_ref()
            .filter(|st| st.healthy && !st.served_models.is_empty())
            .map(|st| st.served_models.clone())
            .unwrap_or_default();
        if !live_served.is_empty() {
            ui.add_space(7.0_f32);
            let live_fill = p.wash(p.green);
            let live_resp = egui::Frame::new()
                .fill(live_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.green)))
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 13,
                    right: 10,
                    top: 8,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        design::pill_tag(ui, "LIVE ON BRIDGE", p.green, true, true);
                        ui.label(
                            RichText::new("Served models (click to select):")
                                .size(11.0_f32)
                                .color(p.muted),
                        );
                    });
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                        let live_is_ollama = self.engine == ColabServingEngine::Ollama
                            || self
                                .cached_live_state
                                .as_ref()
                                .is_some_and(|ms| ms.engine == ColabServingEngine::Ollama);
                        for served_id in &live_served {
                            let active = model_id_matches_served(
                                served_id,
                                &self.selected_model_id,
                                live_is_ollama,
                            );
                            if toggle_chip(ui, served_id, active, can_edit, p.green, p)
                                .on_hover_ui(|ui| {
                                    let tp = theme::palette(ui);
                                    ui.set_max_width(300.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "Use live served model '{served_id}' on {}",
                                                self.endpoint_base
                                            ))
                                            .size(12.0_f32)
                                            .color(tp.text),
                                        )
                                        .wrap(),
                                    );
                                })
                                .clicked()
                            {
                                self.select_served_model(served_id.clone(), true);
                                changed = true;
                            }
                        }
                    });
                })
                .response;
            paint_left_accent_spine(ui, live_resp.rect, p.ink_on(p.green, live_fill));
        }

        // 4. Accelerator-Ranked Model Picker (Curated TPU/vLLM Presets + Ranked GGUF + Live HF Search + Custom ID)
        let search_toks = search_tokens(&self.search_query);
        let preset_mem_cap = self.accelerator.accelerator_memory_gb(self.high_mem);
        let presets_for_accel: Vec<ColabPresetModel> = self
            .compatible_presets()
            .into_iter()
            .filter(|pr| preset_matches_tokens(pr, &search_toks))
            .filter(|pr| !self.runnable_only || pr.min_memory_gb <= preset_mem_cap + 0.5)
            .cloned()
            .collect();
        if !presets_for_accel.is_empty() {
            ui.add_space(7.0_f32);
            let preset_tone = if self.accelerator.is_tpu() {
                p.purple
            } else {
                p.teal
            };
            let default_preset_id = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                if self.accelerator.is_tpu() {
                    ColabServingEngine::VllmTpu
                } else {
                    ColabServingEngine::Vllm
                },
            )
            .map(|pr| pr.model_id);
            let has_hf_token = runtime::has_effective_hf_token();
            let mut picked_preset: Option<ColabPresetModel> = None;
            let presets_card = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                        let hdr_label = if self.accelerator.is_tpu() {
                            "Curated TPU / vLLM Models"
                        } else {
                            "Curated vLLM / GPU Models"
                        };
                        ui.label(design::caption(hdr_label, p.ink(preset_tone)));
                        ui.label(
                            RichText::new(format!(
                                "for {}",
                                self.accelerator.short_label(self.high_mem)
                            ))
                            .size(11.0_f32)
                            .color(p.muted),
                        );
                    });
                    ui.add_space(6.0_f32);
                    for (row_idx, preset) in presets_for_accel.iter().enumerate() {
                        if row_idx > 0 {
                            ui.add_space(4.0_f32);
                        }
                        let fits = preset.min_memory_gb <= preset_mem_cap + 0.5;
                        let selected = self.selected_model_id == preset.model_id;
                        let is_recommended =
                            default_preset_id.as_deref() == Some(preset.model_id.as_str());
                        let is_live = self.server_status.as_ref().is_some_and(|st| {
                            if !(st.healthy
                                && st.active_model.as_deref() == Some(preset.model_id.as_str()))
                            {
                                return false;
                            }
                            if st.managed {
                                if let Some(ms) = st.managed_state.as_ref() {
                                    return self.managed_state_matches_target(
                                        ms,
                                        Some(preset.hf_repo.as_str()),
                                        preset.hf_file.as_deref(),
                                    );
                                }
                            }
                            true
                        });
                        if paint_preset_model_row(
                            ui,
                            preset,
                            self.accelerator,
                            selected,
                            is_live,
                            is_recommended,
                            has_hf_token,
                            can_edit,
                            fits,
                            preset_mem_cap,
                            preset_tone,
                            p,
                            dark,
                        ) {
                            picked_preset = Some(preset.clone());
                        }
                    }
                })
                .response;
            design::specimen_card_chrome(ui.painter(), presets_card.rect, 8.0_f32, None, p, dark);
            if let Some(preset) = picked_preset {
                self.select_preset(&preset, true);
                changed = true;
            }
        }

        // Suggested Best GGUF Spotlight (for GPU & CPU)
        if !self.accelerator.is_tpu() {
            if let Some(best) = self.ranked.iter().find(|m| m.is_suggested_best).cloned() {
                ui.add_space(7.0_f32);
                let mut use_and_start_best = false;
                let mut select_best_only = false;
                let best_repo =
                    (!best.spec.hf_repo.trim().is_empty()).then_some(best.spec.hf_repo.trim());
                let best_file =
                    (!best.spec.hf_file.trim().is_empty()).then_some(best.spec.hf_file.trim());
                let best_running = self.server_status.as_ref().is_some_and(|st| {
                    if !(st.healthy
                        && st.active_model.as_deref() == Some(best.spec.model_id.as_str()))
                    {
                        return false;
                    }
                    if st.managed {
                        if let Some(ms) = st.managed_state.as_ref() {
                            return self.managed_state_matches_target(ms, best_repo, best_file);
                        }
                    }
                    true
                });
                let best_resp = egui::Frame::new()
                    .fill(p.wash(p.green))
                    .stroke(Stroke::new(1.0_f32, p.border_for(p.green)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                if best_running {
                                    design::pill_tag(ui, "LIVE NOW", p.green, true, true);
                                } else if self.is_signed_in() && endpoint_ok {
                                    let probing = self.is_probing();
                                    let best_btn_lbl = if probing {
                                        "Checking Colab…"
                                    } else {
                                        "Use & Start"
                                    };
                                    if probing {
                                        design::inline_calm_spinner(ui, 11.0_f32, p.teal);
                                    }
                                    if ui
                                        .add_enabled_ui(can_edit && !probing, |ui| {
                                            theme::tinted_btn(ui, best_btn_lbl, p.green)
                                        })
                                        .inner
                                        .on_hover_text(
                                            "Select this accelerator-matched model and immediately provision & start on Google Colab.",
                                        )
                                        .on_disabled_hover_text(
                                            "Checking Google Colab CLI authentication and loopback bridge status…",
                                        )
                                        .clicked()
                                    {
                                        use_and_start_best = true;
                                    }
                                } else if self.selected_model_id != best.spec.model_id {
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Select best", p.green)
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        select_best_only = true;
                                    }
                                }
                                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    design::pill_tag(ui, "SUGGESTED BEST", p.green, true, false);
                                    ui.add(
                                        egui::Label::new(
                                            design::semibold(&best.spec.display_name, 13.0_f32)
                                                .color(p.text),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                        ui.add_space(2.0_f32);
                        let tok_text = if let Some(m) = best.measured_decode_tok_s {
                            format!("{m:.1} tok/s (measured)")
                        } else {
                            format!("~{:.1} tok/s", best.estimate.estimated_decode_tok_s)
                        };
                        let mem_unit = match best.estimate.fit {
                            ExecutionFit::GpuOptimal => "VRAM",
                            ExecutionFit::GpuPartial => "VRAM+RAM",
                            ExecutionFit::CpuOptimal | ExecutionFit::CpuTight => "RAM",
                            ExecutionFit::TooLarge => {
                                if self.accelerator.is_gpu() {
                                    "VRAM/RAM"
                                } else {
                                    "RAM"
                                }
                            }
                        };
                        let meta = format!(
                            "{tok_text} · {:.1} GB weights · {:.1} GB {mem_unit} · {} · {}K ctx",
                            best.spec.size_gb(),
                            best.estimate.required_memory_gb,
                            best.estimate.fit.label(),
                            best.estimate.recommended_ctx_size / 1024
                        );
                        ui.add(
                            egui::Label::new(RichText::new(meta).size(11.0_f32).color(p.muted))
                                .wrap(),
                        )
                        .on_hover_ui(|ui| {
                            show_colab_benchmark_tooltip(ui, &best, self.accelerator, self.high_mem)
                        });
                    })
                    .response;
                design::specimen_card_chrome(
                    ui.painter(),
                    best_resp.rect,
                    8.0_f32,
                    Some(p.green),
                    p,
                    dark,
                );
                if use_and_start_best {
                    self.select_gguf_spec(&best.spec, true);
                    changed = true;
                    self.trigger_start(ctx);
                } else if select_best_only {
                    self.select_gguf_spec(&best.spec, true);
                    changed = true;
                }
            }
        }

        // Live HF GGUF Search (`design::search_field`) + Sort Tabs + Runnable-only toggle
        ui.add_space(7.0_f32);
        let mut do_search = false;
        let has_query = !self.search_query.trim().is_empty();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let search_lbl = if self.busy_searching {
                    "Searching…"
                } else {
                    "Search HF Hub"
                };
                if ui
                    .add_enabled_ui(can_edit && !self.busy_searching && has_query, |ui| {
                        theme::tinted_btn(ui, search_lbl, p.teal)
                    })
                    .inner
                    .clicked()
                {
                    do_search = true;
                }
                if self.busy_searching {
                    design::inline_calm_spinner(ui, 13.0_f32, p.accent);
                }
                let avail_w = ui.available_width().max(80.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(avail_w, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(avail_w);
                        ui.add_enabled_ui(can_edit && !self.busy_searching, |ui| {
                            let edit_id = ui
                                .id()
                                .with(("studio-search-field", "colab-hf-search"));
                            let had_focus = ui.memory(|m| m.has_focus(edit_id));
                            if design::search_field(
                                ui,
                                &mut self.search_query,
                                "Filter gallery or search HF owner/repo / GGUF…",
                                "colab-hf-search",
                            ) {
                                let trimmed = self.search_query.trim();
                                if trimmed.is_empty() {
                                    self.last_search_query.clear();
                                    self.last_search_ids.clear();
                                } else if trimmed != self.last_search_query {
                                    self.last_search_ids.clear();
                                }
                            }
                            if had_focus
                                && !ui.memory(|m| m.has_focus(edit_id))
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                && !self.search_query.trim().is_empty()
                            {
                                do_search = true;
                            }
                        });
                    },
                );
            });
        });
        if do_search {
            self.trigger_hf_search(ctx);
        }

        ui.add_space(5.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
            design::segmented_tabs(
                ui,
                "colab-model-sort-tabs",
                &mut self.sort_mode,
                &[
                    (SortMode::Recommended, "Recommended", None),
                    (SortMode::FastestTokS, "Fastest", None),
                    (SortMode::HighestQuality, "Quality", None),
                    (SortMode::Smallest, "Smallest", None),
                ],
                None,
            );
            if toggle_chip_sized(
                ui,
                if self.runnable_only {
                    "✓ Runnable only"
                } else {
                    "Runnable only"
                },
                self.runnable_only,
                can_edit,
                p.green,
                p,
                12.5_f32,
                32.0_f32,
                7,
            )
            .on_hover_text("Hide models that exceed the chosen Colab accelerator's VRAM / HBM / RAM")
            .clicked()
            {
                self.runnable_only = !self.runnable_only;
            }
        });

        // Ranked GGUF Model Specimen Gallery
        ui.add_space(6.0_f32);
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

        // One-click safetensors selection when an HF `owner/repo` query has no GGUF files
        let cleaned_query = strip_hf_prefix(&self.search_query);
        let cleaned_search_repo = local_llm::catalog::parse_hf_selector_quant(cleaned_query)
            .0
            .to_owned();
        let search_is_valid_hf_repo = local_llm::validate_hf_repo(&cleaned_search_repo).is_ok();
        let searched_empty_gguf = self.search_query.trim() == self.last_search_query
            && !self.last_search_query.is_empty()
            && self.last_search_ids.is_empty();
        if !self.accelerator.is_cpu()
            && search_is_valid_hf_repo
            && !accelerators::looks_like_gguf_selector(cleaned_query)
            && !self.busy_searching
            && self.last_search_ids.is_empty()
            && (searched_empty_gguf || indices.is_empty())
        {
            let mut use_safetensors_repo = false;
            let st_fill = p.wash(p.teal);
            let st_resp = egui::Frame::new()
                .fill(st_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(p.teal)))
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 13,
                    right: 10,
                    top: 7,
                    bottom: 7,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        design::pill_tag(ui, "HF SAFETENSORS", p.teal, true, true);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "No GGUF files matched '{cleaned_search_repo}'. Serve this Hugging Face repository directly as safetensors:"
                                ))
                                .size(11.0_f32)
                                .color(p.text),
                            )
                            .wrap(),
                        );
                        if ui
                            .add_enabled_ui(can_edit, |ui| {
                                theme::tinted_btn(
                                    ui,
                                    &format!(
                                        "Use '{cleaned_search_repo}' via vLLM / TPU (safetensors)"
                                    ),
                                    p.teal,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            use_safetensors_repo = true;
                        }
                    });
                })
                .response;
            paint_left_accent_spine(ui, st_resp.rect, p.ink_on(p.teal, st_fill));
            ui.add_space(6.0_f32);
            if use_safetensors_repo {
                self.select_custom_model(cleaned_search_repo.clone());
                self.notice = Some(format!(
                    "Selected '{cleaned_search_repo}' for vLLM / TPU (safetensors)."
                ));
                changed = true;
            }
        }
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

        let cur_accel = self.accelerator;
        let cur_high_mem = self.high_mem;
        let mut picked_spec: Option<LocalModelSpec> = None;
        let render_rows = |ui: &mut Ui, picked: &mut Option<LocalModelSpec>| {
            for (row_idx, &idx) in indices.iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(4.0_f32);
                }
                let m = &self.ranked[idx];
                let selected = self.selected_model_id == m.spec.model_id;
                if paint_gguf_specimen_row(
                    ui,
                    m,
                    selected,
                    can_edit,
                    cur_accel,
                    cur_high_mem,
                    p,
                    dark,
                ) {
                    *picked = Some(m.spec.clone());
                }
            }
        };

        if indices.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No matching GGUF models in gallery",
                "Click 'Search HF Hub' above to inspect any Hugging Face repository, or enter a custom model ID below.",
                |_| {},
            );
        } else {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0_f32;
                    if let Some(max_h) = max_list_height {
                        let capped_height = max_h.clamp(190.0_f32, 300.0_f32);
                        egui::ScrollArea::vertical()
                            .id_salt(ui.id().with("colab-gguf-model-scroll"))
                            .min_scrolled_height(capped_height)
                            .max_height(capped_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| render_rows(ui, &mut picked_spec));
                    } else {
                        render_rows(ui, &mut picked_spec);
                    }
                });
        }
        if let Some(spec) = picked_spec {
            self.select_gguf_spec(&spec, true);
            changed = true;
        }

        // Custom Model ID input row
        ui.add_space(6.0_f32);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            ui.label(
                RichText::new("Custom model ID:")
                    .size(11.5_f32)
                    .color(p.muted),
            );
            let is_known_catalog = self.is_known_catalog_model(&self.selected_model_id);
            let mut custom = if !self.custom_model_input.is_empty() {
                self.custom_model_input.clone()
            } else if !is_known_catalog && !self.selected_model_id.trim().is_empty() {
                self.selected_model_id.clone()
            } else {
                String::new()
            };
            if ui
                .add_enabled(
                    can_edit,
                    egui::TextEdit::singleline(&mut custom)
                        .hint_text("e.g. Qwen/Qwen2.5-14B-Instruct, llama3.2:latest, or served ID")
                        .desired_width(ui.available_width().max(110.0_f32)),
                )
                .changed()
            {
                self.select_custom_model(custom);
                changed = true;
            }
        });

        // 5a. Standalone CTA row (used in Create Workspace; Settings modal uses unified footer)
        if standalone_cta {
            ui.add_space(7.0_f32);
            let mut do_start = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
                let already_running = self.is_selected_running();
                let probing = self.is_probing();
                let btn_label = if self.busy_starting {
                    if self.cancel.load(Ordering::Acquire) {
                        "Cancelling…"
                    } else {
                        "Provisioning Colab…"
                    }
                } else if self.busy_stopping {
                    "Stopping Colab…"
                } else if probing {
                    "Checking Colab…"
                } else if already_running {
                    "Running on Colab ✓"
                } else {
                    "Start Colab Runtime"
                };
                let start_enabled = can_edit
                    && !probing
                    && self.is_signed_in()
                    && !self.selected_model_id.trim().is_empty()
                    && !already_running
                    && endpoint_ok;
                let hover_hint = if probing {
                    "Checking Google Colab CLI authentication and loopback bridge status…"
                } else if !self.is_signed_in() {
                    "Sign in with Google Colab CLI above before provisioning a remote runtime."
                } else if !endpoint_ok {
                    "Enter a valid loopback URL (127.0.0.1 or localhost) under Advanced settings."
                } else {
                    "Allocates the selected Google Colab GPU/TPU runtime, boots the inference server, and opens a local loopback bridge."
                };
                let resp = ui
                    .add_enabled_ui(start_enabled, |ui| {
                        theme::tinted_btn(ui, btn_label, p.accent)
                    })
                    .inner
                    .on_hover_text(hover_hint)
                    .on_disabled_hover_text(hover_hint);
                if resp.clicked() {
                    do_start = true;
                }
                if probing || self.busy_starting || self.busy_stopping {
                    design::inline_calm_spinner(
                        ui,
                        12.0_f32,
                        if probing { p.teal } else { p.accent },
                    );
                }
                let selected_display = if self.selected_model_id.trim().is_empty() {
                    "(none)".to_owned()
                } else {
                    self.selected_model_id.clone()
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Selected: {selected_display} · {}",
                            self.accelerator.short_label(self.high_mem)
                        ))
                        .monospace()
                        .size(11.0_f32)
                        .color(p.muted),
                    )
                    .wrap(),
                );
            });
            if do_start {
                self.trigger_start(ctx);
            }
        }

        // 5b. 4-Stage Live Provisioning Progress Card
        if let Some(prog) = self.progress.clone() {
            ui.add_space(7.0_f32);
            let cancelling = self.cancel.load(Ordering::Acquire);
            if paint_provisioning_progress_card(ui, &prog, cancelling, p, dark) {
                self.cancel_start();
            }
        }

        // 5c. Calm Notice
        if let Some(notice) = &self.notice {
            ui.add_space(5.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(notice)
                        .size(11.5_f32)
                        .color(p.ink(p.green)),
                )
                .wrap(),
            );
        }

        // 5d. Bottom Action-Required Error Recovery Card (mirrored here when scrolled down)
        if self.show_error_recovery_card(ui, ctx, can_edit, endpoint_ok, p, "colab-err-bottom") {
            changed = true;
        }

        // 5e. Collapsible Advanced Colab Runtime Settings
        ui.add_space(7.0_f32);
        let adv_resp = ui.collapsing(
            "Advanced Colab settings (loopback port, session name, CLI binary, exit policy)",
            |ui| {
                ui.add_space(3.0_f32);
                let mut do_probe = false;
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        if ui
                            .add_enabled_ui(can_edit, |ui| theme::ghost_btn(ui, "Probe"))
                            .inner
                            .clicked()
                        {
                            do_probe = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            ui.label(
                                RichText::new("Loopback URL")
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                            let url_resp = ui.add_enabled(
                                can_edit,
                                egui::TextEdit::singleline(&mut self.endpoint_base)
                                    .hint_text("http://127.0.0.1:18081/v1")
                                    .desired_width(ui.available_width().max(110.0_f32)),
                            );
                            if url_resp.changed() {
                                self.user_edited = true;
                                self.server_status = None;
                                self.probe_seq = self.probe_seq.wrapping_add(1);
                                changed = true;
                            }
                            if url_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                do_probe = true;
                            }
                        });
                    });
                });
                if do_probe {
                    self.trigger_probe(ctx);
                }

                if let Err(err) = runtime::normalize_colab_endpoint_base(&self.endpoint_base) {
                    ui.add_space(2.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err).size(11.0_f32).color(p.ink(p.coral)),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(5.0_f32);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(
                        RichText::new("Session name")
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    if ui
                        .add_enabled(
                            can_edit,
                            egui::TextEdit::singleline(&mut self.session_name)
                                .hint_text(DEFAULT_COLAB_SESSION_NAME)
                                .desired_width(ui.available_width().max(100.0_f32)),
                        )
                        .changed()
                    {
                        self.user_edited = true;
                        changed = true;
                    }
                });

                ui.add_space(5.0_f32);
                let detected_hint = self
                    .detected_binary
                    .as_ref()
                    .map(|p| format!("Auto-detected: {}", p.display()))
                    .unwrap_or_else(|| "Optional custom path to `colab` binary".to_owned());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(
                        RichText::new("Colab binary")
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    let bin_resp = ui.add_enabled(
                        can_edit,
                        egui::TextEdit::singleline(&mut self.colab_binary)
                            .hint_text(detected_hint)
                            .desired_width(ui.available_width().max(100.0_f32)),
                    );
                    if bin_resp.changed() {
                        self.user_edited = true;
                        changed = true;
                    }
                });

                ui.add_space(5.0_f32);
                if ui
                    .add_enabled(
                        can_edit,
                        egui::Checkbox::new(
                            &mut self.auto_stop_on_exit,
                            "Stop Colab VM when Studio closes",
                        ),
                    )
                    .on_hover_text(
                        "Automatically release the Studio-owned Google Colab VM and SSH/proxy bridge on exit to prevent idle Compute Unit burn.",
                    )
                    .changed()
                {
                    self.user_edited = true;
                    changed = true;
                }
                if !self.auto_stop_on_exit {
                    ui.add_space(5.0_f32);
                    let (warn_rate, warn_live) = self
                        .active_cu_rate()
                        .unwrap_or_else(|| self.selected_cu_rate());
                    let _ = paint_auto_stop_warning(
                        ui,
                        false,
                        can_edit,
                        Some((warn_rate, warn_live)),
                        p,
                    );
                }
            },
        );
        if !self.auto_stop_on_exit && adv_resp.body_returned.is_none() {
            ui.add_space(5.0_f32);
            let (warn_rate, warn_live) = self
                .active_cu_rate()
                .unwrap_or_else(|| self.selected_cu_rate());
            if paint_auto_stop_warning(ui, true, can_edit, Some((warn_rate, warn_live)), p) {
                self.auto_stop_on_exit = true;
                self.user_edited = true;
                changed = true;
            }
        }

        changed
    }

    fn show_error_recovery_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        can_edit: bool,
        endpoint_ok: bool,
        p: theme::Palette,
        id_salt: &str,
    ) -> bool {
        let Some(err) = self.error.clone() else {
            return false;
        };
        ui.add_space(7.0_f32);
        let kind = classify_colab_error_kind(&err);
        let (diag_title, diag_hint) = diagnose_colab_error(&err);
        let detail_text = if diag_hint.is_empty() {
            err.clone()
        } else {
            format!("{diag_hint}\n{err}")
        };

        let mut retry_clicked = false;
        let mut refresh_clicked = false;
        let mut dismiss_clicked = false;
        let mut install_cli_clicked = false;
        let mut sign_in_clicked = false;
        let mut switch_adc_clicked = false;
        let mut switch_oauth_clicked = false;
        let mut switch_t4_clicked = false;
        let mut switch_cpu_clicked = false;
        let mut switch_l4_clicked = false;
        let mut switch_bf16_clicked = false;
        let mut stop_sessions_clicked = false;
        let mut pick_open_model_clicked = false;
        let mut pick_smaller_model_clicked = false;
        let mut copied_notice: Option<&'static str> = None;
        let mut hf_token_action = HfTokenAction::None;

        let can_retry = can_edit
            && !self.is_probing()
            && self.is_signed_in()
            && endpoint_ok
            && !self.selected_model_id.trim().is_empty();
        let auth_mode = self.auth_mode;
        let accelerator = self.accelerator;
        let high_mem = self.high_mem;
        let busy_installing = self.busy_installing;
        let busy_login_start = self.busy_login_start;
        let busy_login_submit = self.busy_login_submit;
        let busy_stopping = self.busy_stopping;
        let has_active_vm = self.cached_live_state.is_some()
            || self.sessions.iter().any(session_entry_is_active)
            || self
                .usage_info
                .as_ref()
                .is_some_and(|u| u.active_assignments > 0);
        let session_hf_token_set = self.session_hf_token_set;
        let hf_url = self
            .hf_repo()
            .map(|r| format!("https://huggingface.co/{r}"))
            .or_else(|| {
                let cleaned = local_llm::catalog::parse_hf_selector_quant(strip_hf_prefix(
                    self.selected_model_id.trim(),
                ))
                .0;
                local_llm::validate_hf_repo(cleaned)
                    .ok()
                    .map(|()| format!("https://huggingface.co/{cleaned}"))
            })
            .unwrap_or_else(|| "https://huggingface.co/settings/tokens".to_owned());

        ui.push_id(id_salt, |ui| {
            design::state_card(
                ui,
                design::StateKind::Error,
                diag_title,
                &detail_text,
                |ui| {
                    if kind == ColabErrorKind::GatedHf {
                        ui.push_id("hf-token-row", |ui| {
                            hf_token_action = paint_hf_token_input_row(
                                ui,
                                &mut self.hf_token_input,
                                session_hf_token_set,
                                can_edit,
                                p,
                            );
                        });
                        ui.add_space(5.0_f32);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        match kind {
                            ColabErrorKind::UvMissing => {
                                if theme::tinted_btn(ui, "Install uv ↗", p.accent)
                                    .on_hover_text(
                                        "Open uv installation instructions (https://docs.astral.sh/uv/getting-started/installation/).",
                                    )
                                    .clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(UV_INSTALL_URL));
                                }
                                if theme::tinted_btn(ui, "Copy pip cmd", p.teal)
                                    .on_hover_text("Copy `pip install google-colab-cli`.")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(PIP_INSTALL_COLAB_CMD.to_owned());
                                    copied_notice = Some(
                                        "Copied `pip install google-colab-cli` to clipboard.",
                                    );
                                }
                            }
                            ColabErrorKind::CliMissing => {
                                if !busy_installing
                                    && ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Install Colab CLI", p.accent)
                                        })
                                        .inner
                                        .clicked()
                                {
                                    install_cli_clicked = true;
                                }
                                if theme::ghost_btn(ui, "Copy pip cmd")
                                    .on_hover_text("Copy `pip install google-colab-cli`.")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(PIP_INSTALL_COLAB_CMD.to_owned());
                                    copied_notice = Some(
                                        "Copied `pip install google-colab-cli` to clipboard.",
                                    );
                                }
                            }
                            ColabErrorKind::KeyringLocked => {
                                if auth_mode != ColabAuthMode::Adc
                                    && ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Switch to ADC", p.teal)
                                        })
                                        .inner
                                        .clicked()
                                {
                                    switch_adc_clicked = true;
                                }
                                if theme::ghost_btn(ui, "Copy gcloud ADC cmd").clicked() {
                                    ui.ctx().copy_text(GCLOUD_ADC_LOGIN_CMD.to_owned());
                                    copied_notice = Some(
                                        "Copied `gcloud auth application-default login` command to clipboard.",
                                    );
                                }
                            }
                            ColabErrorKind::Auth => {
                                if auth_mode == ColabAuthMode::OAuth2 {
                                    if ui
                                        .add_enabled_ui(
                                            can_edit && !busy_login_start && !busy_login_submit,
                                            |ui| theme::tinted_btn(ui, "Sign in", p.green),
                                        )
                                        .inner
                                        .clicked()
                                    {
                                        sign_in_clicked = true;
                                    }
                                } else {
                                    if theme::tinted_btn(ui, "Copy gcloud ADC cmd", p.teal)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(GCLOUD_ADC_LOGIN_CMD.to_owned());
                                        copied_notice = Some(
                                            "Copied `gcloud auth application-default login` command to clipboard.",
                                        );
                                    }
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::ghost_btn(ui, "Switch to OAuth2")
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        switch_oauth_clicked = true;
                                    }
                                }
                            }
                            ColabErrorKind::GatedHf => {
                                if theme::tinted_btn(ui, "Open on Hugging Face ↗", p.amber)
                                    .clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(hf_url.clone()));
                                }
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Pick open model", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    pick_open_model_clicked = true;
                                }
                            }
                            ColabErrorKind::Fp8Unsupported => {
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to open BF16 model", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    switch_bf16_clicked = true;
                                }
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to L4 (24G)", p.green)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    switch_l4_clicked = true;
                                }
                            }
                            ColabErrorKind::SessionLimit412 => {
                                if ui
                                    .add_enabled_ui(can_edit && !busy_stopping, |ui| {
                                        theme::tinted_btn(ui, "Stop active sessions", p.amber)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    stop_sessions_clicked = true;
                                }
                                if theme::ghost_btn(ui, "Manage sessions in Colab ↗").clicked() {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                                        "https://colab.research.google.com/",
                                    ));
                                }
                            }
                            ColabErrorKind::Oom => {
                                if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(
                                            ui,
                                            "Pick smaller runnable model",
                                            p.teal,
                                        )
                                    })
                                    .inner
                                    .clicked()
                                {
                                    pick_smaller_model_clicked = true;
                                }
                            }
                            ColabErrorKind::TosOr503 => {
                                if theme::tinted_btn(ui, "Accept Terms in Colab ↗", p.amber)
                                    .on_hover_text(
                                        "Open https://colab.research.google.com/ in your browser to accept Google Colab Terms of Service or start a matching GPU/TPU runtime (Persona Studio auto-attaches on Retry).",
                                    )
                                    .clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                                        "https://colab.research.google.com/",
                                    ));
                                }
                                if accelerator != ColabAccelerator::T4 || high_mem {
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Switch to T4 (16G)", p.green)
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        switch_t4_clicked = true;
                                    }
                                } else if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to CPU", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    switch_cpu_clicked = true;
                                }
                                if theme::ghost_btn(ui, "Copy Colab URL").clicked() {
                                    ui.ctx().copy_text(
                                        "https://colab.research.google.com/".to_owned(),
                                    );
                                    copied_notice = Some("Copied Colab URL to clipboard.");
                                }
                            }
                            ColabErrorKind::QuotaOr400 => {
                                if accelerator != ColabAccelerator::T4 || high_mem {
                                    if ui
                                        .add_enabled_ui(can_edit, |ui| {
                                            theme::tinted_btn(ui, "Switch to T4 (16G)", p.green)
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        switch_t4_clicked = true;
                                    }
                                } else if ui
                                    .add_enabled_ui(can_edit, |ui| {
                                        theme::tinted_btn(ui, "Switch to CPU", p.teal)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    switch_cpu_clicked = true;
                                }
                                if theme::tinted_btn(ui, "Open Colab Plans ↗", p.amber).clicked() {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                                        "https://colab.research.google.com/signup",
                                    ));
                                }
                            }
                            ColabErrorKind::BridgeFailed => {
                                if ui
                                    .add_enabled_ui(can_retry, |ui| {
                                        theme::tinted_btn(ui, "Reconnect Bridge", p.blue)
                                    })
                                    .inner
                                    .on_hover_text(
                                        "Fast-reattach the local loopback bridge on a fresh kernel without re-downloading the model.",
                                    )
                                    .clicked()
                                {
                                    retry_clicked = true;
                                }
                                if has_active_vm
                                    && ui
                                        .add_enabled_ui(can_edit && !busy_stopping, |ui| {
                                            theme::tinted_btn(ui, "Stop Active VM", p.amber)
                                        })
                                        .inner
                                        .on_hover_text(
                                            "Stop the active remote Colab VM immediately to end Compute Unit burn.",
                                        )
                                        .clicked()
                                {
                                    stop_sessions_clicked = true;
                                }
                            }
                            ColabErrorKind::LoopbackInvalid
                            | ColabErrorKind::Generic => {}
                        }
                        if kind != ColabErrorKind::BridgeFailed
                            && ui
                                .add_enabled_ui(can_retry, |ui| {
                                    theme::tinted_btn(ui, "Retry", p.coral)
                                })
                                .inner
                                .clicked()
                        {
                            retry_clicked = true;
                        }
                        if ui
                            .add_enabled_ui(can_edit, |ui| theme::ghost_btn(ui, "Refresh status"))
                            .inner
                            .clicked()
                        {
                            refresh_clicked = true;
                        }
                        if theme::ghost_btn(ui, "Copy").clicked() {
                            ui.ctx().copy_text(err.clone());
                            copied_notice = Some("Copied error details to clipboard.");
                        }
                        if theme::ghost_btn(ui, "Dismiss").clicked() {
                            dismiss_clicked = true;
                        }
                    });
                },
            );
        });

        let mut changed = false;
        if let Some(note) = copied_notice {
            self.notice = Some(note.to_owned());
        }
        if self.apply_hf_token_action(hf_token_action) {
            changed = true;
        }
        if install_cli_clicked {
            self.trigger_install_cli(ctx);
        } else if switch_adc_clicked {
            self.auth_mode = ColabAuthMode::Adc;
            self.cancel_login();
            self.error = None;
            self.user_edited = true;
            self.trigger_auth_refresh(ctx);
            changed = true;
        } else if switch_oauth_clicked {
            self.auth_mode = ColabAuthMode::OAuth2;
            self.cancel_login();
            self.error = None;
            self.user_edited = true;
            self.trigger_auth_refresh(ctx);
            changed = true;
        } else if sign_in_clicked {
            self.trigger_begin_login(ctx);
        } else if switch_t4_clicked {
            self.error = None;
            self.on_accelerator_changed(ColabAccelerator::T4, false);
            changed = true;
        } else if switch_cpu_clicked {
            self.error = None;
            self.on_accelerator_changed(ColabAccelerator::Cpu, false);
            changed = true;
        } else if switch_l4_clicked {
            self.error = None;
            self.on_accelerator_changed(ColabAccelerator::L4, false);
            changed = true;
        } else if switch_bf16_clicked {
            self.error = None;
            if let Some(preset) = accelerators::default_preset_for_accelerator(
                self.accelerator,
                self.high_mem,
                ColabServingEngine::Auto,
            ) {
                self.select_preset(&preset, true);
            } else {
                self.pick_default_model_for_accelerator();
                self.user_edited = true;
            }
            changed = true;
        } else if stop_sessions_clicked {
            self.trigger_stop(ctx);
        } else if pick_open_model_clicked {
            self.error = None;
            self.pick_open_model_for_accelerator();
            changed = true;
        } else if pick_smaller_model_clicked {
            self.error = None;
            self.pick_smaller_runnable_model();
            changed = true;
        } else if retry_clicked {
            self.trigger_start(ctx);
        } else if refresh_clicked {
            self.error = None;
            self.trigger_refresh_all(ctx);
        } else if dismiss_clicked {
            self.error = None;
        }
        changed
    }

    fn selected_required_memory_gb(&self) -> f64 {
        let sel = self.selected_model_id.trim();
        if sel.is_empty() {
            return 0.0;
        }
        if let Some(p) = self.curated_presets.iter().find(|p| p.model_id == sel) {
            return p.min_memory_gb;
        }
        if let Some(m) = self.ranked.iter().find(|m| m.spec.model_id == sel) {
            return m.estimate.required_memory_gb;
        }
        0.0
    }
}

/// Vector Google Colab dual-infinity/cloud-compute emblem.
fn paint_colab_emblem(ui: &mut Ui, tone: Color32, p: theme::Palette, dark: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let well = p.wash(tone);
    let ink = p.ink_on(tone, well);
    painter.rect(
        rect,
        7.0_f32,
        well,
        Stroke::new(1.0_f32, p.border_for(tone)),
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    let r = 4.6_f32;
    let left_c = Pos2::new(c.x - 3.6_f32, c.y);
    let right_c = Pos2::new(c.x + 3.6_f32, c.y);
    let fill = ink.gamma_multiply(if dark { 0.22_f32 } else { 0.14_f32 });
    painter.circle(left_c, r, fill, Stroke::new(1.4_f32, ink));
    painter.circle(right_c, r, fill, Stroke::new(1.4_f32, ink));
    painter.circle_filled(c, 1.8_f32, ink);
}

fn paint_left_accent_spine(ui: &Ui, rect: Rect, color: Color32) {
    if rect.height() > 14.0_f32 {
        let spine = Rect::from_min_max(
            Pos2::new(rect.left() + 2.0_f32, rect.top() + 5.0_f32),
            Pos2::new(rect.left() + 4.5_f32, rect.bottom() - 5.0_f32),
        );
        ui.painter().rect_filled(spine, 1.5_f32, color);
    }
}

fn fmt_gb(gb: f64) -> String {
    if !gb.is_finite() {
        return "0".to_owned();
    }
    if (gb - gb.round()).abs() < 0.05 {
        format!("{:.0}", gb.round())
    } else if ((gb * 10.0) - (gb * 10.0).round()).abs() < 0.05 {
        format!("{gb:.1}")
    } else {
        format!("{gb:.2}")
    }
}

fn colab_usable_ram_gb(accelerator: ColabAccelerator, high_mem: bool) -> f64 {
    let total = accelerator.system_ram_gb(high_mem);
    ((total * 0.86) * 10.0).round() / 10.0
}

fn colab_usable_accel_memory_gb(
    accelerator: ColabAccelerator,
    high_mem: bool,
    observed_vram_gb: Option<f64>,
) -> f64 {
    let cap = accelerator.accelerator_memory_gb(high_mem);
    if cap <= 0.5 {
        return 0.0;
    }
    if let Some(obs) = observed_vram_gb.filter(|v| v.is_finite() && *v > 0.5) {
        return obs.min(cap);
    }
    if accelerator == ColabAccelerator::T4 {
        // NVIDIA Tesla T4 has 16 GB physical GPU memory (~15360 MiB = 15 GB usable VRAM).
        15.0
    } else {
        cap
    }
}

fn colab_accel_memory_summary(
    accelerator: ColabAccelerator,
    high_mem: bool,
    observed_vram_gb: Option<f64>,
) -> String {
    let cap_gb = accelerator.accelerator_memory_gb(high_mem);
    if accelerator.is_tpu() {
        format!("{} GB HBM", fmt_gb(cap_gb))
    } else if accelerator.is_gpu() {
        let pool = if matches!(accelerator, ColabAccelerator::A100 | ColabAccelerator::H100) {
            "HBM"
        } else {
            "VRAM"
        };
        let usable_gb = colab_usable_accel_memory_gb(accelerator, high_mem, observed_vram_gb);
        if (cap_gb - usable_gb).abs() >= 0.4 {
            format!(
                "{} GB GPU · {} GB usable {pool}",
                fmt_gb(cap_gb),
                fmt_gb(usable_gb)
            )
        } else {
            format!("{} GB {pool}", fmt_gb(cap_gb))
        }
    } else {
        String::new()
    }
}

fn format_cu_rate_label(cu_hr: f64, is_live: bool) -> String {
    if is_live {
        format!("{cu_hr:.2} CU/hr live")
    } else {
        format!("~{cu_hr:.2} CU/hr ref")
    }
}

/// Unmistakable amber inline warning displayed whenever `auto_stop_on_exit` is disabled.
/// Returns `true` when the optional one-click "Enable auto-stop" button is clicked.
fn paint_auto_stop_warning(
    ui: &mut Ui,
    show_enable_btn: bool,
    can_edit: bool,
    cu_rate: Option<(f64, bool)>,
    p: theme::Palette,
) -> bool {
    let mut enable_clicked = false;
    let fill = p.wash(p.amber);
    let warn_text = match cu_rate.filter(|(r, _)| r.is_finite() && *r > 0.0) {
        Some((r, is_live)) => format!(
            "Colab VM stays running & keeps burning compute units ({}) after Studio exits — remember to stop when idle.",
            format_cu_rate_label(r, is_live)
        ),
        None => "Colab VM stays running & keeps burning compute units after Studio exits — remember to stop when idle.".to_owned(),
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
        .corner_radius(7)
        .inner_margin(egui::Margin {
            left: 13,
            right: 10,
            top: 7,
            bottom: 7,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                design::pill_tag(ui, "AUTO-STOP OFF", p.amber, true, true);
                ui.add(
                    egui::Label::new(
                        RichText::new(warn_text)
                            .size(11.0_f32)
                            .color(p.ink_on(p.amber, fill)),
                    )
                    .wrap(),
                );
                if show_enable_btn
                    && ui
                        .add_enabled_ui(can_edit, |ui| {
                            theme::tinted_btn(ui, "Enable auto-stop", p.amber)
                        })
                        .inner
                        .on_hover_text(
                            "Re-enable automatic Colab VM shutdown when Persona Studio closes.",
                        )
                        .clicked()
                {
                    enable_clicked = true;
                }
            });
        })
        .response;
    paint_left_accent_spine(ui, resp.rect, p.ink_on(p.amber, fill));
    enable_clicked
}

fn format_ctx_label(ctx_size: u32) -> String {
    if ctx_size == 0 {
        return "default ctx".to_owned();
    }
    if ctx_size >= 1024 && ctx_size % 1024 == 0 {
        format!("{}K ctx", ctx_size / 1024)
    } else if ctx_size >= 1000 && ctx_size % 1000 == 0 {
        format!("{}K ctx", ctx_size / 1000)
    } else if ctx_size >= 1024 {
        format!("{:.1}K ctx", ctx_size as f64 / 1024.0)
    } else {
        format!("{ctx_size} ctx")
    }
}

fn format_uptime(started_unix: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(started_unix);
    let secs = now.saturating_sub(started_unix);
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{secs}s")
    }
}

struct RunningInstanceCard<'a> {
    status: Option<&'a ColabServerStatus>,
    live_state: Option<&'a ManagedColabState>,
    usage_info: Option<&'a ColabUsageInfo>,
    live_cu_rate: Option<(f64, bool)>,
    endpoint_base: &'a str,
    probing_bridge: bool,
    busy_stopping: bool,
    can_edit: bool,
    selector_differs: bool,
    auto_stop_on_exit: bool,
}

#[derive(Default)]
struct RunningInstanceAction {
    stop_vm: bool,
    use_running: bool,
    copied_model: bool,
}

fn paint_running_instance_card(
    ui: &mut Ui,
    card: RunningInstanceCard<'_>,
    p: theme::Palette,
    dark: bool,
) -> RunningInstanceAction {
    let RunningInstanceCard {
        status,
        live_state,
        usage_info,
        live_cu_rate,
        endpoint_base,
        probing_bridge,
        busy_stopping,
        can_edit,
        selector_differs,
        auto_stop_on_exit,
    } = card;

    let mut action = RunningInstanceAction::default();
    let live_ms = status
        .and_then(|st| st.managed_state.as_ref())
        .or(live_state);
    let healthy = status.is_some_and(|st| st.healthy);
    let status_detail = status
        .map(|st| st.detail.trim())
        .filter(|d| !d.is_empty());
    let detail_busy = status_detail.is_some_and(|d| d.to_ascii_lowercase().contains("busy"));

    let (spine_tone, badge_label, status_note): (Color32, &str, Option<&str>) = if healthy {
        if detail_busy {
            (p.green, "LIVE · BUSY", status_detail)
        } else {
            (p.green, "LIVE", None)
        }
    } else if probing_bridge || status.is_none() {
        (
            p.teal,
            "LIVE · CHECKING",
            Some("Verifying loopback bridge health…"),
        )
    } else {
        let note = status_detail.filter(|d| !d.to_ascii_lowercase().contains("not running"));
        (
            p.amber,
            "LIVE · BUSY",
            note.or(Some("Bridge process is active; server is busy or warming up.")),
        )
    };

    let hw_short = live_ms.map(|ms| ms.accelerator.short_label(ms.high_mem));
    let hw_title = if let Some(ms) = live_ms {
        let short_hw = ms.accelerator.short_label(ms.high_mem);
        match ms
            .remote_gpu_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(short_hw))
        {
            Some(gpu) => format!("{gpu} · {short_hw}"),
            None => short_hw.to_owned(),
        }
    } else {
        "Colab Server".to_owned()
    };

    let vram_chip: Option<String> = live_ms.and_then(|ms| {
        let unit = if ms.accelerator.is_tpu() { "HBM" } else { "VRAM" };
        if let Some(obs) = ms.remote_vram_gb.filter(|v| v.is_finite() && *v > 0.5) {
            Some(format!("{obs:.1} GB {unit}"))
        } else if !ms.accelerator.is_cpu() {
            let cap = ms.accelerator.accelerator_memory_gb(ms.high_mem);
            (cap > 0.5).then(|| format!("{} GB {unit}", fmt_gb(cap)))
        } else {
            None
        }
    });

    let fallback_req_short: Option<String> = live_ms.and_then(|ms| {
        ms.requested_accelerator
            .filter(|&ra| {
                ra != ms.accelerator || ms.requested_high_mem.unwrap_or(false) != ms.high_mem
            })
            .map(|ra| {
                ra.short_label(ms.requested_high_mem.unwrap_or(false))
                    .to_owned()
            })
    });
    let fallback_note: Option<&str> = live_ms
        .and_then(|ms| ms.fallback_note.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let model_id: Option<&str> = status
        .and_then(|st| st.active_model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            live_ms
                .map(|ms| ms.model_id.trim())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            status
                .and_then(|st| st.served_models.first())
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });

    let serving_line: Option<String> = live_ms.map(|ms| {
        let eng = engine_chip_label(ms.engine);
        let ctx_lbl = format_ctx_label(ms.ctx_size);
        let slots = ms.parallel_slots.max(1);
        let slots_lbl = if slots == 1 {
            "1 parallel slot".to_owned()
        } else {
            format!("{slots} parallel slots")
        };
        format!("{eng} · {ctx_lbl} · {slots_lbl}")
    });

    let compute_line: Option<String> = {
        let mut parts = Vec::new();
        if let Some((rate, is_live)) = live_cu_rate.filter(|(r, _)| r.is_finite() && *r > 0.0) {
            parts.push(format_cu_rate_label(rate, is_live));
        }
        let balance_opt = usage_info
            .map(|u| u.balance_compute_units)
            .or_else(|| live_ms.and_then(|ms| ms.cu_balance_snapshot))
            .filter(|b| b.is_finite());
        if let Some(bal) = balance_opt {
            parts.push(format!("{bal:.1} CU left"));
        }
        if let Some(started) = live_ms
            .map(|ms| ms.vm_started_unix.unwrap_or(ms.started_unix))
            .filter(|&ts| ts > 0)
        {
            parts.push(format!("up {}", format_uptime(started)));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    };

    let bridge_line: String = if let Some(ms) = live_ms {
        let ep = if ms.endpoint_base.trim().is_empty() {
            endpoint_base
        } else {
            ms.endpoint_base.trim()
        };
        let sess = ms.colab_session_name.trim();
        if sess.is_empty() {
            format!("{ep} · {}", ms.bridge_kind.label())
        } else {
            format!("{ep} · session '{sess}' · {}", ms.bridge_kind.label())
        }
    } else {
        let ep = status
            .map(|st| st.endpoint_base.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(endpoint_base);
        format!("{ep} · external bridge")
    };

    let can_stop = live_ms.is_some() || status.is_some_and(|st| st.managed);

    let card_resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border_for(spine_tone)))
        .corner_radius(9)
        .inner_margin(egui::Margin {
            left: 15,
            right: 12,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            // Eyebrow caption + right-aligned quick actions
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                ui.label(design::caption("CURRENT RUNNING INSTANCE", p.muted));
                if probing_bridge && !busy_stopping {
                    design::inline_calm_spinner(ui, 11.0_f32, spine_tone);
                }
                if !auto_stop_on_exit {
                    design::pill_tag(ui, "AUTO-STOP OFF", p.amber, true, true).on_hover_text(
                        "Colab VM stays running & burning Compute Units after Studio exits.",
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if can_stop {
                        let stop_lbl = if busy_stopping {
                            "Stopping…"
                        } else {
                            "Stop VM"
                        };
                        if ui
                            .add_enabled_ui(can_edit && !busy_stopping, |ui| {
                                theme::tinted_btn(ui, stop_lbl, p.coral)
                            })
                            .inner
                            .on_hover_text(
                                "Terminate the local bridge and release the remote Google Colab VM to stop Compute Unit billing.",
                            )
                            .clicked()
                        {
                            action.stop_vm = true;
                        }
                    }
                    if selector_differs {
                        let use_lbl = match hw_short {
                            Some(hw) => format!("Use running {hw}"),
                            None => "Use running model".to_owned(),
                        };
                        if ui
                            .add_enabled_ui(can_edit, |ui| {
                                theme::tinted_btn(ui, &use_lbl, p.green)
                            })
                            .inner
                            .on_hover_text(
                                "Align the hardware and model selector below with this currently running Colab instance.",
                            )
                            .clicked()
                        {
                            action.use_running = true;
                        }
                    }
                });
            });

            ui.add_space(5.0_f32);

            // Header row: ● LIVE badge + bold hardware name + VRAM chip + optional FALLBACK pill
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                design::pill_tag(ui, badge_label, spine_tone, true, true);
                ui.label(design::semibold(&hw_title, 13.5_f32).color(p.text));
                if let Some(vram) = vram_chip.as_deref() {
                    design::pill_tag(ui, vram, p.teal, true, false);
                }
                if let Some(req_short) = fallback_req_short.as_deref() {
                    let fb_pill = design::pill_tag(
                        ui,
                        &format!("FALLBACK ← {req_short}"),
                        p.amber,
                        true,
                        true,
                    );
                    if let Some(note) = fallback_note {
                        fb_pill.on_hover_text(note);
                    } else {
                        fb_pill.on_hover_text(
                            "Requested accelerator was unavailable; running on assigned fallback hardware.",
                        );
                    }
                }
            });

            if let Some(note) = status_note {
                ui.add_space(3.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(note)
                            .size(11.0_f32)
                            .color(p.ink_on(spine_tone, p.panel)),
                    )
                    .wrap(),
                );
            }

            ui.add_space(7.0_f32);
            design::divider_h(ui);
            ui.add_space(6.0_f32);

            // Clean key-value detail rows
            let key_w = 64.0_f32;
            let paint_kv_row = |ui: &mut Ui, key: &str, value: &str, copy_btn: bool| -> bool {
                let mut copied = false;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 2.0_f32);
                    ui.allocate_ui_with_layout(
                        egui::vec2(key_w, 16.0_f32),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(design::semibold(key, 11.0_f32).color(p.muted));
                        },
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 2.0_f32);
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(value)
                                    .monospace()
                                    .size(if copy_btn { 11.5_f32 } else { 11.0_f32 })
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                        if copy_btn {
                            resp.on_hover_text(value);
                            if theme::ghost_btn(ui, "Copy")
                                .on_hover_text("Copy full model ID to clipboard")
                                .clicked()
                            {
                                ui.ctx().copy_text(value.to_owned());
                                copied = true;
                            }
                        }
                    });
                });
                copied
            };

            if let Some(mid) = model_id {
                if paint_kv_row(ui, "Model", mid, true) {
                    action.copied_model = true;
                }
                ui.add_space(3.0_f32);
            }
            if let Some(serving) = serving_line.as_deref() {
                let _ = paint_kv_row(ui, "Serving", serving, false);
                ui.add_space(3.0_f32);
            }
            if let Some(compute) = compute_line.as_deref() {
                let _ = paint_kv_row(ui, "Compute", compute, false);
                ui.add_space(3.0_f32);
            }
            let _ = paint_kv_row(ui, "Bridge", &bridge_line, false);

            // Optional fallback note callout cleanly underneath when present
            if fallback_req_short.is_some() || fallback_note.is_some() {
                ui.add_space(7.0_f32);
                let fb_fill = p.wash(p.amber);
                let body = match (fallback_req_short.as_deref(), fallback_note) {
                    (Some(req), Some(note)) => {
                        format!("Running on assigned {hw_title} (requested {req}). {note}")
                    }
                    (Some(req), None) => {
                        format!("Requested {req} was unavailable; running on assigned {hw_title}.")
                    }
                    (None, Some(note)) => note.to_owned(),
                    (None, None) => String::new(),
                };
                let fb_resp = egui::Frame::new()
                    .fill(fb_fill)
                    .stroke(Stroke::new(1.0_f32, p.border_for(p.amber)))
                    .corner_radius(6)
                    .inner_margin(egui::Margin {
                        left: 11,
                        right: 9,
                        top: 6,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(body)
                                    .size(11.0_f32)
                                    .color(p.ink_on(p.amber, fb_fill)),
                            )
                            .wrap(),
                        );
                    })
                    .response;
                paint_left_accent_spine(ui, fb_resp.rect, p.ink_on(p.amber, fb_fill));
            }
        })
        .response;

    design::specimen_card_chrome(
        ui.painter(),
        card_resp.rect,
        9.0_f32,
        Some(spine_tone),
        p,
        dark,
    );
    paint_left_accent_spine(ui, card_resp.rect, p.ink_on(spine_tone, p.panel));
    action
}

struct SessionStatusStrip<'a> {
    status: Option<&'a ColabServerStatus>,
    live_state: Option<&'a ManagedColabState>,
    sessions: &'a [ColabSessionEntry],
    endpoint_base: &'a str,
    live_cu_rate: Option<(f64, bool)>,
    probing_bridge: bool,
    busy_starting: bool,
    busy_stopping: bool,
    auto_stop_on_exit: bool,
    can_edit: bool,
}

fn paint_session_status_strip(
    ui: &mut Ui,
    strip: SessionStatusStrip<'_>,
    p: theme::Palette,
) -> bool {
    let SessionStatusStrip {
        status,
        live_state,
        sessions,
        endpoint_base,
        live_cu_rate,
        probing_bridge,
        busy_starting,
        busy_stopping,
        auto_stop_on_exit,
        can_edit,
    } = strip;
    let mut stop_clicked = false;
    let mut fallback_pill: Option<(String, Option<String>)> = None;
    let push_managed_parts = |ms: &ManagedColabState,
                              parts: &mut Vec<String>,
                              fallback_pill: &mut Option<(String, Option<String>)>| {
        let active_short = ms.accelerator.short_label(ms.high_mem);
        let hw_lbl = ms
            .remote_gpu_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|gpu| {
                if gpu.eq_ignore_ascii_case(active_short) {
                    active_short.to_owned()
                } else {
                    format!("{active_short} · {gpu}")
                }
            })
            .unwrap_or_else(|| active_short.to_owned());
        parts.push(hw_lbl);
        if let Some(req_acc) = ms.requested_accelerator.filter(|&ra| {
            ra != ms.accelerator || ms.requested_high_mem.unwrap_or(false) != ms.high_mem
        }) {
            let req_short = req_acc.short_label(ms.requested_high_mem.unwrap_or(false));
            *fallback_pill = Some((format!("FALLBACK ← {req_short}"), ms.fallback_note.clone()));
        }
        parts.push(ms.bridge_kind.label().to_owned());
    };
    let (dot_tone, label, items): (Color32, &str, Vec<String>) = if busy_starting {
        (
            p.accent,
            "STARTING",
            vec!["Provisioning Colab runtime & local bridge…".to_owned()],
        )
    } else {
        match status {
            Some(st) if st.healthy => {
                let mut parts = Vec::new();
                if let Some(ms) = st.managed_state.as_ref().or(live_state) {
                    push_managed_parts(ms, &mut parts, &mut fallback_pill);
                }
                if let Some((rate, is_live)) =
                    live_cu_rate.filter(|(r, _)| r.is_finite() && *r > 0.0)
                {
                    parts.push(format_cu_rate_label(rate, is_live));
                }
                parts.push(st.endpoint_base.clone());
                if let Some(model) = st
                    .active_model
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| live_state.map(|m| m.model_id.as_str()))
                {
                    parts.push(model.to_owned());
                }
                let lbl = if st.detail.to_ascii_lowercase().contains("busy") {
                    "LIVE · BUSY"
                } else {
                    "LIVE"
                };
                (p.green, lbl, parts)
            }
            Some(st) if live_state.is_some() => {
                let mut parts = Vec::new();
                if let Some(ms) = live_state {
                    push_managed_parts(ms, &mut parts, &mut fallback_pill);
                    if let Some((rate, is_live)) =
                        live_cu_rate.filter(|(r, _)| r.is_finite() && *r > 0.0)
                    {
                        parts.push(format_cu_rate_label(rate, is_live));
                    }
                    parts.push(if ms.endpoint_base.trim().is_empty() {
                        endpoint_base.to_owned()
                    } else {
                        ms.endpoint_base.clone()
                    });
                    if !ms.model_id.trim().is_empty() {
                        parts.push(ms.model_id.clone());
                    }
                }
                let trimmed_detail = st.detail.trim();
                if !trimmed_detail.is_empty()
                    && !trimmed_detail.to_ascii_lowercase().contains("not running")
                {
                    parts.push(trimmed_detail.to_owned());
                }
                if probing_bridge {
                    (p.teal, "LIVE (probing…)", parts)
                } else {
                    (p.amber, "LIVE · BUSY", parts)
                }
            }
            None if live_state.is_some() => {
                let mut parts = Vec::new();
                if let Some(ms) = live_state {
                    push_managed_parts(ms, &mut parts, &mut fallback_pill);
                    if let Some((rate, is_live)) =
                        live_cu_rate.filter(|(r, _)| r.is_finite() && *r > 0.0)
                    {
                        parts.push(format_cu_rate_label(rate, is_live));
                    }
                    parts.push(if ms.endpoint_base.trim().is_empty() {
                        endpoint_base.to_owned()
                    } else {
                        ms.endpoint_base.clone()
                    });
                    if !ms.model_id.trim().is_empty() {
                        parts.push(ms.model_id.clone());
                    }
                }
                (p.teal, "LIVE (probing…)", parts)
            }
            Some(st) => {
                let mut parts = vec![endpoint_base.to_owned()];
                if !st.detail.trim().is_empty() {
                    parts.push(st.detail.clone());
                }
                (p.amber, "STOPPED", parts)
            }
            None => (
                p.teal,
                "PROBING",
                vec![format!("Checking loopback bridge at {endpoint_base}…")],
            ),
        }
    };

    let has_stoppable = status.is_some_and(|st| st.healthy && st.managed)
        || live_state.is_some()
        || sessions.iter().any(|s| !s.is_orphan);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0_f32), Sense::hover());
        let dot_ink = p.ink(dot_tone);
        ui.painter()
            .circle_filled(dot_rect.center(), 4.5_f32, dot_ink.gamma_multiply(0.24_f32));
        ui.painter().circle_filled(dot_rect.center(), 2.6_f32, dot_ink);
        ui.label(design::mono_bold(label, 11.0_f32).color(dot_ink));
        if probing_bridge && !busy_starting && !busy_stopping {
            design::inline_calm_spinner(ui, 11.0_f32, p.teal);
        }
        if let Some((fb_tag, fb_note)) = fallback_pill {
            let resp = design::pill_tag(ui, &fb_tag, p.amber, true, true);
            if let Some(note) = fb_note.as_deref().filter(|s| !s.trim().is_empty()) {
                resp.on_hover_text(note);
            } else {
                resp.on_hover_text(
                    "Requested accelerator timed out or lacked capacity; automatically fell back to this active Colab runtime.",
                );
            }
        }
        for item in items {
            ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
            ui.add(
                egui::Label::new(
                    RichText::new(item)
                        .monospace()
                        .size(11.0_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
        if !sessions.is_empty() {
            let tag = format!(
                "{} VM{}",
                sessions.len(),
                if sessions.len() == 1 { "" } else { "s" }
            );
            design::pill_tag(ui, &tag, p.teal, true, false).on_hover_ui(|ui| {
                let tp = theme::palette(ui);
                ui.set_max_width(340.0_f32);
                ui.label(
                    design::semibold("Active Google Colab Runtimes", 12.0_f32).color(tp.text),
                );
                for s in sessions {
                    let orphan = if s.is_orphan { " [orphan]" } else { "" };
                    let line = format!(
                        "{} · {} ({}){} — {}",
                        s.name,
                        s.hardware,
                        s.variant,
                        orphan,
                        s.status.as_deref().unwrap_or("active")
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(line)
                                .monospace()
                                .size(11.0_f32)
                                .color(if s.is_orphan {
                                    tp.ink(tp.amber)
                                } else {
                                    tp.muted
                                }),
                        )
                        .wrap(),
                    );
                }
            });
        }
        if !auto_stop_on_exit {
            design::pill_tag(ui, "AUTO-STOP OFF", p.amber, true, true).on_hover_text(
                "Colab VM stays running & keeps burning compute units after Studio exits — remember to stop when idle.",
            );
        }
        if has_stoppable {
            let stop_lbl = if busy_stopping {
                "Stopping VM…"
            } else {
                "Stop Session & Release VM"
            };
            if ui
                .add_enabled_ui(can_edit && !busy_stopping, |ui| {
                    theme::tinted_btn(ui, stop_lbl, p.coral)
                })
                .inner
                .on_hover_text(
                    "Terminate the local SSH tunnel / kernel proxy and release the Google Colab remote runtime to stop Compute Unit consumption.",
                )
                .clicked()
            {
                stop_clicked = true;
            }
        }
    });
    stop_clicked
}

/// 2-track truthful Colab Accelerator (VRAM / HBM) & stacked Host RAM Readiness Meter
/// (`VM OS reserve | Model RAM | Headroom`), matching `local_llm_ui`'s pool-truthful standard.
#[allow(clippy::too_many_arguments)]
fn paint_colab_memory_readiness_meter(
    ui: &mut Ui,
    accelerator: ColabAccelerator,
    high_mem: bool,
    observed_vram_gb: Option<f64>,
    resolved_engine: ColabServingEngine,
    selected_preset: Option<&ColabPresetModel>,
    selected_ranked: Option<&RankedLocalModel>,
    accel_tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let accel_cap_gb = accelerator.accelerator_memory_gb(high_mem);
    let accel_usable_gb =
        colab_usable_accel_memory_gb(accelerator, high_mem, observed_vram_gb);
    let has_distinct_usable = (accel_cap_gb - accel_usable_gb).abs() >= 0.4;
    let accel_meter_cap_gb = if has_distinct_usable {
        accel_usable_gb
    } else {
        accel_cap_gb
    };
    let accel_cap_unit = if has_distinct_usable {
        format!("{} GB usable", fmt_gb(accel_usable_gb))
    } else {
        format!("{} GB", fmt_gb(accel_cap_gb))
    };
    let accel_capacity_desc = colab_accel_memory_summary(accelerator, high_mem, observed_vram_gb);
    let ram_total_gb = accelerator.system_ram_gb(high_mem).max(0.1);
    let ram_avail_gb = colab_usable_ram_gb(accelerator, high_mem).clamp(0.0, ram_total_gb);
    let os_used_gb = (ram_total_gb - ram_avail_gb).max(0.0);
    let has_accel_mem = !accelerator.is_cpu() && accel_cap_gb > 0.5;
    let accel_mem_title: &'static str = if accelerator.is_tpu() {
        "TPU HBM"
    } else if matches!(accelerator, ColabAccelerator::A100 | ColabAccelerator::H100) {
        "GPU HBM"
    } else {
        "GPU VRAM"
    };

    let (
        accel_used_gb,
        accel_overflow,
        accel_bar_tone,
        accel_note,
        accel_idle_for_gguf,
        ram_used_gb,
        ram_overflow,
        ram_bar_tone,
    ): (f64, bool, Color32, String, bool, f64, bool, Color32) =
        if let Some(preset) = selected_preset {
            let req = preset.min_memory_gb;
            if has_accel_mem {
                let overflow = req > accel_cap_gb + 0.5;
                let bar_tone = if overflow {
                    p.coral
                } else if req > accel_meter_cap_gb * 0.88 {
                    p.amber
                } else {
                    accel_tone
                };
                let eng_tag = if accelerator.is_tpu() {
                    "vLLM-TPU"
                } else {
                    "vLLM"
                };
                let note = if overflow {
                    format!("{req:.1} / {accel_cap_unit} · exceeds")
                } else {
                    format!("{req:.1} / {accel_cap_unit} · {eng_tag}")
                };
                (req, overflow, bar_tone, note, false, 0.0, false, p.green)
            } else {
                let overflow = req > ram_avail_gb;
                let tone = if overflow { p.coral } else { p.amber };
                (
                    0.0,
                    false,
                    accel_tone,
                    String::new(),
                    false,
                    req,
                    overflow,
                    tone,
                )
            }
        } else if let Some(m) = selected_ranked {
            let req = m.estimate.required_memory_gb;
            let fit = m.estimate.fit;
            let gpu_pct = m.estimate.gpu_offload_pct;
            if accelerator.is_tpu() {
                let overflow = !fit.runnable() || req > ram_avail_gb;
                let tone = match fit {
                    ExecutionFit::CpuOptimal => p.teal,
                    ExecutionFit::CpuTight => p.amber,
                    _ => p.coral,
                };
                (
                    0.0,
                    false,
                    p.muted,
                    format!("Idle (Host CPU GGUF) · {} GB", fmt_gb(accel_cap_gb)),
                    true,
                    req,
                    overflow,
                    tone,
                )
            } else if has_accel_mem {
                match fit {
                    ExecutionFit::GpuOptimal => (
                        req,
                        false,
                        p.green,
                        format!("{req:.1} / {accel_cap_unit} · 100% GPU"),
                        false,
                        0.0,
                        false,
                        p.green,
                    ),
                    ExecutionFit::GpuPartial => {
                        let v_used = (req * (f64::from(gpu_pct) / 100.0)).min(accel_meter_cap_gb);
                        let r_used = (req - v_used).max(0.0);
                        let r_over = r_used > ram_avail_gb;
                        (
                            v_used,
                            false,
                            p.amber,
                            format!("{v_used:.1} / {accel_cap_unit} · {gpu_pct}% GPU"),
                            false,
                            r_used,
                            r_over,
                            if r_over { p.coral } else { p.amber },
                        )
                    }
                    ExecutionFit::TooLarge => {
                        let r_spill = (req - accel_meter_cap_gb).max(0.0);
                        (
                            req,
                            true,
                            p.coral,
                            format!("{req:.1} GB · exceeds {accel_cap_unit}"),
                            false,
                            r_spill,
                            true,
                            p.coral,
                        )
                    }
                    ExecutionFit::CpuOptimal | ExecutionFit::CpuTight => {
                        let r_over = req > ram_avail_gb;
                        (
                            0.0,
                            false,
                            p.muted,
                            format!("0.0 / {accel_cap_unit} · CPU"),
                            false,
                            req,
                            r_over,
                            if r_over {
                                p.coral
                            } else if fit == ExecutionFit::CpuOptimal {
                                p.teal
                            } else {
                                p.amber
                            },
                        )
                    }
                }
            } else {
                let overflow = !fit.runnable() || req > ram_avail_gb;
                let tone = match fit {
                    ExecutionFit::CpuOptimal => p.green,
                    ExecutionFit::CpuTight => p.amber,
                    _ => p.coral,
                };
                (
                    0.0,
                    false,
                    accel_tone,
                    String::new(),
                    false,
                    req,
                    overflow,
                    tone,
                )
            }
        } else {
            let idle_gguf =
                accelerator.is_tpu() && resolved_engine == ColabServingEngine::LlamaServer;
            let note = if idle_gguf {
                format!("Idle (Host CPU GGUF) · {} GB", fmt_gb(accel_cap_gb))
            } else if has_accel_mem {
                if has_distinct_usable {
                    format!(
                        "{} GB usable / {} GB",
                        fmt_gb(accel_usable_gb),
                        fmt_gb(accel_cap_gb)
                    )
                } else {
                    format!("{} GB available", fmt_gb(accel_cap_gb))
                }
            } else {
                String::new()
            };
            (
                0.0,
                false,
                accel_tone,
                note,
                idle_gguf,
                0.0,
                false,
                p.accent,
            )
        };

    let paint_accel_track = |ui: &mut Ui| {
        let ratio = if accel_meter_cap_gb > 0.05 {
            (accel_used_gb / accel_meter_cap_gb) as f32
        } else {
            0.0_f32
        };
        let fill_frac = ratio.clamp(0.0_f32, 1.0_f32);
        let bar_ink = p.ink(if accel_overflow { p.coral } else { accel_bar_tone });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0_f32;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&accel_note)
                                .monospace()
                                .size(11.0_f32)
                                .color(if accel_overflow {
                                    p.ink(p.coral)
                                } else {
                                    p.muted
                                }),
                        )
                        .truncate(),
                    );
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.label(design::mono_bold(accel_mem_title, 11.0_f32).color(p.text));
                    });
                });
            });
            let w = ui.available_width().max(40.0_f32);
            let (rect, bar_resp) = ui.allocate_exact_size(egui::vec2(w, 7.0_f32), Sense::hover());
            let painter = ui.painter();
            let track_bg = if dark { p.plinth } else { p.header };
            painter.rect(
                rect,
                3.5_f32,
                track_bg,
                Stroke::new(
                    0.75_f32,
                    if accel_overflow {
                        p.border_for(p.coral)
                    } else {
                        p.hairline
                    },
                ),
                egui::StrokeKind::Inside,
            );
            if fill_frac > 0.005_f32 {
                let fill_w = (rect.width() * fill_frac).max(6.0_f32).min(rect.width());
                let fill_rect =
                    Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
                painter.rect_filled(fill_rect, 3.5_f32, bar_ink);
            }
            let engine_lbl = resolved_engine.label();
            let cap_desc_hover = accel_capacity_desc.clone();
            bar_resp.on_hover_ui(move |ui| {
                let tp = theme::palette(ui);
                ui.set_max_width(330.0_f32);
                ui.label(
                    design::semibold(format!("{accel_mem_title} pool breakdown"), 12.0_f32)
                        .color(tp.text),
                );
                ui.label(
                    RichText::new(format!(
                        "Accelerator capacity: {cap_desc_hover} · Engine: {engine_lbl}"
                    ))
                    .monospace()
                    .size(11.0_f32)
                    .color(tp.muted),
                );
                if accel_idle_for_gguf {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "GGUF models execute via llama-server on the TPU VM's host CPU RAM. Pick a curated vLLM-TPU preset to run directly on TPU HBM.",
                            )
                            .size(11.5_f32)
                            .color(tp.muted),
                        )
                        .wrap(),
                    );
                } else if accel_used_gb > 0.0 {
                    ui.label(
                        RichText::new(format!("Estimated model footprint: {accel_used_gb:.1} GB"))
                            .monospace()
                            .size(11.0_f32)
                            .color(if accel_overflow {
                                tp.ink(tp.coral)
                            } else {
                                tp.text
                            }),
                    );
                    if accel_overflow {
                        let over = (accel_used_gb - accel_meter_cap_gb).max(0.0);
                        ui.label(
                            RichText::new(format!(
                                "Exceeds {accel_mem_title} by {over:.1} GB"
                            ))
                            .monospace()
                            .size(11.0_f32)
                            .color(tp.ink(tp.coral)),
                        );
                    } else {
                        let headroom = (accel_meter_cap_gb - accel_used_gb).max(0.0);
                        ui.label(
                            RichText::new(format!("KV & runtime headroom: {headroom:.1} GB"))
                                .monospace()
                                .size(11.0_f32)
                                .color(tp.muted),
                        );
                    }
                }
            });
        });
    };

    let paint_ram_track = |ui: &mut Ui| {
        let right_note = if ram_used_gb > 0.0 {
            format!(
                "Model: {ram_used_gb:.1} GB · {ram_avail_gb:.1} GB usable / {} GB",
                fmt_gb(ram_total_gb)
            )
        } else {
            format!("{ram_avail_gb:.1} GB usable / {} GB", fmt_gb(ram_total_gb))
        };
        let model_ink = p.ink(if ram_overflow { p.coral } else { ram_bar_tone });
        let os_fill = p
            .muted
            .gamma_multiply(if dark { 0.42_f32 } else { 0.34_f32 });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0_f32;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&right_note)
                                .monospace()
                                .size(11.0_f32)
                                .color(if ram_overflow {
                                    p.ink(p.coral)
                                } else {
                                    p.muted
                                }),
                        )
                        .truncate(),
                    );
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.label(design::mono_bold("HOST RAM", 11.0_f32).color(p.text));
                    });
                });
            });
            let w = ui.available_width().max(40.0_f32);
            let (rect, bar_resp) = ui.allocate_exact_size(egui::vec2(w, 7.0_f32), Sense::hover());
            let painter = ui.painter();
            let track_bg = if dark { p.plinth } else { p.header };
            painter.rect_filled(rect, 3.5_f32, track_bg);

            let os_frac = (os_used_gb / ram_total_gb) as f32;
            let model_frac = (ram_used_gb / ram_total_gb) as f32;
            let mut os_w = (rect.width() * os_frac.clamp(0.0_f32, 1.0_f32)).min(rect.width());
            if ram_overflow && rect.width() - os_w < 10.0_f32 {
                os_w = (rect.width() - 10.0_f32).max(0.0_f32);
            }
            if os_w > 1.0_f32 {
                let os_rect = Rect::from_min_size(rect.min, egui::vec2(os_w, rect.height()));
                let os_corners = egui::CornerRadius {
                    nw: 3,
                    sw: 3,
                    ne: if ram_used_gb > 0.0 { 0 } else { 3 },
                    se: if ram_used_gb > 0.0 { 0 } else { 3 },
                };
                painter.rect_filled(os_rect, os_corners, os_fill);
            }
            if ram_used_gb > 0.0 {
                let model_left = rect.left() + os_w;
                let max_model_w = (rect.right() - model_left).max(0.0_f32);
                let model_w = if ram_overflow {
                    max_model_w
                } else {
                    (rect.width() * model_frac.clamp(0.0_f32, 1.0_f32))
                        .max(4.0_f32)
                        .min(max_model_w)
                };
                if model_w > 0.5_f32 {
                    let model_rect = Rect::from_min_size(
                        Pos2::new(model_left, rect.top()),
                        egui::vec2(model_w, rect.height()),
                    );
                    let model_corners = egui::CornerRadius {
                        nw: if os_w > 1.0_f32 { 0 } else { 3 },
                        sw: if os_w > 1.0_f32 { 0 } else { 3 },
                        ne: 3,
                        se: 3,
                    };
                    painter.rect_filled(model_rect, model_corners, model_ink);
                }
                if os_w > 2.0_f32 && model_left < rect.right() - 1.0_f32 {
                    painter.line_segment(
                        [
                            Pos2::new(model_left, rect.top() + 0.5_f32),
                            Pos2::new(model_left, rect.bottom() - 0.5_f32),
                        ],
                        Stroke::new(1.0_f32, p.panel),
                    );
                }
            }
            painter.rect_stroke(
                rect,
                3.5_f32,
                Stroke::new(
                    0.75_f32,
                    if ram_overflow {
                        p.border_for(p.coral)
                    } else {
                        p.hairline
                    },
                ),
                egui::StrokeKind::Inside,
            );

            let headroom_gb = (ram_avail_gb - ram_used_gb).max(0.0);
            let over_gb = (ram_used_gb - ram_avail_gb).max(0.0);
            bar_resp.on_hover_ui(move |ui| {
                let tp = theme::palette(ui);
                ui.set_max_width(310.0_f32);
                ui.label(
                    design::semibold("Colab VM Host RAM breakdown", 12.0_f32).color(tp.text),
                );
                ui.label(
                    RichText::new(format!("VM OS & Jupyter reserve: ~{os_used_gb:.1} GB"))
                        .monospace()
                        .size(11.0_f32)
                        .color(tp.muted),
                );
                if ram_used_gb > 0.0 {
                    ui.label(
                        RichText::new(format!("Model host RAM placement: {ram_used_gb:.1} GB"))
                            .monospace()
                            .size(11.0_f32)
                            .color(if ram_overflow {
                                tp.ink(tp.coral)
                            } else {
                                tp.text
                            }),
                    );
                }
                if ram_overflow {
                    ui.label(
                        RichText::new(format!(
                            "Exceeds usable RAM by {over_gb:.1} GB ({ram_avail_gb:.1} usable / {} GB)",
                            fmt_gb(ram_total_gb)
                        ))
                        .monospace()
                        .size(11.0_f32)
                        .color(tp.ink(tp.coral)),
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "Free headroom after load: {headroom_gb:.1} GB ({ram_avail_gb:.1} / {} GB)",
                            fmt_gb(ram_total_gb)
                        ))
                        .monospace()
                        .size(11.0_f32)
                        .color(tp.muted),
                    );
                }
            });
        });
    };

    let avail_w = ui.available_width();
    if has_accel_mem && avail_w >= 460.0_f32 {
        let gutter = 22.0_f32;
        let col_w = ((avail_w - gutter) * 0.5_f32).floor().max(120.0_f32);
        let prev_spacing_x = ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0_f32;
            let left_resp = ui.allocate_ui_with_layout(
                egui::vec2(col_w, 0.0_f32),
                egui::Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.x = prev_spacing_x;
                    ui.set_width(col_w);
                    paint_accel_track(ui);
                },
            );
            let (gutter_rect, _) =
                ui.allocate_exact_size(egui::vec2(gutter, 1.0_f32), Sense::hover());
            let right_resp = ui.allocate_ui_with_layout(
                egui::vec2(col_w, 0.0_f32),
                egui::Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.x = prev_spacing_x;
                    ui.set_width(col_w);
                    paint_ram_track(ui);
                },
            );
            let top = left_resp
                .response
                .rect
                .top()
                .min(right_resp.response.rect.top())
                + 1.0_f32;
            let bottom = left_resp
                .response
                .rect
                .bottom()
                .max(right_resp.response.rect.bottom())
                - 1.0_f32;
            if bottom > top {
                let div_x = gutter_rect.center().x.round() + 0.5_f32;
                ui.painter().line_segment(
                    [Pos2::new(div_x, top), Pos2::new(div_x, bottom)],
                    Stroke::new(1.0_f32, p.hairline),
                );
            }
        });
    } else {
        if has_accel_mem {
            paint_accel_track(ui);
            ui.add_space(5.0_f32);
        }
        paint_ram_track(ui);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_preset_model_row(
    ui: &mut Ui,
    preset: &ColabPresetModel,
    accelerator: ColabAccelerator,
    selected: bool,
    is_live: bool,
    is_recommended: bool,
    has_hf_token: bool,
    editable: bool,
    fits: bool,
    mem_cap: f64,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let accel_compat = accelerators::preset_compatible_with_accelerator(preset, accelerator);
    let usable = fits && accel_compat;
    let is_gated = accelerators::model_looks_likely_gated(&preset.hf_repo, Some(&preset.notes))
        || accelerators::model_looks_likely_gated(&preset.model_id, None);
    let pool_unit = if accelerator.is_tpu()
        || matches!(accelerator, ColabAccelerator::A100 | ColabAccelerator::H100)
    {
        "HBM"
    } else {
        "VRAM"
    };
    let bar_tone = if !usable {
        p.coral
    } else if mem_cap > 0.5 && preset.min_memory_gb > mem_cap * 0.88 {
        p.amber
    } else if is_recommended {
        p.green
    } else {
        tone
    };
    let resolved_engine = preset.recommended_engine.resolve(
        accelerator,
        preset.hf_file.is_some(),
        &preset.model_id,
    );

    let base_fill = if selected {
        p.wash(tone)
    } else if is_recommended && usable {
        p.field
            .lerp_to_gamma(p.green, if dark { 0.055_f32 } else { 0.038_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let base_stroke = if selected {
        Stroke::new(1.1_f32, p.border_for(tone))
    } else if is_recommended && usable {
        Stroke::new(0.9_f32, p.border_for(p.green))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };

    ui.push_id(("colab-preset", &preset.model_id), |ui| {
        let mut prepared = egui::Frame::new()
            .fill(base_fill)
            .stroke(base_stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin {
                left: 11,
                right: 10,
                top: 7,
                bottom: 7,
            })
            .begin(ui);
        {
            let ui = &mut prepared.content_ui;
            ui.set_min_width(ui.available_width());
            ui.style_mut().interaction.selectable_labels = false;

            let show_two_col = ui.available_width() >= 340.0_f32;
            let right_col_w = 132.0_f32;

            let draw_telemetry_lane = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                    let (top_text, top_col) = if !accel_compat {
                        let lbl = if !accelerator.supports_fp8()
                            && accelerators::model_looks_fp8(&preset.model_id, Some(&preset.quant))
                        {
                            "No FP8 on HW"
                        } else {
                            "Incompatible"
                        };
                        (lbl.to_owned(), p.ink(p.coral))
                    } else if !fits {
                        (format!("Exceeds {pool_unit}"), p.ink(p.coral))
                    } else {
                        (
                            format!("{:.1}B · {}", preset.params_b, preset.quant),
                            p.text,
                        )
                    };
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(design::mono_bold(top_text, 11.5_f32).color(top_col));
                    });
                    // 4px truthful accelerator HBM/VRAM fit bar scaled against the actual pool capacity.
                    let bar_w = ui.available_width().max(48.0_f32);
                    let (bar_rect, _) =
                        ui.allocate_exact_size(egui::vec2(bar_w, 4.0_f32), Sense::hover());
                    let track_bg = if dark { p.plinth } else { p.header };
                    ui.painter().rect_filled(bar_rect, 2.0_f32, track_bg);
                    let ratio = if mem_cap > 0.05 {
                        (preset.min_memory_gb / mem_cap) as f32
                    } else {
                        1.0_f32
                    };
                    let fill_w = (bar_rect.width() * ratio.clamp(0.06_f32, 1.0_f32))
                        .min(bar_rect.width());
                    ui.painter().rect_filled(
                        Rect::from_min_size(bar_rect.min, egui::vec2(fill_w, bar_rect.height())),
                        2.0_f32,
                        p.ink(bar_tone),
                    );
                    let mem_line = format!(
                        "{} / {} GB {pool_unit}",
                        fmt_gb(preset.min_memory_gb),
                        fmt_gb(mem_cap)
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(mem_line)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(if usable { p.muted } else { p.ink(p.coral) }),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
            };

            let draw_identity_lane = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 2.0_f32);
                        let marker = if selected { "●" } else { "○" };
                        ui.label(
                            design::semibold(marker, 13.0_f32).color(if selected {
                                p.ink(if is_recommended { p.green } else { tone })
                            } else {
                                p.muted
                            }),
                        );
                        ui.label(
                            design::semibold(&preset.display_name, 13.0_f32)
                                .color(if usable { p.text } else { p.muted }),
                        );
                        if is_live {
                            design::pill_tag(ui, "LIVE", p.green, true, true);
                        } else if is_recommended && usable {
                            design::pill_tag(ui, "BEST", p.green, true, false);
                        }
                        design::pill_tag(
                            ui,
                            engine_chip_label(resolved_engine),
                            if usable { tone } else { p.coral },
                            true,
                            false,
                        );
                        if !accel_compat {
                            let badge = if !accelerator.supports_fp8()
                                && accelerators::model_looks_fp8(
                                    &preset.model_id,
                                    Some(&preset.quant),
                                )
                            {
                                "NO FP8"
                            } else {
                                "INCOMPATIBLE"
                            };
                            design::pill_tag(ui, badge, p.coral, true, true);
                        } else if is_gated && !has_hf_token {
                            design::pill_tag(ui, "HF TOKEN", p.amber, true, false);
                        }
                    });
                    if !preset.notes.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(preset.notes.trim())
                                    .size(11.0_f32)
                                    .color(p.muted),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                });
            };

            if show_two_col {
                let avail = ui.available_width();
                let left_w = (avail - right_col_w - 10.0_f32).max(120.0_f32);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 0.0_f32),
                        egui::Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_min_width(left_w);
                            draw_identity_lane(ui);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_col_w, 0.0_f32),
                        egui::Layout::top_down(Align::RIGHT),
                        |ui| {
                            ui.set_min_width(right_col_w);
                            draw_telemetry_lane(ui);
                        },
                    );
                });
            } else {
                draw_identity_lane(ui);
                ui.add_space(4.0_f32);
                draw_telemetry_lane(ui);
            }
        }
        let row_resp = prepared.allocate_space(ui);
        let mut interact = ui.interact(
            row_resp.rect,
            ui.id().with("colab-preset-click"),
            Sense::click(),
        );
        if editable {
            interact = interact.on_hover_cursor(egui::CursorIcon::PointingHand);
            if !selected && (interact.hovered() || ui.rect_contains_pointer(row_resp.rect)) {
                prepared.frame.fill =
                    p.hover.gamma_multiply(if dark { 0.78_f32 } else { 0.68_f32 });
                prepared.frame.stroke = Stroke::new(
                    1.0_f32,
                    p.border.lerp_to_gamma(p.muted, 0.45_f32),
                );
            }
        }
        prepared.paint(ui);
        if (is_recommended && usable) || selected {
            let spine_col = if is_recommended && usable {
                p.ink(p.green)
            } else {
                p.ink(tone)
            };
            paint_left_accent_spine(ui, row_resp.rect, spine_col);
        }
        interact = interact.on_hover_ui(|ui| {
            show_preset_tooltip(
                ui,
                preset,
                resolved_engine,
                pool_unit,
                mem_cap,
                fits,
                accel_compat,
                is_gated,
            )
        });
        editable && interact.clicked()
    })
    .inner
}

/// Structured 2-column GGUF model specimen row with constraining-pool 4px memory-fit bar
/// and aligned right tok/s + runtime memory telemetry. Returns `true` when clicked.
#[allow(clippy::too_many_arguments)]
fn paint_gguf_specimen_row(
    ui: &mut Ui,
    m: &RankedLocalModel,
    selected: bool,
    editable: bool,
    accelerator: ColabAccelerator,
    high_mem: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let runnable = m.estimate.fit.runnable();
    let fit_tone = match m.estimate.fit {
        ExecutionFit::GpuOptimal => p.green,
        ExecutionFit::CpuOptimal => p.teal,
        ExecutionFit::GpuPartial | ExecutionFit::CpuTight => p.amber,
        ExecutionFit::TooLarge => p.coral,
    };
    // On Cloud TPU, GGUF executes via llama-server on the VM's host CPU RAM (matching rank_models_for_colab_with_running).
    let has_gpu_for_gguf = accelerator.is_gpu();
    let vram_gb = if has_gpu_for_gguf {
        accelerator.accelerator_memory_gb(high_mem)
    } else {
        0.0
    };
    let usable_ram_gb = colab_usable_ram_gb(accelerator, high_mem);

    let mem_line = match m.estimate.fit {
        ExecutionFit::GpuOptimal => format!("{:.1} GB VRAM · GPU", m.estimate.required_memory_gb),
        ExecutionFit::GpuPartial => format!("{:.1} GB Hybrid", m.estimate.required_memory_gb),
        ExecutionFit::CpuOptimal => {
            if accelerator.is_tpu() {
                format!("{:.1} GB Host RAM", m.estimate.required_memory_gb)
            } else {
                format!("{:.1} GB RAM · CPU", m.estimate.required_memory_gb)
            }
        }
        ExecutionFit::CpuTight => {
            if accelerator.is_tpu() {
                format!("{:.1} GB Host · Tight", m.estimate.required_memory_gb)
            } else {
                format!("{:.1} GB RAM · Tight", m.estimate.required_memory_gb)
            }
        }
        ExecutionFit::TooLarge => format!(
            "{:.1} GB {}",
            m.estimate.required_memory_gb,
            if has_gpu_for_gguf {
                "VRAM/RAM"
            } else if accelerator.is_tpu() {
                "Host RAM"
            } else {
                "RAM"
            }
        ),
    };
    let constraining_pool_gb = match m.estimate.fit {
        ExecutionFit::GpuOptimal => vram_gb,
        ExecutionFit::CpuOptimal | ExecutionFit::CpuTight => usable_ram_gb,
        ExecutionFit::GpuPartial => vram_gb + usable_ram_gb,
        ExecutionFit::TooLarge => {
            if has_gpu_for_gguf && vram_gb > 0.0 {
                vram_gb + usable_ram_gb
            } else {
                usable_ram_gb
            }
        }
    };

    let base_fill = if selected {
        p.wash(p.teal)
    } else if m.is_suggested_best {
        p.field
            .lerp_to_gamma(p.green, if dark { 0.055_f32 } else { 0.038_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let base_stroke = if selected {
        Stroke::new(1.1_f32, p.border_for(p.teal))
    } else if m.is_suggested_best {
        Stroke::new(0.9_f32, p.border_for(p.green))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };

    ui.push_id(("colab-gguf", &m.spec.model_id), |ui| {
        let mut prepared = egui::Frame::new()
            .fill(base_fill)
            .stroke(base_stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin {
                left: 11,
                right: 10,
                top: 7,
                bottom: 7,
            })
            .begin(ui);
        {
            let ui = &mut prepared.content_ui;
            ui.set_min_width(ui.available_width());
            ui.style_mut().interaction.selectable_labels = false;

            let show_two_col = ui.available_width() >= 340.0_f32;
            let right_col_w = 132.0_f32;
            let draw_telemetry_lane = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                    let (tps_text, tps_col) = if !runnable {
                        ("Exceeds mem".to_owned(), p.ink(p.coral))
                    } else if let Some(meas) = m.measured_decode_tok_s {
                        (format!("{meas:.1} tok/s ✓"), p.ink(p.green))
                    } else {
                        (
                            format!("~{:.1} tok/s", m.estimate.estimated_decode_tok_s),
                            p.text,
                        )
                    };
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(design::mono_bold(tps_text, 11.5_f32).color(tps_col));
                    });
                    // Inline 4px memory-fit bar scaled against this row's actual constraining memory pool.
                    let bar_w = ui.available_width().max(48.0_f32);
                    let (bar_rect, _) =
                        ui.allocate_exact_size(egui::vec2(bar_w, 4.0_f32), Sense::hover());
                    let track_bg = if dark { p.plinth } else { p.header };
                    ui.painter().rect_filled(bar_rect, 2.0_f32, track_bg);
                    let ratio = if constraining_pool_gb > 0.05 {
                        (m.estimate.required_memory_gb / constraining_pool_gb) as f32
                    } else {
                        1.0_f32
                    };
                    let fill_w = (bar_rect.width() * ratio.clamp(0.06_f32, 1.0_f32))
                        .min(bar_rect.width());
                    ui.painter().rect_filled(
                        Rect::from_min_size(bar_rect.min, egui::vec2(fill_w, bar_rect.height())),
                        2.0_f32,
                        p.ink(fit_tone),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&mem_line)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(if runnable { p.muted } else { p.ink(p.coral) }),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
            };

            let draw_identity_lane = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 2.0);
                        let marker = if selected { "●" } else { "○" };
                        ui.label(
                            design::semibold(marker, 13.0_f32).color(if selected {
                                p.ink(if m.is_suggested_best { p.green } else { p.teal })
                            } else {
                                p.muted
                            }),
                        );
                        ui.label(
                            design::semibold(&m.spec.display_name, 13.0_f32)
                                .color(if runnable { p.text } else { p.muted }),
                        );
                        if m.running {
                            design::pill_tag(ui, "LIVE", p.green, true, true);
                        } else if m.is_suggested_best {
                            design::pill_tag(ui, "BEST", p.green, true, false);
                        }
                    });
                    let params = if m.spec.is_moe() {
                        format!(
                            "{:.1}B ({:.1}B MoE)",
                            m.spec.total_params_b, m.spec.active_params_b
                        )
                    } else {
                        format!("{:.1}B", m.spec.total_params_b)
                    };
                    let mut detail = format!(
                        "{} · {} · {:.1} GB dl · {}K ctx",
                        m.spec.quant,
                        params,
                        m.spec.size_gb(),
                        m.estimate.recommended_ctx_size / 1024
                    );
                    if !runnable && !m.estimate.fit_note.is_empty() {
                        detail.push_str(" · ");
                        detail.push_str(&m.estimate.fit_note);
                    } else if m.measured_decode_tok_s.is_some() {
                        detail.push_str(" · measured");
                    } else if accelerator.is_tpu() {
                        detail.push_str(" · Host-CPU fallback");
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(detail)
                                .size(11.0_f32)
                                .color(if runnable { p.muted } else { p.ink(p.coral) }),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });
            };

            if show_two_col {
                let avail = ui.available_width();
                let left_w = (avail - right_col_w - 10.0_f32).max(120.0_f32);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 0.0_f32),
                        egui::Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_min_width(left_w);
                            draw_identity_lane(ui);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_col_w, 0.0_f32),
                        egui::Layout::top_down(Align::RIGHT),
                        |ui| {
                            ui.set_min_width(right_col_w);
                            draw_telemetry_lane(ui);
                        },
                    );
                });
            } else {
                draw_identity_lane(ui);
                ui.add_space(4.0_f32);
                draw_telemetry_lane(ui);
            }
        }
        let row_resp = prepared.allocate_space(ui);
        let mut interact = ui.interact(
            row_resp.rect,
            ui.id().with("colab-gguf-click"),
            Sense::click(),
        );
        if editable {
            interact = interact.on_hover_cursor(egui::CursorIcon::PointingHand);
            if !selected && (interact.hovered() || ui.rect_contains_pointer(row_resp.rect)) {
                prepared.frame.fill =
                    p.hover.gamma_multiply(if dark { 0.78_f32 } else { 0.68_f32 });
                prepared.frame.stroke = Stroke::new(
                    1.0_f32,
                    p.border.lerp_to_gamma(p.muted, 0.45_f32),
                );
            }
        }
        prepared.paint(ui);
        if m.is_suggested_best || selected {
            let spine_col = if m.is_suggested_best {
                p.ink(p.green)
            } else {
                p.ink(p.teal)
            };
            paint_left_accent_spine(ui, row_resp.rect, spine_col);
        }
        interact = interact.on_hover_ui(|ui| {
            show_colab_benchmark_tooltip(ui, m, accelerator, high_mem)
        });
        editable && interact.clicked()
    })
    .inner
}

#[allow(clippy::too_many_arguments)]
fn show_preset_tooltip(
    ui: &mut Ui,
    preset: &ColabPresetModel,
    resolved_engine: ColabServingEngine,
    pool_unit: &str,
    mem_cap: f64,
    fits: bool,
    accel_compat: bool,
    is_gated: bool,
) {
    let tp = theme::palette(ui);
    ui.set_max_width(340.0_f32);
    ui.label(design::semibold(&preset.display_name, 12.0_f32).color(tp.text));
    ui.label(
        RichText::new(format!("Repo: {}", preset.hf_repo))
            .monospace()
            .size(11.0_f32)
            .color(tp.muted),
    );
    ui.label(
        RichText::new(format!(
            "Weights: ~{:.1} GB ({:.1}B · {}) · Engine: {}",
            preset.size_gb,
            preset.params_b,
            preset.quant,
            resolved_engine.label()
        ))
        .monospace()
        .size(11.0_f32)
        .color(tp.muted),
    );
    ui.label(
        RichText::new(format!(
            "Memory requirement: min {} GB / {} GB {pool_unit}",
            fmt_gb(preset.min_memory_gb),
            fmt_gb(mem_cap)
        ))
        .monospace()
        .size(11.0_f32)
        .color(if fits && accel_compat {
            tp.muted
        } else {
            tp.ink(tp.coral)
        }),
    );
    if is_gated {
        ui.label(
            RichText::new("Gated Hugging Face repository — requires license acceptance & HF_TOKEN.")
                .size(11.0_f32)
                .color(tp.ink(tp.amber)),
        );
    }
    if !preset.notes.trim().is_empty() {
        ui.add_space(3.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(preset.notes.trim())
                    .size(11.5_f32)
                    .color(tp.text),
            )
            .wrap(),
        );
    }
}

fn show_colab_benchmark_tooltip(
    ui: &mut Ui,
    m: &RankedLocalModel,
    accelerator: ColabAccelerator,
    high_mem: bool,
) {
    let tp = theme::palette(ui);
    ui.set_max_width(340.0_f32);
    let mut lines = Vec::new();
    if !m.spec.hf_repo.trim().is_empty() {
        lines.push(format!("Repo: {}", m.spec.hf_repo));
    }
    lines.push(format!("Target VM: {}", accelerator.short_label(high_mem)));
    if let Some(meas) = m.measured_decode_tok_s {
        lines.push(format!("Measured on Colab: {meas:.1} tok/s decode"));
        lines.push(format!(
            "Estimated baseline: ~{:.1} tok/s decode · ~{:.0} tok/s prefill",
            m.estimate.estimated_decode_tok_s, m.estimate.estimated_prefill_tok_s
        ));
    } else if m.estimate.fit.runnable() {
        lines.push(format!(
            "Estimated throughput: ~{:.1} tok/s decode · ~{:.0} tok/s prefill",
            m.estimate.estimated_decode_tok_s, m.estimate.estimated_prefill_tok_s
        ));
    }
    if !m.estimate.fit_note.is_empty() {
        lines.push(format!("Fit: {}", m.estimate.fit_note));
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
    ui.add(
        egui::Label::new(
            RichText::new(lines.join("\n"))
                .size(12.0_f32)
                .color(tp.text),
        )
        .wrap(),
    );
}

/// 4-stage live Colab provisioning progress card (`01 Auth & CLI -> 02 Allocate GPU/TPU -> 03 Load Model -> 04 Bridge Live`).
/// Returns `true` when Cancel is clicked.
fn paint_provisioning_progress_card(
    ui: &mut Ui,
    prog: &ColabProgress,
    cancelling: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let stage_l = prog.stage.to_ascii_lowercase();
    let msg_l = prog.message.to_ascii_lowercase();
    let detail_trimmed = prog
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_fallback_stage = stage_l.contains("fallback")
        || msg_l.contains("fallback")
        || msg_l.contains("fell back")
        || detail_trimmed.is_some_and(|d| {
            let dl = d.to_ascii_lowercase();
            dl.contains("fell back") || dl.contains("fallback") || dl.contains("timed out")
        });
    let active_stage: usize = if stage_l == "ready"
        || stage_l.starts_with("bridge")
        || stage_l.contains("tunnel")
        || stage_l.contains("proxy")
        || stage_l.contains("live")
        || msg_l.contains("bridge")
        || msg_l.contains("tunnel")
    {
        3
    } else if stage_l == "model_resolve"
        || stage_l == "remote_bootstrap"
        || stage_l == "remote_ready"
        || stage_l.contains("bootstrap")
        || stage_l.contains("load")
        || stage_l.contains("server")
        || stage_l.contains("download")
        || msg_l.contains("loading model")
    {
        2
    } else if stage_l.starts_with("session")
        || stage_l == "tpu_prepare"
        || stage_l.contains("alloc")
        || stage_l.contains("vm")
        || stage_l.contains("gpu")
        || stage_l.contains("tpu")
        || stage_l.contains("runtime")
    {
        1
    } else {
        0
    };

    let progress_tone = if cancelling || is_fallback_stage {
        p.amber
    } else {
        p.accent
    };

    let mut cancel_clicked = false;
    let card_resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(
            1.0_f32,
            if is_fallback_stage {
                p.border_for(p.amber)
            } else {
                p.border
            },
        ))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            let stages = [
                ("01", "Auth & CLI"),
                ("02", "Allocate GPU/TPU"),
                ("03", "Load Model"),
                ("04", "Bridge Live"),
            ];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                for (idx, (num, title)) in stages.iter().enumerate() {
                    if idx > 0 {
                        ui.label(RichText::new("→").size(11.0_f32).color(p.muted));
                    }
                    if idx < active_stage {
                        ui.label(
                            design::mono_bold(format!("✓ {title}"), 11.0_f32)
                                .color(p.ink(p.green)),
                        );
                    } else if idx == active_stage {
                        design::inline_calm_spinner(ui, 11.0_f32, progress_tone);
                        ui.label(
                            design::mono_bold(format!("{num} {title}"), 11.0_f32)
                                .color(p.ink(progress_tone)),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!("{num} {title}"))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        );
                    }
                }
                if is_fallback_stage && !cancelling {
                    design::pill_tag(ui, "FALLBACK", p.amber, true, true);
                }
            });

            ui.add_space(7.0_f32);

            let track_w = ui.available_width().max(60.0_f32);
            let (track_rect, _) =
                ui.allocate_exact_size(egui::vec2(track_w, 8.0_f32), Sense::hover());
            let painter = ui.painter();
            let track_bg = if dark { p.plinth } else { p.header };
            painter.rect(
                track_rect,
                4.0_f32,
                track_bg,
                Stroke::new(0.75_f32, p.hairline),
                egui::StrokeKind::Inside,
            );
            let fill_col = p.ink(progress_tone);
            let frac = prog.pct.filter(|v| v.is_finite()).map(|v| {
                if v > 1.0_f32 {
                    (v / 100.0_f32).clamp(0.0_f32, 1.0_f32)
                } else {
                    v.clamp(0.0_f32, 1.0_f32)
                }
            });
            if let Some(pct) = frac {
                let fill_w = (track_rect.width() * pct)
                    .max(6.0_f32)
                    .min(track_rect.width());
                let fill_rect =
                    Rect::from_min_size(track_rect.min, egui::vec2(fill_w, track_rect.height()));
                painter.rect_filled(fill_rect, 4.0_f32, fill_col);
                if fill_rect.width() > 8.0_f32 {
                    painter.line_segment(
                        [
                            Pos2::new(fill_rect.left() + 3.0_f32, fill_rect.top() + 1.2_f32),
                            Pos2::new(fill_rect.right() - 3.0_f32, fill_rect.top() + 1.2_f32),
                        ],
                        Stroke::new(1.0_f32, p.specular),
                    );
                }
            } else {
                let stage_frac = ((active_stage as f32) + 0.5_f32) / 4.0_f32;
                let fill_w = (track_rect.width() * stage_frac).clamp(16.0_f32, track_rect.width());
                let fill_rect =
                    Rect::from_min_size(track_rect.min, egui::vec2(fill_w, track_rect.height()));
                painter.rect_filled(fill_rect, 4.0_f32, fill_col.gamma_multiply(0.75_f32));
            }

            ui.add_space(6.0_f32);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(!cancelling, |ui| {
                            theme::ghost_btn(ui, if cancelling { "Cancelling…" } else { "Cancel" })
                        })
                        .inner
                        .clicked()
                    {
                        cancel_clicked = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&prog.message)
                                    .monospace()
                                    .size(11.0_f32)
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                });
            });
            if let Some(detail) = detail_trimmed {
                ui.add_space(4.0_f32);
                let detail_col = if is_fallback_stage {
                    p.ink(p.amber)
                } else {
                    p.muted
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(detail)
                            .monospace()
                            .size(10.5_f32)
                            .color(detail_col),
                    )
                    .wrap(),
                );
            }
        })
        .response;
    design::specimen_card_chrome(
        ui.painter(),
        card_resp.rect,
        8.0_f32,
        Some(progress_tone),
        p,
        dark,
    );
    cancel_clicked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColabErrorKind {
    UvMissing,
    CliMissing,
    KeyringLocked,
    GatedHf,
    Fp8Unsupported,
    Auth,
    SessionLimit412,
    Oom,
    BridgeFailed,
    LoopbackInvalid,
    TosOr503,
    QuotaOr400,
    Generic,
}

enum HfTokenAction {
    None,
    Apply(String),
    Clear,
}

fn paint_hf_token_input_row(
    ui: &mut Ui,
    token_input: &mut String,
    session_token_set: bool,
    can_edit: bool,
    p: theme::Palette,
) -> HfTokenAction {
    let mut action = HfTokenAction::None;
    let has_input = !token_input.trim().is_empty();
    let from_env_only = !session_token_set && runtime::has_effective_hf_token();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            if from_env_only && !has_input {
                ui.label(
                    RichText::new("HF_TOKEN active (from env)")
                        .size(10.5_f32)
                        .color(p.ink(p.green)),
                )
                .on_hover_text(
                    "Inherited from process environment (HF_TOKEN / HUGGING_FACE_HUB_TOKEN). Paste a token to override for this session.",
                );
            } else if ui
                .add_enabled_ui(can_edit && (has_input || session_token_set), |ui| {
                    theme::ghost_btn(ui, "Clear")
                })
                .inner
                .on_hover_text(if session_token_set {
                    "Clear the in-memory session HF_TOKEN."
                } else {
                    "Clear the token input field."
                })
                .clicked()
            {
                if session_token_set {
                    action = HfTokenAction::Clear;
                } else {
                    token_input.clear();
                }
            }
            if ui
                .add_enabled_ui(can_edit && has_input, |ui| {
                    theme::tinted_btn(ui, "Apply token", p.green)
                })
                .inner
                .on_hover_text(
                    "Store HF_TOKEN in memory for this Studio session (never saved to disk).",
                )
                .clicked()
            {
                action = HfTokenAction::Apply(token_input.trim().to_owned());
            }
            let input_w = ui.available_width().max(120.0_f32);
            let resp = ui.add_enabled(
                can_edit,
                egui::TextEdit::singleline(token_input)
                    .password(true)
                    .hint_text("Paste HF_TOKEN (hf_…) — session memory only")
                    .desired_width(input_w),
            );
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && can_edit
                && has_input
            {
                action = HfTokenAction::Apply(token_input.trim().to_owned());
            }
        });
    });
    action
}

fn is_keyring_locked_detail(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("keyring")
        || lower.contains("secretservice")
        || lower.contains("secret service")
        || lower.contains("keychain")
        || lower.contains("kwallet")
        || lower.contains("gnome-keyring")
}

fn is_uv_missing_error(lower: &str) -> bool {
    lower.contains("could not locate `uv`")
        || lower.contains("could not locate uv")
        || lower.contains("install `uv`")
        || lower.contains("install uv")
        || lower.contains("`uv` not found")
        || lower.contains("uv not found")
        || lower.contains("uv: command not found")
        || lower.contains("`uv`: no such file")
        || lower.contains("uv: no such file")
        || lower.contains("uv is missing")
        || lower.contains("missing `uv`")
        || lower.contains("missing uv")
        || lower.contains("docs.astral.sh/uv")
}

fn is_colab_cli_missing_error(lower: &str) -> bool {
    if lower.contains("no module named 'colab_cli'")
        || lower.contains("no module named \"colab_cli\"")
        || lower.contains("missing `colab_cli`")
        || lower.contains("missing 'colab_cli'")
        || lower.contains("neither colab_cli python sdk nor 'colab' binary is available")
    {
        return true;
    }
    if lower.contains("scope") || lower.contains("credential") || lower.contains("session") {
        return false;
    }
    let mentions_cli = lower.contains("colab cli")
        || lower.contains("google-colab-cli")
        || lower.contains("`colab`")
        || lower.contains("'colab'")
        || lower.contains("colab binary");
    (mentions_cli
        && (lower.contains("not found")
            || lower.contains("no such file")
            || lower.contains("missing")
            || lower.contains("not installed")))
        || (lower.contains("colab") && lower.contains("no such file"))
}

fn classify_colab_error_kind(err: &str) -> ColabErrorKind {
    let lower = err.to_ascii_lowercase();

    if is_uv_missing_error(&lower) {
        return ColabErrorKind::UvMissing;
    }
    if is_colab_cli_missing_error(&lower) {
        return ColabErrorKind::CliMissing;
    }
    if is_keyring_locked_detail(&lower) {
        return ColabErrorKind::KeyringLocked;
    }

    // Route local loopback bridge / kernel-slot / inference API-key 401/403 errors to BridgeFailed
    // before GatedHf or Google OAuth/ADC Auth classification.
    let is_local_bridge_api_key_err = lower.contains("loopback bridge")
        || lower.contains("kernel slot")
        || lower.contains("generated api key")
        || lower.contains("bearer api key")
        || lower.contains("endpoint rejected authentication");
    if is_local_bridge_api_key_err {
        return ColabErrorKind::BridgeFailed;
    }

    // Check explicit gated / Hugging Face authorization errors BEFORE generic Google Colab 401/scope auth errors.
    let mentions_hf = lower.contains("huggingface")
        || lower.contains("hugging face")
        || lower.contains("hf.co")
        || lower.contains("hf_token")
        || lower.contains("hugging_face_hub_token")
        || lower.contains("gatedrepoerror");
    let is_colab_google_auth_err = lower.contains("colab authentication")
        || lower.contains("googleapis.com")
        || lower.contains("colab.research.google.com");
    let is_gated_hf = !is_colab_google_auth_err
        && (lower.contains("hf_token")
            || lower.contains("hugging_face_hub_token")
            || lower.contains("gatedrepoerror")
            || lower.contains("gated repo")
            || lower.contains("gated model")
            || lower.contains("is gated")
            || lower.contains("accept the license")
            || lower.contains("accept license")
            || lower.contains("access to model")
            || lower.contains("cannot access gated")
            || (mentions_hf
                && (lower.contains("401")
                    || lower.contains("403")
                    || lower.contains("unauthorized")
                    || lower.contains("forbidden")
                    || lower.contains("invalid token")
                    || lower.contains("authentication"))));
    if is_gated_hf {
        return ColabErrorKind::GatedHf;
    }

    if lower.contains("fp8")
        && (lower.contains("not supported")
            || lower.contains("unsupported")
            || lower.contains("compute capability")
            || lower.contains("sm_75")
            || lower.contains("turing")
            || lower.contains("t4"))
    {
        return ColabErrorKind::Fp8Unsupported;
    }

    if lower.contains("scope")
        || lower.contains("oauth")
        || lower.contains("sign in")
        || lower.contains("sign-in")
        || lower.contains("signed out")
        || lower.contains("not signed in")
        || lower.contains("denied")
        || lower.contains("invalid_grant")
        || lower.contains("authorization code")
        || lower.contains("reauthenticate")
        || lower.contains("application-default")
        || lower.contains("colab authentication")
        || lower.contains("401")
    {
        return ColabErrorKind::Auth;
    }

    let is_rate_limit_429 = lower.contains("too many requests")
        || lower.contains("http 429")
        || lower.contains("status 429")
        || lower.contains("429 client error");
    if !is_rate_limit_429
        && (lower.contains("412")
            || lower.contains("too many sessions")
            || lower.contains("too many active")
            || lower.contains("session limit")
            || lower.contains("maximum number of sessions")
            || lower.contains("precondition failed"))
    {
        return ColabErrorKind::SessionLimit412;
    }

    if lower.contains("out of memory")
        || lower.contains("outofmemory")
        || lower.contains("oom")
        || lower.contains("resource_exhausted")
        || lower.contains("failed to allocate")
        || lower.contains("no available memory for the cache blocks")
        || lower.contains("kv cache")
        || (lower.contains("cuda") && lower.contains("alloc"))
    {
        return ColabErrorKind::Oom;
    }

    let is_generic_net_err = lower.contains("network/dns/tls")
        || lower.contains("proxy settings")
        || lower.contains("name resolution")
        || lower.contains("certificate verify");
    if !is_generic_net_err
        && (lower.contains("ssh")
            || lower.contains("tunnel")
            || lower.contains("kernel proxy")
            || lower.contains("kernel_proxy")
            || lower.contains("kernel http proxy"))
    {
        return ColabErrorKind::BridgeFailed;
    }

    if lower.contains("loopback") {
        return ColabErrorKind::LoopbackInvalid;
    }

    if lower.contains("terms of service")
        || lower.contains("http 503")
        || lower.contains("503 service unavailable")
        || lower.contains("status 503")
        || lower.contains("http 502")
        || lower.contains("502 bad gateway")
        || lower.contains("status 502")
        || lower.contains("http 504")
        || lower.contains("504 gateway")
        || lower.contains("status 504")
        || lower.contains("readtimeout")
        || ((lower.contains("allocat")
            || lower.contains("provision")
            || lower.contains("assign")
            || lower.contains("fallback"))
            && (lower.contains("timed out") || lower.contains("timeout")))
    {
        return ColabErrorKind::TosOr503;
    }

    if lower.contains("400")
        || lower.contains("rejected accelerator")
        || lower.contains("compute unit")
        || lower.contains("quota")
        || lower.contains("entitlement")
        || (lower.contains("unavailable") && !lower.contains("session unavailable"))
        || lower.contains("capacity")
        || lower.contains("cannot assign")
    {
        return ColabErrorKind::QuotaOr400;
    }

    ColabErrorKind::Generic
}

fn diagnose_colab_error(err: &str) -> (&'static str, &'static str) {
    match classify_colab_error_kind(err) {
        ColabErrorKind::UvMissing => (
            "`uv` package manager not found",
            "Install `uv` via 'Install uv ↗', or click 'Copy pip cmd' to install `google-colab-cli` with pip.",
        ),
        ColabErrorKind::CliMissing => (
            "Google Colab CLI not installed",
            "Click 'Install Colab CLI' below, copy the pip install command, or specify a custom `colab` binary path in Advanced settings.",
        ),
        ColabErrorKind::KeyringLocked => (
            "OS keyring is locked — unlock or switch to ADC",
            "Unlock your system keyring so `colab` can read OAuth credentials, or click 'Switch to ADC' below.",
        ),
        ColabErrorKind::GatedHf => (
            "Hugging Face license or HF_TOKEN required",
            "Open the model on Hugging Face to accept its license and paste an HF_TOKEN below, or click 'Pick open model'.",
        ),
        ColabErrorKind::Fp8Unsupported => (
            "FP8 model is unsupported on T4 — pick BF16/GGUF or L4/TPU",
            "NVIDIA T4 does not support native FP8 models. Click 'Switch to open BF16 model' or 'Switch to L4 (24G)'.",
        ),
        ColabErrorKind::Auth => (
            "Google Colab authentication required",
            "Click 'Sign in' below (or run gcloud ADC login / switch between OAuth2 and ADC) to refresh your Google Colab credentials.",
        ),
        ColabErrorKind::SessionLimit412 => (
            "Too many active Colab sessions (HTTP 412)",
            "Stop unused Colab runtimes via 'Stop active sessions' or 'Manage sessions in Colab ↗', then click Retry.",
        ),
        ColabErrorKind::Oom => (
            "Model exceeded Colab accelerator memory",
            "Click 'Pick smaller runnable model' below or choose a larger Colab GPU/TPU (e.g. L4, A100, or H100).",
        ),
        ColabErrorKind::BridgeFailed => (
            "Colab loopback bridge failed",
            "Click 'Reconnect Bridge' to re-attach on a fresh kernel (reuses your warm remote VM without re-downloading), or click 'Stop Active VM' to release it.",
        ),
        ColabErrorKind::LoopbackInvalid => (
            "Endpoint must remain on loopback",
            "Use http://127.0.0.1:<port>/v1 or http://localhost:<port>/v1.",
        ),
        ColabErrorKind::TosOr503 => {
            let lower = err.to_ascii_lowercase();
            let is_timeout = lower.contains("readtimeout")
                || lower.contains("timed out")
                || lower.contains("timeout")
                || lower.contains("504");
            if is_timeout && !lower.contains("terms of service") {
                (
                    "Colab accelerator request timed out or lacked capacity",
                    "Google's Colab assign endpoint timed out for the requested accelerator (and automatic fallback tiers were unavailable). Switch to T4 (16G) or CPU below, or connect a runtime in Colab and click Retry.",
                )
            } else {
                (
                    "Accept Google Colab Terms of Service or check capacity",
                    "1. Click 'Accept Terms in Colab ↗' (https://colab.research.google.com/) and accept Google Colab Terms of Service for your signed-in account.\n2. Optionally connect a matching TPU/GPU notebook there (Studio auto-attaches on Retry), or switch to a more available accelerator below.",
                )
            }
        }
        ColabErrorKind::QuotaOr400 => (
            "Colab GPU/TPU entitlement or Compute Units needed",
            "Switch to a lower-tier accelerator below or click 'Open Colab Plans ↗' to check your Google Colab Compute Units and tier eligibility.",
        ),
        ColabErrorKind::Generic => ("Google Colab setup failed", ""),
    }
}

fn session_entry_is_active(entry: &ColabSessionEntry) -> bool {
    if let Some(status) = entry.status.as_deref() {
        let low = status.trim().to_ascii_lowercase();
        if low.contains("stop")
            || low.contains("term")
            || low.contains("dead")
            || low.contains("error")
            || low.contains("disconnect")
            || low.contains("expired")
        {
            return false;
        }
    }
    true
}

fn format_session_hardware_desc(entry: &ColabSessionEntry) -> String {
    let hw_label = if !entry.hardware.trim().is_empty() {
        entry.hardware.trim()
    } else if !entry.variant.trim().is_empty() {
        entry.variant.trim()
    } else {
        "Colab VM"
    };
    let var_label = entry.variant.trim();
    let shape_note = if !entry.shape.trim().is_empty() {
        format!(", {}", entry.shape.trim())
    } else {
        String::new()
    };
    if !var_label.is_empty() && !hw_label.eq_ignore_ascii_case(var_label) {
        format!("{hw_label} ({var_label}{shape_note})")
    } else {
        format!("{hw_label}{shape_note}")
    }
}

fn parse_session_accelerator(entry: &ColabSessionEntry) -> Option<(ColabAccelerator, bool)> {
    let hw = entry.hardware.trim();
    let accel = ColabAccelerator::parse(hw).or_else(|| {
        let upper = hw.to_ascii_uppercase();
        if upper.contains("H100") {
            Some(ColabAccelerator::H100)
        } else if upper.contains("A100") {
            Some(ColabAccelerator::A100)
        } else if upper.contains("G4") || upper.contains("RTX") {
            Some(ColabAccelerator::G4)
        } else if upper.contains("L4") {
            Some(ColabAccelerator::L4)
        } else if upper.contains("T4") {
            Some(ColabAccelerator::T4)
        } else if upper.contains("V6E") {
            Some(ColabAccelerator::TpuV6e1)
        } else if upper.contains("V5E") {
            Some(ColabAccelerator::TpuV5e1)
        } else if upper.contains("CPU") || upper.is_empty() {
            let var = entry.variant.trim().to_ascii_uppercase();
            if var == "DEFAULT" || var == "CPU" || var.is_empty() {
                Some(ColabAccelerator::Cpu)
            } else {
                None
            }
        } else {
            None
        }
    })?;
    let shape_upper = entry.shape.trim().to_ascii_uppercase();
    let high_mem = accel.supports_high_mem() && shape_upper.contains("HIGH");
    Some((accel, high_mem))
}

fn strip_ollama_prefix(raw: &str) -> (&str, bool) {
    let trimmed = raw.trim();
    if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "ollama:") {
        (rest.trim(), true)
    } else {
        (trimmed, false)
    }
}

fn model_id_matches_served(served: &str, selected: &str, is_ollama: bool) -> bool {
    let served_t = served.trim();
    let selected_t = selected.trim();
    if served_t.is_empty() || selected_t.is_empty() {
        return false;
    }
    if served_t == selected_t {
        return true;
    }
    let (sel_base, sel_had_prefix) = strip_ollama_prefix(selected_t);
    let (srv_base, srv_had_prefix) = strip_ollama_prefix(served_t);
    let treat_as_ollama = is_ollama
        || sel_had_prefix
        || srv_had_prefix
        || accelerators::looks_like_ollama_tag(selected_t);
    if !treat_as_ollama {
        return false;
    }
    if srv_base == sel_base {
        return true;
    }
    if !sel_base.contains(':') && srv_base == format!("{sel_base}:latest") {
        return true;
    }
    if let Some(stripped) = sel_base.strip_suffix(":latest") {
        if srv_base == stripped {
            return true;
        }
    }
    if let Some(stripped) = srv_base.strip_suffix(":latest") {
        if sel_base == stripped {
            return true;
        }
    }
    false
}

fn preset_matches_tokens(preset: &ColabPresetModel, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return true;
    }
    let display = preset.display_name.to_ascii_lowercase();
    let model_id = preset.model_id.to_ascii_lowercase();
    let hf_repo = preset.hf_repo.to_ascii_lowercase();
    let quant = preset.quant.to_ascii_lowercase();
    let notes = preset.notes.to_ascii_lowercase();

    tokens.iter().all(|tok| {
        display.contains(tok)
            || model_id.contains(tok)
            || hf_repo.contains(tok)
            || quant.contains(tok)
            || notes.contains(tok)
    })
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
        "https://www.huggingface.co/",
        "http://www.huggingface.co/",
        "https://huggingface.co/",
        "http://huggingface.co/",
        "www.huggingface.co/",
        "huggingface.co/",
        "https://hf.co/",
        "http://hf.co/",
        "hf.co/",
        "hf://",
        "hf/",
    ] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(s, prefix) {
            s = rest;
            break;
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

fn engine_chip_label(engine: ColabServingEngine) -> &'static str {
    match engine {
        ColabServingEngine::Auto => "Auto",
        ColabServingEngine::LlamaServer => "llama-server",
        ColabServingEngine::Vllm => "vLLM",
        ColabServingEngine::VllmTpu => "vLLM TPU",
        ColabServingEngine::Ollama => "Ollama",
    }
}

fn toggle_chip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    enabled: bool,
    tone: Color32,
    p: theme::Palette,
) -> egui::Response {
    toggle_chip_sized(ui, label, selected, enabled, tone, p, 11.5_f32, 24.0_f32, 5)
}

#[allow(clippy::too_many_arguments)]
fn toggle_chip_sized(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    enabled: bool,
    tone: Color32,
    p: theme::Palette,
    font_size: f32,
    min_h: f32,
    corner_radius: u8,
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
    let text = if selected {
        design::semibold(label, font_size).color(ink)
    } else {
        design::medium(label, font_size).color(ink)
    };
    let btn = egui::Button::new(text)
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(corner_radius)
        .min_size(egui::vec2(0.0_f32, min_h))
        .wrap_mode(egui::TextWrapMode::Extend);
    let resp = ui.add_enabled(enabled, btn);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}
