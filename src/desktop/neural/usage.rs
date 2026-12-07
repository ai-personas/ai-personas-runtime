use super::*;
use ai_personas::neural::accounting::normalize_receipt_usage;
use rusqlite::{types::ValueRef, Connection, OptionalExtension, Row};
use serde_json::json;
use std::{
    collections::HashMap,
    fs, io,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError},
        Mutex, OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_CACHED_REPORTS: usize = 16;
const DEFAULT_VISIBLE_CALLS: usize = 80;
const CALL_PAGE_STEP: usize = 100;
const CALL_PAGE_BIG_STEP: usize = 500;
const PHASE1_CALL_LIMIT: usize = 250;
const STAMP_RECHECK_INTERVAL: Duration = Duration::from_millis(500);
const MAX_UNRANGED_READ_BYTES: u64 = 32_768;
const MAX_MODE_PROBES_PER_ACTOR: usize = 16;

enum UsageProgress {
    Phase1(Arc<Value>, Option<Arc<ActivityStats>>),
    Complete(Arc<Value>, Option<Arc<ActivityStats>>),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CacheStamp {
    status_hash: u64,
    sqlite_len: u64,
    sqlite_mtime: u64,
    wal_len: u64,
    wal_mtime: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    storage: bool,
    scope: String,
    stamp: CacheStamp,
}

struct CachedReport {
    report: Arc<Value>,
    stats: Option<Arc<ActivityStats>>,
    last_used: u64,
}

#[derive(Default)]
struct CallFilterCache {
    report_ptr: usize,
    gaps_only: bool,
    query_lower: String,
    indices: Vec<usize>,
}

struct SparklineSummary {
    bins: Vec<f32>,
    count: usize,
    first: f32,
    recent_avg: f32,
    peak: f32,
}

impl SparklineSummary {
    fn from_samples(samples: &[f32]) -> Option<Self> {
        if samples.len() < 2 {
            return None;
        }
        let bins_n = samples.len().min(42);
        let mut bins = Vec::with_capacity(bins_n);
        for b in 0..bins_n {
            let lo = (b * samples.len()) / bins_n;
            let hi = (((b + 1) * samples.len()) / bins_n)
                .max(lo + 1)
                .min(samples.len());
            let sum: f32 = samples[lo..hi].iter().copied().sum();
            bins.push((sum / ((hi - lo) as f32)).clamp(0.0_f32, 1.0_f32));
        }
        let tail_len = (samples.len() / 5).clamp(1, 50);
        let recent_avg: f32 =
            samples[samples.len() - tail_len..].iter().copied().sum::<f32>() / (tail_len as f32);
        let peak = samples
            .iter()
            .copied()
            .fold(0.0_f32, f32::max)
            .clamp(0.0_f32, 1.0_f32);
        let first = samples[0].clamp(0.0_f32, 1.0_f32);
        Some(Self {
            bins,
            count: samples.len(),
            first,
            recent_avg,
            peak,
        })
    }
}

struct ActivityStats {
    call_count: u64,
    loaded_calls: u64,
    by_actor: BTreeMap<String, ActorStats>,
    max_actor_tokens: u64,
    max_actor_calls: f32,
    any_actor_cache_reported: bool,
    overall_cache: CacheStats,
    decisions: KindStats,
    appraisals: KindStats,
    comparisons: KindStats,
    init_calls: u64,
    sparkline: Option<SparklineSummary>,
    gaps: usize,
    gap_indices: Vec<usize>,
    max_tokens: u64,
    any_chartable_all: bool,
    any_chartable_gaps: bool,
    all_local_non_caching: bool,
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
    fn from_calls(calls: &[CallData], call_count: u64, totals: &Value) -> Self {
        let loaded_calls = calls.len() as u64;
        let mut by_actor: BTreeMap<String, ActorStats> = BTreeMap::new();
        let mut overall_cache = CacheStats::default();
        let mut decisions = KindStats::default();
        let mut appraisals = KindStats::default();
        let mut comparisons = KindStats::default();
        let mut init_calls = 0_u64;
        let mut cache_samples: Vec<f32> = Vec::with_capacity(calls.len());
        let mut gap_indices: Vec<usize> = Vec::new();
        let mut max_tokens = 1_u64;
        let mut any_chartable_all = false;
        let mut any_chartable_gaps = false;
        let mut all_local_non_caching = !calls.is_empty();

        for (idx, c) in calls.iter().enumerate() {
            if !is_local_non_caching_transport(c.transport_profile.as_deref()) {
                all_local_non_caching = false;
            }
            let entry = if let Some(existing) = by_actor.get_mut(c.actor.as_str()) {
                existing
            } else {
                by_actor.entry(c.actor.clone()).or_default()
            };
            entry.calls += 1;
            let usage = c.usage.as_ref();
            let total_tok = usage.and_then(|u| u.total_tokens);
            if let Some(tok) = total_tok {
                entry.total_tokens += tok;
                entry.reported_tokens += 1;
            }
            let out = usage.and_then(|u| u.output_tokens);
            entry.output_tokens += out.unwrap_or(0);
            entry.cache.observe_compact(usage);
            overall_cache.observe_compact(usage);

            let inp = usage.and_then(|u| u.input_tokens);
            let chartable = inp.is_some() && out.is_some();
            if let (Some(i), Some(o)) = (inp, out) {
                if let Some(sum) = i.checked_add(o) {
                    max_tokens = max_tokens.max(sum);
                }
            }
            if chartable {
                any_chartable_all = true;
            }

            if let (Some(i), Some(cac)) = (
                inp.filter(|&n| n > 0),
                usage.and_then(|u| u.cached_input_tokens),
            ) {
                cache_samples
                    .push((cac.min(i) as f64 / i as f64).clamp(0.0_f64, 1.0_f64) as f32);
            }

            if c.mode == "initialization" {
                init_calls += 1;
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
        if overall_cache.reported_calls == 0 {
            let fallback_calls = if loaded_calls > 0 {
                loaded_calls
            } else {
                call_count
            };
            overall_cache = CacheStats::from_totals(totals, fallback_calls);
        }
        let max_actor_tokens = by_actor
            .values()
            .map(|v| v.total_tokens)
            .max()
            .unwrap_or(0);
        let max_actor_calls = by_actor
            .values()
            .map(|v| v.calls)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let any_actor_cache_reported = by_actor.values().any(|v| v.cache.ratio().is_some());
        let gaps = gap_indices.len();
        let sparkline = SparklineSummary::from_samples(&cache_samples);

        Self {
            call_count,
            loaded_calls,
            by_actor,
            max_actor_tokens,
            max_actor_calls,
            any_actor_cache_reported,
            overall_cache,
            decisions,
            appraisals,
            comparisons,
            init_calls,
            sparkline,
            gaps,
            gap_indices,
            max_tokens,
            any_chartable_all,
            any_chartable_gaps,
            all_local_non_caching,
        }
    }
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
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

fn root_fingerprint(root: &Path) -> u64 {
    let mut h = Fnv64::new();
    h.str(&root.to_string_lossy());
    h.0
}

fn status_fingerprint(root_hash: u64, status: &Value, workspace_assessments: usize) -> u64 {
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

fn file_len_mtime(path: &Path) -> (u64, u64) {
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

fn tune_read_connection(db: &Connection) {
    // data::open starts a deferred read transaction; end it so PRAGMAs like
    // temp_store and mmap_size apply cleanly, then re-pin a snapshot.
    let _ = db.execute_batch("COMMIT");
    for pragma in [
        "PRAGMA query_only = ON;",
        "PRAGMA temp_store = MEMORY;",
        "PRAGMA mmap_size = 2147418112;",
        "PRAGMA cache_size = -16384;",
    ] {
        let _ = db.execute_batch(pragma);
    }
    let _ = db.execute_batch("BEGIN DEFERRED");
}

fn text_col<'a>(row: &'a Row<'_>, idx: usize) -> Option<&'a str> {
    match row.get_ref_unwrap(idx) {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok(),
        _ => None,
    }
}

fn blob_col<'a>(row: &'a Row<'_>, idx: usize) -> Option<&'a [u8]> {
    match row.get_ref_unwrap(idx) {
        ValueRef::Blob(bytes) | ValueRef::Text(bytes) => Some(bytes),
        _ => None,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// --- Fast 2-Phase Workspace Storage Loader ---

fn measured_file(path: &Path) -> Value {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => json!({"path": path, "state": "present", "bytes": meta.len()}),
        Ok(_) => json!({"path": path, "state": "not_regular_file", "bytes": null}),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            json!({"path": path, "state": "absent", "bytes": 0})
        }
        Err(e) => {
            json!({"path": path, "state": "unavailable", "bytes": null, "reason": e.to_string()})
        }
    }
}

fn staging_files(path: &Path, found: &mut Vec<Value>) {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) => {
            found.push(json!({
                "path": path,
                "state": "unavailable",
                "bytes": null,
                "reason": e.to_string()
            }));
            return;
        }
    };
    for entry in entries {
        match entry {
            Ok(entry) => match entry.file_type() {
                Ok(t) if t.is_dir() => staging_files(&entry.path(), found),
                Ok(t) if t.is_file() => found.push(measured_file(&entry.path())),
                Ok(_) => found.push(json!({
                    "path": entry.path(),
                    "state": "other_file_type",
                    "bytes": null
                })),
                Err(e) => found.push(json!({
                    "path": entry.path(),
                    "state": "unavailable",
                    "bytes": null,
                    "reason": e.to_string()
                })),
            },
            Err(e) => found.push(json!({
                "path": path,
                "state": "unavailable",
                "bytes": null,
                "reason": e.to_string()
            })),
        }
    }
}

fn collect_workspace_files(root: &Path) -> Result<(Vec<Value>, u64, usize), String> {
    let mut files: Vec<Value> = [
        "neural.sqlite",
        "neural.sqlite-wal",
        "neural.sqlite-shm",
        "neural.sqlite-journal",
        "runner.lock",
        ".runner-session.json",
        ".runner-workers.json",
    ]
    .iter()
    .map(|name| measured_file(&root.join(name)))
    .collect();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if name
            .strip_prefix(".stream-")
            .is_some_and(|suffix| suffix.len() == 64 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            files.push(measured_file(&entry.path()));
        }
        if (name.starts_with(".personas-init-") || name.starts_with(".personas-restore-"))
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            staging_files(&entry.path(), &mut files);
        }
    }
    let known_bytes: u64 = files.iter().filter_map(|f| f["bytes"].as_u64()).sum();
    let unknown_files = files.iter().filter(|f| f["bytes"].is_null()).count();
    Ok((files, known_bytes, unknown_files))
}

fn query_private_provider_output(db: &Connection) -> Result<Value, String> {
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='provider_outputs')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let (receipts, payload_bytes): (i64, i64) = if exists {
        db.query_row(
            "SELECT count(*), coalesce(sum(length(bytes)), 0) FROM provider_outputs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?
    } else {
        (0, 0)
    };
    Ok(json!({
        "receipts": receipts,
        "payload_bytes": payload_bytes
    }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StorageBreakdownStamp {
    data_version: i64,
    page_count: i64,
    free_pages: i64,
    sqlite_len: u64,
    sqlite_mtime: u64,
    wal_len: u64,
    wal_mtime: u64,
}

#[derive(Clone)]
struct CachedStorageBreakdown {
    stamp: StorageBreakdownStamp,
    distinct_object_payload: Value,
    overlapping_payload_roles: Value,
}

static STORAGE_BREAKDOWN_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedStorageBreakdown>>> =
    OnceLock::new();

fn query_storage_role_sql(db: &Connection, sql: &str) -> Result<(u64, u64), String> {
    let (objs, bytes): (i64, i64) = db
        .query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?;
    Ok((objs.max(0) as u64, bytes.max(0) as u64))
}

fn load_storage_2phase(
    db: &Connection,
    root: &Path,
    sender: &Sender<UsageProgress>,
    ctx: &egui::Context,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    // Phase 1 (< 10 ms): disk file stats + private_provider_output + SQLite header pragmas
    let (files, known_bytes, unknown_files) = collect_workspace_files(root)?;
    let private_output = query_private_provider_output(db)?;
    let page_size: i64 = db.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap_or(0);
    let page_count: i64 = db.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap_or(0);
    let free_pages: i64 = db
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .unwrap_or(0);
    let data_version: i64 = db
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .unwrap_or(0);
    let (sqlite_len, sqlite_mtime) = file_len_mtime(&root.join("neural.sqlite"));
    let (wal_len, wal_mtime) = file_len_mtime(&root.join("neural.sqlite-wal"));
    let breakdown_stamp = StorageBreakdownStamp {
        data_version,
        page_count,
        free_pages,
        sqlite_len,
        sqlite_mtime,
        wal_len,
        wal_mtime,
    };
    let observed_at = now_unix_secs();

    let mut report = json!({
        "observed_at_unix": observed_at,
        "workspace": root,
        "database_files_and_observed_staging": files,
        "known_workspace_file_bytes": known_bytes,
        "workspace_files_with_unknown_size": unknown_files,
        "sqlite_page_size": page_size,
        "sqlite_pages": page_count,
        "sqlite_free_pages": free_pages,
        "sqlite_object_page_bytes": Value::Null,
        "distinct_object_payload": Value::Null,
        "private_provider_output": private_output,
        "overlapping_payload_roles": Value::Null,
        "selected_external_files": [],
        "unmeasured": [
            "unlisted backups, exports and other copies",
            "previous peak temporary storage",
            "external working directory and caches",
            "provider-side storage"
        ]
    });

    // Fast path: reuse SQLite-aggregated storage breakdown when `data_version` & file stamps match.
    let cache = STORAGE_BREAKDOWN_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(root).filter(|c| c.stamp == breakdown_stamp) {
            report["distinct_object_payload"] = hit.distinct_object_payload.clone();
            report["overlapping_payload_roles"] = hit.overlapping_payload_roles.clone();
            if !cancel.load(Ordering::Acquire)
                && sender
                    .send(UsageProgress::Complete(Arc::new(report), None))
                    .is_ok()
            {
                ctx.request_repaint();
            }
            return Ok(());
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    if sender
        .send(UsageProgress::Phase1(Arc::new(report.clone()), None))
        .is_err()
    {
        return Ok(());
    }
    ctx.request_repaint();

    // Phase 2: Aggregate distinct objects & 7 role payload totals natively inside SQLite
    // (zero Rust HashMap<String, u8> allocations across large object tables).
    let (all_objects, all_bytes) =
        query_storage_role_sql(db, "SELECT COUNT(*), COALESCE(SUM(length(bytes)), 0) FROM objects")?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }

    const ROLE_QUERIES: [(&str, &str); 7] = [
        (
            "head_asset_content",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o2.digest, length(o2.bytes) AS len \
                FROM heads h \
                JOIN objects meta ON meta.digest = h.digest \
                JOIN objects o2 ON o2.digest = CASE WHEN json_valid(CAST(meta.bytes AS TEXT)) \
                    THEN json_extract(CAST(meta.bytes AS TEXT), '$.blob') END \
                WHERE h.kind = 'asset' \
             )",
        ),
        (
            "all_retained_asset_content",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o2.digest, length(o2.bytes) AS len \
                FROM versions v \
                JOIN objects meta ON meta.digest = v.digest \
                JOIN objects o2 ON o2.digest = CASE WHEN json_valid(CAST(meta.bytes AS TEXT)) \
                    THEN json_extract(CAST(meta.bytes AS TEXT), '$.blob') END \
                WHERE v.kind = 'asset' \
             )",
        ),
        (
            "asset_revision_metadata",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o.digest, length(o.bytes) AS len \
                FROM versions v \
                JOIN objects o ON o.digest = v.digest \
                WHERE v.kind = 'asset' \
             )",
        ),
        (
            "request_snapshots",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o.digest, length(o.bytes) AS len \
                FROM invocations i \
                JOIN objects o ON o.digest = i.snapshot \
             )",
        ),
        (
            "provider_responses",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o.digest, length(o.bytes) AS len \
                FROM invocations i \
                JOIN objects o ON o.digest = i.response \
                WHERE i.response IS NOT NULL \
             )",
        ),
        (
            "provider_receipts",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o.digest, length(o.bytes) AS len \
                FROM invocations i \
                JOIN objects o ON o.digest = i.receipt \
                WHERE i.receipt IS NOT NULL \
             )",
        ),
        (
            "event_records",
            "SELECT COUNT(*), COALESCE(SUM(len), 0) FROM ( \
                SELECT DISTINCT o.digest, length(o.bytes) AS len \
                FROM events e \
                JOIN objects o ON o.digest = e.digest \
                WHERE e.digest IS NOT NULL \
             )",
        ),
    ];

    let mut roles = serde_json::Map::new();
    for (name, sql) in ROLE_QUERIES {
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let (objs, bytes) = query_storage_role_sql(db, sql)?;
        roles.insert(
            name.to_owned(),
            json!({
                "distinct_objects": objs,
                "payload_bytes": bytes
            }),
        );
    }

    let distinct_payload = json!({
        "distinct_objects": all_objects,
        "payload_bytes": all_bytes
    });
    let roles_val = Value::Object(roles);

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 16 && !guard.contains_key(root) {
            guard.clear();
        }
        guard.insert(
            root.to_path_buf(),
            CachedStorageBreakdown {
                stamp: breakdown_stamp,
                distinct_object_payload: distinct_payload.clone(),
                overlapping_payload_roles: roles_val.clone(),
            },
        );
    }

    report["distinct_object_payload"] = distinct_payload;
    report["overlapping_payload_roles"] = roles_val;

    if !cancel.load(Ordering::Acquire)
        && sender
            .send(UsageProgress::Complete(Arc::new(report), None))
            .is_ok()
    {
        ctx.request_repaint();
    }
    Ok(())
}

// --- Fast 2-Phase Selected Activity Loader ---

#[derive(Default)]
struct Measure {
    sum: u64,
    reported: usize,
    missing: usize,
}

impl Measure {
    fn observe(&mut self, amount: Option<u64>) {
        if let Some(n) = amount {
            self.sum = self.sum.saturating_add(n);
            self.reported += 1;
        } else {
            self.missing += 1;
        }
    }

    fn report(&self) -> Value {
        json!({
            "sum": (self.reported > 0).then_some(self.sum),
            "reported": self.reported,
            "missing": self.missing,
            "complete": self.reported > 0 && self.missing == 0
        })
    }
}

#[derive(Default)]
struct Coverage {
    path: Option<String>,
    supplied: u64,
    appearances: usize,
    whole: usize,
    ranges: Vec<(u64, u64)>,
}

impl Coverage {
    fn add_many(&mut self, start: u64, end: u64, whole: bool, count: usize) {
        if count == 0 || end < start {
            return;
        }
        let span = end - start;
        self.supplied = self.supplied.saturating_add(span.saturating_mul(count as u64));
        self.appearances = self.appearances.saturating_add(count);
        if whole {
            self.whole = self.whole.saturating_add(count);
        }
        self.ranges.push((start, end));
    }

    fn report(mut self, reference: String) -> Value {
        self.ranges.sort_unstable();
        self.ranges.dedup();
        let mut unique_bytes = 0_u64;
        let mut covered_to = 0_u64;
        for &(start, end) in &self.ranges {
            unique_bytes = unique_bytes.saturating_add(end.saturating_sub(start.max(covered_to)));
            covered_to = covered_to.max(end);
        }
        json!({
            "reference": reference,
            "path": self.path,
            "appearances": self.appearances,
            "whole": self.whole,
            "distinct_ranges": self.ranges.len(),
            "text_bytes_with_repeats": self.supplied,
            "unique_covered_bytes": unique_bytes
        })
    }
}

#[derive(Default)]
struct IsJsonString(bool);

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
struct CompactUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    cached_input_tokens: Option<u64>,
    #[serde(default)]
    cache_write_input_tokens: Option<u64>,
    #[serde(default)]
    cache_write_30m_input_tokens: Option<u64>,
    #[serde(default)]
    cache_write_12h_input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
    #[serde(default)]
    reasoning_tokens: Option<u64>,
    #[serde(default)]
    total_tokens: Option<u64>,
    #[serde(default)]
    actual_cost_microusd: Option<u64>,
}

