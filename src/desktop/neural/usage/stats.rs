//! Data models, compact serde parsers, cache/activity statistics, FNV-1a
//! fingerprints, and formatting helpers for the Usage panel.

use super::super::{counted, number, s, title};
use crate::desktop::fmt as desktop_fmt;
use ai_personas::neural::accounting::normalize_receipt_usage;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path, time::UNIX_EPOCH};

pub(super) type PersonaIndex = HashMap<String, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct FileStamp {
    sqlite_len: u64,
    sqlite_mtime: u64,
    wal_len: u64,
    wal_mtime: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct CacheStamp {
    pub(super) status_hash: u64,
    pub(super) file: FileStamp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallKind {
    Decision,
    Appraisal,
    Comparison,
}

#[derive(Default, Clone, Copy)]
pub(super) struct KindStats {
    pub(super) count: u64,
    pub(super) tokens: u64,
    pub(super) reported_tokens: u64,
}

#[derive(Default, Clone, Copy)]
pub(super) struct CallBarMix {
    pub(super) chartable: bool,
    pub(super) fresh: u64,
    pub(super) cached: u64,
    pub(super) direct_output: u64,
    pub(super) reasoning: u64,
}

pub(super) struct ActivityStats {
    pub(super) call_count: u64,
    pub(super) loaded_calls: u64,
    pub(super) decisions: KindStats,
    pub(super) appraisals: KindStats,
    pub(super) comparisons: KindStats,
    pub(super) init_calls: u64,
    pub(super) abandoned_count: u64,
    pub(super) gaps: usize,
    pub(super) gap_indices: Vec<usize>,
    pub(super) max_tokens: u64,
    pub(super) any_chartable_all: bool,
    pub(super) any_chartable_gaps: bool,
    pub(super) any_reasoning: bool,
    pub(super) all_local_non_caching: bool,
    /// Precomputed normalized token bar segments per loaded call (parallel to `report["calls"]`).
    pub(super) call_bars: Vec<CallBarMix>,
}

fn is_local_non_caching_transport(transport_profile: Option<&str>) -> bool {
    let Some(tp) = transport_profile else {
        return false;
    };
    let lower = tp.to_ascii_lowercase();
    lower.contains("local")
        || lower.contains("ollama")
        || lower.contains("llama")
        || lower.contains("vllm")
}

pub(super) fn is_abandoned_state(state: &str) -> bool {
    matches!(
        state,
        "abandoned_preparation"
            | "probe_canceled"
            | "canceled_response"
            | "interrupted"
            | "uncertain"
    )
}

fn call_kind_from_data(c: &CallData) -> CallKind {
    if c.mode == "pre_decision_appraisal" || c.mode == "appraisal" || c.id.starts_with("appr-") {
        CallKind::Appraisal
    } else if c.mode == "assessment"
        || c.id.starts_with("probe-")
        || c.state.starts_with("probe_")
    {
        CallKind::Comparison
    } else {
        CallKind::Decision
    }
}

fn reporting_gap_from_data(c: &CallData) -> bool {
    let evidence_gap =
        c.input_evidence != "verified_completed_input" && c.input_evidence != "pending_verification";
    let local_no_cache = is_local_non_caching_transport(c.transport_profile.as_deref());
    let usage_gap = match &c.usage {
        Some(u) => {
            u.total_tokens.is_none()
                || u.input_tokens.is_none()
                || u.output_tokens.is_none()
                || (!local_no_cache && u.cached_input_tokens.is_none())
        }
        None => true,
    };
    evidence_gap || usage_gap
}

impl ActivityStats {
    pub(super) fn from_calls(calls: &[CallData], call_count: u64) -> Self {
        let loaded_calls = calls.len() as u64;
        let mut decisions = KindStats::default();
        let mut appraisals = KindStats::default();
        let mut comparisons = KindStats::default();
        let mut init_calls = 0_u64;
        let mut abandoned_count = 0_u64;
        let mut gap_indices: Vec<usize> = Vec::new();
        let mut max_tokens = 1_u64;
        let mut any_chartable_all = false;
        let mut any_chartable_gaps = false;
        let mut any_reasoning = false;
        let mut all_local_non_caching = !calls.is_empty();
        let mut call_bars: Vec<CallBarMix> = Vec::with_capacity(calls.len());

        for (idx, c) in calls.iter().enumerate() {
            if !is_local_non_caching_transport(c.transport_profile.as_deref()) {
                all_local_non_caching = false;
            }
            let usage = c.usage.as_ref();
            let total_tok = usage.and_then(|u| u.total_tokens);
            let inp = usage.and_then(|u| u.input_tokens);
            let out = usage.and_then(|u| u.output_tokens);
            let chartable = inp.is_some() && out.is_some();

            let bar_mix = if let (Some(i), Some(o)) = (inp, out) {
                if let Some(sum) = i.checked_add(o) {
                    max_tokens = max_tokens.max(sum);
                }
                let cached = usage
                    .and_then(|u| u.cached_input_tokens)
                    .unwrap_or(0)
                    .min(i);
                let fresh = i.saturating_sub(cached);
                let reasoning = usage.and_then(|u| u.reasoning_tokens).unwrap_or(0).min(o);
                if reasoning > 0 {
                    any_reasoning = true;
                }
                let direct_output = o.saturating_sub(reasoning);
                CallBarMix {
                    chartable: true,
                    fresh,
                    cached,
                    direct_output,
                    reasoning,
                }
            } else {
                CallBarMix::default()
            };
            call_bars.push(bar_mix);

            if chartable {
                any_chartable_all = true;
            }

            if c.mode == "initialization" {
                init_calls += 1;
            }
            if c.is_abandoned {
                abandoned_count += 1;
            }
            let bucket = match call_kind_from_data(c) {
                CallKind::Decision => &mut decisions,
                CallKind::Appraisal => &mut appraisals,
                CallKind::Comparison => &mut comparisons,
            };
            bucket.count += 1;
            if let Some(tok) = total_tok {
                bucket.tokens += tok;
                bucket.reported_tokens += 1;
            }

            if reporting_gap_from_data(c) {
                gap_indices.push(idx);
                if chartable {
                    any_chartable_gaps = true;
                }
            }
        }
        let gaps = gap_indices.len();

        Self {
            call_count,
            loaded_calls,
            decisions,
            appraisals,
            comparisons,
            init_calls,
            abandoned_count,
            gaps,
            gap_indices,
            max_tokens,
            any_chartable_all,
            any_chartable_gaps,
            any_reasoning,
            all_local_non_caching,
            call_bars,
        }
    }
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(desktop_fmt::FNV1A_64_OFFSET_BASIS)
    }
    fn bytes(&mut self, data: &[u8]) {
        self.0 = desktop_fmt::fnv1a_64_mix(self.0, data);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.bytes(&[0xff]);
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.bytes(&v.to_le_bytes());
    }
}

pub(super) fn root_fingerprint(root: &Path) -> u64 {
    desktop_fmt::fnv1a_64(root.to_string_lossy().as_bytes())
}

pub(super) fn status_fingerprint(root_hash: u64, status: &Value, workspace_assessments: usize) -> u64 {
    let mut h = Fnv64::new();
    h.u64(root_hash);
    h.u64(workspace_assessments as u64);
    if let Some(inv) = status["invocations"].as_object() {
        h.u64(inv.len() as u64);
        for (k, v) in inv {
            h.str(k);
            h.i64(v.as_i64().unwrap_or(0));
        }
    }
    if let Some(ops) = status["operations"].as_object() {
        h.u64(ops.len() as u64);
        for (k, v) in ops {
            h.str(k);
            h.i64(v.as_i64().unwrap_or(0));
        }
    }
    h.u64(status["work"].as_array().map_or(0, Vec::len) as u64);
    h.u64(status["participation"].as_array().map_or(0, Vec::len) as u64);
    h.u64(status["deliveries"].as_array().map_or(0, Vec::len) as u64);
    h.u64(status["outcomes"].as_array().map_or(0, Vec::len) as u64);
    h.0
}

pub(super) fn personas_fingerprint(status: &Value) -> u64 {
    let mut h = Fnv64::new();
    if let Some(personas) = status["personas"].as_array() {
        h.u64(personas.len() as u64);
        for p in personas {
            let body = &p["body"];
            if let Some(id) = body["id"].as_str() {
                h.str(id);
                h.str(body["label"].as_str().unwrap_or(id));
                h.u64(body["epoch"].as_u64().filter(|&e| e > 0).unwrap_or(0));
            }
        }
    }
    h.0
}

pub(super) fn file_len_mtime(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(meta) => {
            let len = meta.len();
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| {
                    d.as_secs()
                        .wrapping_mul(1_000_000_000)
                        .wrapping_add(u64::from(d.subsec_nanos()))
                })
                .unwrap_or(0);
            (len, mtime)
        }
        Err(_) => (0, 0),
    }
}

