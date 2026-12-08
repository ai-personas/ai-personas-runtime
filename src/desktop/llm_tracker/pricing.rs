//! Market pricing resolution, billing-mode classification, and self-hosted /
//! subscription / free-tier hypothetical economics calculations.
//!
//! Every computed dollar figure carries an explicit provenance (`RateSource`) so
//! measured billed charges, live catalogue rates, inferred market equivalents,
//! and user-configured compute/credit settings are never conflated.
use crate::desktop::providers::CatalogModelPrice;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingMode {
    PayPerToken,
    FreeApi,
    SubscriptionOAuth,
    LocalSelfHosted,
    CloudSelfHosted,
    #[serde(rename = "colab_compute")]
    ColabCompute,
}

impl BillingMode {
    pub const ALL: [Self; 6] = [
        Self::PayPerToken,
        Self::FreeApi,
        Self::SubscriptionOAuth,
        Self::LocalSelfHosted,
        Self::CloudSelfHosted,
        Self::ColabCompute,
    ];

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::PayPerToken => "PAID API",
            Self::FreeApi => "FREE API",
            Self::SubscriptionOAuth => "OAUTH SUB",
            Self::LocalSelfHosted => "LOCAL",
            Self::CloudSelfHosted => "CLOUD GPU",
            Self::ColabCompute => "COLAB CU",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PayPerToken => "Pay-per-token API",
            Self::FreeApi => "Free API tier",
            Self::SubscriptionOAuth => "Subscription / OAuth",
            Self::LocalSelfHosted => "Local self-hosted LLM",
            Self::CloudSelfHosted => "Cloud GPU self-hosted",
            Self::ColabCompute => "Colab Compute Units",
        }
    }
}

/// USD per 1,000,000 tokens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RateCard {
    pub input_per_m: f64,
    pub cached_read_per_m: f64,
    #[serde(default)]
    pub cache_write_per_m: f64,
    /// Optional extended 1-hour prompt-cache write rate (e.g. Anthropic 2× input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_per_m: Option<f64>,
    pub output_per_m: f64,
    #[serde(default)]
    pub label: String,
}

impl Default for RateCard {
    fn default() -> Self {
        Self {
            input_per_m: 0.50,
            cached_read_per_m: 0.125,
            cache_write_per_m: 0.625,
            cache_write_1h_per_m: None,
            output_per_m: 2.00,
            label: "Mid-tier API benchmark".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateSource {
    UserCustom,
    LiveCatalog,
    LiveCatalogPaidCounterpart,
    BuiltinFamily,
    DefaultBenchmark,
}

impl RateSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::UserCustom => "Custom rate",
            Self::LiveCatalog => "Live catalog",
            Self::LiveCatalogPaidCounterpart => "Paid tier catalog",
            Self::BuiltinFamily => "Market family est.",
            Self::DefaultBenchmark => "Fallback benchmark",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedRate {
    pub rate: RateCard,
    pub source: RateSource,
    pub matched_id: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TokenCostBreakdown {
    pub market_equiv_usd: f64,
    pub uncached_equiv_usd: f64,
    /// Exact signed net cache savings: always equals `uncached_equiv_usd - market_equiv_usd`.
    /// May be negative on cold cache-write turns where the write surcharge exceeds read discounts.
    pub net_cache_savings_usd: f64,
    /// Gross savings from cached prompt reads (`cached * (input_rate - cached_read_rate)`).
    pub gross_cache_read_savings_usd: f64,
    /// Surcharge from cache writes above base input rate (`writes * (write_rate - input_rate)`).
    pub cache_write_surcharge_usd: f64,
}

/// Compute market-equivalent token cost and exact signed prompt-cache economics in USD.
pub fn compute_token_cost(
    input_tokens: u64,
    cached_read_tokens: u64,
    cache_write_tokens: u64,
    output_tokens: u64,
    rate: &RateCard,
) -> TokenCostBreakdown {
    compute_token_cost_tiered(
        input_tokens,
        cached_read_tokens,
        cache_write_tokens,
        0,
        output_tokens,
        rate,
    )
}

/// Compute market-equivalent token cost supporting both standard (5m) and extended (1h) cache writes.
pub fn compute_token_cost_tiered(
    input_tokens: u64,
    cached_read_tokens: u64,
    cache_write_5m_tokens: u64,
    cache_write_1h_tokens: u64,
    output_tokens: u64,
    rate: &RateCard,
) -> TokenCostBreakdown {
    let cached = cached_read_tokens.min(input_tokens);
    let rem_after_cached = input_tokens.saturating_sub(cached);
    let writes_1h = cache_write_1h_tokens.min(rem_after_cached);
    let writes_5m = cache_write_5m_tokens.min(rem_after_cached.saturating_sub(writes_1h));
    let fresh_input = rem_after_cached
        .saturating_sub(writes_1h)
        .saturating_sub(writes_5m);
    let write_5m_rate = if rate.cache_write_per_m > 0.0 {
        rate.cache_write_per_m
    } else {
        rate.input_per_m
    };
    let write_1h_rate = rate
        .cache_write_1h_per_m
        .filter(|&r| r > 0.0)
        .unwrap_or(write_5m_rate);

    let uncached_equiv_usd = ((input_tokens as f64) * rate.input_per_m
        + (output_tokens as f64) * rate.output_per_m)
        / 1_000_000.0;
    let market_equiv_usd = ((fresh_input as f64) * rate.input_per_m
        + (cached as f64) * rate.cached_read_per_m
        + (writes_5m as f64) * write_5m_rate
        + (writes_1h as f64) * write_1h_rate
        + (output_tokens as f64) * rate.output_per_m)
        / 1_000_000.0;
    let gross_cache_read_savings_usd =
        ((cached as f64) * (rate.input_per_m - rate.cached_read_per_m)) / 1_000_000.0;
    let cache_write_surcharge_usd = ((writes_5m as f64) * (write_5m_rate - rate.input_per_m)
        + (writes_1h as f64) * (write_1h_rate - rate.input_per_m))
        / 1_000_000.0;
    let net_cache_savings_usd = uncached_equiv_usd - market_equiv_usd;

    TokenCostBreakdown {
        market_equiv_usd,
        uncached_equiv_usd,
        net_cache_savings_usd,
        gross_cache_read_savings_usd,
        cache_write_surcharge_usd,
    }
}

/// Persisted live-retrieved plan & funding snapshot for an account in a specific billing month (`YYYY-MM`).
/// Never guessed or fabricated — only recorded when actually retrieved from the provider API / Codex CLI.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccountPlanSnapshot {
    /// Canonical provider family key (e.g. "chatgpt_oauth", "openrouter").
    pub provider_kind: String,
    /// One-way SHA-256 credential fingerprint(s) matching telemetry `account_sha256` (zero secrets).
    /// Ensures multi-account users on the same provider never mix plans across distinct accounts.
    #[serde(default)]
    pub account_hashes: Vec<String>,
    /// Non-secret account identity retrieved live (e.g. email or safe masked key label `"sk-or-v1-abc...xyz"`).
    #[serde(default)]
    pub account_identity: Option<String>,
    /// Raw live plan identifier returned by the provider (e.g. "free", "plus", "pro", "team", "openrouter_free", "openrouter_paid").
    pub plan_slug: String,
    /// Human-readable plan label (e.g. "ChatGPT Free", "ChatGPT Pro", "OpenRouter Free Tier").
    pub plan_label: String,
    /// Published monthly list price if applicable to this retrieved plan (`Some(0.0)` for Free, `Some(20.0)` for Plus, `Some(200.0)` for Pro, `None` for pay-per-token / enterprise / unknown).
    #[serde(default)]
    pub list_monthly_usd: Option<f64>,
    /// Optional monthly Compute Units included in this plan (e.g. Google Colab Pro / Pro+ / AI Pro / AI Ultra).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included_monthly_cu: Option<f64>,
    /// Optional live remaining Compute Units reported by the provider (e.g. `colab usage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_cu: Option<f64>,
    /// Optional remaining Pay-As-You-Go Compute Units balance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payg_remaining_cu: Option<f64>,
    /// Billing month (`YYYY-MM` UTC) when this plan was observed so plan changes never overwrite past months.
    pub billing_month: String,
    /// UTC unix timestamp when this snapshot was retrieved live from the provider.
    pub retrieved_unix: u64,
    /// Retrieval provenance (e.g. "Codex account/read", "OpenRouter /api/v1/key").
    pub source: String,
}

/// Live metadata returned by `ai_personas::auth::codex_account_snapshot` (zero secrets).
#[derive(Clone, Debug)]
pub struct CodexAccountInfo {
    pub connected: bool,
    pub account_sha256: Option<String>,
    pub email: Option<String>,
    pub plan_slug: Option<String>,
    pub retrieved_unix: u64,
}

/// Live metadata returned by `google-colab-cli` (`colab whoami` + `colab usage`, zero secrets).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ColabLiveSnapshot {
    pub connected: bool,
    pub cli_available: bool,
    pub auth_mode: String,
    pub cli_version: Option<String>,
    pub email: Option<String>,
    pub status_summary: String,
    pub balance_compute_units: Option<f64>,
    pub consumption_rate_hourly: Option<f64>,
    pub active_assignments: Option<u32>,
    pub account_hashes: Vec<String>,
    pub retrieved_unix: u64,
}

/// Official published plan label & monthly list price for a retrieved ChatGPT/Codex `planType`.
/// Returns `None` for monthly price whenever the plan is custom/enterprise/unknown (never guesses!).
pub fn chatgpt_plan_details(plan_slug: &str) -> (String, Option<f64>) {
    match plan_slug.trim().to_ascii_lowercase().as_str() {
        "free" => ("ChatGPT Free".to_owned(), Some(0.0)),
        "go" => ("ChatGPT Go".to_owned(), Some(8.0)),
        "plus" => ("ChatGPT Plus".to_owned(), Some(20.0)),
        "pro" => ("ChatGPT Pro".to_owned(), Some(200.0)),
        "team" => ("ChatGPT Team".to_owned(), Some(25.0)),
        "business" => ("ChatGPT Business".to_owned(), Some(25.0)),
        "edu" => ("ChatGPT Edu".to_owned(), None),
        "enterprise" => ("ChatGPT Enterprise".to_owned(), None),
        "" => ("ChatGPT OAuth (plan unknown)".to_owned(), None),
        other => (format!("ChatGPT ({other})"), None),
    }
}

/// Official published Google Colab / Google AI subscriber plan label, monthly list price (USD),
/// and monthly included Compute Units (`(label, monthly_usd, included_cu)`).
/// Returns `None` for monthly price and included CU whenever the plan is custom, PAYG, or live-probed without a declared tier.
pub fn google_colab_plan_details(plan_slug: &str) -> (String, Option<f64>, Option<f64>) {
    match plan_slug.trim().to_ascii_lowercase().as_str() {
        "free" | "colab_free" => ("Google Colab Free".to_owned(), Some(0.0), Some(0.0)),
        "payg" | "pay_as_you_go" | "colab_payg" => {
            ("Colab Pay As You Go".to_owned(), None, None)
        }
        "pro" | "colab_pro" => ("Colab Pro".to_owned(), Some(9.99), Some(100.0)),
        "pro_plus" | "pro+" | "colab_pro_plus" => {
            ("Colab Pro+".to_owned(), Some(49.99), Some(500.0))
        }
        "ai_pro" | "google_ai_pro" | "gemini_pro" | "google_one_ai_pro" => (
            "Google AI Pro (Colab Pro)".to_owned(),
            Some(19.99),
            Some(100.0),
        ),
        "ai_ultra" | "google_ai_ultra" | "gemini_ultra" | "google_one_ai_ultra" => (
            "Google AI Ultra (Colab Pro+)".to_owned(),
            Some(249.99),
            Some(500.0),
        ),
        "enterprise" | "colab_enterprise" => ("Colab Enterprise".to_owned(), None, None),
        "" | "colab_cli" | "live" | "auto" => ("Google Colab CLI".to_owned(), None, None),
        other => (format!("Google Colab ({other})"), None, None),
    }
}

/// Persisted store of live-retrieved account plan snapshots across billing months (zero secrets).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AccountPlanStore {
    /// Keyed by `"<provider_kind>::<billing_month>"` (e.g. `"chatgpt_oauth::2026-12"`).
    #[serde(default)]
    pub monthly: BTreeMap<String, AccountPlanSnapshot>,
    /// Most recent live snapshot per `provider_kind` (e.g. `"chatgpt_oauth"`, `"openrouter"`).
    #[serde(default)]
    pub latest: BTreeMap<String, AccountPlanSnapshot>,
}

impl AccountPlanStore {
    pub fn store_path() -> Option<PathBuf> {
        state_base().map(|b| b.join("ai-personas/llm-account-plans.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::store_path() else {
            return Self::default();
        };
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::store_path() else {
            return;
        };
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = write_atomic_json(&path, &data);
        }
    }