impl CompactUsage {
    fn normalize_for_transport(mut self, transport_profile: Option<&str>) -> Self {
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
struct CompactAudit {
    #[serde(default)]
    invocation_id: Option<String>,
    #[serde(default)]
    prompt_sha256: Option<String>,
    #[serde(default)]
    prompt_bytes: Option<u64>,
    #[serde(default)]
    request_bytes: Option<u64>,
    #[serde(default)]
    schema_bytes: Option<u64>,
    #[serde(default)]
    transport_profile: Option<String>,
}

#[derive(Default, Deserialize)]
struct CompactReceipt {
    #[serde(default)]
    audit: Option<CompactAudit>,
    #[serde(default)]
    invocation_id: Option<String>,
    #[serde(default)]
    prompt_sha256: Option<String>,
    #[serde(default)]
    request_sha256: Option<String>,
    #[serde(default)]
    prompt_bytes: Option<u64>,
    #[serde(default)]
    request_bytes: Option<u64>,
    #[serde(default)]
    schema_bytes: Option<u64>,
    #[serde(default)]
    transport_profile: Option<String>,
    #[serde(default)]
    dispatch_observation: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    http_status: Option<u16>,
    #[serde(default)]
    stream_bytes_observed: Option<u64>,
    #[serde(default)]
    response_completed: Option<bool>,
    #[serde(default)]
    reported_model: Option<String>,
    #[serde(default)]
    reported_effort: Option<String>,
    #[serde(default)]
    usage: Option<CompactUsage>,
    #[serde(default)]
    elapsed_ms: Option<u64>,
    #[serde(default)]
    #[allow(dead_code)]
    private_output_items: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    #[allow(dead_code)]
    stream_progress: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    #[allow(dead_code)]
    web_search: Option<serde::de::IgnoredAny>,
}

#[derive(Default, Deserialize)]
struct CompactCompletion {
    #[serde(default)]
    invocation: Option<String>,
    #[serde(default)]
    work: Option<String>,
    #[serde(default)]
    actor: Option<String>,
    #[serde(default)]
    snapshot: Option<String>,
    #[serde(default)]
    response: Option<String>,
    #[serde(default)]
    receipt: Option<String>,
    #[serde(default)]
    disposition: Option<String>,
    #[serde(default)]
    prompt_sha256: Option<String>,
}

#[derive(Default, Deserialize)]
struct CompactMeta {
    #[serde(default)]
    path: Option<String>,
}

#[derive(Default, Deserialize)]
struct CompactTextEntry {
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    range: Option<[u64; 2]>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    text: IsJsonString,
    #[serde(default)]
    metadata: Option<CompactMeta>,
}

#[derive(Default, Deserialize)]
struct CompactCommandStreams {
    #[serde(default)]
    stdout: Option<CompactTextEntry>,
    #[serde(default)]
    stderr: Option<CompactTextEntry>,
}

#[derive(Default, Deserialize)]
struct CompactToolObj {
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    range: Option<[u64; 2]>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    text: IsJsonString,
    #[serde(default)]
    metadata: Option<CompactMeta>,
    #[serde(default)]
    scanned_text_bytes: Option<u64>,
    #[serde(default)]
    scanned_revisions: Option<u64>,
    #[serde(default)]
    supplied_excerpts: Vec<CompactTextEntry>,
    #[serde(default)]
    result: Option<CompactCommandStreams>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CompactContextResource {
    Full(String),
    Excerpt {
        reference: String,
        start: u64,
        end: u64,
    },
    #[allow(dead_code)]
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct CompactOpenedFile {
    path: String,
    reference: String,
    bytes: u64,
    start: u64,
    end: u64,
}

#[derive(Clone)]
struct ResolvedTextAsset {
    path: Option<String>,
    bytes: u64,
}

struct CallData {
    id: String,
    actor: String,
    state: String,
    mode: &'static str,
    snapshot_digest: String,
    response_digest: Option<String>,
    receipt_digest: Option<String>,
    created: i64,
    updated: i64,
    transport_profile: Option<String>,
    reported_model: Option<String>,
    reported_effort: Option<String>,
    usage: Option<CompactUsage>,
    prompt_bytes: Option<u64>,
    request_bytes: Option<u64>,
    schema_bytes: Option<u64>,
    elapsed_ms: Option<u64>,
    prompt_sha256: Option<String>,
    response_completed: bool,
    is_failed_connect: bool,
    receipt_problem: Option<String>,
    input_evidence: &'static str,
    images: Vec<Value>,
}

impl CallData {
    fn mark_receipt_problem(&mut self, reason: impl Into<String>) {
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

    fn to_json(&self) -> Value {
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

fn initial_call_mode(id: &str, state: &str) -> &'static str {
    if id.starts_with("appr-") {
        "pre_decision_appraisal"
    } else if id.starts_with("probe-") || state.starts_with("probe_") {
        "assessment"
    } else {
        "decision"
    }
}

fn expected_disposition(state: &str) -> Option<&str> {
    match state {
        "accepted" | "rejected" | "responded" | "interrupted" => Some("responded"),
        "probe_invalid" => Some("probe_complete"),
        "probe_complete" | "probe_canceled" | "canceled_response" | "unverified_response" => {
            Some(state)
        }
        _ => None,
    }
}

fn build_totals(calls: &[CallData]) -> serde_json::Map<String, Value> {
    let mut prompt_bytes = Measure::default();
    let mut request_bytes = Measure::default();
    let mut response_schema_bytes = Measure::default();
    let mut elapsed_ms = Measure::default();
    let mut input_tokens = Measure::default();
    let mut cached_input_tokens = Measure::default();
    let mut cache_write_input_tokens = Measure::default();
    let mut cache_write_30m_input_tokens = Measure::default();
    let mut cache_write_12h_input_tokens = Measure::default();
    let mut output_tokens = Measure::default();
    let mut reasoning_tokens = Measure::default();
    let mut total_tokens = Measure::default();
    let mut actual_cost_microusd = Measure::default();

    for c in calls {
        if !c.is_failed_connect {
            prompt_bytes.observe(c.prompt_bytes);
            request_bytes.observe(c.request_bytes);
            response_schema_bytes.observe(c.schema_bytes);
        }
        elapsed_ms.observe(c.elapsed_ms);
        if let Some(u) = &c.usage {
            input_tokens.observe(u.input_tokens);
            cached_input_tokens.observe(u.cached_input_tokens);
            cache_write_input_tokens.observe(u.cache_write_input_tokens);
            cache_write_30m_input_tokens.observe(u.cache_write_30m_input_tokens);
            cache_write_12h_input_tokens.observe(u.cache_write_12h_input_tokens);
            output_tokens.observe(u.output_tokens);
            reasoning_tokens.observe(u.reasoning_tokens);
            total_tokens.observe(u.total_tokens);
            actual_cost_microusd.observe(u.actual_cost_microusd);
        } else {
            input_tokens.observe(None);
            cached_input_tokens.observe(None);
            cache_write_input_tokens.observe(None);
            cache_write_30m_input_tokens.observe(None);
            cache_write_12h_input_tokens.observe(None);
            output_tokens.observe(None);
            reasoning_tokens.observe(None);
            total_tokens.observe(None);
            actual_cost_microusd.observe(None);
        }
    }

    let mut totals = serde_json::Map::with_capacity(13);
    totals.insert("prompt_bytes".to_owned(), prompt_bytes.report());
    totals.insert("request_bytes".to_owned(), request_bytes.report());
    totals.insert(
        "response_schema_bytes".to_owned(),
        response_schema_bytes.report(),
    );
    totals.insert("elapsed_ms".to_owned(), elapsed_ms.report());
    totals.insert("input_tokens".to_owned(), input_tokens.report());
    totals.insert(
        "cached_input_tokens".to_owned(),
        cached_input_tokens.report(),
    );
    totals.insert(
        "cache_write_input_tokens".to_owned(),
        cache_write_input_tokens.report(),
    );
    totals.insert(
        "cache_write_30m_input_tokens".to_owned(),
        cache_write_30m_input_tokens.report(),
    );
    totals.insert(
        "cache_write_12h_input_tokens".to_owned(),
        cache_write_12h_input_tokens.report(),
    );
    totals.insert("output_tokens".to_owned(), output_tokens.report());
    totals.insert("reasoning_tokens".to_owned(), reasoning_tokens.report());
    totals.insert("total_tokens".to_owned(), total_tokens.report());
    totals.insert(
        "actual_cost_microusd".to_owned(),
        actual_cost_microusd.report(),
    );
    totals
}

fn build_reasoning_receipts(calls: &[CallData], include_pending: bool) -> Vec<Value> {
    let mut groups: BTreeMap<
        (&str, Option<&str>, Option<&str>, Option<&str>),
        (usize, &CallData),
    > = BTreeMap::new();
    for call in calls.iter().filter(|c| {
        c.state == "accepted"
            && c.receipt_problem.is_none()
            && (c.input_evidence == "verified_completed_input"
                || (include_pending && c.input_evidence == "pending_verification"))
    }) {
        let key = (
            call.actor.as_str(),
            call.transport_profile.as_deref(),
            call.reported_model.as_deref(),
            call.reported_effort.as_deref(),
        );
        let entry = groups.entry(key).or_insert((0, call));
        entry.0 += 1;
        entry.1 = call;
    }
    groups
        .into_iter()
        .map(|((actor, transport, model, effort), (count, last))| {
            let last_receipt = last
                .receipt_digest
                .as_ref()
                .filter(|_| last.receipt_problem.is_none())
                .map(|d| format!("object:{d}"));
            json!({
                "actor": actor,
                "transport_profile": transport,
                "reported_model": model,
                "reported_effort": effort,
                "calls": count,
                "last_invocation": last.id,
                "last_receipt": last_receipt,
            })
        })
        .collect()
}

fn is_binary_magic(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(&[0xff, 0xd8, 0xff])
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
        || head.starts_with(b"PK\x03\x04")
        || head.starts_with(b"PK\x05\x06")
        || head.starts_with(b"%PDF-")
        || head.contains(&0)
}

fn resolve_text_asset(
    db: &Connection,
    reference: &str,
    cache: &mut HashMap<String, Option<ResolvedTextAsset>>,
) -> Option<ResolvedTextAsset> {
    if let Some(cached) = cache.get(reference) {
        return cached.clone();
    }
    let resolved = (|| -> Option<ResolvedTextAsset> {
        let (blob, path) = if let Some(digest) = reference.strip_prefix("object:") {
            (digest.to_owned(), None)
        } else if let Some(rest) = reference.strip_prefix("asset:") {
            let (id, rev_str) = rest.rsplit_once('@')?;
            let rev: i64 = rev_str.parse().ok()?;
            let row: Option<(Option<String>, Option<String>)> = db
                .query_row(
                    "SELECT CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                     THEN json_extract(CAST(o.bytes AS TEXT), '$.blob') END, \
                     CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                     THEN json_extract(CAST(o.bytes AS TEXT), '$.path') END \
                     FROM versions v JOIN objects o ON o.digest = v.digest \
                     WHERE v.kind = 'asset' AND v.id = ?1 AND v.revision = ?2",
                    rusqlite::params![id, rev],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .ok()
                .flatten();
            let (blob_opt, path_opt) = row?;
            (blob_opt?, path_opt)
        } else {
            return None;
        };
        let meta: Option<(String, i64, Vec<u8>)> = db
            .query_row(
                "SELECT media, length(bytes), substr(bytes, 1, 16) FROM objects WHERE digest = ?1",
                [&blob],
                |r| {
                    let media: String = r.get(0)?;
                    let len: i64 = r.get(1)?;
                    let head = blob_col(r, 2).map(|b| b.to_vec()).unwrap_or_default();
                    Ok((media, len, head))
                },
            )
            .optional()
            .ok()
            .flatten();
        let (media, len, head) = meta?;
        if media.starts_with("image/")
            || media == "application/zip"
            || media == "application/pdf"
            || is_binary_magic(&head)
        {
            return None;
        }
        Some(ResolvedTextAsset {
            path,
            bytes: len.max(0) as u64,
        })
    })();
    cache.insert(reference.to_owned(), resolved.clone());
    resolved
}

fn observe_text_entry(
    entry: &CompactTextEntry,
    fallback_path: Option<&str>,
    coverage: &mut BTreeMap<String, Coverage>,
) {
    if !entry.text.0 {
        return;
    }
    let (Some(reference), Some([start, end])) = (entry.reference.as_deref(), entry.range) else {
        return;
    };
    if end < start {
        return;
    }
    let whole = start == 0 && entry.bytes == Some(end);
    let cov = coverage.entry(reference.to_owned()).or_default();
    if cov.path.is_none() {
        cov.path = fallback_path
            .map(str::to_owned)
            .or_else(|| entry.metadata.as_ref().and_then(|m| m.path.clone()));
    }
    cov.add_many(start, end, whole, 1);
}

fn matches_object_ref(field: Option<&str>, digest: Option<&str>) -> bool {
    match (field, digest) {
        (Some(raw), Some(d)) => raw.strip_prefix("object:") == Some(d),
        (None, None) => true,
        _ => false,
    }
}

fn parse_invocation_row(row: &Row<'_>) -> Result<(CallData, i64), String> {
    let id: String = row.get(0).map_err(|e| e.to_string())?;
    let actor: String = row.get(1).map_err(|e| e.to_string())?;
    let state: String = row.get(2).map_err(|e| e.to_string())?;
    let snapshot_digest: String = row.get(3).map_err(|e| e.to_string())?;
    let response_digest: Option<String> = row.get(4).map_err(|e| e.to_string())?;
    let receipt_digest: Option<String> = row.get(5).map_err(|e| e.to_string())?;
    let created: i64 = row.get(6).map_err(|e| e.to_string())?;
    let updated: i64 = row.get(7).map_err(|e| e.to_string())?;
    let receipt_bytes = blob_col(row, 8);
    let rowid: i64 = row.get(9).map_err(|e| e.to_string())?;

    let mode = initial_call_mode(&id, &state);
    let mut call = CallData {
        id,
        actor,
        state,
        mode,
        snapshot_digest,
        response_digest,
        receipt_digest,
        created,
        updated,
        transport_profile: None,
        reported_model: None,
        reported_effort: None,
        usage: None,
        prompt_bytes: None,
        request_bytes: None,
        schema_bytes: None,
        elapsed_ms: None,
        prompt_sha256: None,
        response_completed: false,
        is_failed_connect: false,
        receipt_problem: None,
        input_evidence: "completion_unconfirmed",
        images: Vec::new(),
    };

    match (call.receipt_digest.as_deref(), receipt_bytes) {
        (None, _) => {
            if matches!(
                call.state.as_str(),
                "prepared" | "probe_prepared" | "abandoned_preparation" | "interrupted"
            ) && call.response_digest.is_none()
            {
                call.input_evidence = "completion_unconfirmed";
            } else {
                call.mark_receipt_problem("Missing receipt for this call");
            }
        }
        (Some(digest), None) => {
            let msg = format!("Missing retained object: object:{digest}");
            call.mark_receipt_problem(msg);
        }
        (Some(_), Some(bytes)) => match serde_json::from_slice::<CompactReceipt>(bytes) {
            Err(e) => {
                call.mark_receipt_problem(e.to_string());
            }
            Ok(parsed) => match (call.state.as_str(), call.response_digest.as_deref()) {
                ("provider_failed", None) => {
                    if parsed.audit.is_none()
                        && parsed.dispatch_observation.is_some()
                        && parsed.error.is_some()
                    {
                        call.input_evidence = "completion_unconfirmed";
                    } else if parsed
                        .audit
                        .as_ref()
                        .and_then(|a| a.invocation_id.as_deref())
                        != Some(call.id.as_str())
                    {
                        call.mark_receipt_problem("The receipt does not identify this invocation");
                    } else {
                        call.is_failed_connect = parsed.http_status.is_none()
                            && parsed.stream_bytes_observed.unwrap_or(0) == 0;
                        if let Some(a) = parsed.audit {
                            call.transport_profile = a.transport_profile;
                            call.prompt_bytes = a.prompt_bytes;
                            call.request_bytes = a.request_bytes;
                            call.schema_bytes = a.schema_bytes;
                            call.prompt_sha256 = a.prompt_sha256;
                        }
                        call.reported_model = parsed.reported_model;
                        call.reported_effort = parsed.reported_effort;
                        call.usage = parsed
                            .usage
                            .map(|u| u.normalize_for_transport(call.transport_profile.as_deref()));
                        call.elapsed_ms = parsed.elapsed_ms;
                        call.response_completed = parsed.response_completed == Some(true);
                        call.input_evidence = if call.response_completed {
                            "pending_verification"
                        } else {
                            "completion_unconfirmed"
                        };
                    }
                }
                ("dispatched" | "probe_dispatched" | "uncertain" | "interrupted", None) => {
                    if parsed.request_sha256.is_none()
                        || parsed.prompt_sha256.is_none()
                        || parsed.audit.is_some()
                    {
                        call.mark_receipt_problem(
                            "Expected the request audit, not a provider response",
                        );
                    } else if parsed.invocation_id.as_deref() != Some(call.id.as_str()) {
                        call.mark_receipt_problem("The receipt does not identify this invocation");
                    } else {
                        call.transport_profile = parsed.transport_profile;
                        call.prompt_bytes = parsed.prompt_bytes;
                        call.request_bytes = parsed.request_bytes;
                        call.schema_bytes = parsed.schema_bytes;
                        call.prompt_sha256 = parsed.prompt_sha256;
                        call.input_evidence = "completion_unconfirmed";
                    }
                }
                (state, Some(_)) => {
                    if expected_disposition(state).is_none() {
                        call.mark_receipt_problem(
                            "Call state does not identify a provider completion",
                        );
                    } else if parsed.response_completed != Some(true) {
                        call.mark_receipt_problem("Missing completed provider receipt");
                    } else if parsed
                        .audit
                        .as_ref()
                        .and_then(|a| a.invocation_id.as_deref())
                        != Some(call.id.as_str())
                    {
                        call.mark_receipt_problem("The receipt does not identify this invocation");
                    } else {
                        if let Some(a) = parsed.audit {
                            call.transport_profile = a.transport_profile;
                            call.prompt_bytes = a.prompt_bytes;
                            call.request_bytes = a.request_bytes;
                            call.schema_bytes = a.schema_bytes;
                            call.prompt_sha256 = a.prompt_sha256;
                        }
                        call.reported_model = parsed.reported_model;
                        call.reported_effort = parsed.reported_effort;
                        call.usage = parsed
                            .usage
                            .map(|u| u.normalize_for_transport(call.transport_profile.as_deref()));
                        call.elapsed_ms = parsed.elapsed_ms;
                        call.response_completed = true;
                        call.input_evidence = "pending_verification";
                    }
                }
                _ => {
                    call.mark_receipt_problem("Receipt does not match the recorded call state");
                }
            },
        },
    }

    Ok((call, rowid))
}

fn load_activity_2phase(
    db: &Connection,
    work: &str,
    sender: &Sender<UsageProgress>,
    ctx: &egui::Context,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    // Phase 1 (< 120 ms even in debug): exact total count + newest 250 invocations + worker-side ActivityStats.
    let work_rev: i64 = db
        .query_row(
            "SELECT revision FROM heads WHERE kind = 'work' AND id = ?1",
            [work],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing work:{work}"))?;
    let work_reference = format!("work:{work}@{work_rev}");

    let total_call_count: u64 = db
        .query_row(
            "SELECT count(*) FROM invocations WHERE work = ?1",
            [work],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| e.to_string())?
        .max(0) as u64;

    let mut recent_calls: Vec<CallData> =
        Vec::with_capacity((total_call_count as usize).min(PHASE1_CALL_LIMIT));
    let mut oldest_recent: Option<(i64, i64)> = None;
    if total_call_count > 0 {
        let mut stmt = db
            .prepare(
                "SELECT i.id, i.actor, i.state, i.snapshot, i.response, i.receipt, \
                 i.created, i.updated, r.bytes, i.rowid \
                 FROM invocations i \
                 LEFT JOIN objects r ON r.digest = i.receipt \
                 WHERE i.work = ?1 \
                 ORDER BY i.created DESC, i.rowid DESC \
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query(rusqlite::params![work, PHASE1_CALL_LIMIT as i64])
            .map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let (call, rowid) = parse_invocation_row(row)?;
            oldest_recent = Some((call.created, rowid));
            recent_calls.push(call);
        }
        recent_calls.reverse();
    }

    let mut p1_states: BTreeMap<String, usize> = BTreeMap::new();
    let mut p1_actors: BTreeMap<String, usize> = BTreeMap::new();
    let mut p1_first: Option<i64> = None;
    let mut p1_last: Option<i64> = None;
    for c in &recent_calls {
        p1_first.get_or_insert(c.created);
        p1_last = Some(p1_last.map_or(c.updated, |n| n.max(c.updated)));
        if let Some(count) = p1_states.get_mut(&c.state) {
            *count += 1;
        } else {
            p1_states.insert(c.state.clone(), 1);
        }
        if let Some(count) = p1_actors.get_mut(&c.actor) {
            *count += 1;
        } else {
            p1_actors.insert(c.actor.clone(), 1);
        }
    }

    let phase1_totals_val = Value::Object(build_totals(&recent_calls));
    let phase1_stats = Arc::new(ActivityStats::from_calls(
        &recent_calls,
        total_call_count,
        &phase1_totals_val,
    ));
    let phase1_receipts = build_reasoning_receipts(&recent_calls, true);
    let phase1_calls: Vec<Value> = recent_calls.iter().map(CallData::to_json).collect();
    let p1_span = p1_last.zip(p1_first).map(|(b, a)| b - a);

    let phase1_report = Arc::new(json!({
        "work": work,
        "work_reference": work_reference,
        "call_count": total_call_count,
        "states": p1_states,
        "actors": p1_actors,
        "verified_completed_inputs": Value::Null,
        "calls_without_verified_input": 0,
        "first_call_created": p1_first,
        "last_call_updated": p1_last,
        "recorded_call_span_seconds": p1_span,
        "events_by_kind": {},
        "effects_by_state": {},
        "decision_revisions_by_kind": {},
        "totals": phase1_totals_val,
        "tool_results": {},
        "verified_component_json_bytes": {},
        "verified_image_bytes_with_repeats": 0,
        "text_sources": [],
        "reasoning_receipts": phase1_receipts,
        "calls": phase1_calls,
    }));

    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    if sender
        .send(UsageProgress::Phase1(phase1_report, Some(phase1_stats)))
        .is_err()
    {
        return Ok(());
    }
    ctx.request_repaint();

    // Phase 2: Load remaining older invocations (reusing Phase 1's newest <=250) + full verification + worker-side ActivityStats.
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut calls = if (recent_calls.len() as u64) >= total_call_count {
        recent_calls
    } else if let Some((oldest_created, oldest_rowid)) = oldest_recent {
        let mut all_calls = Vec::with_capacity(total_call_count as usize);
        let mut stmt = db
            .prepare(
                "SELECT i.id, i.actor, i.state, i.snapshot, i.response, i.receipt, \
                 i.created, i.updated, r.bytes, i.rowid \
                 FROM invocations i \
                 LEFT JOIN objects r ON r.digest = i.receipt \
                 WHERE i.work = ?1 AND i.created <= ?2 \
                 ORDER BY i.created, i.rowid",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query(rusqlite::params![work, oldest_created])
            .map_err(|e| e.to_string())?;
        let mut row_iter = 0usize;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            row_iter += 1;
            if row_iter & 0xFF == 0 && cancel.load(Ordering::Acquire) {
                return Ok(());
            }
            let created: i64 = row.get(6).map_err(|e| e.to_string())?;
            let rowid: i64 = row.get(9).map_err(|e| e.to_string())?;
            if created > oldest_created || (created == oldest_created && rowid >= oldest_rowid) {
                break;
            }
            let (call, _) = parse_invocation_row(row)?;
            all_calls.push(call);
        }
        all_calls.extend(recent_calls);
        all_calls
    } else {
        recent_calls
    };
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }

    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    let mut actors: BTreeMap<String, usize> = BTreeMap::new();
    let mut first: Option<i64> = None;
    let mut last: Option<i64> = None;
    for c in &calls {
        first.get_or_insert(c.created);
        last = Some(last.map_or(c.updated, |n| n.max(c.updated)));
        if let Some(count) = states.get_mut(&c.state) {
            *count += 1;
        } else {
            states.insert(c.state.clone(), 1);
        }
        if let Some(count) = actors.get_mut(&c.actor) {
            *count += 1;
        } else {
            actors.insert(c.actor.clone(), 1);
        }
    }
    let span = last.zip(first).map(|(b, a)| b - a);

    let mut call_index: HashMap<String, usize> = HashMap::with_capacity(calls.len());
    for (idx, c) in calls.iter().enumerate() {
        call_index.insert(c.id.clone(), idx);
    }

    // 2a. Verify provider_completion records in one indexed join.
    let mut completion_ok: Vec<Option<Option<String>>> = vec![None; calls.len()];
    {
        let mut stmt = db
            .prepare(
                "SELECT i.id, v.invocation, o.bytes \
                 FROM invocations i \
                 JOIN versions v ON v.kind = 'provider_completion' AND v.id = i.id AND v.revision = 1 \
                 JOIN objects o ON o.digest = v.digest \
                 WHERE i.work = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query([work]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let Some(id) = text_col(row, 0) else {
                continue;
            };
            let Some(&idx) = call_index.get(id) else {
                continue;
            };
            let writer = text_col(row, 1);
            let Some(bytes) = blob_col(row, 2) else {
                continue;
            };
            let c = &calls[idx];
            if writer != Some(c.id.as_str()) {
                completion_ok[idx] = Some(Some(
                    "Missing original completion record written for this invocation".to_owned(),
                ));
                continue;
            }
            let Ok(pc) = serde_json::from_slice::<CompactCompletion>(bytes) else {
                completion_ok[idx] = Some(Some(
                    "The retained decision, input or receipt differs from the observed provider completion".to_owned(),
                ));
                continue;
            };
            let expected_disp = expected_disposition(&c.state);
            let matches_binding = pc.invocation.as_deref() == Some(c.id.as_str())
                && pc.work.as_deref() == Some(work)
                && pc.actor.as_deref() == Some(c.actor.as_str())
                && matches_object_ref(pc.snapshot.as_deref(), Some(c.snapshot_digest.as_str()))
                && matches_object_ref(pc.response.as_deref(), c.response_digest.as_deref())
                && matches_object_ref(pc.receipt.as_deref(), c.receipt_digest.as_deref())
                && pc.disposition.as_deref() == expected_disp;
            if !matches_binding {
                completion_ok[idx] = Some(Some(
                    "The retained decision, input or receipt differs from the observed provider completion".to_owned(),
                ));
            } else if pc.prompt_sha256.is_some()
                && c.prompt_sha256.is_some()
                && pc.prompt_sha256 != c.prompt_sha256
            {
                completion_ok[idx] = Some(Some("prompt_mismatch".to_owned()));
            } else {
                completion_ok[idx] = Some(None);
            }
        }
    }

    for (idx, c) in calls.iter_mut().enumerate() {
        if c.receipt_problem.is_some() {
            c.input_evidence = "receipt_unavailable";
            continue;
        }
        if c.response_digest.is_some() && c.response_completed {
            match completion_ok[idx].as_ref() {
                Some(None) => {
                    c.input_evidence = "verified_completed_input";
                }
                Some(Some(tag)) if tag == "prompt_mismatch" => {
                    c.input_evidence = "prompt_mismatch";
                }
                Some(Some(reason)) => {
                    c.mark_receipt_problem(reason.clone());
                }
                None => {
                    c.mark_receipt_problem(
                        "Missing original completion record written for this invocation",
                    );
                }
            }
        } else if c.input_evidence == "pending_verification" {
            c.input_evidence = "completion_unconfirmed";
        }
    }

    // 2b. Verify provider_failure notices only when provider_failed calls exist.
    let has_provider_failed = calls.iter().any(|c| {
        c.state == "provider_failed"
            && c.response_digest.is_none()
            && c.receipt_digest.is_some()
            && c.receipt_problem.is_none()
    });
    if has_provider_failed {
        let mut notices: HashMap<usize, Vec<(Option<String>, Option<String>, Option<String>)>> =
            HashMap::new();
        let mut stmt = db
            .prepare(
                "SELECT e.invocation, e.target, \
                 CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.invocation') END, \
                 CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.receipt') END \
                 FROM events e JOIN objects o ON o.digest = e.digest \
                 WHERE e.work = ?1 AND e.actor = 'runtime' AND e.kind = 'provider_failure' \
                 AND e.invocation IS NOT NULL",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query([work]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            if let Some(inv_id) = text_col(row, 0) {
                if let Some(&idx) = call_index.get(inv_id) {
                    notices.entry(idx).or_default().push((
                        text_col(row, 1).map(str::to_owned),
                        text_col(row, 2).map(str::to_owned),
                        text_col(row, 3).map(str::to_owned),
                    ));
                }
            }
        }
        for (idx, c) in calls.iter_mut().enumerate() {
            if c.state != "provider_failed"
                || c.response_digest.is_some()
                || c.receipt_problem.is_some()
            {
                continue;
            }
            let Some(digest) = c.receipt_digest.as_deref() else {
                continue;
            };
            let matching: Vec<_> = notices
                .get(&idx)
                .map(|v| {
                    v.iter()
                        .filter(|(target, _, _)| target.as_deref() == Some(c.actor.as_str()))
                        .collect()
                })
                .unwrap_or_default();
            if matching.is_empty() {
                c.mark_receipt_problem("Missing failure notice for this call");
            } else if matching.len() > 1 {
                c.mark_receipt_problem("More than one failure notice names this call");
            } else {
                let (_, notice_inv, notice_rcpt) = matching[0];
                let expected_rcpt = format!("object:{digest}");
                if notice_inv.as_deref() != Some(c.id.as_str())
                    || notice_rcpt.as_deref() != Some(expected_rcpt.as_str())
                {
                    c.mark_receipt_problem(
                        "The receipt in the call index differs from the recorded failure notice",
                    );
                }
            }
        }
    }

    // 2c. Lightweight `character_use` scan for active-decision identification + image byte lengths.
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut has_char_use = vec![false; calls.len()];
    let mut first_char_use_idx: HashMap<String, usize> = HashMap::new();
    let mut pending_images: Vec<(usize, Vec<(String, String)>)> = Vec::new();
    {
        let mut stmt = db
            .prepare(
                "SELECT i.id, CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.image_inputs') END \
                 FROM invocations i \
                 JOIN versions v ON v.kind = 'character_use' AND v.id = i.id AND v.revision = 1 \
                 JOIN objects o ON o.digest = v.digest \
                 WHERE i.work = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query([work]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let Some(id) = text_col(row, 0) else {
                continue;
            };
            let Some(&idx) = call_index.get(id) else {
                continue;
            };
            has_char_use[idx] = true;
            let actor = &calls[idx].actor;
            first_char_use_idx
                .entry(actor.clone())
                .and_modify(|e| *e = (*e).min(idx))
                .or_insert(idx);
            if let Some(imgs_json) = text_col(row, 1) {
                if imgs_json.len() > 2 {
                    if let Ok(list) = serde_json::from_str::<Vec<(String, String)>>(imgs_json) {
                        if !list.is_empty() {
                            pending_images.push((idx, list));
                        }
                    }
                }
            }
        }
    }

    // Also inspect image_blobs on verified assessment calls (if any).
    let assessment_indices: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.mode == "assessment" && c.input_evidence == "verified_completed_input")
        .map(|(idx, _)| idx)
        .collect();
    if !assessment_indices.is_empty() {
        let mut stmt = db
            .prepare(
                "SELECT CASE WHEN json_valid(CAST(bytes AS TEXT)) \
                 THEN json_extract(CAST(bytes AS TEXT), '$.image_blobs') END \
                 FROM objects WHERE digest = ?1",
            )
            .map_err(|e| e.to_string())?;
        for idx in assessment_indices {
            if let Ok(Some(imgs_json)) = stmt
                .query_row([&calls[idx].snapshot_digest], |r| r.get::<_, Option<String>>(0))
                .optional()
                .map(Option::flatten)
            {
                if imgs_json.len() > 2 {
                    if let Ok(list) = serde_json::from_str::<Vec<(String, String)>>(&imgs_json) {
                        if !list.is_empty() {
                            pending_images.push((idx, list));
                        }
                    }
                }
            }
        }
    }

    // Resolve image blob lengths once per unique digest using length(bytes) (zero Base64!).
    let mut verified_image_bytes_with_repeats = 0_u64;
    if !pending_images.is_empty() {
        let mut img_len_cache: HashMap<String, u64> = HashMap::new();
        let mut len_stmt = db
            .prepare("SELECT length(bytes) FROM objects WHERE digest = ?1")
            .map_err(|e| e.to_string())?;
        for (idx, list) in pending_images {
            if calls[idx].input_evidence != "verified_completed_input" {
                continue;
            }
            for (digest, mime) in list {
                let bytes = if let Some(&cached) = img_len_cache.get(&digest) {
                    cached
                } else {
                    let measured = len_stmt
                        .query_row([&digest], |r| r.get::<_, i64>(0))
                        .optional()
                        .ok()
                        .flatten()
                        .unwrap_or(0)
                        .max(0) as u64;
                    img_len_cache.insert(digest.clone(), measured);
                    measured
                };
                verified_image_bytes_with_repeats =
                    verified_image_bytes_with_repeats.saturating_add(bytes);
                calls[idx].images.push(json!({
                    "reference": format!("object:{digest}"),
                    "mime": mime,
                    "bytes": bytes
                }));
            }
        }
    }

    // 2d. Refine `mode` ONLY for ordinary calls before each actor's first `character_use`.
    {
        let mut probe_stmt = db
            .prepare(
                "SELECT CASE WHEN json_valid(CAST(bytes AS TEXT)) \
                 THEN json_extract(CAST(bytes AS TEXT), '$.purpose') END, \
                 CASE WHEN json_valid(CAST(bytes AS TEXT)) \
                 THEN json_type(CAST(bytes AS TEXT), '$.model') END \
                 FROM objects WHERE digest = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut probes_per_actor: HashMap<String, usize> = HashMap::new();
        for (idx, c) in calls.iter_mut().enumerate() {
            if c.mode != "decision" || has_char_use[idx] {
                continue;
            }
            if first_char_use_idx
                .get(&c.actor)
                .is_some_and(|&first_idx| idx > first_idx)
            {
                continue;
            }
            let count = probes_per_actor.entry(c.actor.clone()).or_default();
            if *count >= MAX_MODE_PROBES_PER_ACTOR {
                continue;
            }
            *count += 1;
            if let Ok(Some((purpose, model_type))) = probe_stmt
                .query_row([&c.snapshot_digest], |r| {
                    Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .optional()
            {
                if purpose.as_deref() == Some("isolated_character_assessment") {
                    c.mode = "assessment";
                } else if purpose.as_deref() == Some("pre_decision_appraisal") {
                    c.mode = "pre_decision_appraisal";
                } else if matches!(model_type.as_deref(), None | Some("null")) {
                    c.mode = "initialization";
                }
            }
        }
    }

    // Compute verified counts and per-actor verified-decision prefix positions.
    let mut verified_count = 0usize;
    let mut max_verified_time_by_actor: HashMap<&str, i64> = HashMap::new();
    let mut actor_call_pos: HashMap<&str, usize> = HashMap::with_capacity(calls.len());
    let mut actor_call_times: HashMap<&str, Vec<(i64, usize)>> = HashMap::new();
    let mut actor_total_verified_decisions: HashMap<&str, usize> = HashMap::new();
    for c in &calls {
        let is_verified = c.input_evidence == "verified_completed_input";
        if is_verified {
            verified_count += 1;
            max_verified_time_by_actor
                .entry(c.actor.as_str())
                .and_modify(|t| *t = (*t).max(c.created))
                .or_insert(c.created);
        }
        let running = actor_total_verified_decisions
            .entry(c.actor.as_str())
            .or_default();
        actor_call_times
            .entry(c.actor.as_str())
            .or_default()
            .push((c.created, *running));
        if is_verified && c.mode == "decision" {
            *running += 1;
        }
        actor_call_pos.insert(c.id.as_str(), *running);
    }

    // 2e. Fast `tool_results` + text source coverage from tool_result events.
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut tool_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut find_scans = Measure::default();
    let mut search_revisions = Measure::default();
    let mut coverage: BTreeMap<String, Coverage> = BTreeMap::new();
    {
        let mut obj_cache: HashMap<String, Option<CompactToolObj>> = HashMap::new();
        let mut obj_stmt = db
            .prepare("SELECT bytes FROM objects WHERE digest = ?1")
            .map_err(|e| e.to_string())?;
        let mut stmt = db
            .prepare(
                "SELECT e.actor, e.created, \
                 CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.tool') END, \
                 CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.context') END, \
                 CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                 THEN json_extract(CAST(o.bytes AS TEXT), '$.result') END \
                 FROM events e JOIN objects o ON o.digest = e.digest \
                 WHERE e.work = ?1 AND e.kind = 'tool_result' \
                 ORDER BY e.seq",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query([work]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let Some(tool) = text_col(row, 2) else {
                continue;
            };
            if let Some(count) = tool_counts.get_mut(tool) {
                *count += 1;
            } else {
                tool_counts.insert(tool.to_owned(), 1);
            }

            let need_obj = matches!(
                tool,
                "asset.find" | "asset.search" | "asset.read" | "command.local"
            );
            if !need_obj {
                continue;
            }
            let event_actor = text_col(row, 0).unwrap_or("");
            let event_created: i64 = row.get(1).unwrap_or(0);
            let ctx_mode = text_col(row, 3).unwrap_or("");
            let result_digest = text_col(row, 4).and_then(|r| r.strip_prefix("object:"));

            let should_collect_text = verified_count > 0
                && ctx_mode != "reference"
                && max_verified_time_by_actor
                    .get(event_actor)
                    .is_some_and(|&max_t| max_t >= event_created);

            if !matches!(tool, "asset.find" | "asset.search") && !should_collect_text {
                continue;
            }

            let parsed_obj: Option<&CompactToolObj> = if let Some(digest) = result_digest {
                if !obj_cache.contains_key(digest) {
                    let loaded = obj_stmt
                        .query_row([digest], |r| {
                            Ok(blob_col(r, 0)
                                .and_then(|b| serde_json::from_slice::<CompactToolObj>(b).ok()))
                        })
                        .optional()
                        .ok()
                        .flatten()
                        .flatten();
                    obj_cache.insert(digest.to_owned(), loaded);
                }
                obj_cache.get(digest).and_then(Option::as_ref)
            } else {
                None
            };

            if tool == "asset.find" {
                find_scans.observe(parsed_obj.and_then(|o| o.scanned_text_bytes));
                if should_collect_text {
                    if let Some(obj) = parsed_obj {
                        let shared_path = obj.metadata.as_ref().and_then(|m| m.path.as_deref());
                        for ex in &obj.supplied_excerpts {
                            observe_text_entry(ex, shared_path, &mut coverage);
                        }
                    }
                }
            } else if tool == "asset.search" {
                search_revisions.observe(parsed_obj.and_then(|o| o.scanned_revisions));
            } else if tool == "asset.read" && should_collect_text {
                if let Some(obj) = parsed_obj {
                    if obj.text.0 {
                        if let (Some(reference), Some([start, end])) =
                            (obj.reference.as_deref(), obj.range)
                        {
                            if end >= start {
                                let whole = start == 0 && obj.bytes == Some(end);
                                let cov = coverage.entry(reference.to_owned()).or_default();
                                if cov.path.is_none() {
                                    cov.path = obj.metadata.as_ref().and_then(|m| m.path.clone());
                                }
                                cov.add_many(start, end, whole, 1);
                            }
                        }
                    }
                }
            } else if tool == "command.local" && should_collect_text {
                if let Some(streams) = parsed_obj.and_then(|o| o.result.as_ref()) {
                    if let Some(out) = &streams.stdout {
                        observe_text_entry(out, None, &mut coverage);
                    }
                    if let Some(err) = &streams.stderr {
                        observe_text_entry(err, None, &mut coverage);
                    }
                }
            }
        }
    }

    // 2f. Lightweight `participation` & `project_view` PK range scans for selected/opened text sources.
    if verified_count > 0 {
        let range_lo = format!("{work}/");
        let range_hi = format!("{work}0");
        let mut asset_cache: HashMap<String, Option<ResolvedTextAsset>> = HashMap::new();

        let resolve_pos = |actor: &str, inv: Option<&str>, created: i64| -> usize {
            if let Some(inv_id) = inv {
                if let Some(&pos) = actor_call_pos.get(inv_id) {
                    return pos;
                }
            }
            if let Some(times) = actor_call_times.get(actor) {
                let idx = times.partition_point(|&(t, _)| t < created);
                if idx < times.len() {
                    times[idx].1
                } else {
                    actor_total_verified_decisions.get(actor).copied().unwrap_or(0)
                }
            } else {
                0
            }
        };

        // Selected resources from `versions(kind = 'participation')`
        {
            let mut per_actor: HashMap<String, Vec<(usize, String)>> = HashMap::new();
            let mut stmt = db
                .prepare(
                    "SELECT v.id, v.invocation, v.created, \
                     CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                     THEN json_extract(CAST(o.bytes AS TEXT), '$.context') END \
                     FROM versions v JOIN objects o ON o.digest = v.digest \
                     WHERE v.kind = 'participation' AND v.id >= ?1 AND v.id < ?2 \
                     ORDER BY v.id, v.revision",
                )
                .map_err(|e| e.to_string())?;
            let mut rows = stmt
                .query(rusqlite::params![&range_lo, &range_hi])
                .map_err(|e| e.to_string())?;
            while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let Some(vid) = text_col(row, 0) else {
                    continue;
                };
                let Some(actor) = vid.strip_prefix(&range_lo) else {
                    continue;
                };
                let inv = text_col(row, 1);
                let created: i64 = row.get(2).unwrap_or(0);
                let ctx_json = text_col(row, 3).unwrap_or("[]").to_owned();
                let pos = resolve_pos(actor, inv, created);
                let entry = per_actor.entry(actor.to_owned()).or_default();
                let clamped = entry.last().map_or(pos, |&(prev, _)| pos.max(prev));
                entry.push((clamped, ctx_json));
            }
            for (actor, revisions) in per_actor {
                let total = actor_total_verified_decisions
                    .get(actor.as_str())
                    .copied()
                    .unwrap_or(0);
                for (i, (start_pos, ctx_json)) in revisions.iter().enumerate() {
                    if ctx_json.len() <= 2 {
                        continue;
                    }
                    let end_pos = revisions.get(i + 1).map_or(total, |&(next, _)| next);
                    let count = end_pos.saturating_sub(*start_pos);
                    if count == 0 {
                        continue;
                    }
                    let Ok(items) = serde_json::from_str::<Vec<CompactContextResource>>(ctx_json)
                    else {
                        continue;
                    };
                    for item in items {
                        let (reference, range) = match item {
                            CompactContextResource::Full(r) => (r, None),
                            CompactContextResource::Excerpt {
                                reference,
                                start,
                                end,
                            } => (reference, Some((start, end))),
                            CompactContextResource::Other(_) => continue,
                        };
                        if !reference.starts_with("asset:") && !reference.starts_with("object:") {
                            continue;
                        }
                        let Some(asset) = resolve_text_asset(db, &reference, &mut asset_cache)
                        else {
                            continue;
                        };
                        let (start, end) = match range {
                            Some((s, e)) => (s.min(asset.bytes), e.min(asset.bytes)),
                            None => (0, asset.bytes.min(MAX_UNRANGED_READ_BYTES)),
                        };
                        if end < start {
                            continue;
                        }
                        let whole = start == 0 && end == asset.bytes;
                        let cov = coverage.entry(reference).or_default();
                        if cov.path.is_none() {
                            cov.path = asset.path;
                        }
                        cov.add_many(start, end, whole, count);
                    }
                }
            }
        }

        // Open workspace files from `versions(kind = 'project_view')`
        {
            let mut per_actor: HashMap<String, Vec<(usize, String)>> = HashMap::new();
            let mut stmt = db
                .prepare(
                    "SELECT v.id, v.invocation, v.created, \
                     CASE WHEN json_valid(CAST(o.bytes AS TEXT)) \
                     THEN json_extract(CAST(o.bytes AS TEXT), '$.files') END \
                     FROM versions v JOIN objects o ON o.digest = v.digest \
                     WHERE v.kind = 'project_view' AND v.id >= ?1 AND v.id < ?2 \
                     ORDER BY v.id, v.revision",
                )
                .map_err(|e| e.to_string())?;
            let mut rows = stmt
                .query(rusqlite::params![&range_lo, &range_hi])
                .map_err(|e| e.to_string())?;
            while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let Some(vid) = text_col(row, 0) else {
                    continue;
                };
                let Some(actor) = vid.strip_prefix(&range_lo) else {
                    continue;
                };
                let inv = text_col(row, 1);
                let created: i64 = row.get(2).unwrap_or(0);
                let files_json = text_col(row, 3).unwrap_or("[]").to_owned();
                let pos = resolve_pos(actor, inv, created);
                let entry = per_actor.entry(actor.to_owned()).or_default();
                let clamped = entry.last().map_or(pos, |&(prev, _)| pos.max(prev));
                entry.push((clamped, files_json));
            }
            for (actor, revisions) in per_actor {
                let total = actor_total_verified_decisions
                    .get(actor.as_str())
                    .copied()
                    .unwrap_or(0);
                for (i, (start_pos, files_json)) in revisions.iter().enumerate() {
                    if files_json.len() <= 2 {
                        continue;
                    }
                    let end_pos = revisions.get(i + 1).map_or(total, |&(next, _)| next);
                    let count = end_pos.saturating_sub(*start_pos);
                    if count == 0 {
                        continue;
                    }
                    let Ok(files) = serde_json::from_str::<Vec<CompactOpenedFile>>(files_json)
                    else {
                        continue;
                    };
                    for f in files {
                        if f.end < f.start {
                            continue;
                        }
                        let whole = f.start == 0 && f.end == f.bytes;
                        let cov = coverage.entry(f.reference).or_default();
                        if cov.path.is_none() {
                            cov.path = Some(f.path);
                        }
                        cov.add_many(f.start, f.end, whole, count);
                    }
                }
            }
        }
    }

    let mut tool_results_map = serde_json::Map::new();
    for (tool, count) in tool_counts {
        let mut entry = json!({ "results": count });
        if tool == "asset.find" {
            entry["scanned_text_bytes"] = find_scans.report();
        } else if tool == "asset.search" {
            entry["scanned_revisions"] = search_revisions.report();
        }
        tool_results_map.insert(tool, entry);
    }

    let final_totals_val = Value::Object(build_totals(&calls));
    let final_stats = Arc::new(ActivityStats::from_calls(
        &calls,
        calls.len() as u64,
        &final_totals_val,
    ));
    let final_receipts = build_reasoning_receipts(&calls, false);
    let final_calls: Vec<Value> = calls.iter().map(CallData::to_json).collect();
    let sources: Vec<Value> = coverage
        .into_iter()
        .map(|(reference, ranges)| ranges.report(reference))
        .collect();

    let complete_report = Arc::new(json!({
        "work": work,
        "work_reference": work_reference,
        "call_count": calls.len(),
        "states": states,
        "actors": actors,
        "verified_completed_inputs": verified_count,
        "calls_without_verified_input": calls.len().saturating_sub(verified_count),
        "first_call_created": first,
        "last_call_updated": last,
        "recorded_call_span_seconds": span,
        "events_by_kind": {},
        "effects_by_state": {},
        "decision_revisions_by_kind": {},
        "totals": final_totals_val,
        "tool_results": Value::Object(tool_results_map),
        "verified_component_json_bytes": {},
        "verified_image_bytes_with_repeats": verified_image_bytes_with_repeats,
        "text_sources": sources,
        "reasoning_receipts": final_receipts,
        "calls": final_calls,
    }));

    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    if sender
        .send(UsageProgress::Complete(complete_report, Some(final_stats)))
        .is_ok()
    {
        ctx.request_repaint();
    }
    Ok(())
}

fn drop_large_report_off_thread(report: Option<Arc<Value>>) {
    if let Some(r) = report {
        if Arc::strong_count(&r) == 1
            && r["calls"].as_array().is_some_and(|calls| calls.len() > 500)
        {
            std::thread::spawn(move || drop(r));
        }
    }
}

pub(super) struct Panel {
    storage: bool,
    gaps_only: bool,
    selected_call: Option<String>,
    scope: Option<String>,
    active_key: Option<CacheKey>,
    active_cancel: Option<Arc<AtomicBool>>,
    pending: Option<Receiver<UsageProgress>>,
    verifying: bool,
    report: Option<Arc<Value>>,
    stats: Option<Arc<ActivityStats>>,
    error: Option<String>,
    cache: HashMap<CacheKey, CachedReport>,
    cache_tick: u64,
    last_stamp_root: PathBuf,
    last_root_hash: u64,
    last_stamp_assessments: usize,
    last_status_hash: u64,
    last_stamp: Option<(Instant, CacheStamp)>,
    visible_calls: usize,
    call_filter: String,
    filter_cache: CallFilterCache,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(flag) = self.active_cancel.take() {
            flag.store(true, Ordering::Release);
        }
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            storage: false,
            gaps_only: false,
            selected_call: None,
            scope: None,
            active_key: None,
            active_cancel: None,
            pending: None,
            verifying: false,
            report: None,
            stats: None,
            error: None,
            cache: HashMap::new(),
            cache_tick: 0,
            last_stamp_root: PathBuf::new(),
            last_root_hash: 0,
            last_stamp_assessments: 0,
            last_status_hash: 0,
            last_stamp: None,
            visible_calls: DEFAULT_VISIBLE_CALLS,
            call_filter: String::new(),
            filter_cache: CallFilterCache::default(),
        }
    }
}

impl Panel {
    fn current_stamp(
        &mut self,
        root: &Path,
        status: &Value,
        workspace_assessments: usize,
        force_stat: bool,
    ) -> CacheStamp {
        let now = Instant::now();
        let root_changed = self.last_stamp_root.as_path() != root;
        if root_changed {
            self.last_stamp_root = root.to_path_buf();
            self.last_root_hash = root_fingerprint(root);
        }
        let status_hash = status_fingerprint(self.last_root_hash, status, workspace_assessments);
        let unchanged = !force_stat
            && !root_changed
            && self.last_stamp_assessments == workspace_assessments
            && status_hash == self.last_status_hash;
        if unchanged {
            if let Some((at, stamp)) = self.last_stamp {
                if now.duration_since(at) < STAMP_RECHECK_INTERVAL {
                    return stamp;
                }
            }
        }
        self.last_stamp_assessments = workspace_assessments;
        self.last_status_hash = status_hash;
        let (sqlite_len, sqlite_mtime) = file_len_mtime(&root.join("neural.sqlite"));
        let (wal_len, wal_mtime) = file_len_mtime(&root.join("neural.sqlite-wal"));
        let stamp = CacheStamp {
            status_hash,
            sqlite_len,
            sqlite_mtime,
            wal_len,
            wal_mtime,
        };
        self.last_stamp = Some((now, stamp));
        stamp
    }

    fn insert_cache(&mut self, key: CacheKey, report: Arc<Value>, stats: Option<Arc<ActivityStats>>) {
        if !self.cache.contains_key(&key) && self.cache.len() >= MAX_CACHED_REPORTS {
            if let Some(evict_key) = self
                .cache
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
            {
                if let Some(evicted) = self.cache.remove(&evict_key) {
                    drop_large_report_off_thread(Some(evicted.report));
                }
            }
        }
        self.cache_tick = self.cache_tick.wrapping_add(1);
        if let Some(prev) = self.cache.insert(
            key,
            CachedReport {
                report,
                stats,
                last_used: self.cache_tick,
            },
        ) {
            drop_large_report_off_thread(Some(prev.report));
        }
    }

    fn drain_pending(&mut self) {
        let Some(receiver) = self.pending.take() else {
            return;
        };
        let mut keep_open = true;
        let mut latest_phase1: Option<(Arc<Value>, Option<Arc<ActivityStats>>)> = None;
        let mut latest_complete: Option<(Arc<Value>, Option<Arc<ActivityStats>>)> = None;
        let mut latest_error: Option<String> = None;
        loop {
            match receiver.try_recv() {
                Ok(UsageProgress::Phase1(report, stats)) => {
                    latest_phase1 = Some((report, stats));
                }
                Ok(UsageProgress::Complete(report, stats)) => {
                    latest_complete = Some((report, stats));
                    keep_open = false;
                    break;
                }
                Ok(UsageProgress::Error(reason)) => {
                    latest_error = Some(reason);
                    keep_open = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if latest_phase1.is_none()
                        && latest_complete.is_none()
                        && self.report.is_none()
                        && self.error.is_none()
                    {
                        latest_error = Some("Measurement worker closed".to_owned());
                    }
                    self.verifying = false;
                    keep_open = false;
                    break;
                }
            }
        }
        if let Some((report, stats)) = latest_complete {
            let prev = self.report.replace(Arc::clone(&report));
            drop_large_report_off_thread(prev);
            self.stats = stats.clone();
            self.error = None;
            self.verifying = false;
            if let Some(active_key) = self.active_key.clone() {
                self.insert_cache(active_key, report, stats);
            }
        } else if let Some((report, stats)) = latest_phase1 {
            let is_partial = stats
                .as_deref()
                .is_some_and(|st| st.loaded_calls < st.call_count);
            let keep_existing_full = is_partial
                && self.stats.as_deref().is_some_and(|cur| {
                    cur.loaded_calls >= cur.call_count && cur.loaded_calls > 0
                });
            if !keep_existing_full {
                let prev = self.report.replace(report);
                drop_large_report_off_thread(prev);
                self.stats = stats;
            }
            self.error = None;
            self.verifying = keep_open;
        } else if let Some(reason) = latest_error {
            self.error = Some(reason);
            self.verifying = false;
        }
        if keep_open {
            self.pending = Some(receiver);
        }
    }

    fn cancel_active_scan(&mut self) {
        if let Some(flag) = self.active_cancel.take() {
            flag.store(true, Ordering::Release);
        }
    }

    fn load(&mut self, ctx: &egui::Context, root: &Path, work: &str, preserve_report: bool) {
        self.cancel_active_scan();
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_cancel = Some(Arc::clone(&cancel));
        let root = root.to_owned();
        let work = work.to_owned();
        let storage = self.storage;
        let ctx = ctx.clone();
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        if !preserve_report {
            let prev = self.report.take();
            drop_large_report_off_thread(prev);
            self.stats = None;
        }
        self.verifying = true;
        self.error = None;
        std::thread::spawn(move || {
            let outcome = match data::open(&root) {
                Ok(db) => {
                    tune_read_connection(&db);
                    if storage {
                        load_storage_2phase(&db, &root, &sender, &ctx, &cancel)
                    } else {
                        load_activity_2phase(&db, &work, &sender, &ctx, &cancel)
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            if let Err(reason) = outcome {
                if !cancel.load(Ordering::Acquire)
                    && sender.send(UsageProgress::Error(reason)).is_ok()
                {
                    ctx.request_repaint();
                }
            }
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        work: &mut String,
        activities: &[(String, String)],
        status: &Value,
        sigils: &BTreeMap<String, design::PersonaSigilSpec>,
        workspace_assessments: usize,
    ) -> Option<String> {
        self.drain_pending();
        eyebrow(ui, "Telemetry & storage");
        ui.label(design::display("Usage", 26.0_f32).color(theme::palette(ui).text));
        ui.add_space(4.0_f32);
        let row_w = ui.available_width();
        let mode_tabs = [
            (false, "Selected activity", None),
            (true, "Workspace storage", None),
        ];
        let mut refresh = false;
        let show_inline_picker = !self.storage && activities.len() > 1 && row_w >= 680.0_f32;
        let verifying_badge: Option<(String, String)> = if self.verifying && self.report.is_some() {
            if !self.storage {
                if let Some(st) = self.stats.as_deref() {
                    if st.loaded_calls < st.call_count {
                        Some((
                            format!(
                                "Showing newest {} of {} · Loading full history…",
                                number(st.loaded_calls),
                                number(st.call_count),
                            ),
                            format!(
                                "Live telemetry from the newest {} of {}; full history and verification are loading in the background.",
                                number(st.loaded_calls),
                                counted(st.call_count, "call", "calls"),
                            ),
                        ))
                    } else {
                        Some((
                            "Verifying details…".to_owned(),
                            "Primary telemetry is live; background verification is completing."
                                .to_owned(),
                        ))
                    }
                } else {
                    Some((
                        "Verifying details…".to_owned(),
                        "Primary telemetry is live; background verification is completing."
                            .to_owned(),
                    ))
                }
            } else {
                Some((
                    "Verifying details…".to_owned(),
                    "Primary storage stats are live; object store scan is completing.".to_owned(),
                ))
            }
        } else {
            None
        };
        let badge_is_wide = verifying_badge
            .as_ref()
            .is_some_and(|(label, _)| label.len() > 24);
        let inline_badge = verifying_badge.is_some()
            && (!badge_is_wide
                || (!show_inline_picker && row_w >= 760.0_f32)
                || row_w >= 1020.0_f32);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let p = theme::palette(ui);
                let refresh_btn = egui::Button::new(
                    RichText::new("Refresh")
                        .size(theme::SMALL_TEXT)
                        .color(p.text),
                )
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .wrap_mode(egui::TextWrapMode::Extend);
                if ui
                    .add(refresh_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Reload usage measurements")
                    .clicked()
                {
                    refresh = true;
                }
                if inline_badge {
                    if let Some((badge_text, badge_tip)) = &verifying_badge {
                        ui.add_space(4.0_f32);
                        pill(ui, badge_text, p.muted, 0.0_f32).on_hover_text(badge_tip);
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    design::segmented_tabs(
                        ui,
                        "usage-mode-tabs",
                        &mut self.storage,
                        &mode_tabs,
                        None,
                    );
                    if show_inline_picker {
                        ui.add_space(6.0_f32);
                        let picker_w =
                            (ui.available_width() - 8.0_f32).clamp(160.0_f32, 340.0_f32);
                        draw_activity_picker(ui, work, activities, picker_w, true);
                    }
                });
            });
        });
        let show_sub_picker = !self.storage && activities.len() > 1 && !show_inline_picker;
        let show_sub_badge = !inline_badge && verifying_badge.is_some();
        if show_sub_picker || show_sub_badge {
            ui.add_space(4.0_f32);
            let p = theme::palette(ui);
            ui.horizontal_wrapped(|ui| {
                if show_sub_picker {
                    let picker_w = row_w.clamp(160.0_f32, 360.0_f32);
                    draw_activity_picker(ui, work, activities, picker_w, false);
                }
                if let Some((badge_text, badge_tip)) = &verifying_badge {
                    if show_sub_badge {
                        pill(ui, badge_text, p.muted, 0.0_f32).on_hover_text(badge_tip);
                    }
                }
            });
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        if !self.storage && work.is_empty() {
            self.cancel_active_scan();
            self.scope = None;
            self.active_key = None;
            self.pending = None;
            self.verifying = false;
            let prev = self.report.take();
            drop_large_report_off_thread(prev);
            self.stats = None;
            self.error = None;
            let p = theme::palette(ui);
            ui.add_space(10.0_f32);
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    let inner_w = (ui.available_width() - 2.0_f32).max(0.0_f32);
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    if activities.is_empty() {
                        ui.label(
                            RichText::new("No activity usage yet")
                                .size(15.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "No activities yet — start a task or conversation to inspect token usage and prompt cache efficiency.",
                                )
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Switch to Workspace storage above to inspect retained database and file bytes.",
                                )
                                .small()
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.label(
                            RichText::new("No activity selected")
                                .size(15.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Select an activity to inspect token usage, prompt cache efficiency, and call receipts.",
                                )
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                });
            return None;
        }
        let scope = if self.storage {
            String::from("workspace storage")
        } else {
            work.clone()
        };
        let same_scope = self.scope.as_ref() == Some(&scope)
            && self
                .active_key
                .as_ref()
                .is_some_and(|k| k.storage == self.storage);
        let stamp = self.current_stamp(root, status, workspace_assessments, !same_scope || refresh);
        let key = CacheKey {
            storage: self.storage,
            scope: scope.clone(),
            stamp,
        };
        if self.active_key.as_ref() != Some(&key) || refresh {
            if !same_scope {
                self.selected_call = None;
                self.gaps_only = false;
                self.visible_calls = DEFAULT_VISIBLE_CALLS;
                self.call_filter.clear();
            }
            self.scope = Some(scope);
            self.active_key = Some(key.clone());
            let cached = if !refresh {
                self.cache.get_mut(&key).map(|entry| {
                    self.cache_tick = self.cache_tick.wrapping_add(1);
                    entry.last_used = self.cache_tick;
                    (Arc::clone(&entry.report), entry.stats.clone())
                })
            } else {
                None
            };
            if let Some((report, stats)) = cached {
                self.cancel_active_scan();
                self.pending = None;
                self.verifying = false;
                self.error = None;
                self.report = Some(report);
                self.stats = stats;
            } else {
                let preserve_report = same_scope && self.report.is_some();
                self.load(ui.ctx(), root, work, preserve_report);
            }
        }
        if self.report.is_none() && self.pending.is_some() {
            ui.add_space(10.0_f32);
            design::state_card(
                ui,
                design::StateKind::Loading,
                if self.storage {
                    "Measuring workspace storage…"
                } else {
                    "Computing usage telemetry…"
                },
                if self.storage {
                    "Scanning database size, artifact files, and retained workspace bytes."
                } else {
                    "Aggregating verified provider calls, token counts, and prompt cache hits."
                },
                |_| {},
            );
            return None;
        }
        if let Some(reason) = &self.error {
            ui.colored_label(theme::palette(ui).ink(theme::ACCENT), reason);
        }
        let report = self.report.as_ref().map(Arc::clone)?;
        let stats = if !self.storage {
            self.stats.as_ref().map(Arc::clone)
        } else {
            None
        };
        let verifying = self.verifying;
        let report_ptr = Arc::as_ptr(&report) as usize;
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt(("neural-usage", &self.scope))
            .show(ui, |ui| {
                ui.add_space(7.0_f32);
                if self.storage {
                    storage_view(ui, &report, verifying)
                } else if let Some(stats) = stats.as_deref() {
                    open = activity_view(
                        ui,
                        work.as_str(),
                        &report,
                        report_ptr,
                        stats,
                        verifying,
                        status,
                        sigils,
                        workspace_assessments,
                        &mut self.selected_call,
                        &mut self.gaps_only,
                        &mut self.visible_calls,
                        &mut self.call_filter,
                        &mut self.filter_cache,
                    );
                }
            });
        open
    }
}

fn value_or(v: &Value, fallback: &str) -> String {
    v.as_u64()
        .map(number)
        .unwrap_or_else(|| fallback.to_owned())
}

fn value(v: &Value) -> String {
    value_or(v, "Unreported")
}

fn counted_value(v: &Value, singular: &str, plural: &str) -> String {
    v.as_u64()
        .map(|n| counted(n, singular, plural))
        .unwrap_or_else(|| format!("Unreported {plural}"))
}

fn reasoning_note(v: &Value) -> Option<String> {
    v.as_u64()
        .filter(|&n| n > 0)
        .map(|n| format!("incl. {} reasoning", number(n)))
}

fn draw_activity_picker(
    ui: &mut Ui,
    work: &mut String,
    activities: &[(String, String)],
    picker_w: f32,
    wide: bool,
) {
    let p = theme::palette(ui);
    let text_limit = if wide { 52 } else { 36 };
    let dropdown_limit = if wide { 64 } else { 48 };
    let full_title = activities
        .iter()
        .find(|(id, _)| id == work)
        .map(|(_, t)| t.as_str());
    let current = full_title
        .map(|t| widgets::short_text(t, text_limit))
        .unwrap_or_else(|| "Choose activity…".into());
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = p.panel;
        w.inactive.bg_fill = p.panel;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
        let combo = egui::ComboBox::from_id_salt("usage-activity-picker")
            .selected_text(current)
            .width(picker_w)
            .truncate()
            .show_ui(ui, |ui| {
                for (id, title) in activities {
                    ui.selectable_value(
                        work,
                        id.clone(),
                        widgets::short_text(title, dropdown_limit),
                    )
                    .on_hover_text(title);
                }
            });
        let resp = combo
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(title) = full_title {
            resp.on_hover_text(title);
        }
    });
}

fn fact(ui: &mut Ui, label: &str, detail: String, color: Color32, sub: Option<&str>) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            let inner_w = (ui.available_width() - 2.0_f32).max(0.0_f32);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.add(
                egui::Label::new(
                    RichText::new(label.to_uppercase())
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted)
                        .extra_letter_spacing(0.9_f32),
                )
                .truncate(),
            );
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(detail.as_str())
                        .size(23.0_f32)
                        .strong()
                        .color(ink),
                )
                .truncate(),
            )
            .on_hover_text(if detail == "—" {
                "No calls yet"
            } else {
                detail.as_str()
            });
            if let Some(sub) = sub {
                if sub.trim().is_empty() {
                    let row_h = ui
                        .ctx()
                        .fonts_mut(|f| f.row_height(&FontId::proportional(11.5_f32)));
                    ui.allocate_space(egui::vec2(0.0_f32, row_h));
                } else {
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(11.5_f32).color(p.muted))
                            .truncate(),
                    )
                    .on_hover_text(sub);
                }
            }
        })
        .response;
    design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, Some(color), p, dark);
}

