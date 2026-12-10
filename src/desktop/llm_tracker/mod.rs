//! Live LLM API Tracker & Multi-Billing Economics Engine for Persona Studio.
//!
//! Tracks real token volumes, prompt cache hit rates & savings, exact account
//! & purpose attribution, calendar/time provenance, HTTP 429 / provider quota
//! diagnostics, actual spend, and transparent hypothetical market-equivalent
//! economics across Pay-per-token, Free API, OAuth Subscription, Local LLM,
//! Cloud GPU self-hosted instances (hourly rate + claimed/purchased credits),
//! and Google Colab CLI Compute Units (GPU/TPU).
pub mod hardware;
pub mod pricing;
pub mod store;
pub mod ui;

pub use pricing::ColabLiveSnapshot;

use crate::desktop::providers::{
    fetch_openrouter_key_quota, fetch_openrouter_market_pricing, locate_openrouter_keys,
    OpenRouterKeyQuota,
};
use eframe::egui;
use pricing::{
    chatgpt_plan_details, now_unix, utc_billing_month, AccountPlanSnapshot, AccountPlanStore,
    CodexAccountInfo, EconomicsConfig, PricingCatalogCache,
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use store::{
    compute_rollup, TelemetryCache, TimeWindow, TrackerRollup, TrackerScope, WorkspaceTelemetry,
};

const POLL_INTERVAL_ACTIVE: Duration = Duration::from_millis(1800);
const POLL_INTERVAL_IDLE: Duration = Duration::from_secs(5);
const POLL_INTERVAL_LIBRARY_IDLE: Duration = Duration::from_secs(10);
const QUOTA_REFRESH_TTL: Duration = Duration::from_secs(90);
const VITALS_POLL_INTERVAL: Duration = Duration::from_secs(2);
const VITALS_INITIAL_DELTA_INTERVAL: Duration = Duration::from_millis(450);
const LIVE_VITALS_MAX_SAMPLES: usize = 60;

static SHARED_REPAINT_CTX: OnceLock<Mutex<Option<egui::Context>>> = OnceLock::new();

/// Register the active desktop `egui::Context` once per window so background
/// tracker workers can request a repaint strictly when fresh telemetry arrives.
pub(crate) fn register_repaint_ctx(ctx: &egui::Context) {
    let reg_id = egui::Id::new("llm-tracker/repaint-ctx-registered");
    if ctx.data(|d| d.get_temp::<bool>(reg_id)).unwrap_or(false) {
        return;
    }
    let lock = SHARED_REPAINT_CTX.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(ctx.clone());
    }
    ctx.data_mut(|d| d.insert_temp(reg_id, true));
}

