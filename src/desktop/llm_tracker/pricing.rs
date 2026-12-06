//! Market pricing resolution, billing-mode classification, and self-hosted /
//! subscription / free-tier hypothetical economics calculations.
//!
//! Every computed dollar figure carries an explicit provenance (`RateSource`) so
//! measured billed charges, live catalogue rates, inferred market equivalents,
//! and user-configured compute/credit settings are never conflated.
use crate::desktop::providers::CatalogModelPrice;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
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
}

impl BillingMode {
    pub const ALL: [Self; 5] = [
        Self::PayPerToken,
        Self::FreeApi,
        Self::SubscriptionOAuth,
        Self::LocalSelfHosted,
        Self::CloudSelfHosted,
    ];

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::PayPerToken => "PAID API",
            Self::FreeApi => "FREE API",
            Self::SubscriptionOAuth => "OAUTH SUB",
            Self::LocalSelfHosted => "LOCAL",
            Self::CloudSelfHosted => "CLOUD GPU",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PayPerToken => "Pay-per-token API",
            Self::FreeApi => "Free API tier",
            Self::SubscriptionOAuth => "Subscription / OAuth",
            Self::LocalSelfHosted => "Local self-hosted LLM",
            Self::CloudSelfHosted => "Cloud GPU self-hosted",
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
    pub cache_savings_usd: f64,
}