fn connection(call: &Value) -> &str {
    let profile = call["transport_profile"].as_str().unwrap_or("Connection unreported");
    crate::desktop::providers::transport_label(profile).unwrap_or(profile)
}

fn build_persona_index<'a>(status: &'a Value) -> HashMap<&'a str, (&'a str, Option<u64>)> {
    let Some(personas) = status["personas"].as_array() else {
        return HashMap::new();
    };
    let mut map = HashMap::with_capacity(personas.len());
    for p in personas {
        let body = &p["body"];
        if let Some(id) = body["id"].as_str() {
            let label = body["label"].as_str().unwrap_or(id);
            let epoch = body["epoch"].as_u64().filter(|&e| e > 0);
            map.entry(id).or_insert((label, epoch));
        }
    }
    map
}

fn persona_name<'a>(
    personas: &HashMap<&'a str, (&'a str, Option<u64>)>,
    actor: &'a str,
) -> &'a str {
    personas.get(actor).map_or(actor, |&(label, _)| label)
}

fn persona_epoch_lookup(
    personas: &HashMap<&str, (&str, Option<u64>)>,
    actor: &str,
) -> Option<u64> {
    personas.get(actor).and_then(|&(_, epoch)| epoch)
}

fn reasoning_receipts(
    ui: &mut Ui,
    report: &Value,
    personas: &HashMap<&str, (&str, Option<u64>)>,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) -> Option<String> {
    let rows = report["reasoning_receipts"].as_array().map(Vec::as_slice).unwrap_or_default();
    ui.strong("Reasoning receipts");
    ui.small("Accepted decisions with verified inputs. Model and effort are provider reports, not current settings.");
    let mut open = None;
    card(ui).show(ui, |ui| {
        if rows.is_empty() {
            ui.weak("No matching receipts yet. Pending and unsuccessful calls remain in the call list.");
        }
        for (i, row) in rows.iter().enumerate() {
            if i != 0 { ui.separator(); }
            ui.push_id(s(row, "last_invocation"), |ui| {
                let actor = s(row, "actor");
                let name = persona_name(personas, actor);
                ui.horizontal_top(|ui| {
                    let (mark, hover) = ui.allocate_exact_size(egui::Vec2::splat(34.0_f32), egui::Sense::hover());
                    let fallback = design::PersonaSigilSpec::seeded(actor);
                    let spec = sigils.get(actor).unwrap_or(&fallback);
                    design::persona_sigil(ui, mark, name, persona_color(actor), spec);
                    hover.on_hover_text(actor);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(name).on_hover_text(actor);
                            let count = row["calls"].as_u64().unwrap_or_default();
                            ui.weak(counted(count, "call", "calls"));
                            if ui.link("Receipt ↗").on_hover_text(format!("Open the most recently prepared call in this group\n{}", s(row, "last_invocation"))).clicked() {
                                open = row["last_receipt"].as_str().map(str::to_owned);
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(row["reported_model"].as_str().unwrap_or("Model unreported"));
                            theme::badge(ui, row["reported_effort"].as_str().unwrap_or("Effort unreported"), theme::palette(ui).muted);
                            ui.small(connection(row)).on_hover_text(s(row, "transport_profile"));
                        });
                    });
                });
            });
        }
    });
    open
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallKind {
    Decision,
    Appraisal,
    Comparison,
}