    /// Update in-memory plan store without blocking on disk I/O (caller persists off-thread).
    pub fn record_in_memory(&mut self, snap: AccountPlanSnapshot) {
        if snap.account_hashes.is_empty() {
            let mkey = format!("{}::{}", snap.provider_kind, snap.billing_month);
            self.monthly.insert(mkey, snap.clone());
            self.latest.insert(snap.provider_kind.clone(), snap);
        } else {
            for h in &snap.account_hashes {
                let mkey = format!("acct:{h}::{}", snap.billing_month);
                self.monthly.insert(mkey, snap.clone());
                self.latest.insert(format!("acct:{h}"), snap.clone());
            }
        }
    }

    #[allow(dead_code)]
    pub fn record(&mut self, snap: AccountPlanSnapshot) {
        self.record_in_memory(snap);
        self.save();
    }

    pub fn has_any_for_provider(&self, provider_kind: &str) -> bool {
        self.latest
            .values()
            .any(|s| s.provider_kind == provider_kind)
    }

    /// Strict per-account cryptographic lookup for a specific billing month (`YYYY-MM`).
    /// Never mixes Account B's live plan onto Account A's telemetry!
    pub fn for_account_month(
        &self,
        account_sha256: &str,
        provider_kind: &str,
        billing_month: &str,
    ) -> Option<&AccountPlanSnapshot> {
        if !account_sha256.is_empty() {
            let mkey = format!("acct:{account_sha256}::{billing_month}");
            if let Some(s) = self.monthly.get(&mkey) {
                return Some(s);
            }
            if let Some(s) = self.latest.get(&format!("acct:{account_sha256}")) {
                if s.billing_month == billing_month {
                    return Some(s);
                }
            }
            // If we have hash-bound snapshots for this provider, never bleed another account's plan onto a different hash.
            return None;
        }
        let mkey = format!("{provider_kind}::{billing_month}");
        self.monthly.get(&mkey).or_else(|| {
            self.latest
                .get(provider_kind)
                .filter(|s| s.account_hashes.is_empty() && s.billing_month == billing_month)
        })
    }

    pub fn latest_for_account(
        &self,
        account_sha256: &str,
        provider_kind: &str,
    ) -> Option<&AccountPlanSnapshot> {
        if !account_sha256.is_empty() {
            return self.latest.get(&format!("acct:{account_sha256}"));
        }
        self.latest
            .get(provider_kind)
            .filter(|s| s.account_hashes.is_empty())
    }

    /// All recorded monthly snapshots for this exact account in chronological order.
    pub fn history_for_account(
        &self,
        account_sha256: &str,
        provider_kind: &str,
    ) -> Vec<&AccountPlanSnapshot> {
        let prefix = if !account_sha256.is_empty() {
            format!("acct:{account_sha256}::")
        } else {
            format!("{provider_kind}::")
        };
        self.monthly
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(_, v)| v)
            .collect()
    }
}