pub(super) fn read_file_stamp(root: &Path) -> FileStamp {
    let (sqlite_len, sqlite_mtime) = file_len_mtime(&root.join("neural.sqlite"));
    let (wal_len, wal_mtime) = file_len_mtime(&root.join("neural.sqlite-wal"));
    FileStamp {
        sqlite_len,
        sqlite_mtime,
        wal_len,
        wal_mtime,
    }
}

#[derive(Default)]
pub(super) struct IsJsonString(pub(super) bool);

impl<'de> serde::Deserialize<'de> for IsJsonString {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = IsJsonString;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsJsonString(true))
            }
            fn visit_string<E: serde::de::Error>(self, _: String) -> Result<Self::Value, E> {
                Ok(IsJsonString(true))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsJsonString(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(IsJsonString(false))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(IsJsonString(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct CompactUsage {
    #[serde(default)]
    pub(super) input_tokens: Option<u64>,
    #[serde(default)]
    pub(super) cached_input_tokens: Option<u64>,
    #[serde(default)]
    pub(super) cache_write_input_tokens: Option<u64>,
    #[serde(default)]
    pub(super) cache_write_30m_input_tokens: Option<u64>,
    #[serde(default)]
    pub(super) cache_write_12h_input_tokens: Option<u64>,
    #[serde(default)]
    pub(super) output_tokens: Option<u64>,
    #[serde(default)]
    pub(super) reasoning_tokens: Option<u64>,
    #[serde(default)]
    pub(super) total_tokens: Option<u64>,
    #[serde(default)]
    pub(super) actual_cost_microusd: Option<u64>,
}

impl CompactUsage {
    pub(super) fn normalize_for_transport(mut self, transport_profile: Option<&str>) -> Self {
        let norm = normalize_receipt_usage(transport_profile.unwrap_or(""), &self.to_json());
        self.input_tokens = norm.input_tokens;
        self.cached_input_tokens = norm.cached_input_tokens;
        self.reasoning_tokens = norm.reasoning_tokens;
        self.total_tokens = norm.total_tokens;
        self
    }

    fn to_json(&self) -> Value {
        json!({
            "input_tokens": self.input_tokens,
            "cached_input_tokens": self.cached_input_tokens,
            "cache_write_input_tokens": self.cache_write_input_tokens,
            "cache_write_30m_input_tokens": self.cache_write_30m_input_tokens,
            "cache_write_12h_input_tokens": self.cache_write_12h_input_tokens,
            "output_tokens": self.output_tokens,
            "reasoning_tokens": self.reasoning_tokens,
            "total_tokens": self.total_tokens,
            "actual_cost_microusd": self.actual_cost_microusd,
        })
    }
}

#[derive(Default, Deserialize)]
pub(super) struct CompactAudit {
    #[serde(default)]
    pub(super) invocation_id: Option<String>,
    #[serde(default)]
    pub(super) prompt_sha256: Option<String>,
    #[serde(default)]
    pub(super) prompt_bytes: Option<u64>,
    #[serde(default)]
    pub(super) request_bytes: Option<u64>,
    #[serde(default)]
    pub(super) schema_bytes: Option<u64>,
    #[serde(default)]
    pub(super) transport_profile: Option<String>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactReceipt {
    #[serde(default)]
    pub(super) audit: Option<CompactAudit>,
    #[serde(default)]
    pub(super) invocation_id: Option<String>,
    #[serde(default)]
    pub(super) prompt_sha256: Option<String>,
    #[serde(default)]
    pub(super) request_sha256: Option<String>,
    #[serde(default)]
    pub(super) prompt_bytes: Option<u64>,
    #[serde(default)]
    pub(super) request_bytes: Option<u64>,
    #[serde(default)]
    pub(super) schema_bytes: Option<u64>,
    #[serde(default)]
    pub(super) transport_profile: Option<String>,
    #[serde(default)]
    pub(super) dispatch_observation: Option<String>,
    #[serde(default)]
    pub(super) error: Option<String>,
    #[serde(default)]
    pub(super) http_status: Option<u16>,
    #[serde(default)]
    pub(super) stream_bytes_observed: Option<u64>,
    #[serde(default)]
    pub(super) response_completed: Option<bool>,
    #[serde(default)]
    pub(super) reported_model: Option<String>,
    #[serde(default)]
    pub(super) reported_effort: Option<String>,
    #[serde(default)]
    pub(super) usage: Option<CompactUsage>,
    #[serde(default)]
    pub(super) elapsed_ms: Option<u64>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactCompletion {
    #[serde(default)]
    pub(super) invocation: Option<String>,
    #[serde(default)]
    pub(super) work: Option<String>,
    #[serde(default)]
    pub(super) actor: Option<String>,
    #[serde(default)]
    pub(super) snapshot: Option<String>,
    #[serde(default)]
    pub(super) response: Option<String>,
    #[serde(default)]
    pub(super) receipt: Option<String>,
    #[serde(default)]
    pub(super) disposition: Option<String>,
    #[serde(default)]
    pub(super) prompt_sha256: Option<String>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactMeta {
    #[serde(default)]
    pub(super) path: Option<String>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactTextEntry {
    #[serde(default)]
    pub(super) reference: Option<String>,
    #[serde(default)]
    pub(super) range: Option<[u64; 2]>,
    #[serde(default)]
    pub(super) bytes: Option<u64>,
    #[serde(default)]
    pub(super) text: IsJsonString,
    #[serde(default)]
    pub(super) metadata: Option<CompactMeta>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactCommandStreams {
    #[serde(default)]
    pub(super) stdout: Option<CompactTextEntry>,
    #[serde(default)]
    pub(super) stderr: Option<CompactTextEntry>,
}

#[derive(Default, Deserialize)]
pub(super) struct CompactToolObj {
    #[serde(default)]
    pub(super) reference: Option<String>,
    #[serde(default)]
    pub(super) range: Option<[u64; 2]>,
    #[serde(default)]
    pub(super) bytes: Option<u64>,
    #[serde(default)]
    pub(super) text: IsJsonString,
    #[serde(default)]
    pub(super) metadata: Option<CompactMeta>,
    #[serde(default)]
    pub(super) scanned_text_bytes: Option<u64>,
    #[serde(default)]
    pub(super) scanned_revisions: Option<u64>,
    #[serde(default)]
    pub(super) supplied_excerpts: Vec<CompactTextEntry>,
    #[serde(default)]
    pub(super) result: Option<CompactCommandStreams>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum CompactContextResource {
    Full(String),
    Excerpt {
        reference: String,
        start: u64,
        end: u64,
    },
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
pub(super) struct CompactOpenedFile {
    pub(super) path: String,
    pub(super) reference: String,
    pub(super) bytes: u64,
    pub(super) start: u64,
    pub(super) end: u64,
}

#[derive(Clone)]
pub(super) struct ResolvedTextAsset {
    pub(super) path: Option<String>,
    pub(super) bytes: u64,
}

pub(super) struct CallData {
    pub(super) id: String,
    pub(super) actor: String,
    pub(super) state: String,
    pub(super) mode: &'static str,
    pub(super) snapshot_digest: String,
    pub(super) response_digest: Option<String>,
    pub(super) receipt_digest: Option<String>,
    pub(super) created: i64,
    pub(super) updated: i64,
    pub(super) transport_profile: Option<String>,
    pub(super) reported_model: Option<String>,
    pub(super) reported_effort: Option<String>,
    pub(super) usage: Option<CompactUsage>,
    pub(super) prompt_bytes: Option<u64>,
    pub(super) request_bytes: Option<u64>,
    pub(super) schema_bytes: Option<u64>,
    pub(super) elapsed_ms: Option<u64>,
    pub(super) prompt_sha256: Option<String>,
    pub(super) response_completed: bool,
    pub(super) is_failed_connect: bool,
    pub(super) is_abandoned: bool,
    pub(super) http_status: Option<u16>,
    pub(super) is_colab_disconnect: bool,
    pub(super) receipt_problem: Option<String>,
    pub(super) input_evidence: &'static str,
    pub(super) images: Vec<Value>,
}

impl CallData {
    pub(super) fn mark_receipt_problem(&mut self, reason: impl Into<String>) {
        self.receipt_problem = Some(reason.into());
        self.transport_profile = None;
        self.reported_model = None;
        self.reported_effort = None;
        self.usage = None;
        self.prompt_bytes = None;
        self.request_bytes = None;
        self.schema_bytes = None;
        self.elapsed_ms = None;
        self.response_completed = false;
        self.input_evidence = "receipt_unavailable";
    }

    pub(super) fn to_json(&self) -> Value {
        let receipt = self
            .receipt_digest
            .as_ref()
            .filter(|_| self.receipt_problem.is_none())
            .map(|d| format!("object:{d}"));
        let usage = self
            .usage
            .as_ref()
            .map(CompactUsage::to_json)
            .unwrap_or(Value::Null);
        let mut row = json!({
            "id": self.id,
            "actor": self.actor,
            "state": self.state,
            "mode": self.mode,
            "snapshot": format!("object:{}", self.snapshot_digest),
            "receipt": receipt,
            "created": self.created,
            "updated": self.updated,
            "transport_profile": self.transport_profile,
            "reported_model": self.reported_model,
            "reported_effort": self.reported_effort,
            "usage": usage,
            "prompt_bytes": self.prompt_bytes,
            "request_bytes": self.request_bytes,
            "elapsed_ms": self.elapsed_ms,
            "is_abandoned": self.is_abandoned,
            "http_status": self.http_status,
            "is_colab_disconnect": self.is_colab_disconnect,
            "input_evidence": self.input_evidence,
            "sources": [],
            "images": self.images,
        });
        if let Some(reason) = &self.receipt_problem {
            row["receipt_problem"] = json!(reason);
        }
        row
    }
}

fn value_or(v: &Value, fallback: &str) -> String {
    v.as_u64()
        .map(number)
        .unwrap_or_else(|| fallback.to_owned())
}

pub(super) fn value(v: &Value) -> String {
    value_or(v, "Unreported")
}

pub(super) fn counted_value(v: &Value, singular: &str, plural: &str) -> String {
    v.as_u64()
        .map(|n| counted(n, singular, plural))
        .unwrap_or_else(|| format!("Unreported {plural}"))
}

pub(super) fn reasoning_note(v: &Value) -> Option<String> {
    v.as_u64()
        .filter(|&n| n > 0)
        .map(|n| format!("incl. {} reasoning", number(n)))
}

pub(super) fn connection(call: &Value) -> &str {
    let profile = call["transport_profile"].as_str().unwrap_or("Connection unreported");
    crate::desktop::providers::transport_label(profile).unwrap_or(profile)
}

pub(super) fn build_persona_index(status: &Value) -> PersonaIndex {
    let Some(personas) = status["personas"].as_array() else {
        return HashMap::new();
    };
    let mut map = HashMap::with_capacity(personas.len());
    for p in personas {
        let body = &p["body"];
        if let Some(id) = body["id"].as_str() {
            let label = body["label"].as_str().unwrap_or(id);
            map.entry(id.to_owned()).or_insert_with(|| label.to_owned());
        }
    }
    map
}

pub(super) fn persona_name<'a>(personas: &'a PersonaIndex, actor: &'a str) -> &'a str {
    personas.get(actor).map_or(actor, String::as_str)
}

pub(super) fn human_bytes(bytes: u64) -> String {
    desktop_fmt::format_bytes(bytes)
}

fn call_kind(call: &Value) -> CallKind {
    let mode = s(call, "mode");
    let id = s(call, "id");
    if mode == "pre_decision_appraisal" || mode == "appraisal" || id.starts_with("appr-") {
        CallKind::Appraisal
    } else if mode == "assessment"
        || id.starts_with("probe-")
        || s(call, "state").starts_with("probe_")
    {
        CallKind::Comparison
    } else {
        CallKind::Decision
    }
}

pub(super) fn call_mode_label(call: &Value) -> String {
    let mode = s(call, "mode");
    if !mode.is_empty() {
        return title(mode);
    }
    match call_kind(call) {
        CallKind::Appraisal => "Pre-decision appraisal".into(),
        CallKind::Comparison => "Behavioral comparison".into(),
        CallKind::Decision => "Ordinary decision".into(),
    }
}
