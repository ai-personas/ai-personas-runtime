use super::{
    ChangeKind, FileRevision, FileRevisionLedger, FileSnapshotRef, RevisionSource,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

#[derive(Clone, Default)]
struct CachedInvocation {
    rationale: String,
    op_tools: HashMap<String, String>,
}

#[derive(Clone)]
struct LastAssetState {
    snapshot: FileSnapshotRef,
    origin_decision: Option<String>,
    origin_operation: Option<String>,
    retired: bool,
}

#[derive(Clone)]
struct LastPathState {
    snapshot: FileSnapshotRef,
    asset_id: Option<String>,
}

#[derive(Deserialize)]
struct AssetBodyLite {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    blob: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    last_content_author: Option<String>,
    #[serde(default)]
    organized_by: Option<String>,
    #[serde(default)]
    organization_reason: Option<String>,
    #[serde(default)]
    organized_in_work: Option<String>,
    #[serde(default)]
    work: Option<String>,
    #[serde(default)]
    origin_decision: Option<String>,
    #[serde(default)]
    origin_operation: Option<String>,
    #[serde(default)]
    retired: bool,
    #[serde(default)]
    resource: Option<ResourceSummaryLite>,
}

#[derive(Deserialize)]
struct ResourceSummaryLite {
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize)]
struct InvResponseLite {
    #[serde(default)]
    asset_maintenance: Option<ReasonLite>,
    #[serde(default)]
    work: Option<ReasonLite>,
    #[serde(default)]
    continuation: Option<ContinuationLite>,
    #[serde(default)]
    operations: Vec<OpLite>,
}

