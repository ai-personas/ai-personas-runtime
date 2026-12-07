//! Live LLM API Tracker & Multi-Billing Economics Engine for Persona Studio.
//!
//! Tracks real token volumes, prompt cache hit rates & savings, exact account
//! & purpose attribution, calendar/time provenance, HTTP 429 / provider quota
//! diagnostics, actual spend, and transparent hypothetical market-equivalent
//! economics across Pay-per-token, Free API, OAuth Subscription, Local LLM,
//! and Cloud GPU self-hosted instances (hourly rate + claimed/purchased credits).
pub mod hardware;
pub mod pricing;
pub mod store;
pub mod ui;

use crate::desktop::providers::{
    fetch_openrouter_key_quota, fetch_openrouter_market_pricing, locate_openrouter_keys,
    OpenRouterKeyQuota,
};
use pricing::{
    chatgpt_plan_details, now_unix, utc_billing_month, AccountPlanSnapshot, AccountPlanStore,
    CodexAccountInfo, EconomicsConfig, PricingCatalogCache,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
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

enum WorkerEvent {
    WorkspacesLoaded(Vec<Arc<WorkspaceTelemetry>>),
    SingleWorkspaceLoaded(Arc<WorkspaceTelemetry>),
    ScanUnchanged { full: bool },
    PricingLoaded(PricingCatalogCache),
    QuotaLoaded(Vec<OpenRouterKeyQuota>),
    CodexAccountLoaded(Vec<CodexAccountInfo>),
}

pub struct TrackerController {
    pub scope: TrackerScope,
    pub window: TimeWindow,
    pub tab: TrackerTab,
    pub econ_tab: EconomicsSubTab,
    pub breakdown: BreakdownKind,
    pub call_filter: CallFilter,
    pub call_search: String,
    pub model_search: String,
    /// Interactive cross-filter set by clicking an Account node in the Flow Ribbon or Accounts tab.
    pub filter_account: Option<String>,
    /// Interactive day filter (UTC midnight unix) set by clicking a Day cell in the Activity Strip.
    pub filter_day_utc: Option<u64>,
    pub config: EconomicsConfig,
    pub catalog: PricingCatalogCache,
    /// Persisted store of live-retrieved account plan snapshots per provider & billing month (`YYYY-MM`).
    pub plan_store: AccountPlanStore,
    pub openrouter_quota: Option<OpenRouterKeyQuota>,
    pub workspaces: Vec<Arc<WorkspaceTelemetry>>,
    pub rollup: Option<TrackerRollup>,
    pub workspace_summary: TopBarSummary,
    pub global_summary: TopBarSummary,
    pub status_notice: Option<String>,
    pub editing_model: Option<String>,
    pub edit_in_str: String,
    pub edit_cached_str: String,
    pub edit_out_str: String,
    pub renaming_account: Option<String>,
    pub rename_account_buf: String,
    /// Detected local workstation CPU / RAM / GPU specs used to drive realistic Local Rig economics.
    pub local_hw: hardware::LocalHardwareProfile,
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
    scan_cache: Arc<Mutex<TelemetryCache>>,
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    scan_in_flight: bool,
    pricing_in_flight: bool,
    quota_in_flight: bool,
    codex_account_in_flight: bool,
    last_scan: Option<Instant>,
    last_quota_fetch: Option<Instant>,
    last_codex_fetch: Option<Instant>,
    quota_attempted_once: bool,
    codex_attempted_once: bool,
    was_console_open: bool,
    has_full_scan: bool,
    needs_full_scan: bool,
    force_emit_next_scan: bool,
    seen_or_key_files: BTreeSet<PathBuf>,
    seen_codex_routes: BTreeSet<(PathBuf, PathBuf, PathBuf)>,
    dirty_rollup: bool,
}

impl Default for TrackerController {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl TrackerController {
    pub fn new(current_workspace: Option<PathBuf>, current_work: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut config = EconomicsConfig::load();
        let local_hw = hardware::LocalHardwareProfile::detect_cached();
        if !config.local_hosting.user_customized {
            config.local_hosting.hardware_label = local_hw.recommended_rig_label.clone();
            config.local_hosting.load_watts = local_hw.estimated_load_watts;
            config.local_hosting.electricity_usd_per_kwh = local_hw.electricity_usd_per_kwh;
        }
        let catalog = PricingCatalogCache::load();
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
            model_search: String::new(),
            filter_account: None,
            filter_day_utc: None,
            config,
            catalog,
            plan_store,
            openrouter_quota: None,
            workspaces: Vec::new(),
            rollup: None,
            workspace_summary: TopBarSummary::default(),
            global_summary: TopBarSummary::default(),
            status_notice: None,
            editing_model: None,
            edit_in_str: String::new(),
            edit_cached_str: String::new(),
            edit_out_str: String::new(),
            renaming_account: None,
            rename_account_buf: String::new(),
            local_hw,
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
            scan_cache: Arc::new(Mutex::new(TelemetryCache::default())),
            tx,
            rx,
            scan_in_flight: false,
            pricing_in_flight: false,
            quota_in_flight: false,
            codex_account_in_flight: false,
            last_scan: None,
            last_quota_fetch: None,
            last_codex_fetch: None,
            quota_attempted_once: false,
            codex_attempted_once: false,
            was_console_open: false,
            has_full_scan: false,
            needs_full_scan: false,
            force_emit_next_scan: false,
            seen_or_key_files: BTreeSet::new(),
            seen_codex_routes: BTreeSet::new(),
            dirty_rollup: true,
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
        self.last_quota_fetch = None;
        self.last_codex_fetch = None;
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
    }

    pub fn refresh_live_plans(&mut self) {
        self.last_quota_fetch = None;
        self.last_codex_fetch = None;
        self.quota_attempted_once = true;
        self.codex_attempted_once = true;
        self.trigger_quota_fetch(true);
        self.trigger_codex_account_fetch();
        self.status_notice = Some("Refreshing live account plans from providers…".to_owned());
    }

    pub fn poll(&mut self, live_activity: bool, console_open: bool) -> bool {
        let mut changed = false;

        let console_just_opened = console_open && !self.was_console_open;
        self.was_console_open = console_open;
        if console_just_opened {
            self.needs_full_scan = true;
            if !self.has_full_scan {
                self.force_emit_next_scan = true;
            }
            self.last_scan = None;
            self.dirty_rollup = true;
        }

        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::WorkspacesLoaded(list) => {
                    self.scan_in_flight = false;
                    self.has_full_scan = true;
                    let mut new_or_files = false;
                    let mut new_codex_routes = false;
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
                    self.dirty_rollup = true;
                    changed = true;
                }
                WorkerEvent::ScanUnchanged { full } => {
                    self.scan_in_flight = false;
                    if full {
                        self.has_full_scan = true;
                    }
                }
                WorkerEvent::PricingLoaded(cat) => {
                    self.pricing_in_flight = false;
                    if !cat.models.is_empty() {
                        self.catalog = cat;
                        self.dirty_rollup = true;
                        changed = true;
                    }
                }
                WorkerEvent::QuotaLoaded(quotas) => {
                    self.quota_in_flight = false;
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
                        self.plan_store.record(AccountPlanSnapshot {
                            provider_kind: "openrouter".to_owned(),
                            account_hashes: q.matched_account_hashes.clone(),
                            account_identity: q.label.clone(),
                            plan_slug,
                            plan_label,
                            list_monthly_usd: list_monthly,
                            billing_month: utc_billing_month(ts),
                            retrieved_unix: ts,
                            source: "OpenRouter /api/v1/key".to_owned(),
                        });
                    }
                    if let Some(first) = quotas.into_iter().next() {
                        self.openrouter_quota = Some(first);
                    }
                    self.dirty_rollup = true;
                    changed = true;
                }
                WorkerEvent::CodexAccountLoaded(infos) => {
                    self.codex_account_in_flight = false;
                    for info in infos {
                        if info.connected {
                            let slug = info
                                .plan_slug
                                .as_deref()
                                .unwrap_or("")
                                .trim()
                                .to_ascii_lowercase();
                            let (plan_label, list_monthly) = chatgpt_plan_details(&slug);
                            self.plan_store.record(AccountPlanSnapshot {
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
                                billing_month: utc_billing_month(info.retrieved_unix),
                                retrieved_unix: info.retrieved_unix,
                                source: "Codex account/read".to_owned(),
                            });
                            self.dirty_rollup = true;
                            changed = true;
                        }
                    }
                }
            }
        }

        let want_full_scan =
            console_open || self.current_workspace.is_none() || self.needs_full_scan;
        let interval = if live_activity || console_open {
            POLL_INTERVAL_ACTIVE
        } else if self.current_workspace.is_none() {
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

        if (console_open || self.catalog.models.is_empty())
            && self.catalog.is_stale()
            && !self.pricing_in_flight
        {
            self.trigger_pricing_fetch(false);
        }

        let quota_due = self
            .last_quota_fetch
            .is_none_or(|t| t.elapsed() >= QUOTA_REFRESH_TTL);
        let quota_needs_initial =
            !self.quota_attempted_once && !self.plan_store.has_any_for_provider("openrouter");
        if (console_open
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
        if (console_open || codex_needs_initial) && codex_due && !self.codex_account_in_flight {
            self.codex_attempted_once = true;
            self.trigger_codex_account_fetch();
        }

        if self.dirty_rollup || (console_open && self.rollup.is_none()) {
            self.recompute_inner(console_open);
            changed = true;
        }
        changed
    }

    pub fn recompute(&mut self) {
        self.recompute_inner(true);
    }

    fn recompute_inner(&mut self, console_open: bool) {
        self.dirty_rollup = false;
        if !console_open {
            if let Some(ws) = &self.current_workspace {
                let ws_rollup = compute_rollup(
                    &self.workspaces,
                    &TrackerScope::Workspace(ws.clone()),
                    TimeWindow::AllTime,
                    None,
                    None,
                    &self.catalog,
                    &self.config,
                    &self.plan_store,
                    self.openrouter_quota.as_ref(),
                );
                self.workspace_summary = summary_from_rollup(&ws_rollup);
            } else {
                let gl_rollup = compute_rollup(
                    &self.workspaces,
                    &TrackerScope::Global,
                    TimeWindow::AllTime,
                    None,
                    None,
                    &self.catalog,
                    &self.config,
                    &self.plan_store,
                    self.openrouter_quota.as_ref(),
                );
                self.global_summary = summary_from_rollup(&gl_rollup);
                if self.scope == TrackerScope::Global
                    && self.window == TimeWindow::AllTime
                    && self.filter_account.is_none()
                    && self.filter_day_utc.is_none()
                {
                    self.rollup = Some(gl_rollup);
                }
            }
            return;
        }

        if let TrackerScope::Task {
            ref workspace,
            ref mut work_id,
        } = self.scope
        {
            if let Some(ws) = self.workspaces.iter().find(|w| &w.dir == workspace) {
                if !ws.works.contains_key(work_id) {
                    if let Some(cw) = self
                        .current_work
                        .as_ref()
                        .filter(|id| ws.works.contains_key(*id))
                    {
                        *work_id = cw.clone();
                    } else if let Some(first) = ws.works.keys().next() {
                        *work_id = first.clone();
                    }
                }
            }
        }

        let rollup = compute_rollup(
            &self.workspaces,
            &self.scope,
            self.window,
            self.filter_account.as_deref(),
            self.filter_day_utc,
            &self.catalog,
            &self.config,
            &self.plan_store,
            self.openrouter_quota.as_ref(),
        );

        if let Some(ws) = &self.current_workspace {
            if self.scope == TrackerScope::Workspace(ws.clone())
                && self.window == TimeWindow::AllTime
                && self.filter_account.is_none()
                && self.filter_day_utc.is_none()
            {
                self.workspace_summary = summary_from_rollup(&rollup);
            } else {
                let ws_rollup = compute_rollup(
                    &self.workspaces,
                    &TrackerScope::Workspace(ws.clone()),
                    TimeWindow::AllTime,
                    None,
                    None,
                    &self.catalog,
                    &self.config,
                    &self.plan_store,
                    self.openrouter_quota.as_ref(),
                );
                self.workspace_summary = summary_from_rollup(&ws_rollup);
            }
            if self.scope == TrackerScope::Global
                && self.window == TimeWindow::AllTime
                && self.filter_account.is_none()
                && self.filter_day_utc.is_none()
            {
                self.global_summary = summary_from_rollup(&rollup);
            }
        } else if self.scope == TrackerScope::Global
            && self.window == TimeWindow::AllTime
            && self.filter_account.is_none()
            && self.filter_day_utc.is_none()
        {
            self.global_summary = summary_from_rollup(&rollup);
        } else {
            let gl_rollup = compute_rollup(
                &self.workspaces,
                &TrackerScope::Global,
                TimeWindow::AllTime,
                None,
                None,
                &self.catalog,
                &self.config,
                &self.plan_store,
                self.openrouter_quota.as_ref(),
            );
            self.global_summary = summary_from_rollup(&gl_rollup);
        }

        self.rollup = Some(rollup);
    }

    pub fn save_config(&mut self) {
        self.dirty_rollup = true;
        match self.config.save() {
            Ok(()) => self.status_notice = Some("Economics & account settings saved.".to_owned()),
            Err(e) => self.status_notice = Some(format!("Save error: {e}")),
        }
    }

    fn trigger_scan(&mut self, full: bool, force_emit: bool) {
        self.scan_in_flight = true;
        self.last_scan = Some(Instant::now());
        let tx = self.tx.clone();
        let extra = self.current_workspace.clone();
        let cache = Arc::clone(&self.scan_cache);
        std::thread::spawn(move || {
            if !full {
                if let Some(active) = extra.as_deref() {
                    let loaded = if let Ok(mut guard) = cache.lock() {
                        guard.load_single(active, force_emit)
                    } else {
                        TelemetryCache::default().load_single(active, true)
                    };
                    let ev = match loaded {
                        Some(ws) => WorkerEvent::SingleWorkspaceLoaded(ws),
                        None => WorkerEvent::ScanUnchanged { full: false },
                    };
                    let _ = tx.send(ev);
                    return;
                }
            }
            let loaded = if let Ok(mut guard) = cache.lock() {
                guard.load_all(extra.as_deref(), force_emit)
            } else {
                TelemetryCache::default().load_all(extra.as_deref(), true)
            };
            let ev = match loaded {
                Some(list) => WorkerEvent::WorkspacesLoaded(list),
                None => WorkerEvent::ScanUnchanged { full: true },
            };
            let _ = tx.send(ev);
        });
    }

    fn trigger_pricing_fetch(&mut self, force: bool) {
        if !force && !self.catalog.is_stale() {
            return;
        }
        self.pricing_in_flight = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if let Ok(models) = fetch_openrouter_market_pricing() {
                let cache = PricingCatalogCache {
                    fetched_at_unix: pricing::now_unix(),
                    models,
                };
                cache.save();
                let _ = tx.send(WorkerEvent::PricingLoaded(cache));
            } else {
                let _ = tx.send(WorkerEvent::PricingLoaded(PricingCatalogCache::default()));
            }
        });
    }

    fn trigger_quota_fetch(&mut self, _force: bool) {
        let extra_files: Vec<PathBuf> = self.seen_or_key_files.iter().cloned().collect();
        let keys = locate_openrouter_keys(&extra_files);
        if keys.is_empty() {
            self.last_quota_fetch = Some(Instant::now());
            return;
        }
        self.quota_in_flight = true;
        self.last_quota_fetch = Some(Instant::now());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for key in keys {
                if let Ok(q) = fetch_openrouter_key_quota(&key) {
                    out.push(q);
                }
            }
            let _ = tx.send(WorkerEvent::QuotaLoaded(out));
        });
    }

    #[cfg(unix)]
    fn trigger_codex_account_fetch(&mut self) {
        let mut routes: BTreeSet<(PathBuf, PathBuf, PathBuf)> = self.seen_codex_routes.clone();
        if let Some(c) = crate::desktop::helpers::codex(None) {
            routes.insert((
                PathBuf::from(c.executable),
                PathBuf::from(c.host_home),
                PathBuf::from(c.codex_home),
            ));
        }
        if routes.is_empty() {
            self.last_codex_fetch = Some(Instant::now());
            return;
        }
        self.codex_account_in_flight = true;
        self.last_codex_fetch = Some(Instant::now());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for (exe, host_home, codex_home) in routes {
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
            let _ = tx.send(WorkerEvent::CodexAccountLoaded(out));
        });
    }

    #[cfg(not(unix))]
    fn trigger_codex_account_fetch(&mut self) {
        self.last_codex_fetch = Some(Instant::now());
    }
}

fn summary_from_rollup(r: &TrackerRollup) -> TopBarSummary {
    let active_alert = r.quota_alerts.iter().find(|a| a.active_now);
    TopBarSummary {
        has_data: r.total.calls > 0,
        total_tokens: r.total.total_tokens,
        cache_hit_pct: r.total.cache_hit_ratio().map(|v| v * 100.0),
        actual_usd: r.total.actual_billed_usd,
        market_equiv_usd: r.total.market_equiv_usd,
        active_quota_alert: active_alert.map(|a| a.message.clone()),
        active_quota_provider: active_alert.map(|a| a.account_display.clone()),
        free_reqs_today: r.openrouter_free.as_ref().map(|f| {
            (
                f.requests_today_utc,
                f.daily_cap,
                f.daily_limit_hit_today,
            )
        }),
        calls: r.total.calls,
    }
}
