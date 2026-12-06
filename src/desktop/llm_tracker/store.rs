//! Fast incremental SQLite scanner & multi-scope aggregator (Per-Task,
//! Workspace, and Global across all saved studios on the machine).
use super::pricing::{
    compute_cloud_economics, compute_token_cost, infer_billing_mode, now_unix, resolve_market_rate,
    BillingMode, CloudEconomicsSummary, EconomicsConfig, PricingCatalogCache, RateCard, RateSource,
};
use crate::desktop::providers::{transport_label, OpenRouterKeyQuota};
use ai_personas::provider::RateLimitDiagnostic;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileStamp {
    pub sqlite_len: u64,
    pub sqlite_mtime: u64,
    pub wal_len: u64,
    pub wal_mtime: u64,
}

fn file_meta_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (len, mtime)
}

pub fn workspace_stamp(workspace_dir: &Path) -> Option<FileStamp> {
    let db = workspace_dir.join("neural.sqlite");
    if !db.is_file() {
        return None;
    }
    let (sqlite_len, sqlite_mtime) = file_meta_stamp(&db);
    let wal = workspace_dir.join("neural.sqlite-wal");
    let (wal_len, wal_mtime) = file_meta_stamp(&wal);
    Some(FileStamp {
        sqlite_len,
        sqlite_mtime,
        wal_len,
        wal_mtime,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Decision,
    Appraisal,
    Comparison,
}

impl CallKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Decision => "Decision",
            Self::Appraisal => "Appraisal",
            Self::Comparison => "Probe",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CallRecord {
    pub workspace_dir: PathBuf,
    pub workspace_name: String,
    pub work_id: String,
    pub work_title: String,
    pub actor: String,
    pub actor_label: String,
    pub invocation_id: String,
    pub kind: CallKind,
    pub state: String,
    pub created_unix: u64,
    pub updated_unix: u64,
    pub elapsed_ms: u64,
    pub transport_profile: String,
    pub provider_label: String,
    pub model: String,
    pub effort: String,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub tokens_reported: bool,
    pub actual_cost_microusd: Option<u64>,
    pub http_status: Option<u16>,
    pub error_message: Option<String>,
    pub is_quota_error: bool,
    pub is_daily_free_limit: bool,
    pub is_rate_limit: bool,
    pub rate_limit: Option<RateLimitDiagnostic>,
}

#[derive(Clone, Debug)]
pub struct WorkMeta {
    pub title: String,
    pub open: bool,
}

#[derive(Clone, Debug)]
pub struct WorkspaceTelemetry {
    pub dir: PathBuf,
    pub name: String,
    pub stamp: FileStamp,
    pub works: BTreeMap<String, WorkMeta>,
    pub calls: Vec<CallRecord>,
}

#[derive(Default)]
pub struct TelemetryCache {
    entries: HashMap<PathBuf, WorkspaceTelemetry>,
}

impl TelemetryCache {
    pub fn load_all(&mut self, extra_workspace: Option<&Path>) -> Vec<WorkspaceTelemetry> {
        let mut dirs: Vec<PathBuf> = discover_workspace_dirs();
        if let Some(extra) = extra_workspace {
            let canon = fs::canonicalize(extra).unwrap_or_else(|_| extra.to_path_buf());
            if !dirs.iter().any(|d| d == &canon) && canon.join("neural.sqlite").is_file() {
                dirs.push(canon);
            }
        }
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for dir in dirs {
            let canon = fs::canonicalize(&dir).unwrap_or(dir);
            if !seen.insert(canon.clone()) {
                continue;
            }
            let Some(stamp) = workspace_stamp(&canon) else {
                continue;
            };
            let needs_reload = self
                .entries
                .get(&canon)
                .is_none_or(|cached| cached.stamp != stamp);
            if needs_reload {
                if let Ok(loaded) = scan_workspace(&canon, stamp) {
                    self.entries.insert(canon.clone(), loaded);
                }
            }
            if let Some(entry) = self.entries.get(&canon) {
                out.push(entry.clone());
            }
        }
        // Sort most recently active workspace first.
        out.sort_by(|a, b| {
            let a_max = a.calls.iter().map(|c| c.updated_unix).max().unwrap_or(0);
            let b_max = b.calls.iter().map(|c| c.updated_unix).max().unwrap_or(0);
            b_max.cmp(&a_max).then_with(|| a.name.cmp(&b.name))
        });
        out
    }
}

pub fn discover_workspace_dirs() -> Vec<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|b| b.join("ai-personas/editable-workspaces"));
    let Some(base) = base else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        let p = entry.path();
        if p.is_dir() && p.join("neural.sqlite").is_file() {
            out.push(p);
        }
    }
    out
}

fn friendly_work_title(body: &Value, id: &str) -> String {
    let raw = body["title"]
        .as_str()
        .or_else(|| body["original_need"].as_str())
        .unwrap_or(id)
        .trim();
    let line = raw.lines().next().unwrap_or(id).trim();
    if line.is_empty() {
        id.to_owned()
    } else if line.chars().count() > 72 {
        let s: String = line.chars().take(72).collect();
        format!("{s}…")
    } else {
        line.to_owned()
    }
}