pub fn utc_billing_month(unix_secs: u64) -> String {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}")
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalHostingConfig {
    /// Set true once the user explicitly edits local hardware settings; otherwise auto-populated from detected local specs.
    #[serde(default)]
    pub user_customized: bool,
    pub hardware_label: String,
    /// Estimated total machine power draw under LLM inference (Watts), auto-detected from GPU+CPU.
    #[serde(default = "default_load_watts")]
    pub load_watts: f64,
    /// Local utility electricity price (USD per kWh).
    #[serde(default = "default_kwh_rate")]
    pub electricity_usd_per_kwh: f64,
    /// If true, use manual_hours for actual local electricity calculation; if false, use observed active hours of local LLM calls.
    #[serde(default)]
    pub use_manual_hours: bool,
    #[serde(default)]
    pub manual_hours: f64,
}

fn default_load_watts() -> f64 {
    450.0
}

fn default_kwh_rate() -> f64 {
    0.18
}

impl LocalHostingConfig {
    pub fn hourly_power_usd(&self) -> f64 {
        ((self.load_watts.max(0.0) / 1000.0) * self.electricity_usd_per_kwh.max(0.0)).max(0.0)
    }
}

impl Default for LocalHostingConfig {
    fn default() -> Self {
        Self {
            user_customized: false,
            hardware_label: "Local Machine".to_owned(),
            load_watts: default_load_watts(),
            electricity_usd_per_kwh: default_kwh_rate(),
            use_manual_hours: false,
            manual_hours: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditKind {
    /// Free / promotional / startup / trial grant — burned FIRST before purchased credits on the same account.
    ClaimedFree,
    /// Prepaid / bought balance — burned SECOND before net out-of-pocket cash on the same account.
    PurchasedPrepaid,
}

impl CreditKind {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::ClaimedFree => "CLAIMED GRANT",
            Self::PurchasedPrepaid => "PURCHASED",
        }
    }

    pub fn burn_order_label(self) -> &'static str {
        match self {
            Self::ClaimedFree => "1st · Claimed Free Grant",
            Self::PurchasedPrepaid => "2nd · Purchased Prepaid",
        }
    }
}

/// An explicit cloud credit pool naming the exact cloud provider/account and grant origin.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudCreditSource {
    pub id: String,
    /// Cloud provider & account identifier (e.g. "Google Cloud · personal", "RunPod · main").
    pub account_name: String,
    /// Grant/balance label (e.g. "GCP Free Trial Credit", "RunPod Prepaid Balance").
    pub label: String,
    pub kind: CreditKind,
    pub amount_usd: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// An actual LLM API instance deployed on one of the user's cloud accounts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudDeployedInstance {
    pub id: String,
    /// Friendly deployed API name (e.g. "vllm-qwen3-32b", "deepseek-r1-runpod").
    pub name: String,
    /// GPU / instance type (e.g. "1× H100 80GB SXM", "1× A100 80GB").
    pub gpu_label: String,
    /// Cloud account name this instance bills against (matches `CloudCreditSource::account_name`).
    pub cloud_account: String,
    /// Hourly instance rate in USD/hr.
    pub hourly_usd: f64,
    /// If true, use `manual_uptime_hours` (actual rented VM hours); if false, derive from active hours of matched calls.
    #[serde(default)]
    pub use_manual_hours: bool,
    #[serde(default)]
    pub manual_uptime_hours: f64,
    /// Optional substring matching telemetry `model`, `account_key`, or `provider_label` to bind actual calls to this instance.
    /// When empty, binds calls whose billing mode is `BillingMode::CloudSelfHosted`.
    #[serde(default)]
    pub match_model_or_account: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

pub const CLOUD_CREDIT_TEMPLATES: &[(&str, &str, CreditKind, f64)] = &[
    (
        "Google Cloud · personal",
        "GCP Free Trial Credit",
        CreditKind::ClaimedFree,
        300.0,
    ),
    (
        "AWS · startup-acct",
        "AWS Activate Credit",
        CreditKind::ClaimedFree,
        100.0,
    ),
    (
        "RunPod · main-acct",
        "RunPod Prepaid Balance",
        CreditKind::PurchasedPrepaid,
        50.0,
    ),
    (
        "Lambda Labs · team",
        "Lambda Prepaid Credit",
        CreditKind::PurchasedPrepaid,
        100.0,
    ),
];