fn request_tracker_repaint(local_ctx: &Arc<Mutex<Option<egui::Context>>>) {
    let ctx = local_ctx
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .or_else(|| {
            SHARED_REPAINT_CTX
                .get()
                .and_then(|lock| lock.lock().ok())
                .and_then(|guard| guard.clone())
        });
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

fn pricing_backoff_duration(failure_streak: u32) -> Duration {
    match failure_streak {
        0 => Duration::ZERO,
        1 => Duration::from_secs(60),
        2 => Duration::from_secs(5 * 60),
        _ => Duration::from_secs(30 * 60),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrackerTab {
    #[default]
    Overview,
    Accounts,
    Breakdown,
    Economics,
    Calls,
    Audit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EconomicsSubTab {
    #[default]
    Overview,
    CloudCredits,
    LocalRig,
    MarketRates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BreakdownKind {
    #[default]
    Tasks,
    Models,
    Personas,
    Workspaces,
    Providers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CallFilter {
    #[default]
    All,
    QuotaAnd429,
    Failed,
    Rejected,
    Cached,
}

/// Memoized filter results for the Calls & Quotas tab so steady-state frames do O(1) work.
#[derive(Default)]
pub struct CallFilterCache {
    pub rollup_seq: u64,
    pub filter: CallFilter,
    pub query_lower: String,
    pub indices: Vec<usize>,
    pub width_bucket: i32,
    pub heights: Vec<f32>,
    pub prefix_y: Vec<f32>,
    pub prefix_dirty: bool,
}

/// Actions emitted by the LLM API Tracker UI for its host (Stage or Library) to execute.
#[derive(Clone, Debug)]
pub enum TrackerAction {
    OpenConnectionSettings,
    OpenWorkspace(PathBuf),
}

/// Compact summary rendered in the always-visible Stage or Library top bar pill.
#[derive(Clone, Debug, Default)]
pub struct TopBarSummary {
    pub has_data: bool,
    pub total_tokens: u64,
    pub cache_hit_pct: Option<f64>,
    pub actual_usd: f64,
    pub market_equiv_usd: f64,
    pub active_quota_alert: Option<String>,
    pub active_quota_provider: Option<String>,
    pub free_reqs_today: Option<(u64, u64, bool)>,
    pub calls: u64,
}

enum LocalCmd {
    DetectHardware,
    Scan {
        full: bool,
        force_emit: bool,
        extra_workspace: Option<PathBuf>,
    },
    ComputeRollup {
        gen: u64,
        console_open: bool,
        current_workspace: Option<PathBuf>,
        current_work: Option<String>,
        scope: TrackerScope,
        window: TimeWindow,
        filter_account: Option<String>,
        filter_day_utc: Option<u64>,
        workspaces: Vec<Arc<WorkspaceTelemetry>>,
        catalog: Arc<PricingCatalogCache>,
        config: EconomicsConfig,
        plan_store: AccountPlanStore,
        openrouter_quotas: Vec<OpenRouterKeyQuota>,
        colab_live: Option<ColabLiveSnapshot>,
    },
    SaveConfig(EconomicsConfig),
    SavePlanStore(AccountPlanStore),
    SampleVitals {
        hw: Option<hardware::LocalHardwareProfile>,
    },
}

enum NetCmd {
    FetchPricing,
    FetchQuotas {
        extra_files: Vec<PathBuf>,
    },
    FetchCodexAccounts {
        seen_routes: BTreeSet<(PathBuf, PathBuf, PathBuf)>,
    },
    FetchColabAccounts {
        auth_mode: String,
        account_hashes: Vec<String>,
    },
}

enum WorkerEvent {
    HardwareDetected(hardware::LocalHardwareProfile),
    WorkspacesLoaded(Vec<Arc<WorkspaceTelemetry>>),
    SingleWorkspaceLoaded(Arc<WorkspaceTelemetry>),
    ScanUnchanged { full: bool },
    RollupComputed {
        gen: u64,
        rollup: Option<Arc<TrackerRollup>>,
        workspace_summary: Option<TopBarSummary>,
        global_summary: Option<TopBarSummary>,
        resolved_scope: Option<TrackerScope>,
    },
    ConfigSaved(Result<(), String>),
    PricingLoaded(Option<Arc<PricingCatalogCache>>),
    QuotaLoaded(Vec<OpenRouterKeyQuota>),
    CodexAccountLoaded(Vec<CodexAccountInfo>),
    ColabAccountLoaded(Option<ColabLiveSnapshot>),
    VitalsSampled(hardware::LiveVitalsSnapshot),
}

fn spawn_local_worker(
    cmd_rx: Receiver<LocalCmd>,
    ev_tx: Sender<WorkerEvent>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
) {
    let _ = std::thread::Builder::new()
        .name("llm-tracker-local".into())
        .spawn(move || {
            let mut scan_cache = TelemetryCache::default();
            let mut prev_cpu: Option<(u64, u64)> = None;
            let mut queue: VecDeque<LocalCmd> = VecDeque::new();

            loop {
                if queue.is_empty() {
                    match cmd_rx.recv() {
                        Ok(cmd) => queue.push_back(cmd),
                        Err(_) => break,
                    }
                }
                loop {
                    match cmd_rx.try_recv() {
                        Ok(cmd) => queue.push_back(cmd),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            if queue.is_empty() {
                                return;
                            }
                            break;
                        }
                    }
                }

                // Coalesce bursty duplicate commands (e.g. slider drags or rapid tab clicks).
                if queue.len() > 1 {
                    let mut coalesced: VecDeque<LocalCmd> = VecDeque::with_capacity(queue.len());
                    let mut latest_rollup: Option<LocalCmd> = None;
                    let mut latest_save_cfg: Option<LocalCmd> = None;
                    let mut latest_save_plan: Option<LocalCmd> = None;
                    let mut latest_vitals: Option<LocalCmd> = None;
                    while let Some(item) = queue.pop_front() {
                        match item {
                            LocalCmd::ComputeRollup { .. } => latest_rollup = Some(item),
                            LocalCmd::SaveConfig(_) => latest_save_cfg = Some(item),
                            LocalCmd::SavePlanStore(_) => latest_save_plan = Some(item),
                            LocalCmd::SampleVitals { .. } => latest_vitals = Some(item),
                            other => coalesced.push_back(other),
                        }
                    }
                    if let Some(c) = latest_save_cfg {
                        coalesced.push_back(c);
                    }
                    if let Some(c) = latest_save_plan {
                        coalesced.push_back(c);
                    }
                    if let Some(c) = latest_rollup {
                        coalesced.push_back(c);
                    }
                    if let Some(c) = latest_vitals {
                        coalesced.push_back(c);
                    }
                    queue = coalesced;
                }

                let Some(cmd) = queue.pop_front() else {
                    continue;
                };

                match cmd {
                    LocalCmd::DetectHardware => {
                        let hw = hardware::LocalHardwareProfile::detect_cached();
                        if ev_tx.send(WorkerEvent::HardwareDetected(hw)).is_ok() {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                    LocalCmd::Scan {
                        full,
                        force_emit,
                        extra_workspace,
                    } => {
                        if !full {
                            if let Some(active) = extra_workspace.as_deref() {
                                let ev = match scan_cache.load_single(active, force_emit) {
                                    Some(ws) => {
                                        let sent =
                                            ev_tx.send(WorkerEvent::SingleWorkspaceLoaded(ws));
                                        if sent.is_ok() {
                                            request_tracker_repaint(&repaint_ctx);
                                        }
                                        continue;
                                    }
                                    None => WorkerEvent::ScanUnchanged { full: false },
                                };
                                let _ = ev_tx.send(ev);
                                continue;
                            }
                        }
                        match scan_cache.load_all(extra_workspace.as_deref(), force_emit) {
                            Some(list) => {
                                if ev_tx.send(WorkerEvent::WorkspacesLoaded(list)).is_ok() {
                                    request_tracker_repaint(&repaint_ctx);
                                }
                            }
                            None => {
                                let _ = ev_tx.send(WorkerEvent::ScanUnchanged { full: true });
                            }
                        }
                    }
                    LocalCmd::ComputeRollup {
                        gen,
                        console_open,
                        current_workspace,
                        current_work,
                        mut scope,
                        window,
                        filter_account,
                        filter_day_utc,
                        workspaces,
                        catalog,
                        config,
                        plan_store,
                        openrouter_quotas,
                        colab_live,
                    } => {
                        let mut resolved_scope = None;
                        if !console_open {
                            let (rollup, workspace_summary, global_summary) =
                                if let Some(ws) = &current_workspace {
                                    let ws_rollup = compute_rollup(
                                        &workspaces,
                                        &TrackerScope::Workspace(ws.clone()),
                                        TimeWindow::AllTime,
                                        None,
                                        None,
                                        &catalog,
                                        &config,
                                        &plan_store,
                                        &openrouter_quotas,
                                        colab_live.as_ref(),
                                    );
                                    (None, Some(summary_from_rollup(&ws_rollup)), None)
                                } else {
                                    let gl_rollup = compute_rollup(
                                        &workspaces,
                                        &TrackerScope::Global,
                                        TimeWindow::AllTime,
                                        None,
                                        None,
                                        &catalog,
                                        &config,
                                        &plan_store,
                                        &openrouter_quotas,
                                        colab_live.as_ref(),
                                    );
                                    let summary = summary_from_rollup(&gl_rollup);
                                    let keep = scope == TrackerScope::Global
                                        && window == TimeWindow::AllTime
                                        && filter_account.is_none()
                                        && filter_day_utc.is_none();
                                    (keep.then(|| Arc::new(gl_rollup)), None, Some(summary))
                                };
                            if ev_tx
                                .send(WorkerEvent::RollupComputed {
                                    gen,
                                    rollup,
                                    workspace_summary,
                                    global_summary,
                                    resolved_scope,
                                })
                                .is_ok()
                            {
                                request_tracker_repaint(&repaint_ctx);
                            }
                            continue;
                        }

                        if let TrackerScope::Task {
                            ref workspace,
                            ref mut work_id,
                        } = scope
                        {
                            if let Some(ws) = workspaces.iter().find(|w| &w.dir == workspace) {
                                if !ws.works.contains_key(work_id) {
                                    if let Some(cw) = current_work
                                        .as_ref()
                                        .filter(|id| ws.works.contains_key(*id))
                                    {
                                        *work_id = cw.clone();
                                        resolved_scope = Some(scope.clone());
                                    } else if let Some(first) = ws.works.keys().next() {
                                        *work_id = first.clone();
                                        resolved_scope = Some(scope.clone());
                                    }
                                }
                            }
                        }

                        let rollup = Arc::new(compute_rollup(
                            &workspaces,
                            &scope,
                            window,
                            filter_account.as_deref(),
                            filter_day_utc,
                            &catalog,
                            &config,
                            &plan_store,
                            &openrouter_quotas,
                            colab_live.as_ref(),
                        ));

                        let mut workspace_summary = None;
                        let mut global_summary = None;
                        if let Some(ws) = &current_workspace {
                            if scope == TrackerScope::Workspace(ws.clone())
                                && window == TimeWindow::AllTime
                                && filter_account.is_none()
                                && filter_day_utc.is_none()
                            {
                                workspace_summary = Some(summary_from_rollup(&rollup));
                            } else {
                                let ws_rollup = compute_rollup(
                                    &workspaces,
                                    &TrackerScope::Workspace(ws.clone()),
                                    TimeWindow::AllTime,
                                    None,
                                    None,
                                    &catalog,
                                    &config,
                                    &plan_store,
                                    &openrouter_quotas,
                                    colab_live.as_ref(),
                                );
                                workspace_summary = Some(summary_from_rollup(&ws_rollup));
                            }
                            if scope == TrackerScope::Global
                                && window == TimeWindow::AllTime
                                && filter_account.is_none()
                                && filter_day_utc.is_none()
                            {
                                global_summary = Some(summary_from_rollup(&rollup));
                            }
                        } else if scope == TrackerScope::Global
                            && window == TimeWindow::AllTime
                            && filter_account.is_none()
                            && filter_day_utc.is_none()
                        {
                            global_summary = Some(summary_from_rollup(&rollup));
                        } else {
                            let gl_rollup = compute_rollup(
                                &workspaces,
                                &TrackerScope::Global,
                                TimeWindow::AllTime,
                                None,
                                None,
                                &catalog,
                                &config,
                                &plan_store,
                                &openrouter_quotas,
                                colab_live.as_ref(),
                            );
                            global_summary = Some(summary_from_rollup(&gl_rollup));
                        }

                        if ev_tx
                            .send(WorkerEvent::RollupComputed {
                                gen,
                                rollup: Some(rollup),
                                workspace_summary,
                                global_summary,
                                resolved_scope,
                            })
                            .is_ok()
                        {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                    LocalCmd::SaveConfig(cfg) => {
                        let res = cfg.save();
                        if ev_tx.send(WorkerEvent::ConfigSaved(res)).is_ok() {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                    LocalCmd::SavePlanStore(store) => {
                        store.save();
                    }
                    LocalCmd::SampleVitals { hw } => {
                        let snap = hardware::sample_live_vitals(&mut prev_cpu, hw.as_ref());
                        if ev_tx.send(WorkerEvent::VitalsSampled(snap)).is_ok() {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                }
            }
        });
}

fn spawn_net_worker(
    cmd_rx: Receiver<NetCmd>,
    ev_tx: Sender<WorkerEvent>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
) {
    let _ = std::thread::Builder::new()
        .name("llm-tracker-net".into())
        .spawn(move || {
            type ColabProbeState = (
                bool,
                bool,
                Option<String>,
                Option<u64>,
                Option<u64>,
                Option<u32>,
                String,
            );
            let mut last_colab_state: Option<ColabProbeState> = None;
            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    NetCmd::FetchPricing => {
                        if let Ok(models) = fetch_openrouter_market_pricing() {
                            let cache = PricingCatalogCache {
                                fetched_at_unix: pricing::now_unix(),
                                models,
                            };
                            cache.save();
                            if ev_tx
                                .send(WorkerEvent::PricingLoaded(Some(Arc::new(cache))))
                                .is_ok()
                            {
                                request_tracker_repaint(&repaint_ctx);
                            }
                        } else {
                            // Do NOT call request_repaint on failed/offline fetch (strict 0 Hz idle).
                            let _ = ev_tx.send(WorkerEvent::PricingLoaded(None));
                        }
                    }
                    NetCmd::FetchQuotas { extra_files } => {
                        let keys = locate_openrouter_keys(&extra_files);
                        let mut out = Vec::new();
                        for key in keys {
                            if let Ok(q) = fetch_openrouter_key_quota(&key) {
                                out.push(q);
                            }
                        }
                        let has_fresh = !out.is_empty();
                        if ev_tx.send(WorkerEvent::QuotaLoaded(out)).is_ok() && has_fresh {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                    NetCmd::FetchCodexAccounts { mut seen_routes } => {
                        if let Some(c) = crate::desktop::helpers::codex(None) {
                            seen_routes.insert((
                                PathBuf::from(c.executable),
                                PathBuf::from(c.host_home),
                                PathBuf::from(c.codex_home),
                            ));
                        }
                        let mut out = Vec::new();
                        for (exe, host_home, codex_home) in seen_routes {
                            if let Ok(val) = ai_personas::auth::codex_account_snapshot(
                                &exe,
                                &host_home,
                                &codex_home,
                                ai_personas::provider::Cancellation::default(),
                            ) {
                                out.push(CodexAccountInfo {
                                    connected: val["connected"].as_bool().unwrap_or(false),
                                    account_sha256: val["account_sha256"]
                                        .as_str()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(ToOwned::to_owned),
                                    email: val["email"]
                                        .as_str()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(ToOwned::to_owned),
                                    plan_slug: val["plan"]
                                        .as_str()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(ToOwned::to_owned),
                                    retrieved_unix: now_unix(),
                                });
                            }
                        }
                        let has_fresh = out.iter().any(|i| i.connected);
                        if ev_tx.send(WorkerEvent::CodexAccountLoaded(out)).is_ok() && has_fresh {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                    NetCmd::FetchColabAccounts {
                        auth_mode,
                        account_hashes,
                    } => {
                        let parsed_mode =
                            ai_personas::colab_cli::accelerators::ColabAuthMode::parse(&auth_mode)
                                .unwrap_or_default();
                        // Never execute a `colab_binary` path read out of workspace SQLite in
                        // passive background telemetry; resolve strictly from host-trusted locations.
                        let auth =
                            ai_personas::colab_cli::cli_bridge::probe_auth(None, parsed_mode);
                        let ts = now_unix();
                        let snap = match &auth {
                            ai_personas::colab_cli::cli_bridge::ColabAuthStatus::CliMissing {
                                ..
                            } => Some(ColabLiveSnapshot {
                                connected: false,
                                cli_available: false,
                                auth_mode: parsed_mode.cli_value().to_owned(),
                                cli_version: None,
                                email: None,
                                status_summary: auth.summary(),
                                balance_compute_units: None,
                                consumption_rate_hourly: None,
                                active_assignments: None,
                                account_hashes,
                                retrieved_unix: ts,
                            }),
                            ai_personas::colab_cli::cli_bridge::ColabAuthStatus::SignedIn {
                                cli_version,
                                email,
                                ..
                            } => {
                                let usage = ai_personas::colab_cli::cli_bridge::probe_usage(
                                    None,
                                    parsed_mode,
                                )
                                .ok();
                                Some(ColabLiveSnapshot {
                                    connected: true,
                                    cli_available: true,
                                    auth_mode: parsed_mode.cli_value().to_owned(),
                                    cli_version: cli_version.clone(),
                                    email: email.clone(),
                                    status_summary: auth.summary(),
                                    balance_compute_units: usage
                                        .as_ref()
                                        .map(|u| u.balance_compute_units),
                                    consumption_rate_hourly: usage
                                        .as_ref()
                                        .map(|u| u.consumption_rate_hourly),
                                    active_assignments: usage
                                        .as_ref()
                                        .map(|u| u.active_assignments),
                                    account_hashes,
                                    retrieved_unix: usage
                                        .as_ref()
                                        .map(|u| u.probed_unix)
                                        .unwrap_or(ts),
                                })
                            }
                            ai_personas::colab_cli::cli_bridge::ColabAuthStatus::SignedOut {
                                cli_version,
                                ..
                            }
                            | ai_personas::colab_cli::cli_bridge::ColabAuthStatus::ScopeIncomplete {
                                cli_version,
                                ..
                            }
                            | ai_personas::colab_cli::cli_bridge::ColabAuthStatus::Error {
                                cli_version,
                                ..
                            } => Some(ColabLiveSnapshot {
                                connected: false,
                                cli_available: true,
                                auth_mode: parsed_mode.cli_value().to_owned(),
                                cli_version: cli_version.clone(),
                                email: auth.email().map(ToOwned::to_owned),
                                status_summary: auth.summary(),
                                balance_compute_units: None,
                                consumption_rate_hourly: None,
                                active_assignments: None,
                                account_hashes,
                                retrieved_unix: ts,
                            }),
                        };
                        let norm_bits = |v: f64| -> u64 {
                            if v == 0.0 {
                                0.0_f64.to_bits()
                            } else {
                                v.to_bits()
                            }
                        };
                        let next_state = snap.as_ref().map(|s| {
                            (
                                s.connected,
                                s.cli_available,
                                s.email.clone(),
                                s.balance_compute_units.map(norm_bits),
                                s.consumption_rate_hourly.map(norm_bits),
                                s.active_assignments,
                                s.status_summary.clone(),
                            )
                        });
                        let state_changed = next_state != last_colab_state;
                        if state_changed {
                            last_colab_state = next_state;
                        }
                        let has_fresh = snap.as_ref().is_some_and(|s| s.connected);
                        if ev_tx.send(WorkerEvent::ColabAccountLoaded(snap)).is_ok()
                            && (has_fresh || state_changed)
                        {
                            request_tracker_repaint(&repaint_ctx);
                        }
                    }
                }
            }
        });
}

pub struct TrackerController {
    pub scope: TrackerScope,
    pub window: TimeWindow,
    pub tab: TrackerTab,
    pub econ_tab: EconomicsSubTab,
    pub breakdown: BreakdownKind,
    pub call_filter: CallFilter,
    pub call_search: String,
    pub call_filter_cache: CallFilterCache,
    pub model_search: String,
    /// Interactive cross-filter set by clicking an Account node in the Flow Ribbon or Accounts tab.
    pub filter_account: Option<String>,
    /// Interactive day filter (UTC midnight unix) set by clicking a Day cell in the Activity Strip.
    pub filter_day_utc: Option<u64>,
    pub config: EconomicsConfig,
    pub catalog: Arc<PricingCatalogCache>,
    /// Persisted store of live-retrieved account plan snapshots per provider & billing month (`YYYY-MM`).
    pub plan_store: AccountPlanStore,
    /// All live-fetched OpenRouter key quotas (matched to accounts via `account_sha256`).
    pub openrouter_quotas: Vec<OpenRouterKeyQuota>,
    /// Live Google Colab CLI auth & Compute Units snapshot (probed ONLY when a scanned workspace uses Colab CLI).
    pub colab_live: Option<ColabLiveSnapshot>,
    pub workspaces: Vec<Arc<WorkspaceTelemetry>>,
    pub rollup: Option<Arc<TrackerRollup>>,
    /// Monotonic sequence bumped whenever `rollup` changes (keys `CallFilterCache`).
    pub rollup_seq: u64,
    pub workspace_summary: TopBarSummary,
    pub global_summary: TopBarSummary,
    pub status_notice: Option<String>,
    pub editing_model: Option<String>,
    pub edit_in_str: String,
    pub edit_cached_str: String,
    pub edit_write_str: String,
    pub edit_write_1h: Option<f64>,
    pub edit_out_str: String,
    pub renaming_account: Option<String>,
    pub rename_account_buf: String,
    /// Detected local workstation CPU / RAM / GPU specs used to drive realistic Local Rig economics.
    pub local_hw: hardware::LocalHardwareProfile,
    pub local_hw_ready: bool,
    /// Bounded 60-sample ring buffer of live host vitals (polled at 0.5 Hz ONLY while Local Rig is open).
    pub live_vitals: VecDeque<hardware::LiveVitalsSnapshot>,
    /// Inline "Add Cloud Credit Source" form state inside Economics & Hosting.
    pub adding_credit_source: bool,
    pub new_credit_account: String,
    pub new_credit_label: String,
    pub new_credit_kind: pricing::CreditKind,
    pub new_credit_amount_str: String,
    /// Inline "Register Deployed Cloud LLM Instance" form state.
    pub adding_cloud_instance: bool,
    pub new_inst_name: String,
    pub new_inst_gpu: String,
    pub new_inst_account: String,
    pub new_inst_hourly_str: String,
    pub new_inst_hours_str: String,
    pub new_inst_match_model: String,

    current_workspace: Option<PathBuf>,
    last_raw_workspace: Option<PathBuf>,
    current_work: Option<String>,
    local_cmd_tx: Sender<LocalCmd>,
    net_cmd_tx: Sender<NetCmd>,
    ev_rx: Receiver<WorkerEvent>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
    scan_in_flight: bool,
    rollup_in_flight: bool,
    pricing_in_flight: bool,
    quota_in_flight: bool,
    codex_account_in_flight: bool,
    colab_account_in_flight: bool,
    vitals_in_flight: bool,
    last_scan: Option<Instant>,
    last_pricing_attempt: Option<Instant>,
    pricing_failure_streak: u32,
    last_quota_fetch: Option<Instant>,
    last_codex_fetch: Option<Instant>,
    last_colab_fetch: Option<Instant>,
    last_vitals_sample: Option<Instant>,
    quota_attempted_once: bool,
    codex_attempted_once: bool,
    colab_attempted_once: bool,
    was_console_open: bool,
    was_on_audit: bool,
    has_full_scan: bool,
    needs_full_scan: bool,
    force_emit_next_scan: bool,
    seen_or_key_files: BTreeSet<PathBuf>,
    seen_codex_routes: BTreeSet<(PathBuf, PathBuf, PathBuf)>,
    seen_colab_routes: BTreeSet<store::ColabRouteInfo>,
    seen_colab_account_hashes: BTreeSet<String>,
    seen_colab_calls: bool,
    dirty_rollup: bool,
    rollup_gen: u64,
    rollup_gen_applied: u64,
}

impl Default for TrackerController {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl TrackerController {
    pub fn new(current_workspace: Option<PathBuf>, current_work: Option<String>) -> Self {
        let (ev_tx, ev_rx) = mpsc::channel();
        let (local_cmd_tx, local_cmd_rx) = mpsc::channel();
        let (net_cmd_tx, net_cmd_rx) = mpsc::channel();
        let repaint_ctx = Arc::new(Mutex::new(None));

        spawn_local_worker(local_cmd_rx, ev_tx.clone(), Arc::clone(&repaint_ctx));
        spawn_net_worker(net_cmd_rx, ev_tx, Arc::clone(&repaint_ctx));

        let mut config = EconomicsConfig::load();
        hardware::spawn_background_detect();
        let (local_hw, local_hw_ready) = if hardware::try_cached_has_gpu().is_some() {
            let hw = hardware::LocalHardwareProfile::detect_cached();
            if !config.local_hosting.user_customized {
                config.local_hosting.hardware_label = hw.recommended_rig_label.clone();
                config.local_hosting.load_watts = hw.estimated_load_watts;
                config.local_hosting.electricity_usd_per_kwh = hw.electricity_usd_per_kwh;
            }
            (hw, true)
        } else {
            let _ = local_cmd_tx.send(LocalCmd::DetectHardware);
            (hardware::placeholder_profile(), false)
        };

        let catalog = Arc::new(PricingCatalogCache::load());
        let plan_store = AccountPlanStore::load();
        let canon_ws = current_workspace
            .as_deref()
            .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        let scope = match (&canon_ws, &current_work) {
            (Some(ws), Some(wid)) if !wid.is_empty() => TrackerScope::Task {
                workspace: ws.clone(),
                work_id: wid.clone(),
            },
            (Some(ws), _) => TrackerScope::Workspace(ws.clone()),
            (None, _) => TrackerScope::Global,
        };
        Self {
            scope,
            window: TimeWindow::AllTime,
            tab: TrackerTab::Overview,
            econ_tab: EconomicsSubTab::Overview,
            breakdown: BreakdownKind::Tasks,
            call_filter: CallFilter::All,
            call_search: String::new(),
            call_filter_cache: CallFilterCache::default(),
            model_search: String::new(),
            filter_account: None,
            filter_day_utc: None,
            config,
            catalog,
            plan_store,
            openrouter_quotas: Vec::new(),
            colab_live: None,
            workspaces: Vec::new(),
            rollup: None,
            rollup_seq: 0,
            workspace_summary: TopBarSummary::default(),
            global_summary: TopBarSummary::default(),
            status_notice: None,
            editing_model: None,
            edit_in_str: String::new(),
            edit_cached_str: String::new(),
            edit_write_str: String::new(),
            edit_write_1h: None,
            edit_out_str: String::new(),
            renaming_account: None,
            rename_account_buf: String::new(),
            local_hw,
            local_hw_ready,
            live_vitals: VecDeque::with_capacity(LIVE_VITALS_MAX_SAMPLES),
            adding_credit_source: false,
            new_credit_account: String::new(),
            new_credit_label: String::new(),
            new_credit_kind: pricing::CreditKind::ClaimedFree,
            new_credit_amount_str: "100".to_owned(),
            adding_cloud_instance: false,
            new_inst_name: String::new(),
            new_inst_gpu: "1× A100 80GB".to_owned(),
            new_inst_account: String::new(),
            new_inst_hourly_str: "1.69".to_owned(),
            new_inst_hours_str: "0".to_owned(),
            new_inst_match_model: String::new(),
            current_workspace: canon_ws,
            last_raw_workspace: current_workspace,
            current_work,
            local_cmd_tx,
            net_cmd_tx,
            ev_rx,
            repaint_ctx,
            scan_in_flight: false,
            rollup_in_flight: false,
            pricing_in_flight: false,
            quota_in_flight: false,
            codex_account_in_flight: false,
            colab_account_in_flight: false,
            vitals_in_flight: false,
            last_scan: None,
            last_pricing_attempt: None,
            pricing_failure_streak: 0,
            last_quota_fetch: None,
            last_codex_fetch: None,
            last_colab_fetch: None,
            last_vitals_sample: None,
            quota_attempted_once: false,
            codex_attempted_once: false,
            colab_attempted_once: false,
            was_console_open: false,
            was_on_audit: false,
            has_full_scan: false,
            needs_full_scan: false,
            force_emit_next_scan: false,
            seen_or_key_files: BTreeSet::new(),
            seen_codex_routes: BTreeSet::new(),
            seen_colab_routes: BTreeSet::new(),
            seen_colab_account_hashes: BTreeSet::new(),
            seen_colab_calls: false,
            dirty_rollup: true,
            rollup_gen: 0,
            rollup_gen_applied: 0,
        }
    }

    pub(crate) fn bind_repaint_ctx(&self, ctx: &egui::Context) {
        register_repaint_ctx(ctx);
        if let Ok(mut guard) = self.repaint_ctx.lock() {
            if guard.is_none() {
                *guard = Some(ctx.clone());
            }
        }
    }

    pub fn set_context(&mut self, workspace: Option<&Path>, focused_work: Option<&str>) {
        let work_ref = focused_work.filter(|s| !s.is_empty());
        if self.last_raw_workspace.as_deref() != workspace {
            self.last_raw_workspace = workspace.map(Path::to_path_buf);
            let canon =
                workspace.map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
            if self.current_workspace != canon {
                self.current_workspace = canon.clone();
                self.last_scan = None;
                self.has_full_scan = false;
                self.force_emit_next_scan = true;
                if let Some(ws) = canon {
                    self.scope = match work_ref {
                        Some(wid) => TrackerScope::Task {
                            workspace: ws,
                            work_id: wid.to_owned(),
                        },
                        None => TrackerScope::Workspace(ws),
                    };
                } else {
                    self.scope = TrackerScope::Global;
                }
                self.dirty_rollup = true;
            }
        }
        if self.current_work.as_deref() != work_ref {
            self.current_work = work_ref.map(ToOwned::to_owned);
            if let TrackerScope::Task {
                workspace: ref ws,
                work_id: ref mut wid,
            } = self.scope
            {
                if wid.is_empty() {
                    if let (Some(cws), Some(cw)) = (&self.current_workspace, &self.current_work) {
                        if ws == cws {
                            *wid = cw.clone();
                            self.dirty_rollup = true;
                        }
                    }
                }
            }
        }
    }

    pub fn current_workspace(&self) -> Option<&Path> {
        self.current_workspace.as_deref()
    }

    pub fn current_work(&self) -> Option<&str> {
        self.current_work.as_deref()
    }

    pub fn force_refresh(&mut self) {
        self.last_scan = None;
        self.last_pricing_attempt = None;
        self.pricing_failure_streak = 0;
        self.last_quota_fetch = None;
        self.last_codex_fetch = None;
        self.last_colab_fetch = None;
        self.needs_full_scan = true;
        self.force_emit_next_scan = true;
        if !self.scan_in_flight {
            self.needs_full_scan = false;
            self.force_emit_next_scan = false;
            self.trigger_scan(true, true);
        }
        self.trigger_pricing_fetch(true);
        self.quota_attempted_once = true;
        self.trigger_quota_fetch(true);
        self.codex_attempted_once = true;
        self.trigger_codex_account_fetch();
        if self.has_colab_workspace() {
            self.colab_attempted_once = true;
            self.trigger_colab_account_fetch();
        }
    }

    pub fn refresh_live_plans(&mut self) {
        self.last_quota_fetch = None;
        self.last_codex_fetch = None;
        self.last_colab_fetch = None;
        self.quota_attempted_once = true;
        self.codex_attempted_once = true;
        self.trigger_quota_fetch(true);
        self.trigger_codex_account_fetch();
        if self.has_colab_workspace() {
            self.colab_attempted_once = true;
            self.trigger_colab_account_fetch();
        }
        self.status_notice = Some("Refreshing live account plans from providers…".to_owned());
    }

    pub fn has_colab_workspace(&self) -> bool {
        self.seen_colab_calls
            || !self.seen_colab_routes.is_empty()
            || !self.seen_colab_account_hashes.is_empty()
            || self.workspaces.iter().any(|w| w.is_colab_cli_configured)
    }

    fn record_colab_workspace(&mut self, ws: &WorkspaceTelemetry) -> bool {
        let mut discovered = false;
        if let Some(route) = &ws.colab_route {
            if self.seen_colab_routes.insert(route.clone()) {
                discovered = true;
            }
        }
        if let Some(h) = ws
            .colab_account_sha256
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            if self.seen_colab_account_hashes.insert(h.to_owned()) {
                discovered = true;
            }
        }
        for c in &ws.calls {
            let is_colab = c.transport_profile.to_ascii_lowercase().contains("colab")
                || c.provider_label.to_ascii_lowercase().contains("colab");
            if is_colab {
                if !self.seen_colab_calls {
                    self.seen_colab_calls = true;
                    discovered = true;
                }
                if !c.account_sha256.is_empty()
                    && self
                        .seen_colab_account_hashes
                        .insert(c.account_sha256.clone())
                {
                    discovered = true;
                }
            }
        }
        discovered
    }

    pub fn poll(&mut self, live_activity: bool, console_open: bool) -> bool {
        let mut changed = false;

        let on_audit_tab = console_open && self.tab == TrackerTab::Audit;
        let active_console = console_open && !on_audit_tab;
        let console_just_opened = console_open && !self.was_console_open;
        let left_audit_tab = active_console && self.was_on_audit;
        self.was_console_open = console_open;
        self.was_on_audit = on_audit_tab;
        if (console_just_opened && !on_audit_tab) || left_audit_tab {
            self.needs_full_scan = true;
            if !self.has_full_scan {
                self.force_emit_next_scan = true;
            }
            self.last_scan = None;
            self.dirty_rollup = true;
        }

        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                WorkerEvent::HardwareDetected(hw) => {
                    if !self.config.local_hosting.user_customized {
                        self.config.local_hosting.hardware_label = hw.recommended_rig_label.clone();
                        self.config.local_hosting.load_watts = hw.estimated_load_watts;
                        self.config.local_hosting.electricity_usd_per_kwh =
                            hw.electricity_usd_per_kwh;
                    }
                    self.local_hw = hw;
                    self.local_hw_ready = true;
                    self.dirty_rollup = true;
                    changed = true;
                }
                WorkerEvent::WorkspacesLoaded(list) => {
                    self.scan_in_flight = false;
                    self.has_full_scan = true;
                    let mut new_or_files = false;
                    let mut new_codex_routes = false;
                    let mut new_colab_routes = false;
                    for ws in &list {
                        if let Some(p) = &ws.openrouter_key_file {
                            if self.seen_or_key_files.insert(p.clone()) {
                                new_or_files = true;
                            }
                        }
                        if let Some(r) = &ws.codex_route {
                            if self.seen_codex_routes.insert(r.clone()) {
                                new_codex_routes = true;
                            }
                        }
                        if self.record_colab_workspace(ws) {
                            new_colab_routes = true;
                        }
                    }
                    self.workspaces = list;
                    if new_or_files && !self.quota_in_flight {
                        self.last_quota_fetch = None;
                        self.quota_attempted_once = false;
                    }
                    if new_codex_routes && !self.codex_account_in_flight {
                        self.last_codex_fetch = None;
                        self.codex_attempted_once = false;
                    }
                    if new_colab_routes && !self.colab_account_in_flight {
                        self.last_colab_fetch = None;
                        self.colab_attempted_once = false;
                    }
                    self.dirty_rollup = true;
                    changed = true;
                }
                WorkerEvent::SingleWorkspaceLoaded(ws) => {
                    self.scan_in_flight = false;
                    let mut new_or_files = false;
                    let mut new_codex_routes = false;
                    if let Some(p) = &ws.openrouter_key_file {
                        if self.seen_or_key_files.insert(p.clone()) {
                            new_or_files = true;
                        }
                    }
                    if let Some(r) = &ws.codex_route {
                        if self.seen_codex_routes.insert(r.clone()) {
                            new_codex_routes = true;
                        }
                    }
                    let new_colab_routes = self.record_colab_workspace(&ws);
                    if let Some(slot) = self.workspaces.iter_mut().find(|w| w.dir == ws.dir) {
                        *slot = ws;
                    } else {
                        self.workspaces.push(ws);
                    }
                    if new_or_files && !self.quota_in_flight {
                        self.last_quota_fetch = None;
                        self.quota_attempted_once = false;
                    }
                    if new_codex_routes && !self.codex_account_in_flight {
                        self.last_codex_fetch = None;
                        self.codex_attempted_once = false;
                    }
                    if new_colab_routes && !self.colab_account_in_flight {
                        self.last_colab_fetch = None;
                        self.colab_attempted_once = false;
                    }
                    self.dirty_rollup = true;
                    changed = true;
                }
                WorkerEvent::ScanUnchanged { full } => {
                    self.scan_in_flight = false;
                    if full {
                        self.has_full_scan = true;
                    }
                }
                WorkerEvent::RollupComputed {
                    gen,
                    rollup,
                    workspace_summary,
                    global_summary,
                    resolved_scope,
                } => {
                    if gen >= self.rollup_gen {
                        self.rollup_in_flight = false;
                    }
                    if gen >= self.rollup_gen_applied {
                        self.rollup_gen_applied = gen;
                        if let Some(s) = resolved_scope {
                            self.scope = s;
                        }
                        if let Some(r) = rollup {
                            self.rollup = Some(r);
                            self.rollup_seq = self.rollup_seq.wrapping_add(1).max(1);
                        }
                        if let Some(ws) = workspace_summary {
                            self.workspace_summary = ws;
                        }
                        if let Some(gl) = global_summary {
                            self.global_summary = gl;
                        }
                        changed = true;
                    }
                }
                WorkerEvent::ConfigSaved(res) => {
                    match res {
                        Ok(()) => {
                            self.status_notice =
                                Some("Economics & account settings saved.".to_owned());
                        }
                        Err(e) => {
                            self.status_notice = Some(format!("Save error: {e}"));
                        }
                    }
                    changed = true;
                }
                WorkerEvent::PricingLoaded(maybe_cat) => {
                    self.pricing_in_flight = false;
                    self.last_pricing_attempt = Some(Instant::now());
                    if let Some(cat) = maybe_cat.filter(|c| !c.models.is_empty()) {
                        self.pricing_failure_streak = 0;
                        self.catalog = cat;
                        self.dirty_rollup = true;
                        changed = true;
                    } else {
                        self.pricing_failure_streak = self.pricing_failure_streak.saturating_add(1);
                    }
                }
                WorkerEvent::QuotaLoaded(quotas) => {
                    self.quota_in_flight = false;
                    self.last_quota_fetch = Some(Instant::now());
                    if !quotas.is_empty() {
                        let ts = now_unix();
                        for q in &quotas {
                            let (plan_slug, plan_label, list_monthly) = if q.is_free_tier {
                                (
                                    "openrouter_free".to_owned(),
                                    "OpenRouter Free Tier".to_owned(),
                                    Some(0.0),
                                )
                            } else {
                                (
                                    "openrouter_paid".to_owned(),
                                    "OpenRouter Pay-Per-Token".to_owned(),
                                    None,
                                )
                            };
                            self.plan_store.record_in_memory(AccountPlanSnapshot {
                                provider_kind: "openrouter".to_owned(),
                                account_hashes: q.matched_account_hashes.clone(),
                                account_identity: q.label.clone(),
                                plan_slug,
                                plan_label,
                                list_monthly_usd: list_monthly,
                                included_monthly_cu: None,
                                remaining_cu: None,
                                payg_remaining_cu: None,
                                billing_month: utc_billing_month(ts),
                                retrieved_unix: ts,
                                source: "OpenRouter /api/v1/key".to_owned(),
                            });
                        }
                        let _ = self
                            .local_cmd_tx
                            .send(LocalCmd::SavePlanStore(self.plan_store.clone()));
                        self.openrouter_quotas = quotas;
                        self.dirty_rollup = true;
                        changed = true;
                    }
                }
                WorkerEvent::CodexAccountLoaded(infos) => {
                    self.codex_account_in_flight = false;
                    self.last_codex_fetch = Some(Instant::now());
                    let mut recorded = false;
                    for info in infos {
                        if info.connected {
                            let slug = info
                                .plan_slug
                                .as_deref()
                                .unwrap_or("")
                                .trim()
                                .to_ascii_lowercase();
                            let (plan_label, list_monthly) = chatgpt_plan_details(&slug);
                            self.plan_store.record_in_memory(AccountPlanSnapshot {
                                provider_kind: "chatgpt_oauth".to_owned(),
                                account_hashes: info.account_sha256.into_iter().collect(),
                                account_identity: info.email.clone(),
                                plan_slug: if slug.is_empty() {
                                    "unknown".to_owned()
                                } else {
                                    slug
                                },
                                plan_label,
                                list_monthly_usd: list_monthly,
                                included_monthly_cu: None,
                                remaining_cu: None,
                                payg_remaining_cu: None,
                                billing_month: utc_billing_month(info.retrieved_unix),
                                retrieved_unix: info.retrieved_unix,
                                source: "Codex account/read".to_owned(),
                            });
                            recorded = true;
                        }
                    }
                    if recorded {
                        let _ = self
                            .local_cmd_tx
                            .send(LocalCmd::SavePlanStore(self.plan_store.clone()));
                        self.dirty_rollup = true;
                        changed = true;
                    }
                }
                WorkerEvent::ColabAccountLoaded(maybe_snap) => {
                    self.colab_account_in_flight = false;
                    self.last_colab_fetch = Some(Instant::now());
                    if let Some(mut snap) = maybe_snap {
                        if snap.connected {
                            let mut hashes: Vec<String> =
                                self.seen_colab_account_hashes.iter().cloned().collect();
                            for h in &snap.account_hashes {
                                if !h.is_empty() && !hashes.contains(h) {
                                    hashes.push(h.clone());
                                }
                            }
                            for ws in &self.workspaces {
                                if let Some(h) = ws
                                    .colab_account_sha256
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                {
                                    if !hashes.iter().any(|x| x == h) {
                                        hashes.push(h.to_owned());
                                    }
                                }
                            }
                            if snap
                                .email
                                .as_deref()
                                .map(str::trim)
                                .is_none_or(str::is_empty)
                            {
                                let prev_email = self
                                    .colab_live
                                    .as_ref()
                                    .filter(|prev| prev.connected)
                                    .and_then(|prev| prev.email.clone())
                                    .or_else(|| {
                                        self.plan_store
                                            .latest_for_account("", "google_colab")
                                            .and_then(|s| s.account_identity.clone())
                                    })
                                    .or_else(|| {
                                        hashes.iter().find_map(|h| {
                                            self.plan_store
                                                .latest_for_account(h, "google_colab")
                                                .and_then(|s| s.account_identity.clone())
                                        })
                                    })
                                    .or_else(|| {
                                        self.plan_store
                                            .latest
                                            .values()
                                            .filter(|s| {
                                                s.provider_kind == "google_colab"
                                                    && s.account_identity
                                                        .as_deref()
                                                        .is_some_and(|id| !id.trim().is_empty())
                                            })
                                            .max_by_key(|s| s.retrieved_unix)
                                            .and_then(|s| s.account_identity.clone())
                                    });
                                if prev_email.is_some() {
                                    snap.email = prev_email;
                                }
                            }
                            if snap.balance_compute_units.is_none() {
                                let same_account = |prev_email: Option<&str>| -> bool {
                                    match (prev_email, snap.email.as_deref()) {
                                        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                                        _ => true,
                                    }
                                };
                                let prev_balance = self
                                    .colab_live
                                    .as_ref()
                                    .filter(|prev| {
                                        prev.connected && same_account(prev.email.as_deref())
                                    })
                                    .and_then(|prev| prev.balance_compute_units)
                                    .or_else(|| {
                                        self.plan_store
                                            .latest_for_account("", "google_colab")
                                            .filter(|s| {
                                                s.provider_kind == "google_colab"
                                                    && same_account(s.account_identity.as_deref())
                                            })
                                            .and_then(|s| s.remaining_cu)
                                    })
                                    .or_else(|| {
                                        hashes.iter().find_map(|h| {
                                            self.plan_store
                                                .latest_for_account(h, "google_colab")
                                                .filter(|s| {
                                                    s.provider_kind == "google_colab"
                                                        && same_account(
                                                            s.account_identity.as_deref(),
                                                        )
                                                })
                                                .and_then(|s| s.remaining_cu)
                                        })
                                    });
                                if prev_balance.is_some() {
                                    snap.balance_compute_units = prev_balance;
                                }
                            }
                            // Store ONLY live-probed Colab CLI metadata here; user-selected plan
                            // pricing / CU tiers are applied dynamically in `compute_rollup` so
                            // switching plans (including back to "Auto / Live") takes effect at once.
                            let base_snap = AccountPlanSnapshot {
                                provider_kind: "google_colab".to_owned(),
                                account_hashes: Vec::new(),
                                account_identity: snap.email.clone(),
                                plan_slug: "colab_cli".to_owned(),
                                plan_label: "Google Colab CLI".to_owned(),
                                list_monthly_usd: None,
                                included_monthly_cu: None,
                                remaining_cu: snap.balance_compute_units,
                                payg_remaining_cu: None,
                                billing_month: utc_billing_month(snap.retrieved_unix),
                                retrieved_unix: snap.retrieved_unix,
                                source: "Google Colab CLI (whoami + usage)".to_owned(),
                            };
                            self.plan_store.record_in_memory(base_snap.clone());
                            if !hashes.is_empty() {
                                let mut bound = base_snap;
                                bound.account_hashes = hashes;
                                self.plan_store.record_in_memory(bound);
                            }
                            let _ = self
                                .local_cmd_tx
                                .send(LocalCmd::SavePlanStore(self.plan_store.clone()));
                        }
                        self.colab_live = Some(snap);
                        self.dirty_rollup = true;
                        changed = true;
                    }
                }
                WorkerEvent::VitalsSampled(snap) => {
                    self.vitals_in_flight = false;
                    self.last_vitals_sample = Some(Instant::now());
                    if self.live_vitals.len() >= LIVE_VITALS_MAX_SAMPLES {
                        self.live_vitals.pop_front();
                    }
                    self.live_vitals.push_back(snap);
                    changed = true;
                }
            }
        }

        let want_full_scan =
            active_console || self.current_workspace.is_none() || self.needs_full_scan;
        let interval = if live_activity && !on_audit_tab {
            POLL_INTERVAL_ACTIVE
        } else if on_audit_tab || self.current_workspace.is_none() {
            POLL_INTERVAL_LIBRARY_IDLE
        } else {
            POLL_INTERVAL_IDLE
        };
        let scan_due =
            self.needs_full_scan || self.last_scan.is_none_or(|t| t.elapsed() >= interval);
        if scan_due && !self.scan_in_flight {
            let force_emit = self.force_emit_next_scan;
            self.needs_full_scan = false;
            self.force_emit_next_scan = false;
            self.trigger_scan(want_full_scan, force_emit);
        }

        let pricing_backoff = pricing_backoff_duration(self.pricing_failure_streak);
        let pricing_due = self
            .last_pricing_attempt
            .is_none_or(|t| t.elapsed() >= pricing_backoff);
        if (active_console || self.catalog.models.is_empty())
            && self.catalog.is_stale()
            && pricing_due
            && !self.pricing_in_flight
        {
            self.trigger_pricing_fetch(false);
        }

        let quota_due = self
            .last_quota_fetch
            .is_none_or(|t| t.elapsed() >= QUOTA_REFRESH_TTL);
        let quota_needs_initial =
            !self.quota_attempted_once && !self.plan_store.has_any_for_provider("openrouter");
        if (active_console
            || quota_needs_initial
            || self.workspace_summary.active_quota_alert.is_some())
            && quota_due
            && !self.quota_in_flight
        {
            self.quota_attempted_once = true;
            self.trigger_quota_fetch(false);
        }

        let codex_due = self
            .last_codex_fetch
            .is_none_or(|t| t.elapsed() >= QUOTA_REFRESH_TTL);
        let codex_needs_initial =
            !self.codex_attempted_once && !self.plan_store.has_any_for_provider("chatgpt_oauth");
        if (active_console || codex_needs_initial)
            && codex_due
            && !self.codex_account_in_flight
        {
            self.codex_attempted_once = true;
            self.trigger_codex_account_fetch();
        }

        // Probe Google Colab CLI auth & Compute Units on launch and on a 90s TTL
        // while the tracker console or workspace activity is active — zero subprocess
        // spawn if the user has no Colab workspaces or is idle on Receipt Audit!
        if self.has_colab_workspace() {
            let colab_due = self
                .last_colab_fetch
                .is_none_or(|t| t.elapsed() >= QUOTA_REFRESH_TTL);
            let colab_needs_initial = !self.colab_attempted_once;
            if (active_console
                || (live_activity && !on_audit_tab)
                || colab_needs_initial
                || self.workspace_summary.active_quota_alert.is_some())
                && colab_due
                && !self.colab_account_in_flight
            {
                self.colab_attempted_once = true;
                self.trigger_colab_account_fetch();
            }
        }

        // Poll live host vitals at 0.5 Hz ONLY while the console is open on the Local Rig tab.
        // Strictly 0 Hz when console is closed or another tab is active.
        let local_rig_visible = console_open
            && self.tab == TrackerTab::Economics
            && self.econ_tab == EconomicsSubTab::LocalRig;
        if local_rig_visible && !self.vitals_in_flight {
            let need_initial_cpu_delta = self.live_vitals.len() == 1
                && self.live_vitals[0].cpu_percent.is_none();
            let vitals_interval = if need_initial_cpu_delta {
                VITALS_INITIAL_DELTA_INTERVAL
            } else {
                VITALS_POLL_INTERVAL
            };
            let vitals_due = self
                .last_vitals_sample
                .is_none_or(|t| t.elapsed() >= vitals_interval);
            if vitals_due {
                self.vitals_in_flight = true;
                self.last_vitals_sample = Some(Instant::now());
                let hw = self.local_hw_ready.then(|| self.local_hw.clone());
                let _ = self.local_cmd_tx.send(LocalCmd::SampleVitals { hw });
            }
        }

        if self.dirty_rollup
            || (active_console && self.rollup.is_none() && !self.rollup_in_flight)
        {
            self.dispatch_rollup(active_console);
        }
        changed
    }

    pub fn recompute(&mut self) {
        self.dispatch_rollup(true);
    }

    fn dispatch_rollup(&mut self, console_open: bool) {
        self.dirty_rollup = false;
        self.rollup_gen = self.rollup_gen.wrapping_add(1).max(1);
        self.rollup_in_flight = true;
        let _ = self.local_cmd_tx.send(LocalCmd::ComputeRollup {
            gen: self.rollup_gen,
            console_open,
            current_workspace: self.current_workspace.clone(),
            current_work: self.current_work.clone(),
            scope: self.scope.clone(),
            window: self.window,
            filter_account: self.filter_account.clone(),
            filter_day_utc: self.filter_day_utc,
            workspaces: self.workspaces.clone(),
            catalog: Arc::clone(&self.catalog),
            config: self.config.clone(),
            plan_store: self.plan_store.clone(),
            openrouter_quotas: self.openrouter_quotas.clone(),
            colab_live: self.colab_live.clone(),
        });
    }

    pub fn save_config(&mut self) {
        self.dirty_rollup = true;
        let _ = self
            .local_cmd_tx
            .send(LocalCmd::SaveConfig(self.config.clone()));
    }

    fn trigger_scan(&mut self, full: bool, force_emit: bool) {
        self.scan_in_flight = true;
        self.last_scan = Some(Instant::now());
        let _ = self.local_cmd_tx.send(LocalCmd::Scan {
            full,
            force_emit,
            extra_workspace: self.current_workspace.clone(),
        });
    }

    fn trigger_pricing_fetch(&mut self, force: bool) {
        if !force && !self.catalog.is_stale() {
            return;
        }
        self.pricing_in_flight = true;
        self.last_pricing_attempt = Some(Instant::now());
        let _ = self.net_cmd_tx.send(NetCmd::FetchPricing);
    }

    fn trigger_quota_fetch(&mut self, _force: bool) {
        self.quota_in_flight = true;
        self.last_quota_fetch = Some(Instant::now());
        let extra_files: Vec<PathBuf> = self.seen_or_key_files.iter().cloned().collect();
        let _ = self.net_cmd_tx.send(NetCmd::FetchQuotas { extra_files });
    }

    fn trigger_codex_account_fetch(&mut self) {
        self.codex_account_in_flight = true;
        self.last_codex_fetch = Some(Instant::now());
        let seen_routes = self.seen_codex_routes.clone();
        let _ = self
            .net_cmd_tx
            .send(NetCmd::FetchCodexAccounts { seen_routes });
    }

    fn trigger_colab_account_fetch(&mut self) {
        if !self.has_colab_workspace() || self.colab_account_in_flight {
            return;
        }
        self.colab_account_in_flight = true;
        self.last_colab_fetch = Some(Instant::now());
        let active_route = self
            .current_workspace
            .as_ref()
            .and_then(|dir| self.workspaces.iter().find(|w| &w.dir == dir))
            .and_then(|w| w.colab_route.as_ref())
            .or_else(|| self.seen_colab_routes.iter().next());
        let auth_mode = active_route
            .map(|r| r.auth_mode.clone())
            .unwrap_or_else(|| "oauth2".to_owned());
        let account_hashes: Vec<String> = self.seen_colab_account_hashes.iter().cloned().collect();
        let _ = self.net_cmd_tx.send(NetCmd::FetchColabAccounts {
            auth_mode,
            account_hashes,
        });
    }
}

fn summary_from_rollup(r: &TrackerRollup) -> TopBarSummary {
    let active_alert = r
        .quota_alerts
        .iter()
        .find(|a| a.active_now && !a.is_colab_disconnect && a.http_status != 502);
    let show_openrouter_free = matches!(r.scope, TrackerScope::Global)
        || r.accounts
            .iter()
            .any(|a| a.provider_label.to_ascii_lowercase().contains("openrouter"));
    TopBarSummary {
        has_data: r.total.calls > 0,
        total_tokens: r.total.total_tokens,
        cache_hit_pct: r.total.cache_hit_ratio().map(|v| v * 100.0),
        actual_usd: r.total.actual_billed_usd,
        market_equiv_usd: r.total.market_equiv_usd,
        active_quota_alert: active_alert.map(|a| a.message.clone()),
        active_quota_provider: active_alert.map(|a| a.account_display.clone()),
        free_reqs_today: show_openrouter_free
            .then_some(r.openrouter_free.as_ref())
            .flatten()
            .map(|f| {
                (
                    f.requests_today_utc,
                    f.daily_cap,
                    f.daily_limit_hit_today,
                )
            }),
        calls: r.total.calls,
    }
}