#[derive(Default, Clone, Copy)]
struct KindStats {
    count: u64,
    tokens: u64,
    reported_tokens: u64,
}

#[derive(Default, Clone, Copy)]
struct CacheStats {
    input_tokens: u64,
    cached_tokens: u64,
    reported_calls: u64,
    total_calls: u64,
}

impl CacheStats {
    fn observe_compact(&mut self, usage: Option<&CompactUsage>) {
        self.total_calls += 1;
        if let Some(u) = usage {
            if let (Some(input), Some(cached)) = (u.input_tokens, u.cached_input_tokens) {
                self.reported_calls += 1;
                self.input_tokens = self.input_tokens.saturating_add(input);
                self.cached_tokens = self.cached_tokens.saturating_add(cached.min(input));
            }
        }
    }

    fn from_totals(totals: &Value, call_count: u64) -> Self {
        let input_sum = totals["input_tokens"]["sum"].as_u64();
        let cached_sum = totals["cached_input_tokens"]["sum"].as_u64();
        let reported = totals["cached_input_tokens"]["reported"]
            .as_u64()
            .unwrap_or(0)
            .min(totals["input_tokens"]["reported"].as_u64().unwrap_or(0));
        match (input_sum, cached_sum) {
            (Some(input), Some(cached)) => {
                let reported_calls = reported.max(1);
                Self {
                    input_tokens: input,
                    cached_tokens: cached.min(input),
                    reported_calls,
                    total_calls: call_count.max(reported_calls),
                }
            }
            _ => Self {
                total_calls: call_count,
                ..Self::default()
            },
        }
    }