/// Compute market-equivalent token cost and prompt-cache savings in USD.
pub fn compute_token_cost(
    input_tokens: u64,
    cached_read_tokens: u64,
    cache_write_tokens: u64,
    output_tokens: u64,
    rate: &RateCard,
) -> TokenCostBreakdown {
    let cached = cached_read_tokens.min(input_tokens);
    let fresh_input = input_tokens.saturating_sub(cached);
    let write_rate = if rate.cache_write_per_m > 0.0 {
        rate.cache_write_per_m
    } else {
        rate.input_per_m
    };

    let uncached_equiv_usd = ((input_tokens as f64) * rate.input_per_m
        + (output_tokens as f64) * rate.output_per_m)
        / 1_000_000.0;
    let market_equiv_usd = ((fresh_input as f64) * rate.input_per_m
        + (cached as f64) * rate.cached_read_per_m
        + (cache_write_tokens as f64) * write_rate
        + (output_tokens as f64) * rate.output_per_m)
        / 1_000_000.0;
    let cache_savings_usd = (uncached_equiv_usd - market_equiv_usd).max(0.0);

    TokenCostBreakdown {
        market_equiv_usd,
        uncached_equiv_usd,
        cache_savings_usd,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubscriptionPlan {
    pub label: String,
    pub monthly_usd: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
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
        let raw = (self.load_watts.max(0.0) / 1000.0) * self.electricity_usd_per_kwh.max(0.0);
        ((raw * 100.0).round() / 100.0).max(0.0)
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
    pub output_tokens: u64,
    pub hypothetical_api_usd: f64,
    pub effective_usd_per_m_tokens: Option<f64>,
    pub savings_vs_api_usd: f64,
    pub models_observed: Vec<String>,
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

/// Persisted user economics & hosting preferences (no secrets).
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub subscription_plans: BTreeMap<String, SubscriptionPlan>,
    #[serde(default)]
    pub local_hosting: LocalHostingConfig,
    #[serde(default)]
    pub cloud_hosting: CloudHostingConfig,
}

impl Default for EconomicsConfig {
    fn default() -> Self {
        let mut subscription_plans = BTreeMap::new();
        subscription_plans.insert(
            "ChatGPT OAuth".to_owned(),
            SubscriptionPlan {
                label: "ChatGPT / Codex Subscription".to_owned(),
                monthly_usd: 20.0,
                enabled: true,
            },
        );
        subscription_plans.insert(
            "OpenAI OAuth".to_owned(),
            SubscriptionPlan {
                label: "OpenAI OAuth Plan".to_owned(),
                monthly_usd: 20.0,
                enabled: true,
            },
        );
        Self {
            default_fallback_rate: RateCard::default(),
            custom_model_rates: BTreeMap::new(),
            billing_overrides: BTreeMap::new(),
            account_nicknames: BTreeMap::new(),
            subscription_plans,
            local_hosting: LocalHostingConfig::default(),
            cloud_hosting: CloudHostingConfig::default(),
        }
    }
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
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating state dir: {e}"))?;
        }
        let data = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Failed encoding economics config: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, data).map_err(|e| format!("Failed writing economics config: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("Failed persisting economics config: {e}"))?;
        Ok(())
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
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(data) = serde_json::to_vec(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, data).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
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

fn state_base() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(v));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state"))
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Infer default billing mode from transport profile, provider label, model slug, and user overrides.
pub fn infer_billing_mode(
    transport_profile: &str,
    provider_label: &str,
    model: &str,
    catalog: &PricingCatalogCache,
    config: &EconomicsConfig,
) -> BillingMode {
    if let Some(&mode) = config.billing_overrides.get(model) {
        return mode;
    }
    if let Some(&mode) = config.billing_overrides.get(provider_label) {
        return mode;
    }
    let lower_prof = transport_profile.to_ascii_lowercase();
    let lower_model = model.to_ascii_lowercase();

    if lower_prof.contains("chatgpt") || lower_prof.contains("siwc") || lower_prof.contains("oauth") {
        return BillingMode::SubscriptionOAuth;
    }
    if lower_prof.contains("local")
        || lower_prof.contains("ollama")
        || lower_prof.contains("vllm")
        || lower_prof.contains("llama")
        || lower_model.starts_with("local/")
        || lower_model.starts_with("ollama/")
    {
        return BillingMode::LocalSelfHosted;
    }
    if lower_model.ends_with(":free")
        || catalog
            .models
            .get(model)
            .is_some_and(|p| p.is_free)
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
    RateCard {
        input_per_m: p.input_per_m,
        cached_read_per_m: cached_read,
        cache_write_per_m: cache_write,
        output_per_m: p.output_per_m,
        label: id.to_owned(),
    }
}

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

    // 1. Exact paid entry in live OpenRouter catalogue (try as-is and with vendor prefixes).
    if let Some(price) = catalog.models.get(clean) {
        if !price.is_free && (price.input_per_m > 0.0 || price.output_per_m > 0.0) {
            return ResolvedRate {
                rate: catalog_to_rate(clean, price),
                source: RateSource::LiveCatalog,
                matched_id: clean.to_owned(),
            };
        }
    }

    // 2. If `:free` (or `:exacto`/`:extended`), strip suffix and look up the paid counterpart!
    let base_slug = clean.split(':').next().unwrap_or(clean);
    if base_slug != clean {
        if let Some(price) = catalog.models.get(base_slug) {
            if !price.is_free && (price.input_per_m > 0.0 || price.output_per_m > 0.0) {
                return ResolvedRate {
                    rate: catalog_to_rate(base_slug, price),
                    source: RateSource::LiveCatalogPaidCounterpart,
                    matched_id: base_slug.to_owned(),
                };
            }
        }
    }

    // 3. Bare model slug (e.g. "gpt-5.4" -> "openai/gpt-5.4", "claude-sonnet-4" -> "anthropic/...").
    if !base_slug.contains('/') {
        for prefix in ["openai/", "anthropic/", "google/", "deepseek/", "qwen/", "meta-llama/"] {
            let candidate = format!("{prefix}{base_slug}");
            if let Some(price) = catalog.models.get(&candidate) {
                if !price.is_free && (price.input_per_m > 0.0 || price.output_per_m > 0.0) {
                    return ResolvedRate {
                        rate: catalog_to_rate(&candidate, price),
                        source: RateSource::LiveCatalog,
                        matched_id: candidate,
                    };
                }
            }
        }
    }

    // 4. Built-in reference market price family table (published commercial API tiers).
    let lower = base_slug.to_ascii_lowercase();
    if let Some((family, inp, cached, out)) = match_builtin_family(&lower) {
        return ResolvedRate {
            rate: RateCard {
                input_per_m: inp,
                cached_read_per_m: cached,
                cache_write_per_m: inp,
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

fn match_builtin_family(lower: &str) -> Option<(&'static str, f64, f64, f64)> {
    // Ordered most-specific first; prices in USD per 1M tokens (input, cached_read, output).
    const FAMILIES: &[(&[&str], &str, f64, f64, f64)] = &[
        (&["gpt-6", "gpt-5.4", "gpt-5.3", "gpt-5-pro"], "OpenAI Frontier (GPT-5.4/6 tier)", 2.50, 0.25, 15.00),
        (&["gpt-5-mini", "gpt-5-nano", "o4-mini", "o3-mini"], "OpenAI Mini Reasoning tier", 0.50, 0.125, 2.00),
        (&["gpt-5", "codex", "o3", "o1"], "OpenAI Frontier Reasoning tier", 2.00, 0.25, 10.00),
        (&["gpt-4.1-mini", "gpt-4o-mini"], "OpenAI Mini tier", 0.40, 0.10, 1.60),
        (&["gpt-4.1", "gpt-4o"], "OpenAI GPT-4.1/4o tier", 2.00, 0.50, 8.00),
        (&["claude-opus", "opus-4"], "Anthropic Opus tier", 15.00, 1.50, 75.00),
        (&["claude-sonnet", "sonnet-4", "claude-3.7"], "Anthropic Sonnet tier", 3.00, 0.30, 15.00),
        (&["claude-haiku", "haiku"], "Anthropic Haiku tier", 0.80, 0.08, 4.00),
        (&["gemini-2.5-pro", "gemini-3-pro", "gemini-pro"], "Google Gemini Pro tier", 1.25, 0.31, 10.00),
        (&["gemini", "gemma"], "Google Flash/Gemma tier", 0.20, 0.05, 0.60),
        (&["ernie-5.5-flash", "ernie"], "Flash-class API equiv", 0.25, 0.06, 1.00),
        (&["particle-1", "particle"], "Reasoning-class API equiv", 0.60, 0.15, 2.40),
        (&["nemotron"], "NVIDIA Nemotron API equiv", 0.35, 0.09, 1.20),
        (&["deepseek-r1", "deepseek-reasoner"], "DeepSeek R1 tier", 0.55, 0.14, 2.19),
        (&["deepseek"], "DeepSeek V3 tier", 0.27, 0.07, 1.10),
        (&["qwen3-235", "qwen-235", "qwen3-max"], "Qwen Flagship tier", 0.45, 0.11, 1.80),
        (&["qwen"], "Qwen Open-Weights API tier", 0.20, 0.05, 0.80),
        (&["llama-4", "llama-3.3", "llama-3.1-405", "llama"], "Llama Open-Weights API tier", 0.25, 0.06, 0.90),
        (&["mistral-large", "codestral", "mistral"], "Mistral API tier", 0.50, 0.125, 1.50),
    ];
    for &(needles, label, inp, cac, out) in FAMILIES {
        if needles.iter().any(|n| lower.contains(n)) {
            return Some((label, inp, cac, out));
        }
    }
    None
}
