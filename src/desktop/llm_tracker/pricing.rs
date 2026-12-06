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

impl RateCard {
    pub fn blended_per_m(&self, input_share: f64) -> f64 {
        let inp = input_share.clamp(0.0, 1.0);
        inp * self.input_per_m + (1.0 - inp) * self.output_per_m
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
    pub enabled: bool,
    /// Set true once the user explicitly edits or selects a custom preset; otherwise auto-populated from detected local hardware.
    #[serde(default)]
    pub user_customized: bool,
    pub hardware_label: String,
    /// Electricity + wear ($/hr). Default auto-derived from detected hardware wattage × $0.18/kWh.
    pub hourly_power_usd: f64,
    pub use_manual_hours: bool,
    pub manual_hours: f64,
    /// Sustained output decode tok/s (prefill modeled at ~20× decode speed).
    pub throughput_tok_per_sec: f64,
    /// Optional upfront rig purchase cost (USD) for hardware payback vs commercial API.
    #[serde(default = "default_local_rig_price")]
    pub rig_purchase_usd: f64,
}

fn default_local_rig_price() -> f64 {
    2200.0
}

impl Default for LocalHostingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            user_customized: false,
            hardware_label: "Local GPU Workstation".to_owned(),
            hourly_power_usd: 0.14,
            use_manual_hours: false,
            manual_hours: 4.0,
            throughput_tok_per_sec: 95.0,
            rig_purchase_usd: 2200.0,
        }
    }
}

pub const LOCAL_RIG_PRESETS: &[(&str, f64, f64, f64)] = &[
    // (label, $/hr power+wear, decode tok/s, purchase price $)
    ("Apple M3 Max 64GB", 0.04, 55.0, 3600.0),
    ("1× RTX 4090 24GB", 0.14, 95.0, 2200.0),
    ("1× RTX 5090 32GB", 0.18, 135.0, 2800.0),
    ("2× RTX 4090 48GB", 0.26, 160.0, 4200.0),
    ("Mac Studio M2 Ultra 192GB", 0.06, 42.0, 5600.0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditKind {
    /// Free / promotional / startup / trial grant — burned FIRST before purchased credits.
    ClaimedFree,
    /// Prepaid / bought balance — burned SECOND before net out-of-pocket cash.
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

/// An explicit, attributable cloud credit pool naming the exact provider account and grant origin.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudCreditSource {
    pub id: String,
    /// Cloud provider & account identifier (e.g. "Google Cloud · personal-ml", "RunPod · main").
    pub account_name: String,
    /// Human grant/balance label (e.g. "GCP $300 Free Trial", "RunPod Prepaid Balance").
    pub label: String,
    pub kind: CreditKind,
    pub amount_usd: f64,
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
        "RunPod Prepaid Top-Up",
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudHostingConfig {
    pub enabled: bool,
    /// Which cloud provider/account hosts this GPU instance (e.g. "RunPod · main-acct").
    #[serde(default = "default_cloud_account")]
    pub cloud_account_label: String,
    pub instance_label: String,
    /// Actual cloud instance billing rate in USD per hour.
    pub hourly_usd: f64,
    pub use_manual_hours: bool,
    pub manual_hours: f64,
    /// Explicit per-account credit sources (Claimed Free Grants & Purchased Balances).
    #[serde(default)]
    pub credit_sources: Vec<CloudCreditSource>,
    /// Expected sustained decode output throughput (tok/s); prefill modeled at 20× decode.
    pub throughput_tok_per_sec: f64,
    /// Hypothetical commercial API rate used when evaluating self-hosting capacity value.
    #[serde(default)]
    pub reference_api_rate: RateCard,
}

fn default_cloud_account() -> String {
    "RunPod · personal".to_owned()
}

impl Default for CloudHostingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cloud_account_label: default_cloud_account(),
            instance_label: "1× H100 80GB SXM".to_owned(),
            hourly_usd: 2.49,
            use_manual_hours: false,
            manual_hours: 10.0,
            credit_sources: Vec::new(),
            throughput_tok_per_sec: 180.0,
            reference_api_rate: RateCard {
                input_per_m: 0.60,
                cached_read_per_m: 0.15,
                cache_write_per_m: 0.75,
                output_per_m: 2.40,
                label: "Open-weights API equivalent".to_owned(),
            },
        }
    }
}