#[derive(Deserialize)]
struct ReasonLite {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct ContinuationLite {
    #[serde(default)]
    purpose: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct OpLite {
    #[serde(default)]
    id: String,
    #[serde(default)]
    tool: String,
}

#[derive(Deserialize)]
struct DeliveryBodyLite {
    #[serde(default)]
    artifacts: Vec<String>,
}

#[derive(Deserialize)]
struct DeliveryEventLite {
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    record: Option<DeliveryBodyLite>,
}

#[derive(Deserialize)]
struct ToolEventLite {
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    result: Option<String>,
}

struct PendingAssetRow {
    rowid: i64,
    asset_id: String,
    revision: i64,
    created: i64,
    invocation_id: Option<String>,
    inv_rowid: Option<i64>,
    inv_actor: Option<String>,
    inv_work: Option<String>,
    inv_response_digest: Option<String>,
    path: String,
    blob_digest: String,
    owner: Option<String>,
    last_content_author: Option<String>,
    organized_by: Option<String>,
    organization_reason: Option<String>,
    organized_in_work: Option<String>,
    body_work: Option<String>,
    origin_decision: Option<String>,
    origin_operation: Option<String>,
    retired: bool,
    resource_summary: Option<String>,
    blob_bytes: Option<u64>,
    blob_media: String,
}

struct PendingWorkspaceRow {
    seq: i64,
    created: i64,
    work_id: String,
    actor: String,
    invocation_id: Option<String>,
    inv_rowid: Option<i64>,
    inv_response_digest: Option<String>,
    tool: String,
    path: String,
    blob_digest: String,
    bytes: Option<u64>,
    media: String,
    replacements: Option<u64>,
}

enum PendingEntry {
    Asset(PendingAssetRow),
    Workspace(PendingWorkspaceRow),
}

impl PendingEntry {
    fn sort_key(&self) -> (i64, i64, u8, i64) {
        match self {
            Self::Asset(a) => (a.created, a.inv_rowid.unwrap_or(0), 0, a.rowid),
            Self::Workspace(w) => (w.created, w.inv_rowid.unwrap_or(0), 1, w.seq),
        }
    }
}

fn normalize_path_key(path: &str) -> String {
    let trimmed = path.trim();
    trimmed.strip_prefix("./").unwrap_or(trimmed).to_owned()
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn non_negative_u64(val: Option<i64>) -> Option<u64> {
    val.and_then(|n| u64::try_from(n).ok())
}

fn parse_delivery_handle(handle: &str) -> Option<(&str, i64)> {
    let rest = handle.strip_prefix("delivery:")?;
    let (id, rev_str) = rest.rsplit_once('@')?;
    let rev = rev_str.parse::<i64>().ok()?;
    if id.is_empty() {
        return None;
    }
    Some((id, rev))
}

/// Off-thread incremental tracker for file revisions across retained library
/// assets and workspace file edits. Never run on the UI thread.
pub struct LedgerTracker {
    initialized: bool,
    generation: u64,
    max_version_rowid: i64,
    max_event_seq: i64,
    next_id: u64,
    next_sort_order: i64,
    revisions: Arc<Vec<FileRevision>>,
    by_persona: BTreeMap<String, Vec<usize>>,
    by_path: BTreeMap<String, Vec<usize>>,
    by_asset_rev: HashMap<(String, i64), usize>,
    by_asset_handle: HashMap<String, usize>,
    last_by_asset: HashMap<String, LastAssetState>,
    last_by_path: HashMap<String, LastPathState>,
    workspace_path_rev: HashMap<String, u32>,
    registered_keys: HashSet<(String, String, String)>,
    deliveries_by_asset: HashMap<String, Vec<String>>,
    seen_deliveries: HashSet<String>,
    invocation_cache: HashMap<String, CachedInvocation>,
}

impl Default for LedgerTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl LedgerTracker {
    pub fn new() -> Self {
        Self {
            initialized: false,
            generation: 0,
            max_version_rowid: 0,
            max_event_seq: 0,
            next_id: 1,
            next_sort_order: 1,
            revisions: Arc::new(Vec::new()),
            by_persona: BTreeMap::new(),
            by_path: BTreeMap::new(),
            by_asset_rev: HashMap::new(),
            by_asset_handle: HashMap::new(),
            last_by_asset: HashMap::new(),
            last_by_path: HashMap::new(),
            workspace_path_rev: HashMap::new(),
            registered_keys: HashSet::new(),
            deliveries_by_asset: HashMap::new(),
            seen_deliveries: HashSet::new(),
            invocation_cache: HashMap::new(),
        }
    }

    pub fn refresh(&mut self, conn: &Connection) -> Result<Option<Arc<FileRevisionLedger>>, String> {
        let cur_max_ver: i64 = conn
            .prepare_cached("SELECT COALESCE(MAX(rowid), 0) FROM versions")
            .and_then(|mut stmt| stmt.query_row([], |r| r.get(0)))
            .map_err(|e| format!("failed reading versions cursor: {e}"))?;
        let cur_max_evt: i64 = conn
            .prepare_cached("SELECT COALESCE(MAX(seq), 0) FROM events")
            .and_then(|mut stmt| stmt.query_row([], |r| r.get(0)))
            .map_err(|e| format!("failed reading events cursor: {e}"))?;

        if !self.initialized {
            self.load_initial(conn, cur_max_ver, cur_max_evt)?;
            return Ok(Some(self.publish()));
        }

        if cur_max_ver <= self.max_version_rowid && cur_max_evt <= self.max_event_seq {
            return Ok(None);
        }

        let changed = self.load_incremental(conn, cur_max_ver, cur_max_evt)?;
        if !changed {
            return Ok(None);
        }

        Ok(Some(self.publish()))
    }

    fn load_initial(
        &mut self,
        conn: &Connection,
        cur_max_ver: i64,
        cur_max_evt: i64,
    ) -> Result<(), String> {
        self.load_all_deliveries(conn, cur_max_ver)?;
        let assets = self.query_assets_initial(conn, cur_max_ver)?;
        let workspace = self.query_workspace_initial(conn, cur_max_evt)?;
        self.ingest_batch(conn, assets, workspace)?;
        self.max_version_rowid = cur_max_ver;
        self.max_event_seq = cur_max_evt;
        self.initialized = true;
        Ok(())
    }

    fn load_incremental(
        &mut self,
        conn: &Connection,
        cur_max_ver: i64,
        cur_max_evt: i64,
    ) -> Result<bool, String> {
        let assets = if cur_max_ver > self.max_version_rowid {
            self.query_assets_incremental(conn, self.max_version_rowid, cur_max_ver)?
        } else {
            Vec::new()
        };

        let (workspace, deliveries_changed) = if cur_max_evt > self.max_event_seq {
            self.query_events_incremental(conn, self.max_event_seq, cur_max_evt)?
        } else {
            (Vec::new(), false)
        };

        self.max_version_rowid = self.max_version_rowid.max(cur_max_ver);
        self.max_event_seq = self.max_event_seq.max(cur_max_evt);

        if assets.is_empty() && workspace.is_empty() && !deliveries_changed {
            return Ok(false);
        }

        let ingested_any = self.ingest_batch(conn, assets, workspace)?;
        Ok(ingested_any || deliveries_changed)
    }

    fn load_all_deliveries(&mut self, conn: &Connection, max_rowid: i64) -> Result<(), String> {
        let mut stmt = conn
            .prepare_cached(
                "SELECT v.id, v.revision, CAST(vo.bytes AS TEXT)
                 FROM versions v
                 JOIN objects vo ON vo.digest = v.digest
                 WHERE v.kind = 'delivery' AND v.rowid <= ?1
                 ORDER BY v.rowid ASC",
            )
            .map_err(|e| format!("failed preparing deliveries query: {e}"))?;
        let mut rows = stmt
            .query([max_rowid])
            .map_err(|e| format!("failed querying deliveries: {e}"))?;
        while let Some(row) = rows
            .next()
            .map_err(|e| format!("failed reading delivery row: {e}"))?
        {
            let id: String = row
                .get(0)
                .map_err(|e| format!("delivery id decode error: {e}"))?;
            let rev: i64 = row
                .get(1)
                .map_err(|e| format!("delivery revision decode error: {e}"))?;
            let text: String = row
                .get(2)
                .map_err(|e| format!("delivery body decode error: {e}"))?;
            let delivery_ref = format!("delivery:{id}@{rev}");
            if let Ok(parsed) = serde_json::from_str::<DeliveryBodyLite>(&text) {
                self.record_delivery(&delivery_ref, parsed.artifacts);
            }
        }
        Ok(())
    }

    fn record_delivery(&mut self, delivery_ref: &str, artifacts: Vec<String>) -> bool {
        if !self.seen_deliveries.insert(delivery_ref.to_owned()) {
            return false;
        }
        let mut mutated_existing = false;
        for asset_ref in artifacts {
            let refs = self
                .deliveries_by_asset
                .entry(asset_ref.clone())
                .or_default();
            if !refs.iter().any(|existing| existing == delivery_ref) {
                refs.push(delivery_ref.to_owned());
            }
            if let Some(&idx) = self.by_asset_handle.get(&asset_ref) {
                let revs = Arc::make_mut(&mut self.revisions);
                if let Some(rev) = revs.get_mut(idx) {
                    if !rev
                        .delivery_refs
                        .iter()
                        .any(|existing| existing == delivery_ref)
                    {
                        rev.delivery_refs.push(delivery_ref.to_owned());
                        mutated_existing = true;
                    }
                }
            }
        }
        mutated_existing
    }

    fn lookup_delivery_version(
        &mut self,
        conn: &Connection,
        delivery_ref: &str,
    ) -> Result<bool, String> {
        if self.seen_deliveries.contains(delivery_ref) {
            return Ok(false);
        }
        let Some((id, rev)) = parse_delivery_handle(delivery_ref) else {
            return Ok(false);
        };
        let mut stmt = conn
            .prepare_cached(
                "SELECT CAST(vo.bytes AS TEXT)
                 FROM versions v
                 JOIN objects vo ON vo.digest = v.digest
                 WHERE v.kind = 'delivery' AND v.id = ?1 AND v.revision = ?2",
            )
            .map_err(|e| format!("failed preparing delivery lookup: {e}"))?;
        let text: Option<String> = stmt
            .query_row(params![id, rev], |r| r.get(0))
            .optional()
            .map_err(|e| format!("failed looking up delivery version: {e}"))?;
        if let Some(body_text) = text {
            if let Ok(parsed) = serde_json::from_str::<DeliveryBodyLite>(&body_text) {
                return Ok(self.record_delivery(delivery_ref, parsed.artifacts));
            }
        }
        Ok(false)
    }

    fn query_assets_initial(
        &self,
        conn: &Connection,
        max_rowid: i64,
    ) -> Result<Vec<PendingAssetRow>, String> {
        let mut stmt = conn
            .prepare_cached(
                "SELECT
                    v.rowid,
                    v.id,
                    v.revision,
                    v.created,
                    v.invocation,
                    i.rowid,
                    i.actor,
                    i.work,
                    i.response,
                    CAST(vo.bytes AS TEXT),
                    length(bo.bytes),
                    bo.media
                 FROM versions v
                 JOIN objects vo ON vo.digest = v.digest
                 LEFT JOIN invocations i ON i.id = v.invocation
                 LEFT JOIN objects bo ON bo.digest = CASE
                    WHEN json_valid(CAST(vo.bytes AS TEXT))
                    THEN json_extract(CAST(vo.bytes AS TEXT), '$.blob')
                 END
                 WHERE v.kind = 'asset' AND v.rowid <= ?1
                 ORDER BY v.rowid ASC",
            )
            .map_err(|e| format!("failed preparing initial asset query: {e}"))?;
        let mut rows = stmt
            .query([max_rowid])
            .map_err(|e| format!("failed querying initial assets: {e}"))?;
        collect_asset_rows(&mut rows)
    }

    fn query_assets_incremental(
        &self,
        conn: &Connection,
        after_rowid: i64,
        max_rowid: i64,
    ) -> Result<Vec<PendingAssetRow>, String> {
        let mut stmt = conn
            .prepare_cached(
                "SELECT
                    v.rowid,
                    v.id,
                    v.revision,
                    v.created,
                    v.invocation,
                    i.rowid,
                    i.actor,
                    i.work,
                    i.response,
                    CAST(vo.bytes AS TEXT),
                    length(bo.bytes),
                    bo.media
                 FROM versions v
                 JOIN objects vo ON vo.digest = v.digest
                 LEFT JOIN invocations i ON i.id = v.invocation
                 LEFT JOIN objects bo ON bo.digest = CASE
                    WHEN json_valid(CAST(vo.bytes AS TEXT))
                    THEN json_extract(CAST(vo.bytes AS TEXT), '$.blob')
                 END
                 WHERE v.rowid > ?1 AND v.rowid <= ?2 AND +v.kind = 'asset'
                 ORDER BY v.rowid ASC",
            )
            .map_err(|e| format!("failed preparing incremental asset query: {e}"))?;
        let mut rows = stmt
            .query(params![after_rowid, max_rowid])
            .map_err(|e| format!("failed querying incremental assets: {e}"))?;
        collect_asset_rows(&mut rows)
    }

    fn query_workspace_initial(
        &self,
        conn: &Connection,
        max_seq: i64,
    ) -> Result<Vec<PendingWorkspaceRow>, String> {
        let mut stmt = conn
            .prepare_cached(
                "SELECT
                    e.seq,
                    e.created,
                    e.work,
                    e.actor,
                    e.invocation,
                    i.rowid,
                    i.response,
                    json_extract(CAST(eo.bytes AS TEXT), '$.tool'),
                    json_extract(CAST(ro.bytes AS TEXT), '$.path'),
                    json_extract(CAST(ro.bytes AS TEXT), '$.sha256'),
                    COALESCE(json_extract(CAST(ro.bytes AS TEXT), '$.bytes'), length(bo.bytes)),
                    json_extract(CAST(ro.bytes AS TEXT), '$.replacements'),
                    bo.media
                 FROM events e
                 JOIN objects eo ON eo.digest = e.digest
                 LEFT JOIN invocations i ON i.id = e.invocation
                 LEFT JOIN objects ro ON ro.digest = CASE
                    WHEN json_valid(CAST(eo.bytes AS TEXT))
                     AND json_extract(CAST(eo.bytes AS TEXT), '$.result') LIKE 'object:%'
                    THEN substr(json_extract(CAST(eo.bytes AS TEXT), '$.result'), 8)
                 END
                 LEFT JOIN objects bo ON bo.digest = CASE
                    WHEN ro.bytes IS NOT NULL AND json_valid(CAST(ro.bytes AS TEXT))
                    THEN json_extract(CAST(ro.bytes AS TEXT), '$.sha256')
                 END
                 WHERE e.kind = 'tool_result'
                   AND e.seq <= ?1
                   AND json_valid(CAST(eo.bytes AS TEXT))
                   AND json_extract(CAST(eo.bytes AS TEXT), '$.tool') IN ('workspace.write', 'workspace.edit')
                   AND ro.bytes IS NOT NULL
                   AND json_valid(CAST(ro.bytes AS TEXT))
                   AND json_extract(CAST(ro.bytes AS TEXT), '$.error') IS NULL
                   AND COALESCE(json_extract(CAST(ro.bytes AS TEXT), '$.success'), 1) != 0
                   AND json_extract(CAST(ro.bytes AS TEXT), '$.path') IS NOT NULL
                   AND json_extract(CAST(ro.bytes AS TEXT), '$.sha256') IS NOT NULL
                 ORDER BY e.seq ASC",
            )
            .map_err(|e| format!("failed preparing initial workspace query: {e}"))?;
        let mut rows = stmt
            .query([max_seq])
            .map_err(|e| format!("failed querying initial workspace events: {e}"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|e| format!("failed reading initial workspace row: {e}"))?
        {
            let tool: Option<String> = row.get(7).ok();
            let path: Option<String> = row.get(8).ok();
            let sha256: Option<String> = row.get(9).ok();
            let (Some(tool), Some(path), Some(blob_digest)) = (tool, path, sha256) else {
                continue;
            };
            if path.trim().is_empty() || blob_digest.trim().is_empty() {
                continue;
            }
            out.push(PendingWorkspaceRow {
                seq: row.get(0).map_err(|e| e.to_string())?,
                created: row.get(1).map_err(|e| e.to_string())?,
                work_id: row.get(2).map_err(|e| e.to_string())?,
                actor: row.get(3).map_err(|e| e.to_string())?,
                invocation_id: row.get(4).map_err(|e| e.to_string())?,
                inv_rowid: row.get(5).map_err(|e| e.to_string())?,
                inv_response_digest: row.get(6).map_err(|e| e.to_string())?,
                tool,
                path,
                blob_digest,
                bytes: non_negative_u64(row.get::<_, Option<i64>>(10).unwrap_or(None)),
                replacements: non_negative_u64(row.get::<_, Option<i64>>(11).unwrap_or(None)),
                media: row
                    .get::<_, Option<String>>(12)
                    .unwrap_or(None)
                    .unwrap_or_default(),
            });
        }
        Ok(out)
    }

    fn query_events_incremental(
        &mut self,
        conn: &Connection,
        after_seq: i64,
        max_seq: i64,
    ) -> Result<(Vec<PendingWorkspaceRow>, bool), String> {
        let mut raw_events = Vec::new();
        {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT
                        e.seq,
                        e.kind,
                        e.created,
                        e.work,
                        e.actor,
                        e.invocation,
                        i.rowid,
                        i.response,
                        CAST(eo.bytes AS TEXT)
                     FROM events e
                     JOIN objects eo ON eo.digest = e.digest
                     LEFT JOIN invocations i ON i.id = e.invocation
                     WHERE e.seq > ?1
                       AND e.seq <= ?2
                       AND e.kind IN ('tool_result', 'delivery')
                     ORDER BY e.seq ASC",
                )
                .map_err(|e| format!("failed preparing incremental events query: {e}"))?;
            let mut rows = stmt
                .query(params![after_seq, max_seq])
                .map_err(|e| format!("failed querying incremental events: {e}"))?;
            while let Some(row) = rows
                .next()
                .map_err(|e| format!("failed reading incremental event row: {e}"))?
            {
                raw_events.push((
                    row.get::<_, i64>(0).map_err(|e| e.to_string())?,
                    row.get::<_, String>(1).map_err(|e| e.to_string())?,
                    row.get::<_, i64>(2).map_err(|e| e.to_string())?,
                    row.get::<_, String>(3).map_err(|e| e.to_string())?,
                    row.get::<_, String>(4).map_err(|e| e.to_string())?,
                    row.get::<_, Option<String>>(5).map_err(|e| e.to_string())?,
                    row.get::<_, Option<i64>>(6).map_err(|e| e.to_string())?,
                    row.get::<_, Option<String>>(7).map_err(|e| e.to_string())?,
                    row.get::<_, String>(8).map_err(|e| e.to_string())?,
                ));
            }
        }

        let mut workspace = Vec::new();
        let mut deliveries_changed = false;
        let mut pending_delivery_refs = Vec::new();

        for (seq, kind, created, work_id, actor, invocation_id, inv_rowid, inv_response_digest, text) in
            raw_events
        {
            if kind == "delivery" {
                if let Ok(parsed) = serde_json::from_str::<DeliveryEventLite>(&text) {
                    if let Some(delivery_ref) = parsed.reference {
                        if let Some(record) = parsed.record {
                            if self.record_delivery(&delivery_ref, record.artifacts) {
                                deliveries_changed = true;
                            }
                        } else if !self.seen_deliveries.contains(&delivery_ref) {
                            pending_delivery_refs.push(delivery_ref);
                        }
                    }
                }
                continue;
            }

            if kind == "tool_result" {
                let Ok(ev) = serde_json::from_str::<ToolEventLite>(&text) else {
                    continue;
                };
                let Some(tool) = ev.tool else {
                    continue;
                };
                if tool != "workspace.write" && tool != "workspace.edit" {
                    continue;
                }
                let Some(res_digest) = ev
                    .result
                    .as_deref()
                    .and_then(|r| r.strip_prefix("object:"))
                    .filter(|d| !d.is_empty())
                else {
                    continue;
                };
                let mut res_stmt = conn
                    .prepare_cached(
                        "SELECT
                            json_extract(CAST(ro.bytes AS TEXT), '$.path'),
                            json_extract(CAST(ro.bytes AS TEXT), '$.sha256'),
                            COALESCE(json_extract(CAST(ro.bytes AS TEXT), '$.bytes'), length(bo.bytes)),
                            json_extract(CAST(ro.bytes AS TEXT), '$.replacements'),
                            bo.media
                         FROM objects ro
                         LEFT JOIN objects bo ON bo.digest = CASE
                            WHEN json_valid(CAST(ro.bytes AS TEXT))
                            THEN json_extract(CAST(ro.bytes AS TEXT), '$.sha256')
                         END
                         WHERE ro.digest = ?1
                           AND json_valid(CAST(ro.bytes AS TEXT))
                           AND json_extract(CAST(ro.bytes AS TEXT), '$.error') IS NULL
                           AND COALESCE(json_extract(CAST(ro.bytes AS TEXT), '$.success'), 1) != 0",
                    )
                    .map_err(|e| format!("failed preparing tool result lookup: {e}"))?;
                let found: Option<(
                    Option<String>,
                    Option<String>,
                    Option<i64>,
                    Option<i64>,
                    Option<String>,
                )> = res_stmt
                    .query_row([res_digest], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                    })
                    .optional()
                    .map_err(|e| format!("failed querying tool result object: {e}"))?;
                let Some((Some(path), Some(blob_digest), bytes_i64, repl_i64, media)) = found
                else {
                    continue;
                };
                if path.trim().is_empty() || blob_digest.trim().is_empty() {
                    continue;
                }
                workspace.push(PendingWorkspaceRow {
                    seq,
                    created,
                    work_id,
                    actor,
                    invocation_id,
                    inv_rowid,
                    inv_response_digest,
                    tool,
                    path,
                    blob_digest,
                    bytes: non_negative_u64(bytes_i64),
                    replacements: non_negative_u64(repl_i64),
                    media: media.unwrap_or_default(),
                });
            }
        }

        for delivery_ref in pending_delivery_refs {
            if self.lookup_delivery_version(conn, &delivery_ref)? {
                deliveries_changed = true;
            }
        }

        Ok((workspace, deliveries_changed))
    }

    fn ensure_invocation_cached(
        &mut self,
        conn: &Connection,
        invocation_id: Option<&str>,
        response_digest: Option<&str>,
    ) -> Result<(), String> {
        let Some(inv_id) = invocation_id else {
            return Ok(());
        };
        if self.invocation_cache.contains_key(inv_id) {
            return Ok(());
        }
        let mut entry = CachedInvocation::default();
        if let Some(digest) = response_digest {
            let mut stmt = conn
                .prepare_cached("SELECT bytes FROM objects WHERE digest = ?1")
                .map_err(|e| format!("failed preparing invocation response query: {e}"))?;
            let bytes: Option<Vec<u8>> = stmt
                .query_row([digest], |r| r.get(0))
                .optional()
                .map_err(|e| format!("failed querying invocation response object: {e}"))?;
            if let Some(raw) = bytes {
                if let Ok(parsed) = serde_json::from_slice::<InvResponseLite>(&raw) {
                    entry.rationale = non_empty_trimmed(
                        parsed
                            .asset_maintenance
                            .as_ref()
                            .and_then(|m| m.reason.as_deref()),
                    )
                    .or_else(|| {
                        non_empty_trimmed(parsed.work.as_ref().and_then(|w| w.reason.as_deref()))
                    })
                    .or_else(|| {
                        non_empty_trimmed(
                            parsed
                                .continuation
                                .as_ref()
                                .and_then(|c| c.purpose.as_deref()),
                        )
                    })
                    .or_else(|| {
                        non_empty_trimmed(
                            parsed
                                .continuation
                                .as_ref()
                                .and_then(|c| c.reason.as_deref()),
                        )
                    })
                    .unwrap_or_default();
                    for op in parsed.operations {
                        if !op.id.is_empty() && !op.tool.is_empty() {
                            entry.op_tools.insert(op.id, op.tool);
                        }
                    }
                }
            }
        }
        self.invocation_cache.insert(inv_id.to_owned(), entry);
        Ok(())
    }

    fn ingest_batch(
        &mut self,
        conn: &Connection,
        assets: Vec<PendingAssetRow>,
        workspace: Vec<PendingWorkspaceRow>,
    ) -> Result<bool, String> {
        if assets.is_empty() && workspace.is_empty() {
            return Ok(false);
        }

        // Pre-record (invocation, path, sha256) for all asset rows in this batch so
        // same-invocation workspace.write/edit rows are deterministically deduplicated
        // regardless of timestamp tie ordering.
        for a in &assets {
            if let Some(inv_id) = a.invocation_id.as_deref() {
                self.registered_keys.insert((
                    inv_id.to_owned(),
                    normalize_path_key(&a.path),
                    a.blob_digest.clone(),
                ));
            }
        }

        let mut entries = Vec::with_capacity(assets.len() + workspace.len());
        for a in assets {
            entries.push(PendingEntry::Asset(a));
        }
        for w in workspace {
            entries.push(PendingEntry::Workspace(w));
        }
        entries.sort_by_key(PendingEntry::sort_key);

        let mut ingested = false;
        for entry in entries {
            match entry {
                PendingEntry::Asset(a) => {
                    self.ingest_asset(conn, a)?;
                    ingested = true;
                }
                PendingEntry::Workspace(w) => {
                    if self.ingest_workspace(conn, w)? {
                        ingested = true;
                    }
                }
            }
        }
        Ok(ingested)
    }

    fn ingest_asset(&mut self, conn: &Connection, row: PendingAssetRow) -> Result<(), String> {
        self.ensure_invocation_cached(
            conn,
            row.invocation_id.as_deref(),
            row.inv_response_digest.as_deref(),
        )?;

        let handle = format!("asset:{}@{}", row.asset_id, row.revision);
        let path_key = normalize_path_key(&row.path);

        let exact_prev = if row.revision > 1 {
            self.by_asset_rev
                .get(&(row.asset_id.clone(), row.revision - 1))
                .and_then(|&idx| self.revisions.get(idx))
                .map(|rev| rev.current.clone())
                .or_else(|| {
                    self.last_by_asset
                        .get(&row.asset_id)
                        .map(|s| s.snapshot.clone())
                })
        } else {
            None
        };

        let last_asset = self.last_by_asset.get(&row.asset_id).cloned();
        let last_path = self.last_by_path.get(&path_key).cloned();

        let (previous, linked_by_asset, prev_path_asset_id) = if let Some(prev) = exact_prev {
            (Some(prev), true, Some(row.asset_id.clone()))
        } else if let Some(prev_path) = last_path {
            (Some(prev_path.snapshot), false, prev_path.asset_id)
        } else {
            (None, false, None)
        };

        let cached_inv = row
            .invocation_id
            .as_deref()
            .and_then(|id| self.invocation_cache.get(id));

        let is_organize = if let Some(inv_id) = row.invocation_id.as_deref() {
            let diff_decision = row.origin_decision.as_deref() != Some(inv_id)
                && (row.organized_by.is_some() || row.organization_reason.is_some());
            let same_origin_repeat = last_asset.as_ref().is_some_and(|la| {
                la.snapshot.blob_digest == row.blob_digest
                    && la.origin_decision == row.origin_decision
                    && la.origin_operation == row.origin_operation
                    && (row.organized_by.is_some() || row.organization_reason.is_some())
            });
            diff_decision || same_origin_repeat
        } else {
            false
        };

        let tool = if is_organize {
            "asset.organize".to_owned()
        } else if let Some(op_id) = row.origin_operation.as_deref() {
            cached_inv
                .and_then(|inv| inv.op_tools.get(op_id))
                .cloned()
                .unwrap_or_else(|| {
                    if row.invocation_id.is_some() {
                        "asset.save".to_owned()
                    } else {
                        "asset.import".to_owned()
                    }
                })
        } else if row.invocation_id.is_some() {
            "asset.save".to_owned()
        } else {
            "asset.import".to_owned()
        };

        let change_kind = if row.retired && !last_asset.as_ref().is_some_and(|la| la.retired) {
            ChangeKind::Retired
        } else {
            match &previous {
                None => ChangeKind::Created,
                Some(prev) => {
                    if prev.blob_digest == row.blob_digest {
                        ChangeKind::MetadataOnly
                    } else if linked_by_asset {
                        ChangeKind::Modified
                    } else if prev_path_asset_id.is_some() {
                        ChangeKind::PathRecreated
                    } else {
                        ChangeKind::Modified
                    }
                }
            }
        };

        let persona_id = if is_organize {
            non_empty_trimmed(row.inv_actor.as_deref())
                .or_else(|| non_empty_trimmed(row.organized_by.as_deref()))
                .or_else(|| non_empty_trimmed(row.owner.as_deref()))
        } else {
            non_empty_trimmed(row.inv_actor.as_deref())
                .or_else(|| non_empty_trimmed(row.owner.as_deref()))
                .or_else(|| non_empty_trimmed(row.last_content_author.as_deref()))
        }
        .unwrap_or_else(|| "user".to_owned());

        let content_author = non_empty_trimmed(row.last_content_author.as_deref())
            .or_else(|| non_empty_trimmed(row.owner.as_deref()))
            .or_else(|| non_empty_trimmed(row.inv_actor.as_deref()))
            .unwrap_or_else(|| persona_id.clone());

        let work_id = if is_organize {
            non_empty_trimmed(row.inv_work.as_deref())
                .or_else(|| non_empty_trimmed(row.organized_in_work.as_deref()))
                .or_else(|| non_empty_trimmed(row.body_work.as_deref()))
        } else {
            non_empty_trimmed(row.inv_work.as_deref())
                .or_else(|| non_empty_trimmed(row.body_work.as_deref()))
        }
        .unwrap_or_default();

        let description = if is_organize {
            non_empty_trimmed(row.organization_reason.as_deref())
                .or_else(|| cached_inv.and_then(|inv| non_empty_trimmed(Some(&inv.rationale))))
                .unwrap_or_default()
        } else {
            cached_inv
                .and_then(|inv| non_empty_trimmed(Some(&inv.rationale)))
                .or_else(|| non_empty_trimmed(row.resource_summary.as_deref()))
                .unwrap_or_default()
        };

        let current = FileSnapshotRef {
            path: row.path,
            blob_digest: row.blob_digest,
            bytes: row.blob_bytes,
            media: row.blob_media,
            reference: handle.clone(),
        };

        let delivery_refs = self
            .deliveries_by_asset
            .get(&handle)
            .cloned()
            .unwrap_or_default();

        let id = self.next_id;
        self.next_id += 1;
        let sort_order = self.next_sort_order;
        self.next_sort_order += 1;

        let rev = FileRevision {
            id,
            created: row.created,
            sort_order,
            persona_id: persona_id.clone(),
            content_author,
            work_id,
            invocation_id: row.invocation_id,
            event_seq: None,
            source: RevisionSource::Asset {
                asset_id: row.asset_id.clone(),
                revision: row.revision,
                tool,
            },
            change_kind,
            previous,
            current: current.clone(),
            description,
            delivery_refs,
        };

        let idx = self.push_revision(rev);
        self.by_asset_rev
            .insert((row.asset_id.clone(), row.revision), idx);
        self.by_asset_handle.insert(handle, idx);
        self.last_by_asset.insert(
            row.asset_id.clone(),
            LastAssetState {
                snapshot: current.clone(),
                origin_decision: row.origin_decision,
                origin_operation: row.origin_operation,
                retired: row.retired,
            },
        );
        self.last_by_path.insert(
            path_key,
            LastPathState {
                snapshot: current,
                asset_id: Some(row.asset_id),
            },
        );
        Ok(())
    }

    fn ingest_workspace(
        &mut self,
        conn: &Connection,
        row: PendingWorkspaceRow,
    ) -> Result<bool, String> {
        let path_key = normalize_path_key(&row.path);
        if let Some(inv_id) = row.invocation_id.as_deref() {
            if self.registered_keys.contains(&(
                inv_id.to_owned(),
                path_key.clone(),
                row.blob_digest.clone(),
            )) {
                return Ok(false);
            }
        }

        self.ensure_invocation_cached(
            conn,
            row.invocation_id.as_deref(),
            row.inv_response_digest.as_deref(),
        )?;

        let previous = self.last_by_path.get(&path_key).map(|p| p.snapshot.clone());
        let change_kind = match &previous {
            None => ChangeKind::Created,
            Some(prev) if prev.blob_digest == row.blob_digest => ChangeKind::MetadataOnly,
            Some(_) => ChangeKind::Modified,
        };

        let path_rev = {
            let counter = self
                .workspace_path_rev
                .entry(path_key.clone())
                .or_insert(0);
            *counter = counter.saturating_add(1);
            *counter
        };

        let description = row
            .invocation_id
            .as_deref()
            .and_then(|id| self.invocation_cache.get(id))
            .map(|inv| inv.rationale.clone())
            .unwrap_or_default();

        let persona_id = non_empty_trimmed(Some(row.actor.as_str()))
            .unwrap_or_else(|| "user".to_owned());

        let current = FileSnapshotRef {
            path: row.path,
            blob_digest: row.blob_digest.clone(),
            bytes: row.bytes,
            media: row.media,
            reference: format!("object:{}", row.blob_digest),
        };

        let id = self.next_id;
        self.next_id += 1;
        let sort_order = self.next_sort_order;
        self.next_sort_order += 1;

        let rev = FileRevision {
            id,
            created: row.created,
            sort_order,
            persona_id: persona_id.clone(),
            content_author: persona_id,
            work_id: row.work_id,
            invocation_id: row.invocation_id,
            event_seq: Some(row.seq),
            source: RevisionSource::Workspace {
                tool: row.tool,
                path_rev,
                replacements: row.replacements,
            },
            change_kind,
            previous,
            current: current.clone(),
            description,
            delivery_refs: Vec::new(),
        };

        self.push_revision(rev);
        self.last_by_path.insert(
            path_key,
            LastPathState {
                snapshot: current,
                asset_id: None,
            },
        );
        Ok(true)
    }

    fn push_revision(&mut self, rev: FileRevision) -> usize {
        let persona_id = rev.persona_id.clone();
        let path = rev.current.path.clone();
        let revs = Arc::make_mut(&mut self.revisions);
        let idx = revs.len();
        revs.push(rev);
        self.by_persona.entry(persona_id).or_default().push(idx);
        self.by_path.entry(path).or_default().push(idx);
        idx
    }

    fn publish(&mut self) -> Arc<FileRevisionLedger> {
        self.generation += 1;
        Arc::new(FileRevisionLedger {
            generation: self.generation,
            max_version_rowid: self.max_version_rowid,
            max_event_seq: self.max_event_seq,
            revisions: Arc::clone(&self.revisions),
            by_persona: self.by_persona.clone(),
            by_path: self.by_path.clone(),
        })
    }
}

fn collect_asset_rows(rows: &mut rusqlite::Rows<'_>) -> Result<Vec<PendingAssetRow>, String> {
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("failed reading asset version row: {e}"))?
    {
        let body_text: String = row.get(9).map_err(|e| e.to_string())?;
        let Ok(body) = serde_json::from_str::<AssetBodyLite>(&body_text) else {
            continue;
        };
        let (Some(path), Some(blob_digest)) = (body.path, body.blob) else {
            continue;
        };
        if path.trim().is_empty() || blob_digest.trim().is_empty() {
            continue;
        }
        out.push(PendingAssetRow {
            rowid: row.get(0).map_err(|e| e.to_string())?,
            asset_id: row.get(1).map_err(|e| e.to_string())?,
            revision: row.get(2).map_err(|e| e.to_string())?,
            created: row.get(3).map_err(|e| e.to_string())?,
            invocation_id: row.get(4).map_err(|e| e.to_string())?,
            inv_rowid: row.get(5).map_err(|e| e.to_string())?,
            inv_actor: row.get(6).map_err(|e| e.to_string())?,
            inv_work: row.get(7).map_err(|e| e.to_string())?,
            inv_response_digest: row.get(8).map_err(|e| e.to_string())?,
            path,
            blob_digest,
            owner: body.owner,
            last_content_author: body.last_content_author,
            organized_by: body.organized_by,
            organization_reason: body.organization_reason,
            organized_in_work: body.organized_in_work,
            body_work: body.work,
            origin_decision: body.origin_decision,
            origin_operation: body.origin_operation,
            retired: body.retired,
            resource_summary: body.resource.and_then(|r| r.summary),
            blob_bytes: non_negative_u64(row.get::<_, Option<i64>>(10).unwrap_or(None)),
            blob_media: row
                .get::<_, Option<String>>(11)
                .unwrap_or(None)
                .unwrap_or_default(),
        });
    }
    Ok(out)
}

enum WorkerCommand {
    Nudge,
    Shutdown,
}

/// Persistent single-thread background worker for `LedgerTracker`.
/// Sleeps completely idle on an `mpsc` channel (zero timer polling) and wakes
/// only when the UI explicitly calls `nudge()`.
pub struct LedgerWorker {
    cmd_tx: Option<mpsc::Sender<WorkerCommand>>,
    out_rx: mpsc::Receiver<Result<Arc<FileRevisionLedger>, String>>,
    latest: Option<Arc<FileRevisionLedger>>,
    last_error: Option<String>,
    handle: Option<JoinHandle<()>>,
}

impl LedgerWorker {
    pub fn spawn(root: PathBuf, ctx: eframe::egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCommand>();
        let (out_tx, out_rx) = mpsc::channel::<Result<Arc<FileRevisionLedger>, String>>();

        let spawned = thread::Builder::new()
            .name("delta-ledger".to_owned())
            .spawn(move || {
                let mut tracker = LedgerTracker::new();
                while let Ok(cmd) = cmd_rx.recv() {
                    let mut shutdown = matches!(cmd, WorkerCommand::Shutdown);
                    while !shutdown {
                        match cmd_rx.try_recv() {
                            Ok(WorkerCommand::Nudge) => {}
                            Ok(WorkerCommand::Shutdown) => shutdown = true,
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => shutdown = true,
                        }
                    }
                    if shutdown {
                        break;
                    }

                    let outcome = match crate::desktop::neural::data::open(&root) {
                        Ok(conn) => tracker.refresh(&conn),
                        Err(err) => Err(err.to_string()),
                    };

                    match outcome {
                        Ok(Some(ledger)) => {
                            if out_tx.send(Ok(ledger)).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                        Ok(None) => {}
                        Err(err) => {
                            if out_tx.send(Err(err)).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    }
                }
            });

        let (cmd_tx, handle, last_error) = match spawned {
            Ok(handle) => {
                let _ = cmd_tx.send(WorkerCommand::Nudge);
                (Some(cmd_tx), Some(handle), None)
            }
            Err(err) => (
                None,
                None,
                Some(format!("failed spawning delta ledger worker: {err}")),
            ),
        };

        Self {
            cmd_tx,
            out_rx,
            latest: None,
            last_error,
            handle,
        }
    }

    pub fn nudge(&self) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(WorkerCommand::Nudge);
        }
    }

    pub fn poll(&mut self) -> Option<Arc<FileRevisionLedger>> {
        let mut updated = None;
        loop {
            match self.out_rx.try_recv() {
                Ok(Ok(ledger)) => {
                    self.last_error = None;
                    self.latest = Some(Arc::clone(&ledger));
                    updated = Some(ledger);
                }
                Ok(Err(err)) => {
                    self.last_error = Some(err);
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }
        updated
    }

    pub fn latest(&self) -> Option<&Arc<FileRevisionLedger>> {
        self.latest.as_ref()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn shutdown(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(WorkerCommand::Shutdown);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LedgerWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}