    fn ratio(self) -> Option<f64> {
        if self.reported_calls == 0 || self.input_tokens == 0 {
            None
        } else {
            Some((self.cached_tokens as f64 / self.input_tokens as f64).clamp(0.0_f64, 1.0_f64))
        }
    }
}

#[derive(Default, Clone, Copy)]
struct ActorStats {
    calls: u64,
    total_tokens: u64,
    output_tokens: u64,
    reported_tokens: u64,
    cache: CacheStats,
}

fn cache_tone(ratio: f64, muted: Color32) -> Color32 {
    if ratio >= 0.60_f64 {
        theme::GREEN
    } else if ratio >= 0.25_f64 {
        CACHED
    } else if ratio > 0.0_f64 {
        theme::ACCENT
    } else {
        muted
    }
}

fn cache_percent_label(ratio: f64) -> String {
    let pct = (ratio * 100.0_f64).clamp(0.0_f64, 100.0_f64);
    if pct <= 0.0_f64 {
        "0%".to_owned()
    } else if pct >= 99.95_f64 {
        "100%".to_owned()
    } else if pct < 10.0_f64 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    }
}

fn cache_hover_text(subject: &str, stats: CacheStats) -> String {
    match stats.ratio() {
        Some(ratio) => {
            let pct = ratio * 100.0_f64;
            let scope = if stats.reported_calls < stats.total_calls {
                format!(
                    " across {}/{}",
                    number(stats.reported_calls),
                    counted(stats.total_calls, "call", "calls"),
                )
            } else {
                format!(" across {}", counted(stats.reported_calls, "call", "calls"))
            };
            format!(
                "{subject}: {pct:.1}% cached ({} of {}{scope}).\nCached input tokens are included in reported input tokens.",
                number(stats.cached_tokens),
                counted(stats.input_tokens, "input token", "input tokens"),
            )
        }
        None if stats.total_calls == 0 => format!(
            "{subject}: no model calls have been recorded for this activity yet."
        ),
        None => format!(
            "{subject}: unavailable — provider receipts have not reported both cached and total input tokens."
        ),
    }
}

fn pill(ui: &mut Ui, text: &str, color: Color32, min_width: f32) -> egui::Response {
    let ink = theme::palette(ui).ink(color);
    let galley = egui::WidgetText::from(
        RichText::new(text)
            .monospace()
            .size(11.5_f32)
            .strong()
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad_x = 7.0_f32;
    let pad_y = 2.0_f32;
    let width = (galley.size().x + pad_x * 2.0_f32).max(min_width);
    let height = (galley.size().y + pad_y * 2.0_f32).max(18.0_f32);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = height * 0.5_f32;
    ui.painter()
        .rect_filled(rect, radius, ink.gamma_multiply(0.11_f32));
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(pos, galley, ink);
    response
}

fn epoch_pill(ui: &mut Ui, epoch: u64, color: Color32) {
    let ink = theme::palette(ui).ink(color);
    let galley = egui::WidgetText::from(
        RichText::new(format!("E{epoch}"))
            .monospace()
            .size(10.5_f32)
            .strong()
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad_x = 5.0_f32;
    let pad_y = 1.5_f32;
    let width = galley.size().x + pad_x * 2.0_f32;
    let height = (galley.size().y + pad_y * 2.0_f32).max(16.0_f32);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = 5.0_f32;
    ui.painter()
        .rect_filled(rect, radius, ink.gamma_multiply(0.11_f32));
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(pos, galley, ink);
    response.on_hover_text(format!("Active character epoch {epoch}"));
}

fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.0_f64)
    } else if n >= 10_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0_f64)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0_f64)
    } else if n >= 10_000 {
        format!("{:.1}K", n as f64 / 1_000.0_f64)
    } else if n >= 1_000 {
        format!("{:.2}K", n as f64 / 1_000.0_f64)
    } else {
        n.to_string()
    }
}

fn cache_status_badge(ratio: Option<f64>, no_calls: bool) -> &'static str {
    match ratio {
        Some(r) if r >= 0.60_f64 => "High reuse",
        Some(r) if r >= 0.25_f64 => "Moderate",
        Some(r) if r > 0.0_f64 => "Warming",
        Some(_) => "Cold 0%",
        None if no_calls => "No calls yet",
        None => "Unreported",
    }
}

fn paint_gauge_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start_a: f32,
    end_a: f32,
    segments: usize,
    stroke: Stroke,
) {
    let steps = segments.max(2);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let a = start_a + (end_a - start_a) * t;
        pts.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

fn paint_cache_arc_gauge(
    ui: &mut Ui,
    ratio: Option<f64>,
    tone: Color32,
    hover: &str,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(tone);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(96.0_f32, 82.0_f32), egui::Sense::hover());
    let painter = ui.painter();
    let center = egui::pos2(rect.center().x, rect.top() + 45.0_f32);
    let r_outer = 37.5_f32;
    let r_arc = 30.0_f32;
    let r_plinth = 24.5_f32;
    let start_a = 150.0_f32.to_radians();
    let sweep = 240.0_f32.to_radians();
    let end_full = start_a + sweep;

    // Recessed optical dial well + subtle upper-right specular rim catchlight.
    painter.circle_filled(center, r_plinth, p.plinth);
    painter.circle_stroke(
        center,
        r_plinth,
        Stroke::new(0.8_f32, p.hairline.gamma_multiply(if dark { 0.90_f32 } else { 0.80_f32 })),
    );
    paint_gauge_arc(
        painter,
        center,
        r_plinth - 0.8_f32,
        -1.26_f32,
        -0.28_f32,
        12,
        Stroke::new(
            0.95_f32,
            if dark {
                Color32::from_rgba_unmultiplied(255, 245, 224, 96)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 252, 220)
            },
        ),
    );

    // 21 calibrated outer vernier ticks (0%..100% in 5% increments, major at quartiles).
    let major_col = if dark {
        p.amber
            .lerp_to_gamma(Color32::from_rgb(245, 238, 224), 0.55_f32)
            .gamma_multiply(0.72_f32)
    } else {
        p.muted
            .lerp_to_gamma(p.amber, 0.28_f32)
            .gamma_multiply(0.76_f32)
    };
    let minor_col = p
        .hairline
        .lerp_to_gamma(p.muted, 0.35_f32)
        .gamma_multiply(if dark { 0.65_f32 } else { 0.60_f32 });
    for k in 0..=20 {
        let frac = (k as f32) / 20.0_f32;
        let a = start_a + sweep * frac;
        let (ca, sa) = (a.cos(), a.sin());
        let is_major = k % 5 == 0;
        let r0 = r_arc + 3.6_f32;
        let r1 = if is_major { r_outer } else { r_arc + 5.6_f32 };
        painter.line_segment(
            [
                center + egui::vec2(ca * r0, sa * r0),
                center + egui::vec2(ca * r1, sa * r1),
            ],
            Stroke::new(
                if is_major { 1.0_f32 } else { 0.65_f32 },
                if is_major { major_col } else { minor_col },
            ),
        );
    }

    // Background 240-degree recessed gauge channel.
    paint_gauge_arc(
        painter,
        center,
        r_arc,
        start_a,
        end_full,
        36,
        Stroke::new(5.8_f32, p.field),
    );
    paint_gauge_arc(
        painter,
        center,
        r_arc + 2.8_f32,
        start_a,
        end_full,
        36,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.55_f32)),
    );

    if let Some(r) = ratio {
        let frac = r.clamp(0.0_f64, 1.0_f64) as f32;
        if frac > 0.002_f32 {
            let active_end = start_a + sweep * frac;
            let segs = ((frac * 36.0_f32).ceil() as usize).max(4);
            // Soft outer aura + solid precision sweep + warm inner specular filament.
            paint_gauge_arc(
                painter,
                center,
                r_arc,
                start_a,
                active_end,
                segs,
                Stroke::new(
                    7.8_f32,
                    ink.gamma_multiply(if dark { 0.20_f32 } else { 0.13_f32 }),
                ),
            );
            paint_gauge_arc(
                painter,
                center,
                r_arc,
                start_a,
                active_end,
                segs,
                Stroke::new(5.2_f32, ink.gamma_multiply(0.92_f32)),
            );
            paint_gauge_arc(
                painter,
                center,
                r_arc - 1.3_f32,
                start_a,
                active_end,
                segs,
                Stroke::new(
                    1.0_f32,
                    if dark {
                        Color32::from_rgba_unmultiplied(255, 249, 238, 72)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 130)
                    },
                ),
            );
        }
        // Calibrated needle indicator pearl along the arc track.
        let tip_a = start_a + sweep * frac;
        let tip = center + egui::vec2(tip_a.cos() * r_arc, tip_a.sin() * r_arc);
        painter.circle_filled(tip, 4.3_f32, p.plinth.gamma_multiply(0.92_f32));
        painter.circle_filled(tip, 3.1_f32, ink);
        painter.circle_filled(
            tip + egui::vec2(0.8_f32, -0.8_f32),
            1.05_f32,
            if dark {
                Color32::from_rgb(255, 252, 246)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
            },
        );
    }

    // Center monospace percentage readout + mouth micro-caption.
    let center_text = ratio
        .map(cache_percent_label)
        .unwrap_or_else(|| "—".to_owned());
    let font_size = if center_text.len() >= 5 {
        13.5_f32
    } else if center_text.len() == 4 {
        15.0_f32
    } else {
        16.5_f32
    };
    let val_col = if ratio.is_some() { ink } else { p.muted };
    painter.text(
        center - egui::vec2(0.0_f32, 1.0_f32),
        egui::Align2::CENTER_CENTER,
        center_text,
        FontId::monospace(font_size),
        val_col,
    );
    painter.text(
        egui::pos2(center.x, rect.bottom() - 8.5_f32),
        egui::Align2::CENTER_CENTER,
        "CACHE HIT",
        FontId::monospace(8.5_f32),
        p.muted,
    );

    resp.on_hover_text(hover)
}

fn paint_token_flow_strip(
    ui: &mut Ui,
    cached_input: u64,
    fresh_input: u64,
    direct_output: u64,
    reasoning: u64,
    cache_writes: u64,
) {
    let p = theme::palette(ui);
    let total = cached_input
        .saturating_add(fresh_input)
        .saturating_add(direct_output)
        .saturating_add(reasoning);
    let segments = [
        ("Cached", cached_input, CACHED),
        ("Fresh in", fresh_input, TEAL),
        ("Output", direct_output, PURPLE),
        ("Reasoning", reasoning, p.amber),
    ];

    let strip_h = 8.0_f32;
    let strip_r = 4_u8;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(48.0_f32), strip_h),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, strip_r, p.field);

    let active: Vec<(&str, u64, Color32)> = segments
        .into_iter()
        .filter(|&(_, count, _)| count > 0)
        .collect();
    if !active.is_empty() && total > 0 && rect.width() > 0.0_f32 {
        let gap = 1.8_f32;
        let total_gap = gap * active.len().saturating_sub(1) as f32;
        let usable = (rect.width() - total_gap).max(0.0_f32);
        if usable > 0.0_f32 {
            let min_seg = 4.0_f32.min(usable / active.len() as f32);
            let raw: Vec<f32> = active
                .iter()
                .map(|&(_, count, _)| (usable * (count as f64 / total as f64) as f32).max(min_seg))
                .collect();
            let raw_sum: f32 = raw.iter().sum();
            let scale = if raw_sum > 0.0_f32 {
                usable / raw_sum
            } else {
                0.0_f32
            };
            let mut x = rect.left();
            let last_idx = active.len() - 1;
            for (idx, (&(_, _, col), &w)) in active.iter().zip(&raw).enumerate() {
                let right = if idx == last_idx {
                    rect.right()
                } else {
                    (x + (w * scale).max(1.0_f32)).min(rect.right())
                };
                if right > x {
                    let lr = if idx == 0 { strip_r } else { 1_u8 };
                    let rr = if idx == last_idx { strip_r } else { 1_u8 };
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(x, rect.top()),
                            egui::pos2(right, rect.bottom()),
                        ),
                        egui::CornerRadius {
                            nw: lr,
                            sw: lr,
                            ne: rr,
                            se: rr,
                        },
                        p.ink(col).gamma_multiply(0.88_f32),
                    );
                }
                x = (right + gap).min(rect.right());
            }
        }
    }
    ui.painter().rect_stroke(
        rect,
        strip_r,
        Stroke::new(0.55_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );

    let mut tip = String::from("Reported token flow composition");
    if total > 0 {
        for &(label, count, _) in &active {
            let pct = 100.0_f64 * (count as f64) / (total as f64);
            tip.push_str(&format!("\n{label}: {} ({pct:.1}%)", number(count)));
        }
        if cache_writes > 0 {
            tip.push_str(&format!(
                "\nCache write input tokens: {}",
                number(cache_writes)
            ));
        }
    } else {
        tip.push_str("\nNo token counts reported yet.");
    }
    resp.on_hover_text(tip);

    ui.add_space(3.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0_f32;
        if active.is_empty() || total == 0 {
            ui.label(
                RichText::new("No token flow reported yet")
                    .size(10.5_f32)
                    .color(p.muted),
            );
        } else {
            for &(label, count, col) in &active {
                let pct = 100.0_f64 * (count as f64) / (total as f64);
                let pct_str = if pct < 0.95_f64 {
                    "<1%".to_owned()
                } else {
                    format!("{pct:.0}%")
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                    let (dot_r, _) = ui.allocate_exact_size(
                        egui::vec2(6.0_f32, 12.0_f32),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .circle_filled(dot_r.center(), 2.6_f32, p.ink(col));
                    ui.label(
                        RichText::new(format!("{label} {pct_str}"))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );
                });
            }
        }
    });
}

fn paint_cache_trajectory_sparkline(ui: &mut Ui, summary: &SparklineSummary, tone: Color32) {
    let bins = &summary.bins;
    if bins.len() < 2 {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(tone);

    let recent_avg = summary.recent_avg;
    let peak = summary.peak;
    let first = summary.first;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("CACHE TRAJECTORY")
                .monospace()
                .size(9.5_f32)
                .color(p.muted)
                .extra_letter_spacing(0.7_f32),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "recent {} · {} calls",
                    cache_percent_label(f64::from(recent_avg)),
                    number(summary.count as u64),
                ))
                .monospace()
                .size(9.5_f32)
                .color(ink),
            );
        });
    });
    ui.add_space(2.0_f32);

    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(64.0_f32), 24.0_f32),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 4, p.field);
    painter.rect_stroke(
        rect,
        4,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );

    let inner = rect.shrink2(egui::vec2(4.0_f32, 3.0_f32));
    let mid_y = inner.center().y;
    // 50% calibration reference hairline.
    painter.line_segment(
        [egui::pos2(inner.left(), mid_y), egui::pos2(inner.right(), mid_y)],
        Stroke::new(
            0.65_f32,
            p.hairline.gamma_multiply(if dark { 0.85_f32 } else { 0.78_f32 }),
        ),
    );

    let step = if bins.len() > 1 {
        inner.width() / ((bins.len() - 1) as f32)
    } else {
        0.0_f32
    };
    let mut pts = Vec::with_capacity(bins.len());
    for (i, &val) in bins.iter().enumerate() {
        let x = inner.left() + (i as f32) * step;
        let y = inner.bottom() - val * inner.height();
        pts.push(egui::pos2(x, y));
    }

    let fill_top = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 });
    let fill_bot = ink.gamma_multiply(0.02_f32);
    let mut mesh = egui::Mesh::default();
    for &pt in &pts {
        mesh.colored_vertex(pt, fill_top);
        mesh.colored_vertex(egui::pos2(pt.x, inner.bottom()), fill_bot);
    }
    for i in 0u32..((pts.len() - 1) as u32) {
        let a = i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        mesh.add_triangle(a, b, c);
        mesh.add_triangle(b, d, c);
    }
    painter.add(mesh);

    painter.add(egui::Shape::line(
        pts.clone(),
        Stroke::new(1.35_f32, ink.gamma_multiply(0.92_f32)),
    ));
    if let Some(&tip) = pts.last() {
        painter.circle_filled(tip, 2.2_f32, ink);
    }

    resp.on_hover_text(format!(
        "Chronological prompt cache hit rate across {}\nFirst call: {:.1}% · Recent window: {:.1}% · Peak call: {:.1}%\nHorizontal centerline marks 50%.",
        counted(summary.count as u64, "reported call", "reported calls"),
        first * 100.0_f32,
        recent_avg * 100.0_f32,
        peak * 100.0_f32,
    ));
}