fn scan_workspace(dir: &Path, stamp: FileStamp) -> Result<WorkspaceTelemetry, String> {
    let db_path = dir.join("neural.sqlite");
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("open {}: {e}", db_path.display()))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(250));

    let ws_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace")
        .to_owned();

    let mut works: BTreeMap<String, WorkMeta> = BTreeMap::new();
    let mut actor_labels: HashMap<String, String> = HashMap::new();
    let mut actor_models: HashMap<String, String> = HashMap::new();
    let mut actor_profiles: HashMap<String, String> = HashMap::new();
    let mut default_model: Option<String> = None;
    let mut default_profile: Option<String> = None;

    if let Ok(mut stmt) = conn.prepare(
        "SELECT h.kind, h.id, o.bytes
         FROM heads h
         JOIN objects o ON o.digest = h.digest
         WHERE h.kind IN ('work', 'persona', 'config')",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        }) {
            for row in rows.flatten() {
                let (kind, id, bytes) = row;
                let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
                    continue;
                };
                match kind.as_str() {
                    "work" => {
                        let title = friendly_work_title(&body, &id);
                        let open = body["phase"].as_str() != Some("dissolved");
                        works.insert(id, WorkMeta { title, open });
                    }
                    "persona" => {
                        if let Some(label) = body["label"].as_str().filter(|s| !s.is_empty()) {
                            actor_labels.insert(id.clone(), label.to_owned());
                        }
                        if let Some(m) = body["provider"]["model"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        {
                            actor_models.insert(id.clone(), m.to_owned());
                        }
                        if let Some(tp) = body["provider"]["evidence"]["transport_profile"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        {
                            actor_profiles.insert(id.clone(), tp.to_owned());
                        }
                    }
                    "config" => {
                        if let Some(m) = body["provider"]["model"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        {
                            default_model = Some(m.to_owned());
                        }
                        if let Some(tp) = body["provider"]["evidence"]["transport_profile"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        {
                            default_profile = Some(tp.to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let mut calls = Vec::new();
    let mut stmt = conn
        .prepare(
            "SELECT i.id, i.work, i.actor, i.state, i.created, i.updated, o.bytes
             FROM invocations i
             LEFT JOIN objects o ON o.digest = i.receipt
             ORDER BY i.rowid ASC",
        )
        .map_err(|e| format!("prepare invocations: {e}"))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<Vec<u8>>>(6)?,
            ))
        })
        .map_err(|e| format!("query invocations: {e}"))?;

    for row in rows.flatten() {
        let (inv_id, work_id, actor, state, created, updated, receipt_bytes) = row;
        let rec: Value = receipt_bytes
            .as_deref()
            .and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or(Value::Null);

        let transport_profile = rec["audit"]["transport_profile"]
            .as_str()
            .or_else(|| rec["transport_profile"].as_str())
            .map(ToOwned::to_owned)
            .or_else(|| actor_profiles.get(&actor).cloned())
            .or_else(|| default_profile.clone())
            .unwrap_or_else(|| "unknown".to_owned());

        let provider_label = transport_label(&transport_profile)
            .unwrap_or_else(|| {
                if transport_profile.contains("openrouter") {
                    "OpenRouter API key"
                } else if transport_profile.contains("chatgpt") {
                    "ChatGPT OAuth"
                } else if transport_profile.contains("anthropic") {
                    "Anthropic API key"
                } else if transport_profile.contains("openai") || transport_profile.contains("platform") {
                    "OpenAI API key"
                } else if transport_profile == "unknown" {
                    "Unknown provider"
                } else {
                    "Custom provider"
                }
            })
            .to_owned();

        let model = rec["reported_model"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| rec["requested_model"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| rec["model"].as_str().filter(|s| !s.is_empty()))
            .map(ToOwned::to_owned)
            .or_else(|| actor_models.get(&actor).cloned())
            .or_else(|| default_model.clone())
            .unwrap_or_else(|| "unknown".to_owned());

        let effort = rec["reported_effort"]
            .as_str()
            .unwrap_or("default")
            .to_owned();

        let usage = &rec["usage"];
        let input_tokens = usage["input_tokens"].as_u64().unwrap_or(0);
        let cached_input_tokens = usage["cached_input_tokens"]
            .as_u64()
            .unwrap_or(0)
            .min(input_tokens);
        let cache_write_tokens = usage["cache_write_input_tokens"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(usage["cache_write_30m_input_tokens"].as_u64().unwrap_or(0))
            .saturating_add(usage["cache_write_12h_input_tokens"].as_u64().unwrap_or(0));
        let output_tokens = usage["output_tokens"].as_u64().unwrap_or(0);
        let reasoning_tokens = usage["reasoning_tokens"]
            .as_u64()
            .unwrap_or(0)
            .min(output_tokens);
        let total_tokens = usage["total_tokens"]
            .as_u64()
            .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
        let tokens_reported = usage["input_tokens"].is_u64()
            || usage["output_tokens"].is_u64()
            || usage["total_tokens"].is_u64();
        let actual_cost_microusd = usage["actual_cost_microusd"].as_u64();

        let http_status = rec["http_status"].as_u64().map(|v| v as u16);
        let http_diag = &rec["http_diagnostic"];
        let stream_err = &rec["stream_error_diagnostic"];
        let error_message = http_diag["message"]
            .as_str()
            .or_else(|| stream_err["message"].as_str())
            .or_else(|| rec["error"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let lower_err = error_message
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        let is_daily_free_limit = http_status == Some(429)
            && (lower_err.contains("free-models-per-day")
                || lower_err.contains("daily limit")
                || lower_err.contains("per-day"));
        let is_quota_error = is_daily_free_limit
            || http_status == Some(402)
            || http_diag["error_type"] == "insufficient_quota"
            || http_diag["error_code"] == "insufficient_quota"
            || lower_err.contains("insufficient_quota")
            || lower_err.contains("insufficient credits")
            || lower_err.contains("quota exceeded");
        let is_rate_limit = http_status == Some(429);

        let rate_limit: Option<RateLimitDiagnostic> = rec
            .get("rate_limit")
            .filter(|v| !v.is_null())
            .and_then(|v| serde_json::from_value(v.clone()).ok());

        let elapsed_ms = rec["elapsed_ms"].as_u64().unwrap_or_else(|| {
            updated
                .saturating_sub(created)
                .max(0)
                .saturating_mul(1000) as u64
        });

        let kind = if inv_id.starts_with("appr-") {
            CallKind::Appraisal
        } else if inv_id.starts_with("probe-") || state.starts_with("probe_") {
            CallKind::Comparison
        } else {
            CallKind::Decision
        };

        let work_title = works
            .get(&work_id)
            .map(|w| w.title.clone())
            .unwrap_or_else(|| work_id.clone());
        let actor_label = actor_labels
            .get(&actor)
            .cloned()
            .unwrap_or_else(|| actor.clone());

        calls.push(CallRecord {
            workspace_dir: dir.to_path_buf(),
            workspace_name: ws_name.clone(),
            work_id,
            work_title,
            actor,
            actor_label,
            invocation_id: inv_id,
            kind,
            state,
            created_unix: created.max(0) as u64,
            updated_unix: updated.max(0) as u64,
            elapsed_ms,
            transport_profile,
            provider_label,
            model,
            effort,
            input_tokens,
            cached_input_tokens,
            cache_write_tokens,
            output_tokens,
            reasoning_tokens,
            total_tokens,
            tokens_reported,
            actual_cost_microusd,
            http_status,
            error_message,
            is_quota_error,
            is_daily_free_limit,
            is_rate_limit,
            rate_limit,
        });
    }

    Ok(WorkspaceTelemetry {
        dir: dir.to_path_buf(),
        name: ws_name,
        stamp,
        works,
        calls,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerScope {
    Task { workspace: PathBuf, work_id: String },
    Workspace(PathBuf),
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeWindow {
    Today,
    Days7,
    Days30,
    AllTime,
}

impl TimeWindow {
    pub const ALL: [Self; 4] = [Self::Today, Self::Days7, Self::Days30, Self::AllTime];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today (UTC)",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::AllTime => "All time",
        }
    }

    pub fn cutoff_unix(self, now: u64) -> u64 {
        match self {
            Self::Today => now - (now % 86_400),
            Self::Days7 => now.saturating_sub(7 * 86_400),
            Self::Days30 => now.saturating_sub(30 * 86_400),
            Self::AllTime => 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MetricBucket {
    pub calls: u64,
    pub accepted: u64,
    pub appraisals: u64,
    pub rejected: u64,
    pub provider_failed: u64,
    pub rate_limited_429: u64,
    pub quota_hits: u64,
    pub in_flight: u64,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub actual_billed_usd: f64,
    pub actual_billed_calls: u64,
    pub market_equiv_usd: f64,
    pub uncached_equiv_usd: f64,
    pub cache_savings_usd: f64,
    pub wasted_rejected_tokens: u64,
    pub wasted_rejected_market_usd: f64,
    pub elapsed_ms_total: u64,
}

impl MetricBucket {
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        (self.input_tokens > 0)
            .then_some((self.cached_input_tokens as f64 / self.input_tokens as f64).clamp(0.0, 1.0))
    }

    pub fn fresh_input_tokens(&self) -> u64 {
        self.input_tokens.saturating_sub(self.cached_input_tokens)
    }

    pub fn direct_output_tokens(&self) -> u64 {
        self.output_tokens.saturating_sub(self.reasoning_tokens)
    }

    pub fn saved_vs_market_usd(&self) -> f64 {
        (self.market_equiv_usd - self.actual_billed_usd).max(0.0)
    }

    pub fn avg_latency_ms(&self) -> Option<u64> {
        let done = self.calls.saturating_sub(self.in_flight);
        (done > 0).then_some(self.elapsed_ms_total / done)
    }

    fn accumulate(
        &mut self,
        c: &CallRecord,
        billing: BillingMode,
        actual_usd: f64,
        has_actual: bool,
        market_usd: f64,
        uncached_usd: f64,
        cache_saved_usd: f64,
    ) {
        self.calls += 1;
        match c.state.as_str() {
            "accepted" => self.accepted += 1,
            "probe_complete" => self.appraisals += 1,
            "rejected" | "probe_invalid" => {
                self.rejected += 1;
                self.wasted_rejected_tokens =
                    self.wasted_rejected_tokens.saturating_add(c.total_tokens);
                self.wasted_rejected_market_usd += market_usd;
            }
            "provider_failed" => self.provider_failed += 1,
            "dispatched" | "prepared" => self.in_flight += 1,
            _ => {}
        }
        if c.is_rate_limit {
            self.rate_limited_429 += 1;
        }
        if c.is_quota_error {
            self.quota_hits += 1;
        }
        self.input_tokens = self.input_tokens.saturating_add(c.input_tokens);
        self.cached_input_tokens = self
            .cached_input_tokens
            .saturating_add(c.cached_input_tokens);
        self.cache_write_tokens = self.cache_write_tokens.saturating_add(c.cache_write_tokens);
        self.output_tokens = self.output_tokens.saturating_add(c.output_tokens);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(c.reasoning_tokens);
        self.total_tokens = self.total_tokens.saturating_add(c.total_tokens);
        if has_actual {
            self.actual_billed_usd += actual_usd;
            self.actual_billed_calls += 1;
        } else if matches!(billing, BillingMode::PayPerToken) && c.tokens_reported {
            // Paid API call without provider-reported charge: market rate is the estimated billed charge.
            self.actual_billed_usd += market_usd;
            self.actual_billed_calls += 1;
        }
        self.market_equiv_usd += market_usd;
        self.uncached_equiv_usd += uncached_usd;
        self.cache_savings_usd += cache_saved_usd;
        self.elapsed_ms_total = self.elapsed_ms_total.saturating_add(c.elapsed_ms);
    }
}

#[derive(Clone, Debug)]
pub struct ProviderRow {
    pub provider_label: String,
    pub billing_mode: BillingMode,
    pub metrics: MetricBucket,
    pub last_status: Option<u16>,
    pub last_error: Option<String>,
    pub quota_blocked_now: bool,
    pub last_rate_limit: Option<RateLimitDiagnostic>,
    pub last_call_unix: u64,
}

#[derive(Clone, Debug)]
pub struct ModelRow {
    pub model: String,
    pub provider_label: String,
    pub billing_mode: BillingMode,
    pub rate: RateCard,
    pub rate_source: RateSource,
    pub matched_id: String,
    pub metrics: MetricBucket,
}

#[derive(Clone, Debug)]
pub struct TaskRow {
    pub workspace_dir: PathBuf,
    pub workspace_name: String,
    pub work_id: String,
    pub work_title: String,
    pub open: bool,
    pub metrics: MetricBucket,
    pub last_call_unix: u64,
    pub quota_blocked_now: bool,
}

#[derive(Clone, Debug)]
pub struct PersonaRow {
    pub workspace_name: String,
    pub actor_label: String,
    pub primary_model: String,
    pub metrics: MetricBucket,
}

#[derive(Clone, Debug)]
pub struct WorkspaceRow {
    pub dir: PathBuf,
    pub name: String,
    pub work_count: usize,
    pub metrics: MetricBucket,
    pub last_call_unix: u64,
    pub quota_blocked_now: bool,
}

#[derive(Clone, Debug)]
pub struct SeriesPoint {
    pub label: String,
    pub input_fresh: u64,
    pub input_cached: u64,
    pub output_tokens: u64,
    pub cache_ratio: f32,
    pub market_usd: f64,
    pub calls: u64,
    pub rate_limited: u64,
}

#[derive(Clone, Debug)]
pub struct QuotaAlert {
    pub provider_label: String,
    pub model: String,
    pub workspace_name: String,
    pub http_status: u16,
    pub is_daily_free_limit: bool,
    pub is_quota_exhausted: bool,
    pub active_now: bool,
    pub consecutive_failures: u64,
    pub message: String,
    pub last_seen_unix: u64,
    pub rate_limit: Option<RateLimitDiagnostic>,
}

#[derive(Clone, Debug)]
pub struct SubscriptionRoiRow {
    pub provider_label: String,
    pub plan_label: String,
    pub monthly_usd: f64,
    pub tokens: u64,
    pub market_equiv_usd: f64,
    pub value_multiplier: Option<f64>,
    pub effective_usd_per_m: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct LocalEconomicsSummary {
    pub effective_hours: f64,
    pub estimated_power_usd: f64,
    pub hypothetical_api_usd: f64,
    pub savings_vs_api_usd: f64,
    pub hypothetical_capacity_tokens: f64,
}

#[derive(Clone, Debug)]
pub struct EnrichedCall {
    pub raw: CallRecord,
    pub billing_mode: BillingMode,
    pub actual_usd: f64,
    pub market_equiv_usd: f64,
    pub cache_savings_usd: f64,
    pub rate_source: RateSource,
}

#[derive(Clone, Debug)]
pub struct OpenRouterFreeQuotaStatus {
    pub requests_today_utc: u64,
    pub daily_cap: u64,
    pub daily_limit_hit_today: bool,
    pub key_quota: Option<OpenRouterKeyQuota>,
}

#[derive(Clone, Debug)]
pub struct TrackerRollup {
    pub total: MetricBucket,
    pub active_runtime_hours: f64,
    pub by_billing: BTreeMap<BillingMode, MetricBucket>,
    pub providers: Vec<ProviderRow>,
    pub models: Vec<ModelRow>,
    pub tasks: Vec<TaskRow>,
    pub personas: Vec<PersonaRow>,
    pub workspaces: Vec<WorkspaceRow>,
    pub series: Vec<SeriesPoint>,
    pub quota_alerts: Vec<QuotaAlert>,
    pub openrouter_free: Option<OpenRouterFreeQuotaStatus>,
    pub subscription_roi: Vec<SubscriptionRoiRow>,
    pub cloud_summary: CloudEconomicsSummary,
    pub local_summary: LocalEconomicsSummary,
    pub recent_calls: Vec<EnrichedCall>,
}

/// Estimate active execution hours across calls (summing call spans while capping idle gaps at 10m).
fn estimate_active_hours(calls: &[&CallRecord]) -> f64 {
    if calls.is_empty() {
        return 0.0;
    }
    let mut intervals: Vec<(u64, u64)> = calls
        .iter()
        .map(|c| {
            let start = c.created_unix;
            let dur_s = (c.elapsed_ms / 1000).max(1);
            let end = c.updated_unix.max(start + dur_s);
            (start, end)
        })
        .collect();
    intervals.sort_by_key(|&(s, _)| s);
    let mut total_secs: u64 = 0;
    let mut cur_s = intervals[0].0;
    let mut cur_e = intervals[0].1;
    const MAX_GAP_SECS: u64 = 600;
    for &(s, e) in &intervals[1..] {
        if s <= cur_e.saturating_add(MAX_GAP_SECS) {
            cur_e = cur_e.max(e);
        } else {
            total_secs = total_secs.saturating_add(cur_e.saturating_sub(cur_s).max(1));
            cur_s = s;
            cur_e = e;
        }
    }
    total_secs = total_secs.saturating_add(cur_e.saturating_sub(cur_s).max(1));
    (total_secs as f64) / 3600.0
}

pub fn compute_rollup(
    all_workspaces: &[WorkspaceTelemetry],
    scope: &TrackerScope,
    window: TimeWindow,
    catalog: &PricingCatalogCache,
    config: &EconomicsConfig,
    openrouter_quota: Option<&OpenRouterKeyQuota>,
) -> TrackerRollup {
    let now = now_unix();
    let cutoff = window.cutoff_unix(now);
    let today_utc_start = now - (now % 86_400);

    // Count global OpenRouter free-tier requests today UTC regardless of selected scope,
    // because the provider enforces the 50/day limit globally per API key.
    let mut or_free_today: u64 = 0;
    let mut or_daily_hit_today = false;
    let mut saw_openrouter = openrouter_quota.is_some();
    for ws in all_workspaces {
        for c in &ws.calls {
            if c.transport_profile.contains("openrouter") {
                saw_openrouter = true;
                let billing = infer_billing_mode(
                    &c.transport_profile,
                    &c.provider_label,
                    &c.model,
                    catalog,
                    config,
                );
                if billing == BillingMode::FreeApi && c.created_unix >= today_utc_start {
                    if c.is_daily_free_limit {
                        or_daily_hit_today = true;
                    } else if c.state != "provider_failed" || c.http_status == Some(200) {
                        or_free_today += 1;
                    }
                }
            }
        }
    }

    let openrouter_free = saw_openrouter.then(|| {
        let cap = openrouter_quota
            .and_then(|q| q.free_daily_cap)
            .unwrap_or(50);
        OpenRouterFreeQuotaStatus {
            requests_today_utc: or_free_today,
            daily_cap: cap,
            daily_limit_hit_today: or_daily_hit_today,
            key_quota: openrouter_quota.cloned(),
        }
    });

    // Collect matching calls for the requested scope and time window.
    let mut matched: Vec<&CallRecord> = Vec::new();
    let mut work_open_map: HashMap<(PathBuf, String), bool> = HashMap::new();
    for ws in all_workspaces {
        for (wid, meta) in &ws.works {
            work_open_map.insert((ws.dir.clone(), wid.clone()), meta.open);
        }
        let ws_matches = match scope {
            TrackerScope::Global => true,
            TrackerScope::Workspace(p) => &ws.dir == p,
            TrackerScope::Task { workspace, .. } => &ws.dir == workspace,
        };
        if !ws_matches {
            continue;
        }
        for c in &ws.calls {
            if c.created_unix < cutoff {
                continue;
            }
            if let TrackerScope::Task { work_id, .. } = scope {
                if &c.work_id != work_id {
                    continue;
                }
            }
            matched.push(c);
        }
    }
    matched.sort_by_key(|c| (c.created_unix, c.updated_unix));

    let active_runtime_hours = estimate_active_hours(&matched);

    let mut total = MetricBucket::default();
    let mut by_billing: BTreeMap<BillingMode, MetricBucket> = BTreeMap::new();
    let mut provider_map: BTreeMap<String, ProviderRow> = BTreeMap::new();
    let mut model_map: BTreeMap<(String, String), ModelRow> = BTreeMap::new();
    let mut task_map: BTreeMap<(PathBuf, String), TaskRow> = BTreeMap::new();
    let mut persona_map: BTreeMap<(String, String), PersonaRow> = BTreeMap::new();
    let mut ws_map: BTreeMap<PathBuf, WorkspaceRow> = BTreeMap::new();

    // Track per-(workspace, provider) trailing consecutive failures for live quota alert status.
    let mut trail_state: BTreeMap<(String, String), (u64, Option<&CallRecord>)> = BTreeMap::new();
    let mut enriched_calls: Vec<EnrichedCall> = Vec::with_capacity(matched.len());

    // Pre-populate workspace list in Global scope so even 0-call-in-window workspaces remain visible.
    if matches!(scope, TrackerScope::Global) {
        for ws in all_workspaces {
            ws_map.entry(ws.dir.clone()).or_insert_with(|| WorkspaceRow {
                dir: ws.dir.clone(),
                name: ws.name.clone(),
                work_count: ws.works.len(),
                metrics: MetricBucket::default(),
                last_call_unix: 0,
                quota_blocked_now: false,
            });
        }
    }

    for &c in &matched {
        let billing = infer_billing_mode(
            &c.transport_profile,
            &c.provider_label,
            &c.model,
            catalog,
            config,
        );
        let resolved = resolve_market_rate(&c.model, catalog, config);
        let breakdown = compute_token_cost(
            c.input_tokens,
            c.cached_input_tokens,
            c.cache_write_tokens,
            c.output_tokens,
            &resolved.rate,
        );
        let (actual_usd, has_actual) = match billing {
            BillingMode::FreeApi
            | BillingMode::SubscriptionOAuth
            | BillingMode::LocalSelfHosted
            | BillingMode::CloudSelfHosted => (0.0, true),
            BillingMode::PayPerToken => match c.actual_cost_microusd {
                Some(micro) => (micro as f64 / 1_000_000.0, true),
                None => (0.0, false),
            },
        };

        total.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );
        by_billing.entry(billing).or_default().accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );

        // Provider row
        let prow = provider_map
            .entry(c.provider_label.clone())
            .or_insert_with(|| ProviderRow {
                provider_label: c.provider_label.clone(),
                billing_mode: billing,
                metrics: MetricBucket::default(),
                last_status: None,
                last_error: None,
                quota_blocked_now: false,
                last_rate_limit: None,
                last_call_unix: 0,
            });
        prow.metrics.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );
        if c.updated_unix >= prow.last_call_unix {
            prow.last_call_unix = c.updated_unix;
            prow.billing_mode = billing;
            if c.http_status.is_some() {
                prow.last_status = c.http_status;
            }
            if c.rate_limit.is_some() {
                prow.last_rate_limit = c.rate_limit.clone();
            }
            if c.state == "provider_failed" {
                prow.last_error = c.error_message.clone();
                prow.quota_blocked_now = c.is_quota_error || c.is_rate_limit;
            } else if matches!(c.state.as_str(), "accepted" | "probe_complete" | "rejected") {
                prow.quota_blocked_now = false;
                prow.last_error = None;
            }
        }

        // Model row
        let mrow = model_map
            .entry((c.model.clone(), c.provider_label.clone()))
            .or_insert_with(|| ModelRow {
                model: c.model.clone(),
                provider_label: c.provider_label.clone(),
                billing_mode: billing,
                rate: resolved.rate.clone(),
                rate_source: resolved.source,
                matched_id: resolved.matched_id.clone(),
                metrics: MetricBucket::default(),
            });
        mrow.metrics.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );

        // Task row
        let tkey = (c.workspace_dir.clone(), c.work_id.clone());
        let is_open = *work_open_map.get(&tkey).unwrap_or(&true);
        let trow = task_map.entry(tkey).or_insert_with(|| TaskRow {
            workspace_dir: c.workspace_dir.clone(),
            workspace_name: c.workspace_name.clone(),
            work_id: c.work_id.clone(),
            work_title: c.work_title.clone(),
            open: is_open,
            metrics: MetricBucket::default(),
            last_call_unix: 0,
            quota_blocked_now: false,
        });
        trow.metrics.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );
        if c.updated_unix >= trow.last_call_unix {
            trow.last_call_unix = c.updated_unix;
            if c.state == "provider_failed" {
                trow.quota_blocked_now = c.is_quota_error || c.is_rate_limit;
            } else if matches!(c.state.as_str(), "accepted" | "probe_complete") {
                trow.quota_blocked_now = false;
            }
        }

        // Persona row
        let pkey = (c.workspace_name.clone(), c.actor.clone());
        let arow = persona_map.entry(pkey).or_insert_with(|| PersonaRow {
            workspace_name: c.workspace_name.clone(),
            actor_label: c.actor_label.clone(),
            primary_model: c.model.clone(),
            metrics: MetricBucket::default(),
        });
        arow.primary_model = c.model.clone();
        arow.metrics.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );

        // Workspace row
        let wrow = ws_map
            .entry(c.workspace_dir.clone())
            .or_insert_with(|| WorkspaceRow {
                dir: c.workspace_dir.clone(),
                name: c.workspace_name.clone(),
                work_count: all_workspaces
                    .iter()
                    .find(|w| w.dir == c.workspace_dir)
                    .map(|w| w.works.len())
                    .unwrap_or(1),
                metrics: MetricBucket::default(),
                last_call_unix: 0,
                quota_blocked_now: false,
            });
        wrow.metrics.accumulate(
            c,
            billing,
            actual_usd,
            has_actual,
            breakdown.market_equiv_usd,
            breakdown.uncached_equiv_usd,
            breakdown.cache_savings_usd,
        );
        if c.updated_unix >= wrow.last_call_unix {
            wrow.last_call_unix = c.updated_unix;
            if c.state == "provider_failed" {
                wrow.quota_blocked_now = c.is_quota_error || c.is_rate_limit;
            } else if matches!(c.state.as_str(), "accepted" | "probe_complete") {
                wrow.quota_blocked_now = false;
            }
        }

        // Trailing quota failure tracking
        let tk = (c.workspace_name.clone(), c.provider_label.clone());
        let entry = trail_state.entry(tk).or_insert((0, None));
        if c.state == "provider_failed" && (c.is_quota_error || c.is_rate_limit) {
            entry.0 += 1;
            entry.1 = Some(c);
        } else if matches!(c.state.as_str(), "accepted" | "probe_complete") {
            entry.0 = 0;
        }

        let effective_actual = if has_actual {
            actual_usd
        } else if billing == BillingMode::PayPerToken && c.tokens_reported {
            breakdown.market_equiv_usd
        } else {
            0.0
        };
        enriched_calls.push(EnrichedCall {
            raw: c.clone(),
            billing_mode: billing,
            actual_usd: effective_actual,
            market_equiv_usd: breakdown.market_equiv_usd,
            cache_savings_usd: breakdown.cache_savings_usd,
            rate_source: resolved.source,
        });
    }

    // Build quota alerts (active first, then recent historical).
    let mut quota_alerts: Vec<QuotaAlert> = Vec::new();
    for ((_ws, _prov), (consec, maybe_call)) in trail_state {
        if let Some(c) = maybe_call {
            let msg = c.error_message.clone().unwrap_or_else(|| {
                if c.is_daily_free_limit {
                    "Daily free-model request quota reached (HTTP 429)".to_owned()
                } else if c.is_quota_error {
                    "Provider quota or credit balance exhausted".to_owned()
                } else {
                    format!(
                        "Provider rate limit encountered (HTTP {})",
                        c.http_status.unwrap_or(429)
                    )
                }
            });
            quota_alerts.push(QuotaAlert {
                provider_label: c.provider_label.clone(),
                model: c.model.clone(),
                workspace_name: c.workspace_name.clone(),
                http_status: c.http_status.unwrap_or(429),
                is_daily_free_limit: c.is_daily_free_limit,
                is_quota_exhausted: c.is_quota_error,
                active_now: consec > 0,
                consecutive_failures: consec.max(1),
                message: msg,
                last_seen_unix: c.updated_unix,
                rate_limit: c.rate_limit.clone(),
            });
        }
    }
    quota_alerts.sort_by(|a, b| {
        b.active_now
            .cmp(&a.active_now)
            .then_with(|| b.last_seen_unix.cmp(&a.last_seen_unix))
    });

    // Build chronological time-series (up to 32 visual bars).
    let series = build_series(&enriched_calls);

    // Subscription OAuth ROI breakdown.
    let mut subscription_roi = Vec::new();
    for prow in provider_map.values() {
        if prow.billing_mode == BillingMode::SubscriptionOAuth {
            let plan = config
                .subscription_plans
                .get(&prow.provider_label)
                .cloned()
                .unwrap_or(super::pricing::SubscriptionPlan {
                    label: format!("{} Subscription", prow.provider_label),
                    monthly_usd: 20.0,
                    enabled: true,
                });
            if plan.enabled {
                let mult = (plan.monthly_usd > 0.0)
                    .then_some(prow.metrics.market_equiv_usd / plan.monthly_usd);
                let eff_per_m = (prow.metrics.total_tokens > 0)
                    .then_some(plan.monthly_usd * 1_000_000.0 / prow.metrics.total_tokens as f64);
                subscription_roi.push(SubscriptionRoiRow {
                    provider_label: prow.provider_label.clone(),
                    plan_label: plan.label,
                    monthly_usd: plan.monthly_usd,
                    tokens: prow.metrics.total_tokens,
                    market_equiv_usd: prow.metrics.market_equiv_usd,
                    value_multiplier: mult,
                    effective_usd_per_m: eff_per_m,
                });
            }
        }
    }

    // Cloud GPU & Local self-hosted economics (use Cloud/Local bucket when populated,
    // or full scope volume when modeling "What if I self-hosted this workload?").
    let cloud_bucket = by_billing.get(&BillingMode::CloudSelfHosted);
    let cloud_src = cloud_bucket
        .filter(|b| b.total_tokens > 0)
        .unwrap_or(&total);
    let cloud_summary = compute_cloud_economics(
        &config.cloud_hosting,
        active_runtime_hours,
        cloud_src.fresh_input_tokens(),
        cloud_src.output_tokens,
        cloud_src.total_tokens,
        cloud_src.market_equiv_usd,
    );

    let local_bucket = by_billing.get(&BillingMode::LocalSelfHosted);
    let local_src = local_bucket
        .filter(|b| b.total_tokens > 0)
        .unwrap_or(&total);
    let local_hours = if config.local_hosting.use_manual_hours {
        config.local_hosting.manual_hours.max(0.0)
    } else {
        active_runtime_hours
    };
    let local_power_usd = local_hours * config.local_hosting.hourly_power_usd.max(0.0);
    let local_summary = LocalEconomicsSummary {
        effective_hours: local_hours,
        estimated_power_usd: local_power_usd,
        hypothetical_api_usd: local_src.market_equiv_usd,
        savings_vs_api_usd: local_src.market_equiv_usd - local_power_usd,
        hypothetical_capacity_tokens: local_hours
            * 3600.0
            * config.local_hosting.throughput_tok_per_sec.max(0.0),
    };

    let mut providers: Vec<_> = provider_map.into_values().collect();
    providers.sort_by(|a, b| b.metrics.total_tokens.cmp(&a.metrics.total_tokens));

    let mut models: Vec<_> = model_map.into_values().collect();
    models.sort_by(|a, b| b.metrics.total_tokens.cmp(&a.metrics.total_tokens));

    let mut tasks: Vec<_> = task_map.into_values().collect();
    tasks.sort_by(|a, b| b.last_call_unix.cmp(&a.last_call_unix));

    let mut personas: Vec<_> = persona_map.into_values().collect();
    personas.sort_by(|a, b| b.metrics.total_tokens.cmp(&a.metrics.total_tokens));

    let mut workspaces: Vec<_> = ws_map.into_values().collect();
    workspaces.sort_by(|a, b| b.metrics.total_tokens.cmp(&a.metrics.total_tokens));

    enriched_calls.reverse(); // Newest first for the live log.

    TrackerRollup {
        total,
        active_runtime_hours,
        by_billing,
        providers,
        models,
        tasks,
        personas,
        workspaces,
        series,
        quota_alerts,
        openrouter_free,
        subscription_roi,
        cloud_summary,
        local_summary,
        recent_calls: enriched_calls,
    }
}

fn build_series(calls: &[EnrichedCall]) -> Vec<SeriesPoint> {
    if calls.is_empty() {
        return Vec::new();
    }
    let bins = calls.len().min(32);
    let mut out = Vec::with_capacity(bins);
    for b in 0..bins {
        let lo = (b * calls.len()) / bins;
        let hi = (((b + 1) * calls.len()) / bins).max(lo + 1).min(calls.len());
        let slice = &calls[lo..hi];
        let mut inp_total = 0_u64;
        let mut inp_cached = 0_u64;
        let mut out_tok = 0_u64;
        let mut usd = 0.0_f64;
        let mut rl = 0_u64;
        for item in slice {
            inp_total = inp_total.saturating_add(item.raw.input_tokens);
            inp_cached = inp_cached.saturating_add(item.raw.cached_input_tokens);
            out_tok = out_tok.saturating_add(item.raw.output_tokens);
            usd += item.market_equiv_usd;
            if item.raw.is_rate_limit || item.raw.is_quota_error {
                rl += 1;
            }
        }
        let fresh = inp_total.saturating_sub(inp_cached);
        let cache_ratio = if inp_total > 0 {
            (inp_cached as f32 / inp_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let label = if slice.len() == 1 {
            format!("#{}", lo + 1)
        } else {
            format!("#{}–{}", lo + 1, hi)
        };
        out.push(SeriesPoint {
            label,
            input_fresh: fresh,
            input_cached: inp_cached,
            output_tokens: out_tok,
            cache_ratio,
            market_usd: usd,
            calls: slice.len() as u64,
            rate_limited: rl,
        });
    }
    out
}