pub const CLOUD_GPU_PRESETS: &[(&str, f64, f64)] = &[
    ("1× L40S 48GB", 0.89, 95.0),
    ("1× A100 80GB", 1.69, 130.0),
    ("1× H100 80GB SXM", 2.49, 180.0),
    ("2× H100 80GB", 4.98, 320.0),
    ("4× H100 80GB", 9.96, 600.0),
    ("8× H100 Node", 19.92, 1150.0),
];

pub const BENCHMARK_RATE_PRESETS: &[(&str, f64, f64, f64)] = &[
    ("Flash / Lightweight", 0.25, 0.06, 1.00),
    ("Mid-Tier General", 0.50, 0.125, 2.00),
    ("Frontier Standard (GPT-5.4 / Sonnet)", 2.50, 0.25, 15.00),
    ("Frontier Flagship (Opus / Pro)", 5.00, 0.50, 25.00),
];

#[derive(Clone, Debug)]
pub struct CreditBurnAllocation {
    pub source_id: String,
    pub account_name: String,
    pub label: String,
    pub original_usd: f64,
    pub used_usd: f64,
    pub remaining_usd: f64,
}

#[derive(Clone, Debug, Default)]
pub struct CloudEconomicsSummary {
    pub effective_hours: f64,
    pub gross_compute_usd: f64,
    pub claimed_credits_total_usd: f64,
    pub claimed_credits_used_usd: f64,
    pub claimed_credits_remaining_usd: f64,
    pub purchased_credits_total_usd: f64,
    pub purchased_credits_used_usd: f64,
    pub purchased_credits_remaining_usd: f64,
    pub net_out_of_pocket_usd: f64,
    pub total_credits_remaining_usd: f64,
    pub allocations: Vec<CreditBurnAllocation>,
    pub runway_hours: Option<f64>,
    pub effective_usd_per_m_tokens: Option<f64>,
    pub hypothetical_capacity_tokens: f64,
    pub utilization_pct: f64,
    pub hypothetical_capacity_api_value_usd: f64,
    /// Positive means cloud self-hosting is cheaper than commercial API for observed volume.
    pub self_host_vs_api_delta_usd: f64,
    /// Utilization % needed so hypothetical API value equals gross compute cost.
    pub breakeven_utilization_pct: Option<f64>,
}

/// Shared realistic GPU serving throughput model:
/// `decode_tok_s` is output generation speed; prefill (fresh input) runs ~20× faster.
pub fn estimate_gpu_capacity_and_utilization(
    effective_hours: f64,
    decode_tok_s: f64,
    observed_fresh_input: u64,
    observed_output: u64,
    observed_tokens: u64,
) -> (f64, f64, f64) {
    let dec = decode_tok_s.max(1.0);
    let prefill = dec * 20.0;
    let total_window_secs = effective_hours.max(0.0) * 3600.0;
    let (input_share, output_share) = if observed_tokens > 0 && observed_output > 0 {
        let out_s = (observed_output as f64 / observed_tokens as f64).clamp(0.03, 0.95);
        (1.0 - out_s, out_s)
    } else {
        (0.85, 0.15)
    };
    let secs_per_blended = (input_share / prefill) + (output_share / dec);
    let blended_tok_s = if secs_per_blended > 0.0 {
        1.0 / secs_per_blended
    } else {
        dec
    };
    let capacity_tokens = total_window_secs * blended_tok_s;
    let busy_secs = (observed_output as f64 / dec) + (observed_fresh_input as f64 / prefill);
    let utilization_pct = if total_window_secs > 0.0 {
        (busy_secs / total_window_secs * 100.0).clamp(0.0, 999.0)
    } else {
        0.0
    };
    (capacity_tokens, utilization_pct, input_share)
}