fn cache_bar(
    ui: &mut Ui,
    width: f32,
    height: f32,
    ratio: Option<f64>,
    tone: Color32,
    hover: &str,
) {
    let p = theme::palette(ui);
    let radius = height * 0.5_f32;
    let (track, response) =
        ui.allocate_exact_size(egui::vec2(width.max(0.0_f32), height), egui::Sense::hover());
    ui.painter().rect_filled(track, radius, p.field);
    ui.painter().rect_stroke(
        track,
        radius,
        Stroke::new(0.5_f32, p.border.gamma_multiply(0.7_f32)),
        egui::StrokeKind::Inside,
    );
    if let Some(r) = ratio {
        let clamped = r.clamp(0.0_f64, 1.0_f64) as f32;
        if clamped > 0.0_f32 && track.width() > 0.0_f32 {
            let fill_w = (track.width() * clamped)
                .max(height.min(track.width()))
                .min(track.width());
            let fill = egui::Rect::from_min_size(track.min, egui::vec2(fill_w, track.height()));
            ui.painter()
                .rect_filled(fill, radius, p.ink(tone).gamma_multiply(0.86_f32));
        }
    }
    response.on_hover_text(hover);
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

fn call_mode_label(call: &Value) -> String {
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

#[allow(clippy::too_many_arguments)]
fn activity_view(
    ui: &mut Ui,
    work: &str,
    report: &Value,
    report_ptr: usize,
    stats: &ActivityStats,
    verifying: bool,
    status: &Value,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    workspace_assessments: usize,
    selected_call: &mut Option<String>,
    gaps_only: &mut bool,
    visible_calls: &mut usize,
    call_filter: &mut String,
    filter_cache: &mut CallFilterCache,
) -> Option<String> {
    let totals = &report["totals"];
    let p = theme::palette(ui);
    let personas = build_persona_index(status);
    let calls = report["calls"].as_array().map(Vec::as_slice).unwrap_or_default();
    let call_count = stats.call_count;
    let partial_window = verifying && stats.loaded_calls < call_count;
    let sampled_calls = if partial_window {
        stats.loaded_calls
    } else {
        call_count
    };
    let no_calls = call_count == 0;
    let by_actor = &stats.by_actor;
    let overall_cache = stats.overall_cache;
    let decisions = stats.decisions;
    let appraisals = stats.appraisals;
    let comparisons = stats.comparisons;
    let init_calls = stats.init_calls;

    let missing_label = if no_calls { "—" } else { "Unreported" };
    let output_sub = reasoning_note(&totals["reasoning_tokens"]["sum"]);
    let calls_sub = partial_window.then(|| format!("newest {} sampled", number(stats.loaded_calls)));
    let cards = [
        ("Reported tokens", &totals["total_tokens"]["sum"], p.text, None),
        ("Reported input", &totals["input_tokens"]["sum"], TEAL, None),
        (
            "Reported output",
            &totals["output_tokens"]["sum"],
            PURPLE,
            output_sub.as_deref(),
        ),
        (
            "Recorded calls",
            &report["call_count"],
            theme::ACCENT,
            calls_sub.as_deref(),
        ),
    ];
    let columns = if ui.available_width() < 760.0_f32 { 2 } else { 4 };
    for (row_idx, group) in cards.chunks(columns).enumerate() {
        if row_idx > 0 {
            ui.add_space(6.0_f32);
        }
        let row_has_sub = group.iter().any(|(_, _, _, sub)| sub.is_some());
        ui.columns(group.len(), |cols| {
            for (column, &(label, quantity, color, sub)) in cols.iter_mut().zip(group) {
                let tone = if no_calls && !quantity.is_u64() {
                    p.muted
                } else {
                    color
                };
                fact(
                    column,
                    label,
                    value_or(quantity, missing_label),
                    tone,
                    sub.or(if row_has_sub { Some("") } else { None }),
                );
            }
        });
    }
    let cached = &totals["cached_input_tokens"];
    let cost = &totals["actual_cost_microusd"];
    let dark = ui.visuals().dark_mode;
    let input_sum = totals["input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(overall_cache.input_tokens);
    let cached_sum = totals["cached_input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(overall_cache.cached_tokens)
        .min(input_sum);
    let fresh_input = input_sum.saturating_sub(cached_sum);
    let output_sum = totals["output_tokens"]["sum"].as_u64().unwrap_or(0);
    let reasoning_sum = totals["reasoning_tokens"]["sum"]
        .as_u64()
        .unwrap_or(0)
        .min(output_sum);
    let direct_output = output_sum.saturating_sub(reasoning_sum);
    let ttl_sum = totals["cache_write_30m_input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(0)
        .saturating_add(
            totals["cache_write_12h_input_tokens"]["sum"]
                .as_u64()
                .unwrap_or(0),
        );
    let raw_write = totals["cache_write_input_tokens"]["sum"].as_u64();
    let cache_writes = raw_write.map(|w| w.max(ttl_sum)).unwrap_or(ttl_sum);

    ui.add_space(7.0_f32);
    let overall_ratio = overall_cache.ratio();
    let tone = overall_ratio.map_or(p.muted, |r| cache_tone(r, p.muted));
    let gauge_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            let status_badge = cache_status_badge(overall_ratio, no_calls);
            let hover = cache_hover_text("Prompt cache efficiency", overall_cache);

            // Real verified savings & cost/throughput chips (zero fabricated pricing).
            let mut summary_chips: Vec<(String, Color32, String)> = Vec::new();
            if overall_ratio.is_some() {
                let saved_tip = format!(
                    "{} served from prompt cache instead of uncached fresh prefill (out of {}).",
                    counted(overall_cache.cached_tokens, "input token", "input tokens"),
                    counted(overall_cache.input_tokens, "input token", "input tokens"),
                );
                summary_chips.push((
                    format!("{} saved", compact_tokens(overall_cache.cached_tokens)),
                    CACHED,
                    saved_tip,
                ));
                let uncached = overall_cache
                    .input_tokens
                    .saturating_sub(overall_cache.cached_tokens);
                if overall_cache.cached_tokens > 0 {
                    let reuse_label = if uncached == 0 {
                        "Full cache".to_owned()
                    } else {
                        let factor = (overall_cache.input_tokens as f64) / (uncached as f64);
                        format!("{factor:.2}× reuse")
                    };
                    let reuse_tip = format!(
                        "Effective input reuse ratio: {} total input / {} uncached fresh input.",
                        number(overall_cache.input_tokens),
                        number(uncached),
                    );
                    summary_chips.push((reuse_label, tone, reuse_tip));
                }
            } else if let Some(n) = cached["sum"].as_u64().filter(|&n| n > 0) {
                summary_chips.push((
                    format!("{} cached", compact_tokens(n)),
                    CACHED,
                    format!(
                        "{} reported (included in input)",
                        counted(n, "cached input token", "cached input tokens")
                    ),
                ));
            }
            if let Some(amount) = cost["sum"].as_u64() {
                let usd = amount as f64 / 1_000_000.0_f64;
                let cost_reported = cost["reported"].as_u64().unwrap_or(0);
                let label = if usd >= 1.0_f64 {
                    format!("${usd:.2} USD")
                } else {
                    format!("${usd:.4} USD")
                };
                let mut tip = format!(
                    "Reported charge: ${usd:.6} USD across {}",
                    counted(cost_reported, "call", "calls")
                );
                if cost_reported > 0 {
                    tip.push_str(&format!("\nAverage: ${:.5} USD / call", usd / cost_reported as f64));
                }
                if let Some(tot_tok) = totals["total_tokens"]["sum"].as_u64().filter(|&n| n > 0) {
                    tip.push_str(&format!(
                        "\nEffective: ${:.2} USD / 1M reported tokens",
                        usd * 1_000_000.0_f64 / tot_tok as f64
                    ));
                }
                summary_chips.push((label, p.amber, tip));
            } else if let (Some(tot_tok), Some(rep)) = (
                totals["total_tokens"]["sum"].as_u64().filter(|&n| n > 0),
                totals["total_tokens"]["reported"].as_u64().filter(|&n| n > 0),
            ) {
                let avg = tot_tok / rep;
                summary_chips.push((
                    format!("{}/call avg", compact_tokens(avg)),
                    p.muted,
                    format!(
                        "Average reported tokens per call: {} across {}.",
                        number(avg),
                        counted(rep, "call", "calls")
                    ),
                ));
            }

            let coverage: Vec<_> = [
                ("input_tokens", "Input"),
                ("cached_input_tokens", "Cached input"),
                ("output_tokens", "Output"),
            ]
            .into_iter()
            .filter(|(key, _)| !(*key == "cached_input_tokens" && stats.all_local_non_caching))
            .filter(|(key, _)| totals[*key]["reported"] != totals["total_tokens"]["reported"])
            .map(|(key, label)| {
                format!(
                    "{label}: {}/{}",
                    number(totals[key]["reported"].as_u64().unwrap_or(0)),
                    counted(sampled_calls, "call", "calls"),
                )
            })
            .collect();

            let ledger_text = if no_calls {
                "No model calls have run for this activity yet. Token usage, cache efficiency, and receipts will appear once calls are recorded.".to_owned()
            } else {
                let verified_part = if partial_window {
                    format!(
                        "Showing newest {} of {} ({} with tokens) · Loading full history…",
                        number(stats.loaded_calls),
                        counted(call_count, "call", "calls"),
                        number(totals["total_tokens"]["reported"].as_u64().unwrap_or(0)),
                    )
                } else if verifying && report["verified_completed_inputs"].is_null() {
                    format!(
                        "Tokens reported: {}/{} · Verifying details…",
                        number(totals["total_tokens"]["reported"].as_u64().unwrap_or(0)),
                        counted(call_count, "call", "calls"),
                    )
                } else {
                    format!(
                        "Tokens reported: {}/{} · {} verified",
                        number(totals["total_tokens"]["reported"].as_u64().unwrap_or(0)),
                        counted(call_count, "call", "calls"),
                        counted(
                            report["verified_completed_inputs"].as_u64().unwrap_or(0),
                            "input",
                            "inputs",
                        ),
                    )
                };
                let charge_part = if let Some(amount) = cost["sum"].as_u64() {
                    let cost_reported = cost["reported"].as_u64().unwrap_or(0);
                    let cost_missing = cost["missing"].as_u64().unwrap_or(0);
                    format!(
                        "Reported charge: {:.6} USD ({} reported · {} unreported)",
                        amount as f64 / 1_000_000.0_f64,
                        counted(cost_reported, "call", "calls"),
                        number(cost_missing),
                    )
                } else if call_count == 1 {
                    "Charge unreported (does not mean the call was free)".to_owned()
                } else {
                    "Charge unreported (does not mean the calls were free)".to_owned()
                };
                if coverage.is_empty() {
                    format!("{verified_part} · {charge_part}")
                } else {
                    format!("{verified_part} · {charge_part} · {}", coverage.join(" · "))
                }
            };

            let wide_gauge = ui.available_width() >= 580.0_f32;
            let draw_details = |ui: &mut Ui, show_header: bool| {
                ui.spacing_mut().item_spacing.y = 4.0_f32;
                if show_header {
                    let narrow_row = ui.available_width() < 580.0_f32;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("PROMPT CACHE & TOKEN EFFICIENCY")
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted)
                                .extra_letter_spacing(0.9_f32),
                        );
                        pill(ui, status_badge, tone, 46.0_f32).on_hover_text(hover.as_str());
                        if !narrow_row && !summary_chips.is_empty() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    for (label, col, tip) in summary_chips.iter().rev() {
                                        pill(ui, label, *col, 42.0_f32)
                                            .on_hover_text(tip.as_str());
                                    }
                                },
                            );
                        }
                    });
                    if narrow_row && !summary_chips.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            for (label, col, tip) in &summary_chips {
                                pill(ui, label, *col, 42.0_f32).on_hover_text(tip.as_str());
                            }
                        });
                    }
                } else if !summary_chips.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        for (label, col, tip) in &summary_chips {
                            pill(ui, label, *col, 42.0_f32).on_hover_text(tip.as_str());
                        }
                    });
                }

                if let Some(sparkline) = stats.sparkline.as_ref() {
                    if ui.available_width() >= 520.0_f32 {
                        let avail_w = ui.available_width();
                        let gap = 12.0_f32;
                        let left_w = ((avail_w - gap) * 0.54_f32).max(160.0_f32);
                        let right_w = (avail_w - gap - left_w).max(140.0_f32);
                        let prev_x = ui.spacing().item_spacing.x;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.x = prev_x;
                                ui.spacing_mut().item_spacing.y = 2.0_f32;
                                ui.set_width(left_w);
                                ui.set_max_width(left_w);
                                ui.label(
                                    RichText::new("TOKEN FLOW COMPOSITION")
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted)
                                        .extra_letter_spacing(0.7_f32),
                                );
                                paint_token_flow_strip(
                                    ui,
                                    cached_sum,
                                    fresh_input,
                                    direct_output,
                                    reasoning_sum,
                                    cache_writes,
                                );
                            });
                            ui.add_space(gap);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.x = prev_x;
                                ui.spacing_mut().item_spacing.y = 2.0_f32;
                                ui.set_width(right_w);
                                ui.set_max_width(right_w);
                                paint_cache_trajectory_sparkline(ui, sparkline, tone);
                            });
                        });
                    } else {
                        paint_token_flow_strip(
                            ui,
                            cached_sum,
                            fresh_input,
                            direct_output,
                            reasoning_sum,
                            cache_writes,
                        );
                        ui.add_space(2.0_f32);
                        paint_cache_trajectory_sparkline(ui, sparkline, tone);
                    }
                } else {
                    paint_token_flow_strip(
                        ui,
                        cached_sum,
                        fresh_input,
                        direct_output,
                        reasoning_sum,
                        cache_writes,
                    );
                }

                // Compact hairline + honest verification & charge ledger line.
                let line_y = ui.cursor().min.y;
                let line_x0 = ui.cursor().min.x;
                let line_x1 = line_x0 + ui.available_width().max(0.0_f32);
                if line_x1 > line_x0 {
                    ui.painter().line_segment(
                        [egui::pos2(line_x0, line_y), egui::pos2(line_x1, line_y)],
                        Stroke::new(0.7_f32, p.hairline),
                    );
                }
                ui.add_space(3.0_f32);
                if no_calls {
                    ui.add(
                        egui::Label::new(
                            RichText::new(ledger_text.as_str())
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(ledger_text.as_str())
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(ledger_text.as_str());
                }
            };

            if wide_gauge {
                ui.horizontal_top(|ui| {
                    paint_cache_arc_gauge(ui, overall_ratio, tone, hover.as_str());
                    ui.add_space(10.0_f32);
                    ui.vertical(|ui| {
                        ui.set_min_width((ui.available_width() - 2.0_f32).max(160.0_f32));
                        draw_details(ui, true);
                    });
                });
            } else {
                ui.horizontal(|ui| {
                    paint_cache_arc_gauge(ui, overall_ratio, tone, hover.as_str());
                    ui.add_space(8.0_f32);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("PROMPT CACHE & TOKEN EFFICIENCY")
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted)
                                .extra_letter_spacing(0.9_f32),
                        );
                        pill(ui, status_badge, tone, 46.0_f32).on_hover_text(hover.as_str());
                    });
                });
                ui.add_space(4.0_f32);
                draw_details(ui, false);
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        gauge_card.response.rect,
        8.0_f32,
        overall_ratio.map(|_| tone),
        p,
        dark,
    );
    if !calls.is_empty() && !by_actor.is_empty() {
        ui.add_space(8.0_f32);
        let draw_personas = |ui: &mut Ui, min_h: Option<f32>| -> f32 {
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                    section(
                        ui,
                        "Per-persona breakdown",
                        &counted(by_actor.len() as u64, "participant", "participants"),
                    );
                    let max_tok = stats.max_actor_tokens;
                    let max_calls = stats.max_actor_calls;
                    let any_cache_reported = stats.any_actor_cache_reported;
                    for (idx, (actor_str, actor_stats)) in by_actor.iter().enumerate() {
                        let actor = actor_str.as_str();
                        if idx > 0 {
                            ui.add_space(7.0_f32);
                        }
                        let raw_color = persona_color(actor);
                        let hue = p.ink(raw_color);
                        let name = persona_name(&personas, actor);
                        let epoch = persona_epoch_lookup(&personas, actor);
                        ui.horizontal_wrapped(|ui| {
                            let (sigil_rect, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(22.0_f32),
                                egui::Sense::hover(),
                            );
                            let fallback = design::PersonaSigilSpec::seeded(actor);
                            let spec = sigils.get(actor).unwrap_or(&fallback);
                            design::persona_sigil(ui, sigil_rect, name, raw_color, spec);
                            ui.label(RichText::new(name).strong().color(hue))
                                .on_hover_text(actor);
                            if let Some(ep) = epoch {
                                epoch_pill(ui, ep, raw_color);
                            }
                            let detail = if actor_stats.reported_tokens > 0 {
                                format!(
                                    "{} · {} tok ({} out)",
                                    counted(actor_stats.calls, "call", "calls"),
                                    number(actor_stats.total_tokens),
                                    number(actor_stats.output_tokens),
                                )
                            } else {
                                format!(
                                    "{} · tokens unreported",
                                    counted(actor_stats.calls, "call", "calls"),
                                )
                            };
                            ui.small(RichText::new(detail).color(p.muted));
                        });
                        let frac = if max_tok > 0 {
                            (actor_stats.total_tokens as f32 / max_tok as f32).clamp(0.02_f32, 1.0_f32)
                        } else {
                            (actor_stats.calls as f32 / max_calls).clamp(0.02_f32, 1.0_f32)
                        };
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 6.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 3.0_f32, p.field);
                        let fill = egui::Rect::from_min_size(
                            bar.min,
                            egui::vec2(bar.width() * frac, bar.height()),
                        );
                        ui.painter()
                            .rect_filled(fill, 3.0_f32, hue.gamma_multiply(0.82_f32));
                        ui.painter().rect_stroke(
                            bar,
                            3.0_f32,
                            Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                            egui::StrokeKind::Inside,
                        );

                        if any_cache_reported {
                            ui.add_space(3.0_f32);
                            let p_ratio = actor_stats.cache.ratio();
                            let p_tone = p_ratio.map_or(p.muted, |r| cache_tone(r, p.muted));
                            let p_pill = p_ratio
                                .map(cache_percent_label)
                                .unwrap_or_else(|| "Unreported".to_owned());
                            let p_hover = cache_hover_text(
                                &format!("{name} prompt cache efficiency"),
                                actor_stats.cache,
                            );
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Cache").size(11.5_f32).color(p.muted));
                                let bar_w =
                                    (ui.available_width() * 0.24_f32).clamp(44.0_f32, 76.0_f32);
                                cache_bar(ui, bar_w, 5.0_f32, p_ratio, p_tone, p_hover.as_str());
                                pill(ui, &p_pill, p_tone, 42.0_f32)
                                    .on_hover_text(p_hover.as_str());
                                if p_ratio.is_some() && ui.available_width() >= 96.0_f32 {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} / {} in",
                                                        number(actor_stats.cache.cached_tokens),
                                                        number(actor_stats.cache.input_tokens),
                                                    ))
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(p_hover.as_str());
                                        },
                                    );
                                }
                            });
                        }
                    }
                    let natural_h = ui.min_rect().height();
                    if let Some(target) = min_h {
                        if target.is_finite() && target > natural_h {
                            ui.expand_to_include_y(ui.min_rect().top() + target);
                        }
                    }
                    natural_h
                })
                .inner
        };
        let draw_kinds = |ui: &mut Ui, min_h: Option<f32>| -> f32 {
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                    let kind_subtitle = if partial_window {
                        format!(
                            "newest {} of {}",
                            number(stats.loaded_calls),
                            counted(call_count, "call", "calls"),
                        )
                    } else {
                        counted(calls.len() as u64, "call", "calls")
                    };
                    section(ui, "Call-kind breakdown", &kind_subtitle);
                    let kind_rows = [
                        ("Ordinary decisions", decisions, TEAL, init_calls),
                        ("Pre-decision appraisals", appraisals, theme::ACCENT, 0_u64),
                        ("Behavioral comparisons", comparisons, PURPLE, 0_u64),
                    ];
                    let total_calls = calls.len().max(1) as f64;
                    let strip_h = 9.0_f32;
                    let strip_r = 4_u8;
                    let (strip_rect, strip_resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), strip_h),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(strip_rect, strip_r, p.field);
                    let active: Vec<(u64, Color32)> = kind_rows
                        .iter()
                        .filter(|&&(_, stats, _, _)| stats.count > 0)
                        .map(|&(_, stats, tone, _)| (stats.count, tone))
                        .collect();
                    if !active.is_empty() && strip_rect.width() > 0.0_f32 {
                        let gap = 2.0_f32;
                        let total_gap = gap * active.len().saturating_sub(1) as f32;
                        let usable = (strip_rect.width() - total_gap).max(0.0_f32);
                        if usable > 0.0_f32 {
                            let min_seg = 4.0_f32.min(usable / active.len() as f32);
                            let raw: Vec<f32> = active
                                .iter()
                                .map(|&(count, _)| {
                                    (usable * (count as f64 / total_calls) as f32).max(min_seg)
                                })
                                .collect();
                            let raw_sum: f32 = raw.iter().sum();
                            let scale = if raw_sum > 0.0_f32 {
                                usable / raw_sum
                            } else {
                                0.0_f32
                            };
                            let mut x = strip_rect.left();
                            let last_idx = active.len() - 1;
                            for (idx, (&(_, tone), &w)) in active.iter().zip(&raw).enumerate() {
                                let right = if idx == last_idx {
                                    strip_rect.right()
                                } else {
                                    (x + (w * scale).max(1.0_f32)).min(strip_rect.right())
                                };
                                if right > x {
                                    let left_r = if idx == 0 { strip_r } else { 1_u8 };
                                    let right_r = if idx == last_idx { strip_r } else { 1_u8 };
                                    let corners = egui::CornerRadius {
                                        nw: left_r,
                                        sw: left_r,
                                        ne: right_r,
                                        se: right_r,
                                    };
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(x, strip_rect.top()),
                                            egui::pos2(right, strip_rect.bottom()),
                                        ),
                                        corners,
                                        p.ink(tone).gamma_multiply(0.86_f32),
                                    );
                                }
                                x = (right + gap).min(strip_rect.right());
                            }
                        }
                    }
                    ui.painter().rect_stroke(
                        strip_rect,
                        strip_r,
                        Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                        egui::StrokeKind::Inside,
                    );
                    strip_resp.on_hover_text(format!(
                        "Ordinary decisions: {} ({:.0}%)  ·  Pre-decision appraisals: {} ({:.0}%)  ·  Behavioral comparisons: {} ({:.0}%)",
                        decisions.count,
                        100.0_f64 * decisions.count as f64 / total_calls,
                        appraisals.count,
                        100.0_f64 * appraisals.count as f64 / total_calls,
                        comparisons.count,
                        100.0_f64 * comparisons.count as f64 / total_calls,
                    ));
                    ui.add_space(9.0_f32);
                    for (idx, (label, stats, tone, sub_init)) in kind_rows.into_iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(6.0_f32);
                        }
                        let ink = p.ink(tone);
                        let active_row = stats.count > 0;
                        let share = 100.0_f64 * stats.count as f64 / total_calls;
                        let share_label = if !active_row {
                            "0%".to_owned()
                        } else if share < 1.0_f64 {
                            "<1%".to_owned()
                        } else {
                            format!("{share:.0}%")
                        };
                        ui.horizontal(|ui| {
                            let (dot_rect, _) = ui.allocate_exact_size(
                                egui::vec2(10.0_f32, 18.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                dot_rect.center(),
                                3.5_f32,
                                if active_row {
                                    ink
                                } else {
                                    p.muted.gamma_multiply(0.5_f32)
                                },
                            );
                            let label_max_w = (ui.available_width() - 96.0_f32).max(64.0_f32);
                            ui.scope(|ui| {
                                ui.set_max_width(label_max_w);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(label)
                                            .strong()
                                            .color(if active_row { p.text } else { p.muted }),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(label);
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    pill(
                                        ui,
                                        &number(stats.count),
                                        if active_row { tone } else { p.muted },
                                        34.0_f32,
                                    );
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(share_label.as_str())
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    );
                                },
                            );
                        });
                        ui.add_space(2.0_f32);
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 5.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 2.5_f32, p.field);
                        if active_row {
                            let frac = (stats.count as f64 / total_calls) as f32;
                            let fill = egui::Rect::from_min_size(
                                bar.min,
                                egui::vec2(
                                    (bar.width() * frac).max(3.0_f32).min(bar.width()),
                                    bar.height(),
                                ),
                            );
                            ui.painter()
                                .rect_filled(fill, 2.5_f32, ink.gamma_multiply(0.84_f32));
                        }
                        ui.painter().rect_stroke(
                            bar,
                            2.5_f32,
                            Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                            egui::StrokeKind::Inside,
                        );
                        let detail = if !active_row {
                            if idx == 2 && workspace_assessments > 0 {
                                format!(
                                    "None in this activity · {} workspace-wide (see Character Lab)",
                                    counted(
                                        workspace_assessments as u64,
                                        "assessment",
                                        "assessments",
                                    ),
                                )
                            } else {
                                "No calls recorded in this activity".to_owned()
                            }
                        } else {
                            let tok_note = if stats.reported_tokens > 0 {
                                format!("{} tok", number(stats.tokens))
                            } else {
                                "tokens unreported".to_owned()
                            };
                            if sub_init > 0 {
                                format!("{tok_note} · incl. {sub_init} init")
                            } else {
                                tok_note
                            }
                        };
                        ui.add_space(1.0_f32);
                        ui.label(RichText::new(detail).size(11.5_f32).color(p.muted));
                    }
                    let natural_h = ui.min_rect().height();
                    if let Some(target) = min_h {
                        if target.is_finite() && target > natural_h {
                            ui.expand_to_include_y(ui.min_rect().top() + target);
                        }
                    }
                    natural_h
                })
                .inner
        };
        let split_avail_w = ui.available_width();
        if split_avail_w >= 680.0_f32 {
            let width_bucket = (split_avail_w / 4.0_f32).round() as i32;
            let split_h_id = ui.id().with(("usage-split-h", work, width_bucket));
            let prev_h = ui
                .ctx()
                .data(|d| d.get_temp::<f32>(split_h_id))
                .filter(|h| h.is_finite() && *h > 0.0_f32);
            let (mut left_h, mut right_h) = (0.0_f32, 0.0_f32);
            ui.columns(2, |cols| {
                left_h = draw_personas(&mut cols[0], prev_h);
                right_h = draw_kinds(&mut cols[1], prev_h.or(Some(left_h)));
            });
            let max_h = left_h.max(right_h);
            if max_h.is_finite() && max_h > 0.0_f32 {
                let _ = design::update_layout_height_bounded(ui.ctx(), split_h_id, max_h);
            }
        } else {
            draw_personas(ui, None);
            ui.add_space(8.0_f32);
            draw_kinds(ui, None);
        }
        ui.add_space(4.0_f32);
    }
    let gaps = stats.gaps;
    if gaps == 0 {
        *gaps_only = false;
    }
    if gaps > 0 {
        ui.add_space(2.0_f32);
        let accent = p.ink(theme::ACCENT);
        let label = if *gaps_only {
            "← Full usage report".to_owned()
        } else {
            format!("Inspect reporting gaps · {gaps}")
        };
        let button = egui::Button::new(
            RichText::new(label)
                .size(theme::SMALL_TEXT)
                .strong()
                .color(if *gaps_only { p.text } else { accent }),
        )
        .fill(if *gaps_only { p.selection } else { p.header })
        .stroke(Stroke::new(
            1.0_f32,
            if *gaps_only {
                p.accent
            } else {
                p.border.lerp_to_gamma(accent, 0.40_f32)
            },
        ))
        .corner_radius(6.0_f32);
        if ui
            .add(button)
            .on_hover_text(if *gaps_only {
                "Return to the full activity usage report"
            } else {
                "Filter the call list to calls missing token counts or verified inputs"
            })
            .clicked()
        {
            *gaps_only = !*gaps_only;
            *visible_calls = DEFAULT_VISIBLE_CALLS;
            *selected_call = if *gaps_only && gaps == 1 {
                stats
                    .gap_indices
                    .first()
                    .and_then(|&idx| calls.get(idx))
                    .and_then(|c| c["id"].as_str())
                    .map(str::to_owned)
            } else {
                None
            };
        }
    }
    ui.add_space(6.0_f32);
    design::divider_h(ui);
    ui.add_space(8.0_f32);
    if *gaps_only {
        ui.strong("Reporting gaps");
        ui.small("Calls missing token counts or verified inputs. The figures above still cover the whole activity.");
        ui.add_space(6.0_f32);
        return call_list(
            ui,
            calls,
            report_ptr,
            stats,
            verifying,
            &personas,
            sigils,
            selected_call,
            true,
            visible_calls,
            call_filter,
            filter_cache,
        );
    }
    let mut open = reasoning_receipts(ui, report, &personas, sigils);
    ui.add_space(10.0_f32);
    let sources = report["text_sources"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let images = report["verified_image_bytes_with_repeats"]
        .as_u64()
        .unwrap_or_default();
    let sources_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            section(
                ui,
                "Text supplied to verified calls",
                &counted(sources.len() as u64, "exact source", "exact sources"),
            );
            if sources.is_empty() {
                ui.label(
                    RichText::new(if verifying {
                        "Scanning verified sources…"
                    } else {
                        "No text resource bodies in the verified inputs."
                    })
                    .size(theme::SMALL_TEXT)
                    .color(p.muted),
                );
            } else {
                for (idx, source) in sources.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(5.0_f32);
                        design::divider_h(ui);
                        ui.add_space(5.0_f32);
                    }
                    let reference = s(source, "reference");
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if quiet_chip(ui, "Open ↗", reference) {
                                open = Some(reference.into());
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if let Some(path) = source["path"].as_str() {
                                        let hover = if reference.is_empty() || reference == path {
                                            path.to_owned()
                                        } else {
                                            format!("{path}\n{reference}")
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(path).strong().color(p.text),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(hover);
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(excerpt(reference, 44))
                                                    .monospace()
                                                    .color(p.text),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(reference);
                                    }
                                },
                            );
                        });
                    });
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  {}  ·  {}",
                            counted_value(&source["appearances"], "appearance", "appearances"),
                            counted_value(
                                &source["text_bytes_with_repeats"],
                                "byte supplied",
                                "bytes supplied",
                            ),
                            counted_value(
                                &source["unique_covered_bytes"],
                                "distinct byte covered",
                                "distinct bytes covered",
                            ),
                        ))
                        .size(11.5_f32)
                        .color(p.muted),
                    );
                }
            }
            if images > 0 {
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(4.0_f32);
                ui.label(
                    RichText::new(counted(
                        images,
                        "image byte supplied",
                        "image bytes supplied",
                    ))
                    .size(12.0_f32)
                    .color(p.muted),
                );
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        sources_card.response.rect,
        8.0_f32,
        None,
        p,
        dark,
    );
    if let Some(tools) = report["tool_results"].as_object().filter(|o| !o.is_empty()) {
        ui.add_space(10.0_f32);
        let tools_card = card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .shadow(p.shadow())
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                egui::CollapsingHeader::new(
                    RichText::new(format!(
                        "Local tool results and scans ({})",
                        tools.len()
                    ))
                    .strong(),
                )
                .id_salt(("usage-local-tools", work))
                .show(ui, |ui| {
                    for (idx, (tool, result)) in tools.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(5.0_f32);
                            design::divider_h(ui);
                            ui.add_space(5.0_f32);
                        }
                        ui.horizontal_wrapped(|ui| {
                            design::pill_tag(ui, tool, theme::BLUE, true, false);
                            ui.label(
                                RichText::new(counted_value(
                                    &result["results"],
                                    "result",
                                    "results",
                                ))
                                .size(theme::SMALL_TEXT)
                                .color(p.text),
                            );
                            for (key, singular, plural) in [
                                (
                                    "scanned_text_bytes",
                                    "text byte scanned",
                                    "text bytes scanned",
                                ),
                                (
                                    "scanned_revisions",
                                    "revision examined",
                                    "revisions examined",
                                ),
                            ] {
                                if let Some(measure) = result.get(key) {
                                    ui.label(
                                        RichText::new(counted_value(
                                            &measure["sum"],
                                            singular,
                                            plural,
                                        ))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                    if let Some(missing) =
                                        measure["missing"].as_u64().filter(|&n| n > 0)
                                    {
                                        ui.label(
                                            RichText::new(counted(
                                                missing,
                                                "missing count",
                                                "missing counts",
                                            ))
                                            .size(11.5_f32)
                                            .color(p.ink(theme::ACCENT)),
                                        );
                                    }
                                }
                            }
                        });
                    }
                });
            });
        design::specimen_card_chrome(
            ui.painter(),
            tools_card.response.rect,
            8.0_f32,
            None,
            p,
            dark,
        );
    }
    ui.add_space(10.0_f32);
    design::divider_h(ui);
    ui.add_space(8.0_f32);
    section(
        ui,
        "Call receipts",
        &format!("{} recorded", number(call_count)),
    );
    if calls.is_empty() {
        card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .shadow(p.shadow())
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No call receipts recorded yet. Model calls and their verified inputs will appear here once personas run on this activity.",
                        )
                        .color(p.muted),
                    )
                    .wrap(),
                );
            });
        open
    } else {
        call_list(
            ui,
            calls,
            report_ptr,
            stats,
            verifying,
            &personas,
            sigils,
            selected_call,
            false,
            visible_calls,
            call_filter,
            filter_cache,
        )
        .or(open)
    }
}