pub const CLOUD_GPU_PRESETS: &[(&str, f64)] = &[
    ("1× L40S 48GB", 0.89),
    ("1× A100 80GB", 1.69),
    ("1× H100 80GB SXM", 2.49),
    ("2× H100 80GB", 4.98),
    ("4× H100 80GB", 9.96),
    ("8× H100 Node", 19.92),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CloudHostingConfig {
    /// Explicit per-account cloud credit sources (Claimed Free Grants & Purchased Balances).
    #[serde(default)]
    pub credit_sources: Vec<CloudCreditSource>,
    /// Actual deployed LLM API instances running on your cloud accounts.
    #[serde(default)]
    pub deployed_instances: Vec<CloudDeployedInstance>,
}

pub const BENCHMARK_RATE_PRESETS: &[(&str, f64, f64, f64)] = &[
    ("Flash / Lightweight", 0.25, 0.06, 1.00),
    ("Mid-Tier General", 0.50, 0.125, 2.00),
    ("Frontier Standard (GPT-5.4 / Sonnet)", 2.50, 0.25, 15.00),
    ("Frontier Flagship (Opus / Pro)", 5.00, 0.50, 25.00),
];

#[derive(Clone, Debug)]
pub struct CreditBurnAllocation {
    pub source_id: String,
    pub original_usd: f64,
    pub used_usd: f64,
    pub remaining_usd: f64,
}

#[derive(Clone, Debug)]
pub struct DeployedInstanceUsage {
    pub instance_id: String,
    pub hourly_usd: f64,
    pub active_call_hours: f64,
    pub billed_hours: f64,
    pub instance_cost_usd: f64,
    pub covered_by_credits_usd: f64,
    pub net_cash_usd: f64,
    pub calls: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_reported_input_tokens: u64,
    pub cache_reported_calls: u64,
    pub output_tokens: u64,
    pub hypothetical_api_usd: f64,
    pub effective_usd_per_m_tokens: Option<f64>,
    pub savings_vs_api_usd: f64,
    pub models_observed: Vec<String>,
}

impl DeployedInstanceUsage {
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        (self.cache_reported_calls > 0 && self.cache_reported_input_tokens > 0).then_some(
            (self.cached_tokens as f64 / self.cache_reported_input_tokens as f64).clamp(0.0, 1.0),
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct CloudUsageSummary {
    pub total_credit_pool_usd: f64,
    pub total_credits_used_usd: f64,
    pub total_credits_remaining_usd: f64,
    pub claimed_used_usd: f64,
    pub claimed_remaining_usd: f64,
    pub purchased_used_usd: f64,
    pub purchased_remaining_usd: f64,
    pub total_instance_cost_usd: f64,
    pub total_net_cash_usd: f64,
    pub total_deployed_calls: u64,
    pub total_deployed_tokens: u64,
    pub total_deployed_api_equiv_usd: f64,
    pub allocations: Vec<CreditBurnAllocation>,
    pub instances: Vec<DeployedInstanceUsage>,
}

/// Reference hardware specification & Compute Unit burn-rate preset for Google Colab GPUs, TPUs, and CPUs.
#[derive(Clone, Copy, Debug)]
pub struct ColabAcceleratorPreset {
    pub code: &'static str,
    pub label: &'static str,
    pub variant: &'static str,
    pub high_mem: bool,
    pub memory_gb: f64,
    pub system_ram_gb: f64,
    pub ref_cu_per_hour: f64,
}

/// Reference Colab accelerator catalog covering T4, L4, G4, A100 40GB/80GB, H100, TPU v5e-1, TPU v6e-1, and CPU.
pub const COLAB_ACCELERATOR_PRESETS: &[ColabAcceleratorPreset] = &[
    ColabAcceleratorPreset {
        code: "T4",
        label: "NVIDIA T4 16GB",
        variant: "GPU",
        high_mem: false,
        memory_gb: 16.0,
        system_ram_gb: 12.7,
        ref_cu_per_hour: 1.96,
    },
    ColabAcceleratorPreset {
        code: "T4",
        label: "NVIDIA T4 16GB (High-RAM)",
        variant: "GPU",
        high_mem: true,
        memory_gb: 16.0,
        system_ram_gb: 51.0,
        ref_cu_per_hour: 2.51,
    },
    ColabAcceleratorPreset {
        code: "L4",
        label: "NVIDIA L4 24GB",
        variant: "GPU",
        high_mem: false,
        memory_gb: 24.0,
        system_ram_gb: 53.0,
        ref_cu_per_hour: 4.82,
    },
    ColabAcceleratorPreset {
        code: "G4",
        label: "NVIDIA G4 96GB",
        variant: "GPU",
        high_mem: false,
        memory_gb: 96.0,
        system_ram_gb: 96.0,
        ref_cu_per_hour: 7.00,
    },
    ColabAcceleratorPreset {
        code: "A100",
        label: "NVIDIA A100 40GB",
        variant: "GPU",
        high_mem: false,
        memory_gb: 40.0,
        system_ram_gb: 83.5,
        ref_cu_per_hour: 11.77,
    },
    ColabAcceleratorPreset {
        code: "A100",
        label: "NVIDIA A100 80GB (High-RAM)",
        variant: "GPU",
        high_mem: true,
        memory_gb: 80.0,
        system_ram_gb: 167.0,
        ref_cu_per_hour: 13.08,
    },
    ColabAcceleratorPreset {
        code: "H100",
        label: "NVIDIA H100 80GB",
        variant: "GPU",
        high_mem: false,
        memory_gb: 80.0,
        system_ram_gb: 167.0,
        ref_cu_per_hour: 15.50,
    },
    ColabAcceleratorPreset {
        code: "V5E1",
        label: "Google TPU v5e-1 (16GB HBM)",
        variant: "TPU",
        high_mem: false,
        memory_gb: 16.0,
        system_ram_gb: 48.0,
        ref_cu_per_hour: 2.15,
    },
    ColabAcceleratorPreset {
        code: "V6E1",
        label: "Google TPU v6e-1 (31.25GB HBM)",
        variant: "TPU",
        high_mem: false,
        memory_gb: 31.25,
        system_ram_gb: 172.0,
        ref_cu_per_hour: 4.50,
    },
    ColabAcceleratorPreset {
        code: "CPU",
        label: "Colab Cloud CPU",
        variant: "CPU",
        high_mem: false,
        memory_gb: 0.0,
        system_ram_gb: 12.7,
        ref_cu_per_hour: 0.07,
    },
    ColabAcceleratorPreset {
        code: "CPU",
        label: "Colab Cloud CPU (High-RAM)",
        variant: "CPU",
        high_mem: true,
        memory_gb: 0.0,
        system_ram_gb: 51.0,
        ref_cu_per_hour: 0.11,
    },
];

/// Look up a reference Google Colab accelerator preset by code/name and `high_mem` flag.
pub fn colab_preset_for(
    accelerator: &str,
    high_mem: bool,
) -> Option<&'static ColabAcceleratorPreset> {
    let norm = accelerator
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_");
    let canonical = if norm.contains("h100") {
        "H100"
    } else if norm.contains("a100") {
        "A100"
    } else if norm.contains("g4")
        || norm.contains("rtx_pro_6000")
        || norm.contains("rtx_6000_pro")
    {
        "G4"
    } else if !norm.contains("l40") && norm.contains("l4") {
        "L4"
    } else if norm.contains("t4") {
        "T4"
    } else if norm.contains("v6e") {
        "V6E1"
    } else if norm.contains("v5e") {
        "V5E1"
    } else if norm == "cpu" || norm == "default" || norm == "none" {
        "CPU"
    } else {
        return None;
    };
    COLAB_ACCELERATOR_PRESETS
        .iter()
        .find(|p| p.code == canonical && p.high_mem == high_mem)
        .or_else(|| COLAB_ACCELERATOR_PRESETS.iter().find(|p| p.code == canonical))
}

fn default_colab_usd_per_cu() -> f64 {
    0.10
}

/// User-configured Google Colab Compute Units economics preferences (persisted in `EconomicsConfig`, zero secrets).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ColabHostingConfig {
    /// Selected plan slug (`""` / `"colab_cli"` = auto/live, `"free"`, `"payg"`, `"pro"`, `"pro_plus"`, `"ai_pro"`, `"ai_ultra"`, `"enterprise"`).
    #[serde(default)]
    pub plan_slug: String,
    /// USD valuation per Compute Unit (default `$0.10/CU`, matching published 100 CU / $9.99 PAYG rate).
    #[serde(default = "default_colab_usd_per_cu")]
    pub usd_per_cu: f64,
    /// Optional user override for monthly included Compute Units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included_monthly_cu_override: Option<f64>,
    /// Optional user override for monthly subscription cost in USD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_plan_usd_override: Option<f64>,
    /// If true, use `manual_runtime_hours` for Colab CU burn calculation; if false, use active hours from Colab calls.
    #[serde(default)]
    pub use_manual_hours: bool,
    #[serde(default)]
    pub manual_runtime_hours: f64,
}

impl Default for ColabHostingConfig {
    fn default() -> Self {
        Self {
            plan_slug: String::new(),
            usd_per_cu: default_colab_usd_per_cu(),
            included_monthly_cu_override: None,
            monthly_plan_usd_override: None,
            use_manual_hours: false,
            manual_runtime_hours: 0.0,
        }
    }
}

impl ColabHostingConfig {
    pub fn effective_usd_per_cu(&self) -> f64 {
        if self.usd_per_cu.is_finite() {
            self.usd_per_cu.max(0.0)
        } else {
            default_colab_usd_per_cu()
        }
    }

    pub fn has_explicit_plan(&self) -> bool {
        let slug = self.plan_slug.trim().to_ascii_lowercase();
        !matches!(slug.as_str(), "" | "colab_cli" | "live" | "auto")
            || self
                .monthly_plan_usd_override
                .is_some_and(|v| v.is_finite() && v >= 0.0)
            || self
                .included_monthly_cu_override
                .is_some_and(|v| v.is_finite() && v >= 0.0)
    }

    pub fn effective_plan_details(&self) -> (String, Option<f64>, Option<f64>) {
        let (label, monthly_usd, included_cu) = google_colab_plan_details(&self.plan_slug);
        (
            label,
            self.monthly_plan_usd_override
                .filter(|v| v.is_finite() && *v >= 0.0)
                .or(monthly_usd),
            self.included_monthly_cu_override
                .filter(|v| v.is_finite() && *v >= 0.0)
                .or(included_cu),
        )
    }
}

/// Per-accelerator / per-engine Google Colab runtime usage rollup.
#[derive(Clone, Debug, Default)]
pub struct ColabRuntimeUsage {
    pub accelerator: String,
    pub variant: String,
    pub high_mem: bool,
    pub memory_gb: Option<f64>,
    pub system_ram_gb: Option<f64>,
    pub gpu_name: Option<String>,
    pub engine: String,
    pub bridge_kind: Option<String>,
    pub session_names: Vec<String>,
    pub calls: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_reported_input_tokens: u64,
    pub cache_reported_calls: u64,
    pub output_tokens: u64,
    pub elapsed_ms_total: u64,
    pub active_hours: f64,
    pub cu_rate_per_hour: f64,
    pub cu_rate_is_live: bool,
    pub estimated_cu_burned: f64,
    pub estimated_cu_cost_usd: f64,
    pub hypothetical_api_usd: f64,
    pub avg_measured_decode_tok_s: Option<f64>,
    pub effective_output_tok_s: Option<f64>,
    pub models_observed: Vec<String>,
}

impl ColabRuntimeUsage {
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        (self.cache_reported_calls > 0 && self.cache_reported_input_tokens > 0).then_some(
            (self.cached_tokens as f64 / self.cache_reported_input_tokens as f64).clamp(0.0, 1.0),
        )
    }
}