pub fn compute_cloud_economics(
    cfg: &CloudHostingConfig,
    auto_hours: f64,
    observed_fresh_input: u64,
    observed_output: u64,
    observed_tokens: u64,
    observed_market_usd: f64,
) -> CloudEconomicsSummary {
    let effective_hours = if cfg.use_manual_hours {
        cfg.manual_hours.max(0.0)
    } else {
        auto_hours.max(0.0)
    };
    let hourly = cfg.hourly_usd.max(0.0);
    let gross_compute_usd = effective_hours * hourly;

    // Waterfall burn across explicit per-account credit sources:
    // Pass 1: Claimed Free Grants burn first.
    // Pass 2: Purchased Prepaid balances burn second.
    // Remainder: Net cash out-of-pocket.
    let mut remaining_bill = gross_compute_usd;
    let mut allocations = Vec::new();
    let mut claimed_total = 0.0_f64;
    let mut claimed_used = 0.0_f64;
    let mut purchased_total = 0.0_f64;
    let mut purchased_used = 0.0_f64;

    for pass_kind in [CreditKind::ClaimedFree, CreditKind::PurchasedPrepaid] {
        for src in &cfg.credit_sources {
            if !src.enabled || src.kind != pass_kind {
                continue;
            }
            let orig = src.amount_usd.max(0.0);
            let used = remaining_bill.min(orig);
            remaining_bill = (remaining_bill - used).max(0.0);
            let rem = (orig - used).max(0.0);
            match pass_kind {
                CreditKind::ClaimedFree => {
                    claimed_total += orig;
                    claimed_used += used;
                }
                CreditKind::PurchasedPrepaid => {
                    purchased_total += orig;
                    purchased_used += used;
                }
            }
            allocations.push(CreditBurnAllocation {
                source_id: src.id.clone(),
                account_name: src.account_name.clone(),
                label: src.label.clone(),
                original_usd: orig,
                used_usd: used,
                remaining_usd: rem,
            });
        }
    }

    let net_out_of_pocket_usd = remaining_bill.max(0.0);
    let claimed_credits_remaining_usd = (claimed_total - claimed_used).max(0.0);
    let purchased_credits_remaining_usd = (purchased_total - purchased_used).max(0.0);
    let total_credits_remaining_usd =
        claimed_credits_remaining_usd + purchased_credits_remaining_usd;
    let runway_hours = (hourly > 0.0).then_some(total_credits_remaining_usd / hourly);

    let effective_usd_per_m_tokens = (observed_tokens > 0)
        .then_some(gross_compute_usd * 1_000_000.0 / (observed_tokens as f64));

    let (hypothetical_capacity_tokens, utilization_pct, input_share) =
        estimate_gpu_capacity_and_utilization(
            effective_hours,
            cfg.throughput_tok_per_sec,
            observed_fresh_input,
            observed_output,
            observed_tokens,
        );

    let effective_market_per_m = if observed_tokens > 0 && observed_market_usd > 0.0 {
        observed_market_usd * 1_000_000.0 / (observed_tokens as f64)
    } else {
        cfg.reference_api_rate.blended_per_m(input_share)
    };
    let hypothetical_capacity_api_value_usd =
        hypothetical_capacity_tokens * effective_market_per_m / 1_000_000.0;
    let self_host_vs_api_delta_usd = observed_market_usd - gross_compute_usd;
    let breakeven_utilization_pct = (hypothetical_capacity_api_value_usd > 0.0)
        .then_some((gross_compute_usd / hypothetical_capacity_api_value_usd * 100.0).min(999.0));

    CloudEconomicsSummary {
        effective_hours,
        gross_compute_usd,
        claimed_credits_total_usd: claimed_total,
        claimed_credits_used_usd: claimed_used,
        claimed_credits_remaining_usd,
        purchased_credits_total_usd: purchased_total,
        purchased_credits_used_usd: purchased_used,
        purchased_credits_remaining_usd,
        net_out_of_pocket_usd,
        total_credits_remaining_usd,
        allocations,
        runway_hours,
        effective_usd_per_m_tokens,
        hypothetical_capacity_tokens,
        utilization_pct,
        hypothetical_capacity_api_value_usd,
        self_host_vs_api_delta_usd,
        breakeven_utilization_pct,
    }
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