fn quiet_chip(ui: &mut Ui, label: &str, hover: &str) -> bool {
    let p = theme::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
        let btn = egui::Button::new(RichText::new(label).size(11.0_f32).color(p.muted))
            .fill(p.field)
            .stroke(Stroke::new(0.8_f32, p.hairline))
            .corner_radius(5)
            .min_size(egui::vec2(0.0_f32, 20.0_f32))
            .wrap_mode(egui::TextWrapMode::Extend);
        ui.add(btn)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover)
            .clicked()
    })
    .inner
}

fn call_state_tone(state: &str, muted: Color32) -> Color32 {
    match state {
        "completed" | "accepted" | "recorded" | "probe_complete" | "probe_completed" => {
            theme::GREEN
        }
        "provider_failed" | "probe_invalid" | "failed" | "rejected" | "error" | "probe_failed" => {
            theme::CORAL
        }
        "probe_dispatched" | "probe_prepared" | "running" | "dispatched" | "pending"
        | "prepared" | "responded" => theme::ACCENT,
        _ => muted,
    }
}

fn call_row_tooltip(id: &str, usage: &Value, chartable: bool) -> String {
    if chartable {
        let reasoning = reasoning_note(&usage["reasoning_tokens"])
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        format!(
            "{id}\n{}, including {} cached · {}{reasoning}\nClick to inspect details",
            counted_value(&usage["input_tokens"], "input token", "input tokens"),
            value(&usage["cached_input_tokens"]),
            counted_value(&usage["output_tokens"], "output token", "output tokens"),
        )
    } else {
        format!("{id}\nToken breakdown unreported\nClick to inspect details")
    }
}

#[allow(clippy::too_many_arguments)]
fn call_list(
    ui: &mut Ui,
    calls: &[Value],
    report_ptr: usize,
    stats: &ActivityStats,
    verifying: bool,
    personas: &HashMap<&str, (&str, Option<u64>)>,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    selected_call: &mut Option<String>,
    gaps_only: bool,
    visible_calls: &mut usize,
    call_filter: &mut String,
    filter_cache: &mut CallFilterCache,
) -> Option<String> {
    let mut open = None;
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let max = stats.max_tokens;
    let base_offset = (stats.call_count as usize).saturating_sub(calls.len());
    let chartable = |c: &Value| c["usage"]["input_tokens"].is_u64() && c["usage"]["output_tokens"].is_u64();
    let any_chartable = if gaps_only {
        stats.any_chartable_gaps
    } else {
        stats.any_chartable_all
    };
    let base_total = if gaps_only {
        stats.gap_indices.len()
    } else {
        calls.len()
    };

    let list_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            let show_filter = base_total > 20 || !call_filter.is_empty();
            if any_chartable || show_filter {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    if any_chartable {
                        for (label, color) in [
                            ("Fresh input", TEAL),
                            ("Cached input", CACHED),
                            ("Output", PURPLE),
                        ] {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                let (dot_r, _) = ui.allocate_exact_size(
                                    egui::vec2(7.0_f32, 13.0_f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot_r.center(), 3.0_f32, p.ink(color));
                                ui.label(
                                    RichText::new(label)
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted),
                                );
                            });
                        }
                    }
                    if show_filter {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            if !call_filter.is_empty()
                                && quiet_chip(ui, "×", "Clear call filter")
                            {
                                call_filter.clear();
                                *visible_calls = DEFAULT_VISIBLE_CALLS;
                            }
                            let resp = ui.add(
                                egui::TextEdit::singleline(call_filter)
                                    .desired_width(180.0_f32)
                                    .hint_text("Filter persona, status, #…"),
                            );
                            if resp.changed() {
                                *visible_calls = DEFAULT_VISIBLE_CALLS;
                            }
                        });
                    }
                });
                ui.add_space(6.0_f32);
            }

            let filter_trimmed = call_filter.trim();
            let filtered_indices: Option<&[usize]> = if filter_trimmed.is_empty() {
                None
            } else {
                let query_lower = filter_trimmed.to_lowercase();
                if filter_cache.report_ptr != report_ptr
                    || filter_cache.gaps_only != gaps_only
                    || filter_cache.query_lower != query_lower
                {
                    filter_cache.report_ptr = report_ptr;
                    filter_cache.gaps_only = gaps_only;
                    filter_cache.query_lower = query_lower.clone();
                    filter_cache.indices.clear();
                    let num_query = query_lower
                        .strip_prefix('#')
                        .unwrap_or(&query_lower)
                        .parse::<usize>()
                        .ok();
                    let mut check = |idx: usize| {
                        let call = &calls[idx];
                        if num_query.is_some_and(|n| n == base_offset + idx + 1) {
                            filter_cache.indices.push(idx);
                            return;
                        }
                        let actor = s(call, "actor");
                        let name = persona_name(personas, actor);
                        let id = s(call, "id");
                        let state_raw = s(call, "state");
                        let mode_raw = s(call, "mode");
                        if name.to_lowercase().contains(&query_lower)
                            || actor.to_lowercase().contains(&query_lower)
                            || id.to_lowercase().contains(&query_lower)
                            || state_raw.to_lowercase().contains(&query_lower)
                            || mode_raw.to_lowercase().contains(&query_lower)
                        {
                            filter_cache.indices.push(idx);
                        }
                    };
                    if gaps_only {
                        for &idx in &stats.gap_indices {
                            check(idx);
                        }
                    } else {
                        for idx in 0..calls.len() {
                            check(idx);
                        }
                    }
                }
                Some(filter_cache.indices.as_slice())
            };

            let total_matching = match filtered_indices {
                Some(slice) => slice.len(),
                None => base_total,
            };
            let limit = (*visible_calls).max(1);
            let mut render_indices: Vec<usize> = Vec::with_capacity(limit.min(total_matching));
            match filtered_indices {
                Some(slice) => {
                    render_indices.extend(slice.iter().copied().rev().take(limit));
                }
                None if gaps_only => {
                    render_indices.extend(stats.gap_indices.iter().copied().rev().take(limit));
                }
                None => {
                    render_indices.extend((0..calls.len()).rev().take(limit));
                }
            }

            let inner_w = ui.available_width();
            let wide_table = inner_w >= 620.0_f32;
            let col_gap = 8.0_f32;
            let num_w = if stats.call_count >= 1_000 {
                48.0_f32
            } else {
                38.0_f32
            };
            let persona_w = (inner_w * 0.22_f32).clamp(116.0_f32, 172.0_f32);
            let total_w = 72.0_f32;
            let status_w = 124.0_f32;
            let actions_w = 114.0_f32;
            let bar_w = (inner_w - num_w - persona_w - total_w - status_w - actions_w - col_gap * 5.0_f32 - 8.0_f32)
                .max(80.0_f32);

            if wide_table && !render_indices.is_empty() {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(4, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = col_gap;
                            ui.allocate_ui_with_layout(
                                egui::vec2(num_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("#", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(persona_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Persona", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(bar_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Token mix", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(total_w, 16.0_f32),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Total", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(status_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Status", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(actions_w, 16.0_f32),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Records", p.muted));
                                },
                            );
                        });
                    });
                ui.add_space(2.0_f32);
                design::divider_h(ui);
                ui.add_space(2.0_f32);
            }

            if render_indices.is_empty() {
                ui.label(
                    RichText::new("No calls match the current filter.")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
            }
            let mut shown_rows = 0usize;
            for i in render_indices {
                let call = &calls[i];
                if shown_rows > 0 {
                    ui.add_space(2.0_f32);
                    design::divider_h(ui);
                    ui.add_space(2.0_f32);
                }
                shown_rows += 1;
                let id = s(call, "id");
                let actor = s(call, "actor");
                let actor_name = persona_name(personas, actor);
                let call_num = base_offset + i + 1;
                let state_raw = s(call, "state");
                let state_label = title(state_raw);
                let state_tone = call_state_tone(state_raw, p.muted);
                let is_chartable = chartable(call);
                let total_str = call["usage"]["total_tokens"]
                    .as_u64()
                    .map(number)
                    .unwrap_or_else(|| "—".into());
                let total_col = if call["usage"]["total_tokens"].is_u64() {
                    p.text
                } else {
                    p.muted
                };
                let tip = call_row_tooltip(id, &call["usage"], is_chartable);
                let fallback_spec = design::PersonaSigilSpec::seeded(actor);
                let spec = sigils.get(actor).unwrap_or(&fallback_spec);

                ui.push_id(id, |ui| {
                    let expanded = selected_call.as_deref() == Some(id);
                    let hov_id = ui.id().with("call-row-hov");
                    let was_hovered = ui.data(|d| d.get_temp::<bool>(hov_id).unwrap_or(false));
                    let row_fill = if expanded {
                        p.selection
                            .gamma_multiply(if dark { 0.50_f32 } else { 0.40_f32 })
                    } else if was_hovered {
                        p.hover.gamma_multiply(0.70_f32)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let mut toggled = false;
                    let mut hovered_now = false;

                    egui::Frame::new()
                        .fill(row_fill)
                        .corner_radius(5)
                        .inner_margin(egui::Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if wide_table {
                                let row_h = 24.0_f32;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = col_gap;
                                    let click_group = ui
                                        .horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(num_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{} {}",
                                                                if expanded { "▾" } else { "▸" },
                                                                call_num
                                                            ))
                                                            .monospace()
                                                            .size(11.0_f32)
                                                            .color(if expanded {
                                                                p.accent
                                                            } else {
                                                                p.muted
                                                            }),
                                                        )
                                                        .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(persona_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                    let (sig_rect, _) = ui.allocate_exact_size(
                                                        egui::Vec2::splat(20.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    design::persona_sigil(
                                                        ui,
                                                        sig_rect,
                                                        actor_name,
                                                        persona_color(actor),
                                                        spec,
                                                    );
                                                    let mut name_rich =
                                                        RichText::new(actor_name).size(13.0_f32);
                                                    name_rich = if expanded {
                                                        name_rich.strong().color(p.text)
                                                    } else {
                                                        name_rich.color(p.text)
                                                    };
                                                    ui.add(
                                                        egui::Label::new(name_rich)
                                                            .truncate()
                                                            .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(bar_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    paint_token_bar_aligned(
                                                        ui,
                                                        &call["usage"],
                                                        call["transport_profile"].as_str(),
                                                        max,
                                                        bar_w,
                                                        is_chartable,
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(total_w, row_h),
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&total_str)
                                                                .monospace()
                                                                .size(11.5_f32)
                                                                .color(total_col),
                                                        )
                                                        .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(status_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    design::pill_tag(
                                                        ui,
                                                        &state_label,
                                                        state_tone,
                                                        false,
                                                        true,
                                                    );
                                                },
                                            );
                                        })
                                        .response;
                                    let interact = ui
                                        .interact(
                                            click_group.rect,
                                            ui.id().with("call-row-click"),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&tip);
                                    hovered_now = interact.hovered() || interact.has_focus();
                                    if interact.clicked() {
                                        toggled = true;
                                    }

                                    ui.allocate_ui_with_layout(
                                        egui::vec2(actions_w, row_h),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                                            if let Some(receipt) = call["receipt"].as_str() {
                                                if quiet_chip(
                                                    ui,
                                                    "Receipt",
                                                    &format!("Open provider receipt\n{receipt}"),
                                                ) {
                                                    open = Some(receipt.into());
                                                }
                                            }
                                            if call["mode"].is_string() {
                                                let snap = s(call, "snapshot");
                                                if quiet_chip(
                                                    ui,
                                                    "Input",
                                                    &format!("Open local input\n{snap}"),
                                                ) {
                                                    open = Some(snap.into());
                                                }
                                            }
                                        },
                                    );
                                });
                            } else {
                                let head_resp = ui
                                    .horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{} #{}",
                                                    if expanded { "▾" } else { "▸" },
                                                    call_num
                                                ))
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(if expanded { p.accent } else { p.muted }),
                                            )
                                            .selectable(false),
                                        );
                                        let (sig_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(20.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        design::persona_sigil(
                                            ui,
                                            sig_rect,
                                            actor_name,
                                            persona_color(actor),
                                            spec,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(actor_name)
                                                    .strong()
                                                    .size(13.0_f32)
                                                    .color(p.text),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        design::pill_tag(ui, &state_label, state_tone, false, true);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&total_str)
                                                            .monospace()
                                                            .size(11.5_f32)
                                                            .color(total_col),
                                                    )
                                                    .selectable(false),
                                                );
                                            },
                                        );
                                    })
                                    .response;
                                let interact = ui
                                    .interact(
                                        head_resp.rect,
                                        ui.id().with("call-row-click-narrow"),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(&tip);
                                hovered_now = interact.hovered() || interact.has_focus();
                                if interact.clicked() {
                                    toggled = true;
                                }
                                ui.add_space(4.0_f32);
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                                            if let Some(receipt) = call["receipt"].as_str() {
                                                if quiet_chip(
                                                    ui,
                                                    "Receipt",
                                                    &format!("Open provider receipt\n{receipt}"),
                                                ) {
                                                    open = Some(receipt.into());
                                                }
                                            }
                                            if call["mode"].is_string() {
                                                let snap = s(call, "snapshot");
                                                if quiet_chip(
                                                    ui,
                                                    "Input",
                                                    &format!("Open local input\n{snap}"),
                                                ) {
                                                    open = Some(snap.into());
                                                }
                                            }
                                            let narrow_bar_w =
                                                (ui.available_width() - 6.0_f32).max(64.0_f32);
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    if token_bar(
                                                        ui,
                                                        &call["usage"],
                                                        call["transport_profile"].as_str(),
                                                        max,
                                                        narrow_bar_w,
                                                        is_chartable,
                                                        &tip,
                                                    ) {
                                                        toggled = true;
                                                    }
                                                },
                                            );
                                        },
                                    );
                                });
                            }
                        });

                    if hovered_now != was_hovered {
                        ui.data_mut(|d| d.insert_temp(hov_id, hovered_now));
                        ui.ctx().request_repaint();
                    }
                    if toggled {
                        *selected_call = if expanded { None } else { Some(id.to_owned()) };
                    }

                    if selected_call.as_deref() == Some(id) {
                        ui.add_space(4.0_f32);
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(0.9_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  ·  {}  ·  {}",
                                            call_mode_label(call),
                                            time_label(call["created"].as_i64().unwrap_or_default()),
                                            connection(call)
                                        ))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                });
                                if call["receipt_problem"].is_string() {
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(
                                            "No provider measurements attributed to this call.",
                                        )
                                        .size(12.0_f32)
                                        .color(p.muted),
                                    );
                                } else {
                                    ui.add_space(3.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "Provider report: {}",
                                                call["reported_model"]
                                                    .as_str()
                                                    .unwrap_or("model unreported")
                                            ))
                                            .size(12.0_f32)
                                            .color(p.muted),
                                        );
                                        design::pill_tag(
                                            ui,
                                            call["reported_effort"]
                                                .as_str()
                                                .unwrap_or("effort unreported"),
                                            p.muted,
                                            true,
                                            false,
                                        );
                                    });
                                    let reasoning =
                                        reasoning_note(&call["usage"]["reasoning_tokens"])
                                            .map(|n| format!(" ({n})"))
                                            .unwrap_or_default();
                                    let ttl_write_sum = call["usage"]["cache_write_30m_input_tokens"]
                                        .as_u64()
                                        .unwrap_or(0)
                                        .saturating_add(
                                            call["usage"]["cache_write_12h_input_tokens"]
                                                .as_u64()
                                                .unwrap_or(0),
                                        );
                                    let cache_write_part = call["usage"]["cache_write_input_tokens"]
                                        .as_u64()
                                        .map(|w| w.max(ttl_write_sum))
                                        .or_else(|| (ttl_write_sum > 0).then_some(ttl_write_sum))
                                        .map(|w| format!("  ·  {} cache write", number(w)))
                                        .unwrap_or_default();
                                    let cost_part = call["usage"]["actual_cost_microusd"]
                                        .as_u64()
                                        .map(|micro| {
                                            let usd = micro as f64 / 1_000_000.0_f64;
                                            format!("  ·  ${usd:.6} USD")
                                        })
                                        .unwrap_or_default();
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} input  ·  {} cached{cache_write_part}  ·  {}{reasoning}{cost_part}",
                                            value(&call["usage"]["input_tokens"]),
                                            value(&call["usage"]["cached_input_tokens"]),
                                            counted_value(
                                                &call["usage"]["output_tokens"],
                                                "output token",
                                                "output tokens",
                                            ),
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.text),
                                    );
                                    let call_sources = call["sources"]
                                        .as_array()
                                        .map(Vec::as_slice)
                                        .unwrap_or_default();
                                    if !call_sources.is_empty() {
                                        ui.add_space(5.0_f32);
                                        design::divider_h(ui);
                                        ui.add_space(4.0_f32);
                                        for source in call_sources {
                                            let reference = s(source, "reference");
                                            let range =
                                                if let Some(range) = source["range"].as_array() {
                                                    format!("  ·  bytes {}–{}", range[0], range[1])
                                                } else {
                                                    String::new()
                                                };
                                            ui.horizontal_wrapped(|ui| {
                                                design::pill_tag(
                                                    ui,
                                                    s(source, "via"),
                                                    theme::BLUE,
                                                    true,
                                                    false,
                                                );
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{}{range}",
                                                        excerpt(reference, 42)
                                                    ))
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                                )
                                                .on_hover_text(reference);
                                            });
                                        }
                                    }
                                }
                            });
                    }

                    let evidence = s(call, "input_evidence");
                    if evidence != "verified_completed_input" && evidence != "pending_verification" {
                        ui.add_space(3.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            design::pill_tag(
                                ui,
                                &title(evidence),
                                theme::ACCENT,
                                false,
                                true,
                            );
                        });
                    }
                    for key in ["receipt_problem", "input_problem"] {
                        if let Some(reason) = call[key].as_str() {
                            ui.add_space(4.0_f32);
                            let wash = p.wash(theme::ACCENT);
                            let ink = p.ink_on(theme::ACCENT, wash);
                            egui::Frame::new()
                                .fill(wash)
                                .stroke(Stroke::new(0.9_f32, p.border_for(theme::ACCENT)))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_top(|ui| {
                                        theme::glyph(ui, Icon::Alert, ink);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(reason)
                                                    .size(theme::SMALL_TEXT)
                                                    .color(ink),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                        }
                    }
                });
            }
            let partial_window = verifying && base_offset > 0;
            if total_matching > shown_rows
                || partial_window
                || (limit > DEFAULT_VISIBLE_CALLS && total_matching > DEFAULT_VISIBLE_CALLS)
            {
                let remaining = total_matching.saturating_sub(shown_rows);
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                ui.horizontal_wrapped(|ui| {
                    let summary_label = if partial_window {
                        format!(
                            "Showing {} of {} loaded ({} total · loading full history…)",
                            number(shown_rows as u64),
                            number(total_matching as u64),
                            counted(stats.call_count, "call", "calls"),
                        )
                    } else {
                        format!(
                            "Showing {} of {} (newest first)",
                            number(shown_rows as u64),
                            counted(total_matching as u64, "call", "calls"),
                        )
                    };
                    ui.label(RichText::new(summary_label).size(11.5_f32).color(p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        if limit > DEFAULT_VISIBLE_CALLS
                            && quiet_chip(
                                ui,
                                &format!("Latest {DEFAULT_VISIBLE_CALLS}"),
                                "Collapse back to the most recent calls",
                            )
                        {
                            *visible_calls = DEFAULT_VISIBLE_CALLS;
                        }
                        if remaining > CALL_PAGE_STEP {
                            let big = remaining.min(CALL_PAGE_BIG_STEP);
                            if quiet_chip(
                                ui,
                                &format!("Show {} more", number(big as u64)),
                                "Expand the visible call window",
                            ) {
                                *visible_calls = visible_calls.saturating_add(big);
                            }
                        }
                        if remaining > 0 {
                            let step = remaining.min(CALL_PAGE_STEP);
                            if quiet_chip(
                                ui,
                                &format!("Show {} more", number(step as u64)),
                                "Load additional calls into view",
                            ) {
                                *visible_calls = visible_calls.saturating_add(step);
                            }
                        }
                    });
                });
            }
        });
    design::specimen_card_chrome(ui.painter(), list_card.response.rect, 8.0_f32, None, p, dark);
    open
}