/// Strictly actual Google Colab CLI compute, token, and live CU quota rollup.
#[derive(Clone, Debug, Default)]
pub struct ColabUsageSummary {
    pub calls: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_reported_input_tokens: u64,
    pub cache_reported_calls: u64,
    pub output_tokens: u64,
    pub elapsed_ms_total: u64,
    pub active_hours: f64,
    pub billed_hours: f64,
    pub estimated_cu_burned: f64,
    pub estimated_cu_cost_usd: f64,
    pub hypothetical_api_usd: f64,
    pub net_cache_savings_usd: f64,
    pub savings_vs_api_usd: f64,
    pub effective_usd_per_m_tokens: Option<f64>,
    pub avg_measured_decode_tok_s: Option<f64>,
    pub effective_output_tok_s: Option<f64>,
    pub live_account_email: Option<String>,
    pub live_balance_cu: Option<f64>,
    pub live_consumption_rate_hourly: Option<f64>,
    pub live_active_assignments: Option<u32>,
    pub live_probed_unix: Option<u64>,
    pub included_monthly_cu: Option<f64>,
    pub plan_label: Option<String>,
    pub plan_monthly_usd: Option<f64>,
    pub runtimes: Vec<ColabRuntimeUsage>,
}

impl ColabUsageSummary {
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        (self.cache_reported_calls > 0 && self.cache_reported_input_tokens > 0).then_some(
            (self.cached_tokens as f64 / self.cache_reported_input_tokens as f64).clamp(0.0, 1.0),
        )
    }
}

/// Persisted user economics & hosting preferences (no secrets).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EconomicsConfig {
    #[serde(default)]
    pub default_fallback_rate: RateCard,
    #[serde(default)]
    pub custom_model_rates: BTreeMap<String, RateCard>,
    #[serde(default)]
    pub billing_overrides: BTreeMap<String, BillingMode>,
    /// Friendly user-assigned nicknames keyed by canonical account_key (e.g., "open_router_api_key:a9c58675").
    #[serde(default)]
    pub account_nicknames: BTreeMap<String, String>,
    #[serde(default)]
    pub local_hosting: LocalHostingConfig,
    #[serde(default)]
    pub cloud_hosting: CloudHostingConfig,
    #[serde(default)]
    pub colab_hosting: ColabHostingConfig,
}

pub fn billing_override_key(provider_label: &str, model: &str) -> String {
    format!("{provider_label}::{model}")
}