const CACHED: Color32 = Color32::from_rgb(102, 154, 208);

fn paint_token_bar_aligned(
    ui: &mut Ui,
    usage: &Value,
    transport_profile: Option<&str>,
    max: u64,
    width: f32,
    is_chartable: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let bar_w = width.max(24.0_f32);
    let (bounds, response) =
        ui.allocate_exact_size(egui::vec2(bar_w, 16.0_f32), egui::Sense::hover());
    let track = egui::Rect::from_center_size(bounds.center(), egui::vec2(bar_w, 9.0_f32));
    let radius = 4_u8;
    let painter = ui.painter();
    painter.rect_filled(track, radius, p.field);
    if is_chartable {
        let norm = normalize_receipt_usage(transport_profile.unwrap_or(""), usage);
        if let (Some(input), Some(output)) = (norm.input_tokens, norm.output_tokens) {
            let cached = norm.cached_input_tokens.unwrap_or(0).min(input);
            let fresh = input.saturating_sub(cached);
            let segments: Vec<(u64, Color32)> = [(fresh, TEAL), (cached, CACHED), (output, PURPLE)]
                .into_iter()
                .filter(|&(tokens, _)| tokens > 0)
                .collect();
            if !segments.is_empty() && max > 0 {
                let clip = painter.clip_rect().intersect(track);
                if clip.width() > 0.0_f32 && clip.height() > 0.0_f32 {
                    let clipped = painter.with_clip_rect(clip);
                    let mut x = track.left();
                    let last_idx = segments.len() - 1;
                    for (idx, &(tokens, color)) in segments.iter().enumerate() {
                        let seg_w = (bar_w * (tokens as f64 / max as f64) as f32).max(1.5_f32);
                        let right = (x + seg_w).min(track.right());
                        if right > x {
                            let lr = if idx == 0 { radius } else { 0_u8 };
                            let rr = if idx == last_idx { radius } else { 0_u8 };
                            clipped.rect_filled(
                                egui::Rect::from_min_max(
                                    egui::pos2(x, track.top()),
                                    egui::pos2(right, track.bottom()),
                                ),
                                egui::CornerRadius {
                                    nw: lr,
                                    sw: lr,
                                    ne: rr,
                                    se: rr,
                                },
                                p.ink(color).gamma_multiply(0.88_f32),
                            );
                        }
                        x = right;
                        if x >= track.right() {
                            break;
                        }
                    }
                }
            }
        }
    }
    painter.rect_stroke(
        track,
        radius,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );
    response
}

fn token_bar(
    ui: &mut Ui,
    usage: &Value,
    transport_profile: Option<&str>,
    max: u64,
    width: f32,
    is_chartable: bool,
    tip: &str,
) -> bool {
    let resp = paint_token_bar_aligned(ui, usage, transport_profile, max, width, is_chartable);
    ui.interact(
        resp.rect,
        ui.id().with("token-bar-click"),
        egui::Sense::click(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(tip)
    .clicked()
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0_f64)
    } else if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0_f64)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0_f64)
    } else {
        format!("{bytes} B")
    }
}

fn storage_view(ui: &mut Ui, report: &Value, verifying: bool) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let all = &report["distinct_object_payload"];
    let known_bytes = report["known_workspace_file_bytes"].as_u64();
    let payload_bytes = all["payload_bytes"].as_u64();
    let distinct_objects = all["distinct_objects"].as_u64();
    let outputs = &report["private_provider_output"];
    let private_receipts = outputs["receipts"].as_u64().unwrap_or(0);
    let private_bytes = outputs["payload_bytes"].as_u64().unwrap_or(0);

    let known_display = known_bytes.map(human_bytes).unwrap_or_else(|| "Unreported".into());
    let known_sub = known_bytes.map(|b| format!("{} bytes on disk", number(b)));
    let payload_display = payload_bytes.map(human_bytes).unwrap_or_else(|| {
        if verifying {
            "Measuring…".into()
        } else {
            "Unreported".into()
        }
    });
    let payload_sub = match (payload_bytes, distinct_objects) {
        (Some(b), Some(o)) => Some(format!(
            "{} B · {}",
            number(b),
            counted(o, "distinct object", "distinct objects")
        )),
        (Some(b), None) => Some(format!("{} bytes", number(b))),
        _ if verifying => Some("Scanning retained objects…".to_owned()),
        _ => None,
    };

    let (third_label, third_val, third_color, third_sub) = if private_receipts > 0 {
        (
            "Private outputs",
            human_bytes(private_bytes),
            theme::ACCENT,
            Some(format!(
                "{} B · {}",
                number(private_bytes),
                counted(private_receipts, "receipt", "receipts")
            )),
        )
    } else if let (Some(k), Some(r)) = (known_bytes, payload_bytes) {
        let overhead = k.saturating_sub(r);
        let pct = if k > 0 {
            100.0_f64 * (r as f64) / (k as f64)
        } else {
            0.0_f64
        };
        (
            "SQLite indexes & WAL",
            human_bytes(overhead),
            p.amber,
            Some(format!("{pct:.0}% object payload density")),
        )
    } else if verifying {
        (
            "Distinct objects",
            "Measuring…".to_owned(),
            theme::BLUE,
            Some("Scanning object store…".to_owned()),
        )
    } else {
        (
            "Distinct objects",
            value(&all["distinct_objects"]),
            theme::BLUE,
            Some("Content-addressed store".to_owned()),
        )
    };

    let stat_cols = if ui.available_width() >= 640.0_f32 { 3 } else { 1 };
    if stat_cols == 3 {
        ui.columns(3, |cols| {
            fact(&mut cols[0], "Workspace files", known_display.clone(), TEAL, known_sub.as_deref());
            fact(&mut cols[1], "Retained objects", payload_display.clone(), PURPLE, payload_sub.as_deref());
            fact(&mut cols[2], third_label, third_val.clone(), third_color, third_sub.as_deref());
        });
    } else {
        fact(ui, "Workspace files", known_display, TEAL, known_sub.as_deref());
        ui.add_space(6.0_f32);
        fact(ui, "Retained objects", payload_display, PURPLE, payload_sub.as_deref());
        ui.add_space(6.0_f32);
        fact(ui, third_label, third_val, third_color, third_sub.as_deref());
    }

    let unknown = report["workspace_files_with_unknown_size"]
        .as_u64()
        .unwrap_or(0);
    if unknown > 0 {
        ui.add_space(4.0_f32);
        ui.weak(format!(
            "{} unavailable.",
            counted(
                unknown,
                "workspace file size is",
                "workspace file sizes are",
            ),
        ));
    }

    ui.add_space(10.0_f32);

    // Visual Storage Allocation Instrument — proportional segmented spectrum + role breakdown bars
    let roles_meta: [(&str, &str, Color32); 7] = [
        ("head_asset_content", "Current asset contents", TEAL),
        ("all_retained_asset_content", "All retained asset contents", theme::BLUE),
        ("asset_revision_metadata", "Asset names, versions & qualifications", PURPLE),
        ("request_snapshots", "Recorded decision inputs", theme::ACCENT),
        ("provider_responses", "Provider responses", p.amber),
        ("provider_receipts", "Provider receipts", CACHED),
        ("event_records", "Event records", Color32::from_rgb(132, 198, 152)),
    ];
    let role_entries: Vec<(&str, Color32, Option<u64>, Option<u64>)> = roles_meta
        .iter()
        .map(|&(key, label, tone)| {
            let role = &report["overlapping_payload_roles"][key];
            (
                label,
                tone,
                role["payload_bytes"].as_u64(),
                role["distinct_objects"].as_u64(),
            )
        })
        .collect();
    let role_sum: u64 = role_entries.iter().filter_map(|e| e.2).sum();
    let role_max: u64 = role_entries.iter().filter_map(|e| e.2).max().unwrap_or(0);

    let alloc_resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            section(
                ui,
                "Retained payload allocation",
                if verifying && payload_bytes.is_none() {
                    "Verifying details…"
                } else {
                    "Roles can share deduplicated content-addressed bytes"
                },
            );

            // Segmented proportion strip across non-zero roles
            let strip_h = 11.0_f32;
            let strip_r = 4_u8;
            let (strip_rect, strip_resp) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), strip_h),
                egui::Sense::hover(),
            );
            ui.painter().rect_filled(strip_rect, strip_r, p.field);
            let nonzero: Vec<(u64, Color32, &str)> = role_entries
                .iter()
                .filter_map(|&(label, tone, bytes, _)| {
                    bytes.filter(|&b| b > 0).map(|b| (b, tone, label))
                })
                .collect();
            if !nonzero.is_empty() && role_sum > 0 && strip_rect.width() > 0.0_f32 {
                let gap = 2.0_f32;
                let total_gap = gap * nonzero.len().saturating_sub(1) as f32;
                let usable = (strip_rect.width() - total_gap).max(0.0_f32);
                let min_seg = 4.0_f32.min(usable / nonzero.len() as f32);
                let raw: Vec<f32> = nonzero
                    .iter()
                    .map(|&(bytes, _, _)| {
                        (usable * (bytes as f64 / role_sum as f64) as f32).max(min_seg)
                    })
                    .collect();
                let raw_sum: f32 = raw.iter().sum();
                let scale = if raw_sum > 0.0_f32 {
                    usable / raw_sum
                } else {
                    0.0_f32
                };
                let mut x = strip_rect.left();
                let last_idx = nonzero.len() - 1;
                for (idx, (&(_, tone, _), &w)) in nonzero.iter().zip(&raw).enumerate() {
                    let right = if idx == last_idx {
                        strip_rect.right()
                    } else {
                        (x + (w * scale).max(1.0_f32)).min(strip_rect.right())
                    };
                    if right > x {
                        let lr = if idx == 0 { strip_r } else { 1_u8 };
                        let rr = if idx == last_idx { strip_r } else { 1_u8 };
                        ui.painter().rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(x, strip_rect.top()),
                                egui::pos2(right, strip_rect.bottom()),
                            ),
                            egui::CornerRadius {
                                nw: lr,
                                sw: lr,
                                ne: rr,
                                se: rr,
                            },
                            p.ink(tone).gamma_multiply(0.86_f32),
                        );
                    }
                    x = (right + gap).min(strip_rect.right());
                }
            }
            ui.painter().rect_stroke(
                strip_rect,
                strip_r,
                Stroke::new(0.6_f32, p.border.gamma_multiply(0.7_f32)),
                egui::StrokeKind::Inside,
            );
            let tip_lines: Vec<String> = nonzero
                .iter()
                .map(|&(b, _, label)| {
                    let pct = 100.0_f64 * b as f64 / role_sum.max(1) as f64;
                    format!("{label}: {} ({pct:.1}%)", human_bytes(b))
                })
                .collect();
            if !tip_lines.is_empty() {
                strip_resp.on_hover_text(tip_lines.join("\n"));
            }

            ui.add_space(12.0_f32);
            let draw_role = |ui: &mut Ui, label: &str, tone: Color32, bytes: Option<u64>, objs: Option<u64>| {
                let ink = p.ink(tone);
                let active_bytes = bytes.unwrap_or(0);
                let has_bytes = active_bytes > 0;
                ui.horizontal(|ui| {
                    let (dot_r, _) =
                        ui.allocate_exact_size(egui::vec2(10.0_f32, 16.0_f32), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot_r.center(),
                        3.5_f32,
                        if has_bytes {
                            ink
                        } else {
                            p.muted.gamma_multiply(0.45_f32)
                        },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .strong()
                                .size(12.5_f32)
                                .color(if has_bytes { p.text } else { p.muted }),
                        )
                        .truncate(),
                    )
                    .on_hover_text(label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let human = bytes.map(human_bytes).unwrap_or_else(|| "—".into());
                        let exact = bytes
                            .map(|b| format!("{} B", number(b)))
                            .unwrap_or_else(|| "Unreported".into());
                        ui.label(
                            RichText::new(human)
                                .monospace()
                                .size(11.5_f32)
                                .strong()
                                .color(if has_bytes { ink } else { p.muted }),
                        )
                        .on_hover_text(exact);
                    });
                });
                ui.add_space(2.0_f32);
                let (bar, bar_resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 5.5_f32),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(bar, 2.5_f32, p.field);
                if has_bytes && role_max > 0 {
                    let frac = (active_bytes as f64 / role_max as f64) as f32;
                    let fill = egui::Rect::from_min_size(
                        bar.min,
                        egui::vec2((bar.width() * frac).max(3.0_f32).min(bar.width()), bar.height()),
                    );
                    ui.painter()
                        .rect_filled(fill, 2.5_f32, ink.gamma_multiply(0.84_f32));
                }
                ui.painter().rect_stroke(
                    bar,
                    2.5_f32,
                    Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                    egui::StrokeKind::Inside,
                );
                let meta_str = match (bytes, objs) {
                    (Some(b), Some(o)) => format!(
                        "{} bytes · {}",
                        number(b),
                        counted(o, "object", "objects")
                    ),
                    (Some(b), None) => format!("{} bytes", number(b)),
                    _ if verifying => "Measuring…".to_owned(),
                    _ => "Unreported".to_owned(),
                };
                bar_resp.on_hover_text(format!("{label}\n{meta_str}"));
                ui.label(RichText::new(meta_str).size(11.0_f32).color(p.muted));
            };

            let two_cols = ui.available_width() >= 680.0_f32;
            if two_cols {
                let split = role_entries.len().div_ceil(2);
                let (left, right) = role_entries.split_at(split);
                ui.columns(2, |cols| {
                    for (idx, &(label, tone, bytes, objs)) in left.iter().enumerate() {
                        if idx > 0 {
                            cols[0].add_space(8.0_f32);
                        }
                        draw_role(&mut cols[0], label, tone, bytes, objs);
                    }
                    for (idx, &(label, tone, bytes, objs)) in right.iter().enumerate() {
                        if idx > 0 {
                            cols[1].add_space(8.0_f32);
                        }
                        draw_role(&mut cols[1], label, tone, bytes, objs);
                    }
                });
            } else {
                for (idx, &(label, tone, bytes, objs)) in role_entries.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(8.0_f32);
                    }
                    draw_role(ui, label, tone, bytes, objs);
                }
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        alloc_resp.response.rect,
        8.0_f32,
        None,
        p,
        dark,
    );

    // Database & observed staging files card (visible immediately, proportional bars)
    let db_files = report["database_files_and_observed_staging"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !db_files.is_empty() {
        ui.add_space(10.0_f32);
        let max_db_bytes = db_files
            .iter()
            .filter_map(|f| f["bytes"].as_u64())
            .max()
            .unwrap_or(0);
        let db_resp = card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                section(
                    ui,
                    "Database & staging files",
                    &counted(db_files.len() as u64, "observed file", "observed files"),
                );
                for (idx, file) in db_files.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0_f32);
                    }
                    let full_path = s(file, "path");
                    let name = Path::new(full_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(full_path);
                    let state = s(file, "state");
                    let bytes = file["bytes"].as_u64();
                    let tone = if name.ends_with(".sqlite") || name.ends_with(".db") {
                        TEAL
                    } else if name.contains("wal") || name.contains("shm") {
                        p.amber
                    } else {
                        PURPLE
                    };
                    let ink = p.ink(tone);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).monospace().size(12.0_f32).strong())
                            .on_hover_text(full_path);
                        if !state.is_empty() {
                            pill(ui, state, p.muted, 40.0_f32);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(b) = bytes {
                                ui.label(
                                    RichText::new(format!("{}  ({} B)", human_bytes(b), number(b)))
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(ink),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Unreported")
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                    });
                    if let Some(b) = bytes.filter(|&b| b > 0 && max_db_bytes > 0) {
                        ui.add_space(2.0_f32);
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 4.5_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 2.0_f32, p.field);
                        let frac = (b as f64 / max_db_bytes as f64) as f32;
                        let fill = egui::Rect::from_min_size(
                            bar.min,
                            egui::vec2(
                                (bar.width() * frac).max(3.0_f32).min(bar.width()),
                                bar.height(),
                            ),
                        );
                        ui.painter()
                            .rect_filled(fill, 2.0_f32, ink.gamma_multiply(0.80_f32));
                    }
                }
            });
        design::specimen_card_chrome(
            ui.painter(),
            db_resp.response.rect,
            8.0_f32,
            None,
            p,
            dark,
        );
    }

    ui.add_space(8.0_f32);
    ui.small("External working files, unlisted backups, provider-side storage and earlier peak temporary space are unmeasured.");
}