impl EconomicsConfig {
    pub fn config_path() -> Option<PathBuf> {
        state_base().map(|b| b.join("ai-personas/llm-economics.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path().ok_or("Could not resolve state directory.")?;
        let data = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Failed encoding economics config: {e}"))?;
        write_atomic_json(&path, &data)
    }

    /// Look up user billing override keyed by `(provider_label, model)` first,
    /// falling back to legacy bare `model` and then `provider_label`.
    pub fn billing_override(&self, provider_label: &str, model: &str) -> Option<BillingMode> {
        let scoped = billing_override_key(provider_label, model);
        self.billing_overrides
            .get(&scoped)
            .or_else(|| self.billing_overrides.get(model))
            .or_else(|| self.billing_overrides.get(provider_label))
            .copied()
    }

    pub fn set_billing_override(&mut self, provider_label: &str, model: &str, mode: BillingMode) {
        let scoped = billing_override_key(provider_label, model);
        self.billing_overrides.insert(scoped, mode);
    }

    pub fn clear_billing_override(&mut self, provider_label: &str, model: &str) {
        let scoped = billing_override_key(provider_label, model);
        self.billing_overrides.remove(&scoped);
        self.billing_overrides.remove(model);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PricingCatalogCache {
    pub fetched_at_unix: u64,
    pub models: BTreeMap<String, CatalogModelPrice>,
}

impl PricingCatalogCache {
    pub fn cache_path() -> Option<PathBuf> {
        state_base().map(|b| b.join("ai-personas/llm-pricing-cache.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::cache_path() else {
            return Self::default();
        };
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::cache_path() else {
            return;
        };
        if let Ok(data) = serde_json::to_vec(self) {
            let _ = write_atomic_json(&path, &data);
        }
    }

    pub fn is_stale(&self) -> bool {
        if self.models.is_empty() {
            return true;
        }
        let now = now_unix();
        now.saturating_sub(self.fetched_at_unix) > 24 * 3600
    }
}

pub(crate) fn state_base() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(v));
    }
    ai_personas::platform::home_dir().map(|h| h.join(".local/state"))
}

fn write_atomic_json(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Could not resolve parent state directory.".to_owned())?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed creating state dir: {e}"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Failed creating temp file: {e}"))?;
    tmp.as_file_mut()
        .write_all(data)
        .map_err(|e| format!("Failed writing temp file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tmp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    let _ = tmp.as_file().sync_all();
    tmp.persist(path)
        .map_err(|e| format!("Failed persisting {}: {}", path.display(), e.error))?;
    Ok(())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Infer default billing mode from transport profile, provider label, model slug, and user overrides.
#[allow(dead_code)]
pub fn infer_billing_mode(
    transport_profile: &str,
    provider_label: &str,
    model: &str,
    catalog: &PricingCatalogCache,
    config: &EconomicsConfig,
) -> BillingMode {
    infer_billing_mode_for_call(transport_profile, provider_label, model, None, catalog, config)
}

/// Infer billing mode for a specific call, preserving measured positive API charges
/// (`actual_cost_microusd > 0`) as `PayPerToken` unless the call is OAuth/Local or has
/// an explicit user billing override.
pub fn infer_billing_mode_for_call(
    transport_profile: &str,
    provider_label: &str,
    model: &str,
    actual_cost_microusd: Option<u64>,
    catalog: &PricingCatalogCache,
    config: &EconomicsConfig,
) -> BillingMode {
    if let Some(mode) = config.billing_override(provider_label, model) {
        return mode;
    }
    let lower_prof = transport_profile.to_ascii_lowercase();
    let lower_provider = provider_label.to_ascii_lowercase();
    let lower_model = model.to_ascii_lowercase();

    if lower_prof.contains("colab") || lower_provider.contains("colab") {
        return BillingMode::ColabCompute;
    }
    if lower_prof.contains("chatgpt") || lower_prof.contains("siwc") || lower_prof.contains("oauth") {
        return BillingMode::SubscriptionOAuth;
    }
    if lower_prof.contains("local")
        || lower_prof.contains("ollama")
        || lower_prof.contains("vllm")
        || lower_prof.contains("llama")
        || provider_label.eq_ignore_ascii_case("local llm")
        || lower_model.starts_with("local/")
        || lower_model.starts_with("ollama/")
        || (lower_prof == "unknown" && lower_model.starts_with("hf/"))
    {
        return BillingMode::LocalSelfHosted;
    }
    // Never zero out a positive provider-reported billed charge under inferred FreeApi.
    if actual_cost_microusd.is_some_and(|m| m > 0) {
        return BillingMode::PayPerToken;
    }
    if lower_model.ends_with(":free")
        || catalog.models.get(model).is_some_and(|p| p.is_free)
    {
        return BillingMode::FreeApi;
    }
    BillingMode::PayPerToken
}

fn catalog_to_rate(id: &str, p: &CatalogModelPrice) -> RateCard {
    let cached_read = p
        .cached_read_per_m
        .unwrap_or_else(|| (p.input_per_m * 0.25).max(0.0));
    let cache_write = p.cache_write_per_m.unwrap_or(p.input_per_m);
    let cache_write_1h = id
        .to_ascii_lowercase()
        .contains("claude-")
        .then(|| (p.input_per_m * 2.0).max(cache_write));
    RateCard {
        input_per_m: p.input_per_m,
        cached_read_per_m: cached_read,
        cache_write_per_m: cache_write,
        cache_write_1h_per_m: cache_write_1h,
        output_per_m: p.output_per_m,
        label: id.to_owned(),
    }
}

const BARE_VENDOR_PREFIXES: &[&str] = &[
    "openai/",
    "anthropic/",
    "google/",
    "x-ai/",
    "deepseek/",
    "qwen/",
    "meta-llama/",
    "mistralai/",
    "z-ai/",
    "moonshotai/",
    "cohere/",
    "nvidia/",
];

/// Resolve the market-equivalent API rate for ANY model (including `:free`, OAuth, or self-hosted).
pub fn resolve_market_rate(
    model: &str,
    catalog: &PricingCatalogCache,
    config: &EconomicsConfig,
) -> ResolvedRate {
    let clean = model.trim();
    if let Some(custom) = config.custom_model_rates.get(clean) {
        return ResolvedRate {
            rate: custom.clone(),
            source: RateSource::UserCustom,
            matched_id: clean.to_owned(),
        };
    }

    let lookup_paid = |id: &str, source: RateSource| -> Option<ResolvedRate> {
        let price = catalog.models.get(id)?;
        if !price.is_free && (price.input_per_m > 0.0 || price.output_per_m > 0.0) {
            Some(ResolvedRate {
                rate: catalog_to_rate(id, price),
                source,
                matched_id: id.to_owned(),
            })
        } else {
            None
        }
    };

    // 1. Exact paid entry in live OpenRouter catalogue.
    if let Some(res) = lookup_paid(clean, RateSource::LiveCatalog) {
        return res;
    }

    // 2. Strip routing suffix (`:free`, `:exacto`, `:extended`, etc.) and build normalized candidates.
    let base_slug = clean.split(':').next().unwrap_or(clean);
    let had_tag = base_slug != clean;
    let catalog_src = if had_tag {
        RateSource::LiveCatalogPaidCounterpart
    } else {
        RateSource::LiveCatalog
    };

    let mut candidates: Vec<String> = Vec::new();
    let mut seen_cand: BTreeSet<String> = BTreeSet::new();
    let mut push_cand = |s: String| {
        if !s.is_empty() && seen_cand.insert(s.clone()) {
            candidates.push(s);
        }
    };

    push_cand(base_slug.to_owned());
    if let Some(dotted) = anthropic_hyphen_version_to_dot(base_slug) {
        push_cand(dotted);
    }
    for stripped in strip_model_version_suffixes(base_slug) {
        if let Some(dotted) = anthropic_hyphen_version_to_dot(&stripped) {
            push_cand(dotted);
        }
        push_cand(stripped);
    }

    // 2b. Check all direct/stripped/dotted candidates against live catalog.
    for cand in &candidates {
        if let Some(res) = lookup_paid(cand, catalog_src) {
            return res;
        }
    }

    // 3. Bare model slugs (without vendor prefix): try known commercial/open-weight vendor prefixes.
    for cand in &candidates {
        if cand.contains('/') {
            continue;
        }
        for prefix in BARE_VENDOR_PREFIXES {
            let full = format!("{prefix}{cand}");
            if let Some(res) = lookup_paid(&full, catalog_src) {
                return res;
            }
        }
    }

    // 4. Built-in reference market price family table (published commercial API tiers).
    let lower = base_slug.to_ascii_lowercase();
    if let Some((family, inp, cached, write, write_1h, out)) = match_builtin_family(&lower) {
        return ResolvedRate {
            rate: RateCard {
                input_per_m: inp,
                cached_read_per_m: cached,
                cache_write_per_m: write,
                cache_write_1h_per_m: write_1h,
                output_per_m: out,
                label: family.to_owned(),
            },
            source: RateSource::BuiltinFamily,
            matched_id: family.to_owned(),
        };
    }

    // 5. User-configurable default fallback benchmark.
    ResolvedRate {
        rate: config.default_fallback_rate.clone(),
        source: RateSource::DefaultBenchmark,
        matched_id: config.default_fallback_rate.label.clone(),
    }
}

fn strip_single_suffix(slug: &str) -> Option<&str> {
    let lower = slug.to_ascii_lowercase();
    // `-latest`
    if lower.ends_with("-latest") && slug.len() > 7 {
        return Some(&slug[..slug.len() - 7]);
    }
    // `-YYYY-MM-DD` (11 bytes)
    if slug.len() > 11 {
        let tail = &slug[slug.len() - 11..];
        let b = tail.as_bytes();
        if b[0] == b'-'
            && b[1] == b'2'
            && b[2] == b'0'
            && b[3].is_ascii_digit()
            && b[4].is_ascii_digit()
            && b[5] == b'-'
            && b[6].is_ascii_digit()
            && b[7].is_ascii_digit()
            && b[8] == b'-'
            && b[9].is_ascii_digit()
            && b[10].is_ascii_digit()
        {
            return Some(&slug[..slug.len() - 11]);
        }
    }
    // `-YYYYMMDD` (9 bytes)
    if slug.len() > 9 {
        let tail = &slug[slug.len() - 9..];
        let b = tail.as_bytes();
        if b[0] == b'-'
            && b[1] == b'2'
            && b[2] == b'0'
            && b[3..9].iter().all(u8::is_ascii_digit)
        {
            return Some(&slug[..slug.len() - 9]);
        }
    }
    // `-preview-MM-DD` (14 bytes)
    if slug.len() > 14 {
        let tail = &lower[lower.len() - 14..];
        let b = tail.as_bytes();
        if tail.starts_with("-preview-")
            && b[9].is_ascii_digit()
            && b[10].is_ascii_digit()
            && b[11] == b'-'
            && b[12].is_ascii_digit()
            && b[13].is_ascii_digit()
        {
            return Some(&slug[..slug.len() - 14]);
        }
    }
    // `-preview` (8 bytes)
    if lower.ends_with("-preview") && slug.len() > 8 {
        return Some(&slug[..slug.len() - 8]);
    }
    None
}

fn strip_model_version_suffixes(slug: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = slug;
    while let Some(next) = strip_single_suffix(cur) {
        if next.is_empty() || next == cur {
            break;
        }
        out.push(next.to_owned());
        cur = next;
    }
    out
}

/// Convert Anthropic hyphenated minor versions like `claude-sonnet-4-5`,
/// `anthropic/claude-opus-4-6`, or `claude-3-7-sonnet` into dotted style
/// (`claude-sonnet-4.5`, `anthropic/claude-opus-4.6`, `claude-3.7-sonnet`).
fn anthropic_hyphen_version_to_dot(slug: &str) -> Option<String> {
    let lower = slug.to_ascii_lowercase();
    if !lower.contains("claude-") {
        return None;
    }
    let bytes = slug.as_bytes();
    let mut out = String::with_capacity(slug.len());
    let mut changed = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && (i < 2 || !bytes[i - 2].is_ascii_digit())
            && (i + 2 == bytes.len() || !bytes[i + 2].is_ascii_digit())
        {
            out.push('.');
            changed = true;
        } else {
            out.push(bytes[i] as char);
        }
        i += 1;
    }
    changed.then_some(out)
}

fn contains_token(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn match_builtin_family(lower: &str) -> Option<(&'static str, f64, f64, f64, Option<f64>, f64)> {
    struct FamilySpec {
        needles: &'static [&'static str],
        token_boundary: bool,
        closed_weights_only: bool,
        label: &'static str,
        input_per_m: f64,
        cached_read_per_m: f64,
        cache_write_per_m: f64,
        cache_write_1h_per_m: Option<f64>,
        output_per_m: f64,
    }

    // Ordered most-specific first; prices in USD per 1M tokens
    // (input, cached_read, cache_write_5m, optional cache_write_1h, output).
    // Anthropic families use 1.25× input for 5m prompt-cache writes and 2.0× for 1h writes.
    const FAMILIES: &[FamilySpec] = &[
        FamilySpec {
            needles: &["gpt-oss"],
            token_boundary: false,
            closed_weights_only: false,
            label: "OpenAI gpt-oss Open-Weights API tier",
            input_per_m: 0.15,
            cached_read_per_m: 0.04,
            cache_write_per_m: 0.15,
            cache_write_1h_per_m: None,
            output_per_m: 0.60,
        },
        FamilySpec {
            needles: &["gpt-5-pro", "gpt-5.2-pro"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-5 Pro tier",
            input_per_m: 15.00,
            cached_read_per_m: 1.50,
            cache_write_per_m: 15.00,
            cache_write_1h_per_m: None,
            output_per_m: 120.00,
        },
        FamilySpec {
            needles: &["gpt-5-nano"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-5 Nano tier",
            input_per_m: 0.05,
            cached_read_per_m: 0.005,
            cache_write_per_m: 0.05,
            cache_write_1h_per_m: None,
            output_per_m: 0.40,
        },
        FamilySpec {
            needles: &["gpt-5-mini"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-5 Mini tier",
            input_per_m: 0.25,
            cached_read_per_m: 0.025,
            cache_write_per_m: 0.25,
            cache_write_1h_per_m: None,
            output_per_m: 2.00,
        },
        FamilySpec {
            needles: &["codex-mini"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI Codex Mini tier",
            input_per_m: 1.50,
            cached_read_per_m: 0.375,
            cache_write_per_m: 1.50,
            cache_write_1h_per_m: None,
            output_per_m: 6.00,
        },
        FamilySpec {
            needles: &["gpt-6", "gpt-5.4", "gpt-5.3"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI Frontier (GPT-5.4/6 tier)",
            input_per_m: 2.50,
            cached_read_per_m: 0.25,
            cache_write_per_m: 2.50,
            cache_write_1h_per_m: None,
            output_per_m: 15.00,
        },
        FamilySpec {
            needles: &["gpt-5", "codex"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-5 / Codex tier",
            input_per_m: 1.25,
            cached_read_per_m: 0.125,
            cache_write_per_m: 1.25,
            cache_write_1h_per_m: None,
            output_per_m: 10.00,
        },
        FamilySpec {
            needles: &["o4-mini", "o3-mini", "o1-mini"],
            token_boundary: true,
            closed_weights_only: true,
            label: "OpenAI o3/o4-mini Reasoning tier",
            input_per_m: 1.10,
            cached_read_per_m: 0.275,
            cache_write_per_m: 1.10,
            cache_write_1h_per_m: None,
            output_per_m: 4.40,
        },
        FamilySpec {
            needles: &["o1"],
            token_boundary: true,
            closed_weights_only: true,
            label: "OpenAI o1 Reasoning tier",
            input_per_m: 15.00,
            cached_read_per_m: 7.50,
            cache_write_per_m: 15.00,
            cache_write_1h_per_m: None,
            output_per_m: 60.00,
        },
        FamilySpec {
            needles: &["o3"],
            token_boundary: true,
            closed_weights_only: true,
            label: "OpenAI o3 Reasoning tier",
            input_per_m: 2.00,
            cached_read_per_m: 0.50,
            cache_write_per_m: 2.00,
            cache_write_1h_per_m: None,
            output_per_m: 8.00,
        },
        FamilySpec {
            needles: &["gpt-4.1-nano"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-4.1 Nano tier",
            input_per_m: 0.10,
            cached_read_per_m: 0.025,
            cache_write_per_m: 0.10,
            cache_write_1h_per_m: None,
            output_per_m: 0.40,
        },
        FamilySpec {
            needles: &["gpt-4o-mini"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-4o Mini tier",
            input_per_m: 0.15,
            cached_read_per_m: 0.075,
            cache_write_per_m: 0.15,
            cache_write_1h_per_m: None,
            output_per_m: 0.60,
        },
        FamilySpec {
            needles: &["gpt-4.1-mini"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-4.1 Mini tier",
            input_per_m: 0.40,
            cached_read_per_m: 0.10,
            cache_write_per_m: 0.40,
            cache_write_1h_per_m: None,
            output_per_m: 1.60,
        },
        FamilySpec {
            needles: &["gpt-4o"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-4o tier",
            input_per_m: 2.50,
            cached_read_per_m: 1.25,
            cache_write_per_m: 2.50,
            cache_write_1h_per_m: None,
            output_per_m: 10.00,
        },
        FamilySpec {
            needles: &["gpt-4.1"],
            token_boundary: false,
            closed_weights_only: true,
            label: "OpenAI GPT-4.1 tier",
            input_per_m: 2.00,
            cached_read_per_m: 0.50,
            cache_write_per_m: 2.00,
            cache_write_1h_per_m: None,
            output_per_m: 8.00,
        },
        FamilySpec {
            needles: &[
                "claude-opus-4-6",
                "claude-opus-4.6",
                "claude-opus-4-5",
                "claude-opus-4.5",
                "opus-4-6",
                "opus-4.6",
                "opus-4-5",
                "opus-4.5",
            ],
            token_boundary: false,
            closed_weights_only: true,
            label: "Anthropic Opus 4.5/4.6 tier",
            input_per_m: 5.00,
            cached_read_per_m: 0.50,
            cache_write_per_m: 6.25,
            cache_write_1h_per_m: Some(10.00),
            output_per_m: 25.00,
        },
        FamilySpec {
            needles: &["claude-opus", "opus-4", "opus-3"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Anthropic Legacy Opus tier",
            input_per_m: 15.00,
            cached_read_per_m: 1.50,
            cache_write_per_m: 18.75,
            cache_write_1h_per_m: Some(30.00),
            output_per_m: 75.00,
        },
        FamilySpec {
            needles: &["claude-sonnet", "sonnet-4", "claude-3.7", "claude-3-7", "sonnet"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Anthropic Sonnet tier",
            input_per_m: 3.00,
            cached_read_per_m: 0.30,
            cache_write_per_m: 3.75,
            cache_write_1h_per_m: Some(6.00),
            output_per_m: 15.00,
        },
        FamilySpec {
            needles: &[
                "claude-haiku-4-5",
                "claude-haiku-4.5",
                "haiku-4-5",
                "haiku-4.5",
            ],
            token_boundary: false,
            closed_weights_only: true,
            label: "Anthropic Haiku 4.5 tier",
            input_per_m: 1.00,
            cached_read_per_m: 0.10,
            cache_write_per_m: 1.25,
            cache_write_1h_per_m: Some(2.00),
            output_per_m: 5.00,
        },
        FamilySpec {
            needles: &["claude-haiku", "haiku"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Anthropic Haiku tier",
            input_per_m: 0.80,
            cached_read_per_m: 0.08,
            cache_write_per_m: 1.00,
            cache_write_1h_per_m: Some(1.60),
            output_per_m: 4.00,
        },
        FamilySpec {
            needles: &["gemini-2.5-pro", "gemini-3-pro", "gemini-pro"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Google Gemini Pro tier",
            input_per_m: 1.25,
            cached_read_per_m: 0.31,
            cache_write_per_m: 1.25,
            cache_write_1h_per_m: None,
            output_per_m: 10.00,
        },
        FamilySpec {
            needles: &["gemini-2.5-flash-lite", "gemini-2.0-flash-lite"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Google Gemini Flash-Lite tier",
            input_per_m: 0.10,
            cached_read_per_m: 0.025,
            cache_write_per_m: 0.10,
            cache_write_1h_per_m: None,
            output_per_m: 0.40,
        },
        FamilySpec {
            needles: &["gemini-2.5-flash"],
            token_boundary: false,
            closed_weights_only: true,
            label: "Google Gemini 2.5 Flash tier",
            input_per_m: 0.30,
            cached_read_per_m: 0.075,
            cache_write_per_m: 0.30,
            cache_write_1h_per_m: None,
            output_per_m: 2.50,
        },
        FamilySpec {
            needles: &["gemini", "gemma"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Google Flash/Gemma tier",
            input_per_m: 0.20,
            cached_read_per_m: 0.05,
            cache_write_per_m: 0.20,
            cache_write_1h_per_m: None,
            output_per_m: 0.60,
        },
        FamilySpec {
            needles: &["grok-code-fast"],
            token_boundary: false,
            closed_weights_only: true,
            label: "xAI Grok Code Fast tier",
            input_per_m: 0.20,
            cached_read_per_m: 0.02,
            cache_write_per_m: 0.20,
            cache_write_1h_per_m: None,
            output_per_m: 1.50,
        },
        FamilySpec {
            needles: &["grok-3-mini"],
            token_boundary: false,
            closed_weights_only: true,
            label: "xAI Grok 3 Mini tier",
            input_per_m: 0.30,
            cached_read_per_m: 0.075,
            cache_write_per_m: 0.30,
            cache_write_1h_per_m: None,
            output_per_m: 0.50,
        },
        FamilySpec {
            needles: &["grok-4", "grok-3", "grok"],
            token_boundary: false,
            closed_weights_only: true,
            label: "xAI Grok Frontier tier",
            input_per_m: 3.00,
            cached_read_per_m: 0.75,
            cache_write_per_m: 3.00,
            cache_write_1h_per_m: None,
            output_per_m: 15.00,
        },
        FamilySpec {
            needles: &["ernie-5.5-flash", "ernie"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Flash-class API equiv",
            input_per_m: 0.25,
            cached_read_per_m: 0.06,
            cache_write_per_m: 0.25,
            cache_write_1h_per_m: None,
            output_per_m: 1.00,
        },
        FamilySpec {
            needles: &["particle-1", "particle"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Reasoning-class API equiv",
            input_per_m: 0.60,
            cached_read_per_m: 0.15,
            cache_write_per_m: 0.60,
            cache_write_1h_per_m: None,
            output_per_m: 2.40,
        },
        FamilySpec {
            needles: &["nemotron"],
            token_boundary: false,
            closed_weights_only: false,
            label: "NVIDIA Nemotron API equiv",
            input_per_m: 0.35,
            cached_read_per_m: 0.09,
            cache_write_per_m: 0.35,
            cache_write_1h_per_m: None,
            output_per_m: 1.20,
        },
        FamilySpec {
            needles: &["deepseek-r1", "deepseek-reasoner"],
            token_boundary: false,
            closed_weights_only: false,
            label: "DeepSeek R1 tier",
            input_per_m: 0.55,
            cached_read_per_m: 0.14,
            cache_write_per_m: 0.55,
            cache_write_1h_per_m: None,
            output_per_m: 2.19,
        },
        FamilySpec {
            needles: &["deepseek"],
            token_boundary: false,
            closed_weights_only: false,
            label: "DeepSeek V3 tier",
            input_per_m: 0.27,
            cached_read_per_m: 0.07,
            cache_write_per_m: 0.27,
            cache_write_1h_per_m: None,
            output_per_m: 1.10,
        },
        FamilySpec {
            needles: &["qwen3-235", "qwen-235", "qwen3-max"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Qwen Flagship tier",
            input_per_m: 0.45,
            cached_read_per_m: 0.11,
            cache_write_per_m: 0.45,
            cache_write_1h_per_m: None,
            output_per_m: 1.80,
        },
        FamilySpec {
            needles: &["qwen"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Qwen Open-Weights API tier",
            input_per_m: 0.20,
            cached_read_per_m: 0.05,
            cache_write_per_m: 0.20,
            cache_write_1h_per_m: None,
            output_per_m: 0.80,
        },
        FamilySpec {
            needles: &["kimi", "moonshot"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Moonshot Kimi API tier",
            input_per_m: 0.60,
            cached_read_per_m: 0.15,
            cache_write_per_m: 0.60,
            cache_write_1h_per_m: None,
            output_per_m: 2.50,
        },
        FamilySpec {
            needles: &["command-a", "command-r"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Cohere Command API tier",
            input_per_m: 2.50,
            cached_read_per_m: 0.625,
            cache_write_per_m: 2.50,
            cache_write_1h_per_m: None,
            output_per_m: 10.00,
        },
        FamilySpec {
            needles: &["llama-4", "llama-3.3", "llama-3.1-405", "llama"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Llama Open-Weights API tier",
            input_per_m: 0.25,
            cached_read_per_m: 0.06,
            cache_write_per_m: 0.25,
            cache_write_1h_per_m: None,
            output_per_m: 0.90,
        },
        FamilySpec {
            needles: &["mistral-large", "codestral", "mistral"],
            token_boundary: false,
            closed_weights_only: false,
            label: "Mistral API tier",
            input_per_m: 0.50,
            cached_read_per_m: 0.125,
            cache_write_per_m: 0.50,
            cache_write_1h_per_m: None,
            output_per_m: 1.50,
        },
        FamilySpec {
            needles: &["phi-4", "phi-3", "phi4", "phi3", "phi"],
            token_boundary: true,
            closed_weights_only: false,
            label: "Microsoft Phi Open-Weights API tier",
            input_per_m: 0.15,
            cached_read_per_m: 0.04,
            cache_write_per_m: 0.15,
            cache_write_1h_per_m: None,
            output_per_m: 0.60,
        },
        FamilySpec {
            needles: &["glm", "glm4"],
            token_boundary: true,
            closed_weights_only: false,
            label: "GLM Open-Weights API tier",
            input_per_m: 0.25,
            cached_read_per_m: 0.06,
            cache_write_per_m: 0.25,
            cache_write_1h_per_m: None,
            output_per_m: 1.00,
        },
        FamilySpec {
            needles: &["granite"],
            token_boundary: false,
            closed_weights_only: false,
            label: "IBM Granite Open-Weights API tier",
            input_per_m: 0.15,
            cached_read_per_m: 0.04,
            cache_write_per_m: 0.15,
            cache_write_1h_per_m: None,
            output_per_m: 0.50,
        },
        FamilySpec {
            needles: &["olmo"],
            token_boundary: false,
            closed_weights_only: false,
            label: "AI2 OLMo Open-Weights API tier",
            input_per_m: 0.15,
            cached_read_per_m: 0.04,
            cache_write_per_m: 0.15,
            cache_write_1h_per_m: None,
            output_per_m: 0.50,
        },
    ];

    let is_hf_or_local =
        lower.starts_with("hf/") || lower.starts_with("local/") || lower.starts_with("ollama/");
    let model_segment = lower.rsplit('/').next().unwrap_or(lower);

    let matches_spec = |spec: &FamilySpec, target: &str| -> bool {
        if spec.closed_weights_only && is_hf_or_local {
            return false;
        }
        spec.needles.iter().any(|n| {
            if spec.token_boundary {
                contains_token(target, n)
            } else {
                target.contains(n)
            }
        })
    };

    // Match the model segment first so Hugging Face owner slugs (e.g. `hf/studio1/qwen3-8b`)
    // never shadow the actual model family.
    for spec in FAMILIES {
        if matches_spec(spec, model_segment) {
            return Some((
                spec.label,
                spec.input_per_m,
                spec.cached_read_per_m,
                spec.cache_write_per_m,
                spec.cache_write_1h_per_m,
                spec.output_per_m,
            ));
        }
    }
    if model_segment != lower {
        for spec in FAMILIES {
            if matches_spec(spec, lower) {
                return Some((
                    spec.label,
                    spec.input_per_m,
                    spec.cached_read_per_m,
                    spec.cache_write_per_m,
                    spec.cache_write_1h_per_m,
                    spec.output_per_m,
                ));
            }
        }
    }
    None
}
