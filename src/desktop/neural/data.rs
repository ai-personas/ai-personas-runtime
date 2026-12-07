//! Read-only operator projection. Peer delivery visibility in the runtime is
//! unchanged: this local workspace inspector reads the owner's saved records.
mod provider_failures;
mod read_result;
use ai_personas::{
    neural::{self, store},
    persona_model::{Appraisal, Evaluation, FeatureContract, ModelPackage},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};

/// Cheaply cloneable (`O(1)` `Arc`) read-only vector wrapper preserving
/// `Deref<Target = Vec<T>>`, `AsRef<[T]>`, and `&SharedVec<T>: IntoIterator`.
#[derive(Debug)]
pub(crate) struct SharedVec<T>(Arc<Vec<T>>);

impl<T> SharedVec<T> {
    pub(crate) fn from_vec(v: Vec<T>) -> Self {
        Self(Arc::new(v))
    }
}

impl<T> Clone for SharedVec<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for SharedVec<T> {
    fn default() -> Self {
        Self(Arc::new(Vec::new()))
    }
}

impl<T> std::ops::Deref for SharedVec<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> AsRef<[T]> for SharedVec<T> {
    fn as_ref(&self) -> &[T] {
        self.0.as_slice()
    }
}

impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HydrationState {
    pub status_complete: bool,
    pub assets_complete: bool,
    pub characters_complete: bool,
    pub decisions_complete: bool,
    pub events_complete: bool,
    pub loaded_events: usize,
    pub total_events: usize,
    pub oldest_loaded_seq: i64,
}

impl Default for HydrationState {
    fn default() -> Self {
        Self::complete()
    }
}

impl HydrationState {
    pub(crate) fn complete() -> Self {
        Self {
            status_complete: true,
            assets_complete: true,
            characters_complete: true,
            decisions_complete: true,
            events_complete: true,
            loaded_events: 0,
            total_events: 0,
            oldest_loaded_seq: 0,
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.status_complete
            && self.assets_complete
            && self.characters_complete
            && self.decisions_complete
            && self.events_complete
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub(super) struct EventSeeds {
    pub work_agg: BTreeMap<String, (usize, i64, i64)>,
    pub actor_agg: BTreeMap<String, (usize, i64, i64)>,
    pub delivery_events: Vec<Value>,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BackfillPriority {
    Assets,
    FullStatus,
    Decisions,
    Events,
}

const INITIAL_EVENT_WINDOW: i64 = 300;
const BACKFILL_EVENT_CHUNK: i64 = 2500;
const BACKFILL_DECISION_CHUNK: i64 = 1200;

#[derive(Clone)]
pub(super) struct Character {
    pub model: ModelPackage,
    pub previous: Option<ModelPackage>,
    pub numerical: String,
    pub baseline: Evaluation,
    pub epoch1: Option<ModelPackage>,
    pub epoch1_baseline: Option<Evaluation>,
}
#[derive(Default)]
pub(super) struct Snapshot {
    pub status: Value,
    pub events: Vec<Value>,
    #[allow(dead_code)]
    pub older_events: Vec<Value>,
    #[allow(dead_code)]
    pub event_seeds: Option<EventSeeds>,
    #[allow(dead_code)]
    pub hydration: HydrationState,
    #[allow(dead_code)]
    pub is_backfill_only: bool,
    #[allow(dead_code)]
    pub assets_replaced: bool,
    pub cursor: i64,
    pub assets: SharedVec<Value>,
    pub assets_version: u64,
    pub characters: BTreeMap<String, Character>,
    pub evaluations: BTreeMap<String, Evaluation>,
    pub appraisal_provenance: BTreeMap<(String, String), Value>,
    pub candidates: Vec<Value>,
    pub assessments: Vec<Value>,
    pub character_decisions: Vec<Value>,
    pub active: Vec<Value>,
    pub uncertain_calls: Vec<Value>,
    pub inference_recovery: BTreeMap<String, Value>,
    pub active_effects: Vec<Value>,
    pub directory: PathBuf,
}
pub(super) struct Preview {
    pub directory: Arc<tempfile::TempDir>,
    pub path: PathBuf,
    pub digest: String,
    pub metadata: Value,
}

struct CachedAssetMeta {
    blob: String,
    size: i64,
    media: String,
    created: i64,
    path: Value,
}

#[derive(Clone)]
struct CachedCharacterEntry {
    character: Character,
    full: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct AssetsSignature {
    complete: bool,
    heads: Vec<(String, i64, String)>,
    historical_refs: BTreeSet<String>,
    blob_meta: Vec<(Option<i64>, Option<String>)>,
}

impl AssetsSignature {
    fn has_missing_blob(&self) -> bool {
        self.blob_meta
            .iter()
            .any(|(size, media)| size.is_none() || media.is_none())
    }
}

const MAX_ACTIVE_SNAP_META: usize = 64;

#[derive(Clone)]
struct CachedActiveSnapMeta {
    base_stage: String,
    persona_revision: Option<i64>,
    prepared_selection: Option<Option<Value>>,
}

#[derive(Clone, PartialEq, Eq)]
struct DissolvedProvenanceKey {
    work_revision: i64,
    work_digest: String,
    part_revision: i64,
    part_digest: String,
    persona_model: Option<String>,
    last_evaluation: String,
}

#[derive(Clone)]
struct CachedDissolvedProvenance {
    key: DissolvedProvenanceKey,
    provenance: Option<Value>,
    reconsider_at: Option<i64>,
}

#[derive(Default)]
struct CachedStatusParts {
    head_records: HashMap<(String, String, i64, String), store::Record>,
    delivery_mandates_key: Option<(Vec<(String, i64, String)>, Vec<(String, i64)>)>,
    delivery_mandates: Value,
    delivery_reviews_key: Option<(i64, i64)>,
    delivery_reviews: Value,
    delivery_package_reviews_key: Option<(Vec<(String, i64, String)>, Vec<(String, i64, String)>)>,
    delivery_package_reviews: Value,
    human_requests_key: Option<(Vec<(String, i64, String)>, i64, i64)>,
    human_requests: Value,
    unavailable_human_requests: Option<Value>,
    question_apps_key: Option<(i64, Vec<(String, i64, String)>, i64)>,
    question_applications: Value,
}

#[derive(Default)]
struct SnapshotCache {
    characters: BTreeMap<(String, String), CachedCharacterEntry>,
    evaluations: BTreeMap<String, Evaluation>,
    dissolved_provenance: BTreeMap<(String, String), CachedDissolvedProvenance>,
    assets: BTreeMap<(String, i64), CachedAssetMeta>,
    asset_heads: BTreeMap<(String, i64, String), Value>,
    asset_heads_complete: bool,
    historical_assets: BTreeMap<String, store::Record>,
    cached_assets: SharedVec<Value>,
    assets_version: u64,
    assets_signature: Option<AssetsSignature>,
    candidates: BTreeMap<(String, i64, String), Value>,
    assessments: BTreeMap<(String, i64, String), Value>,
    active_snap_meta: HashMap<(String, String), CachedActiveSnapMeta>,
    status_parts: CachedStatusParts,
}

struct ReadTxGuard<'a> {
    db: &'a Connection,
    active: bool,
}

impl<'a> ReadTxGuard<'a> {
    fn begin(db: &'a Connection) -> neural::Result<Self> {
        db.execute_batch("BEGIN DEFERRED")?;
        Ok(Self { db, active: true })
    }

    fn commit(mut self) -> neural::Result<()> {
        self.active = false;
        if let Err(err) = self.db.execute_batch("COMMIT") {
            let _ = self.db.execute_batch("ROLLBACK");
            return Err(err.into());
        }
        Ok(())
    }
}

impl Drop for ReadTxGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.db.execute_batch("ROLLBACK");
        }
    }
}

struct ToolchainInFlightGuard(Arc<AtomicBool>);

impl Drop for ToolchainInFlightGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Default)]
enum ModelField {
    #[default]
    Missing,
    Null,
    Str,
    Other,
}

#[derive(Default)]
struct SnapPayloadMeta {
    purpose: Option<String>,
    source_invocation_is_str: bool,
    context_recovery_is_obj: bool,
    model: ModelField,
    invocation: Option<String>,
    actor: Option<String>,
    work: Option<String>,
    persona_revision: Option<i64>,
}

struct BorrowedKey<'de>(std::borrow::Cow<'de, str>);

impl<'de> serde::Deserialize<'de> for BorrowedKey<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl<'de> serde::de::Visitor<'de> for KeyVisitor {
            type Value = BorrowedKey<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object key")
            }
            fn visit_borrowed_str<E: serde::de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(std::borrow::Cow::Borrowed(v)))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(std::borrow::Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(BorrowedKey(std::borrow::Cow::Owned(v)))
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

fn drain_seq<'de, A: serde::de::SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
    Ok(())
}

fn drain_map<'de, A: serde::de::MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map
        .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
        .is_some()
    {}
    Ok(())
}

struct OptStr(Option<String>);

impl<'de> serde::Deserialize<'de> for OptStr {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = OptStr;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v.to_owned())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v)))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(OptStr(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(OptStr(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptI64(Option<i64>);

impl<'de> serde::Deserialize<'de> for OptI64 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = OptI64;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(OptI64(Some(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(OptI64(i64::try_from(v).ok()))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptI64(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptI64(None))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OptI64(None))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptI64(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptI64(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(OptI64(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(OptI64(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct IsStr(bool);

impl<'de> serde::Deserialize<'de> for IsStr {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = IsStr;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsStr(true))
            }
            fn visit_string<E: serde::de::Error>(self, _: String) -> Result<Self::Value, E> {
                Ok(IsStr(true))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsStr(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(IsStr(false))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(IsStr(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct IsObj(bool);

impl<'de> serde::Deserialize<'de> for IsObj {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = IsObj;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(IsObj(true))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsObj(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(IsObj(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct DataMeta(bool);

impl<'de> serde::Deserialize<'de> for DataMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = DataMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut found = false;
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key.as_ref() == "context_recovery" {
                        found = map.next_value::<IsObj>()?.0;
                    } else {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(DataMeta(found))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(DataMeta(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(DataMeta(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

impl<'de> serde::Deserialize<'de> for ModelField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ModelField;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ModelField::Str)
            }
            fn visit_string<E: serde::de::Error>(self, _: String) -> Result<Self::Value, E> {
                Ok(ModelField::Str)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ModelField::Null)
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ModelField::Null)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ModelField::Other)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ModelField::Other)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ModelField::Other)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ModelField::Other)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(ModelField::Other)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(ModelField::Other)
            }
        }
        deserializer.deserialize_any(V)
    }
}

impl<'de> serde::Deserialize<'de> for SnapPayloadMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = SnapPayloadMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("invocation snapshot payload")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut meta = SnapPayloadMeta::default();
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    match key.as_ref() {
                        "purpose" => meta.purpose = map.next_value::<OptStr>()?.0,
                        "source_invocation" => {
                            meta.source_invocation_is_str = map.next_value::<IsStr>()?.0;
                        }
                        "data" => {
                            meta.context_recovery_is_obj = map.next_value::<DataMeta>()?.0;
                        }
                        "model" => meta.model = map.next_value::<ModelField>()?,
                        "invocation" => meta.invocation = map.next_value::<OptStr>()?.0,
                        "actor" => meta.actor = map.next_value::<OptStr>()?.0,
                        "work" => meta.work = map.next_value::<OptStr>()?.0,
                        "persona_revision" => {
                            meta.persona_revision = map.next_value::<OptI64>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(meta)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(SnapPayloadMeta::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(SnapPayloadMeta::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct NonEmptySeq(bool);

impl<'de> serde::Deserialize<'de> for NonEmptySeq {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = NonEmptySeq;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let non_empty = seq.next_element::<serde::de::IgnoredAny>()?.is_some();
                if non_empty {
                    drain_seq(seq)?;
                }
                Ok(NonEmptySeq(non_empty))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(NonEmptySeq(false))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(NonEmptySeq(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct IsBeforeAction(bool);

impl<'de> serde::Deserialize<'de> for IsBeforeAction {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = IsBeforeAction;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(v == "before_action"))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(v == "before_action"))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsBeforeAction(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(IsBeforeAction(false))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(IsBeforeAction(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ProvenanceMethodMeta(bool);

impl<'de> serde::Deserialize<'de> for ProvenanceMethodMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ProvenanceMethodMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut before_action = false;
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key.as_ref() == "method" {
                        before_action = map.next_value::<IsBeforeAction>()?.0;
                    } else {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(ProvenanceMethodMeta(before_action))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ProvenanceMethodMeta(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(ProvenanceMethodMeta(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct ContextualMeta {
    is_object: bool,
    is_before_action: bool,
}

impl<'de> serde::Deserialize<'de> for ContextualMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ContextualMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut is_before_action = false;
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key.as_ref() == "provenance" {
                        is_before_action = map.next_value::<ProvenanceMethodMeta>()?.0;
                    } else {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(ContextualMeta {
                    is_object: true,
                    is_before_action,
                })
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ContextualMeta::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(ContextualMeta::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Streaming projection of `character_use` receipts skipping the large
/// `character_state` / `baseline` / `route_responses` blobs via `IgnoredAny`.
#[derive(Default)]
struct CharacterUseMeta {
    contextual_is_object: bool,
    is_before_action: bool,
    has_image_inputs: bool,
}

impl<'de> serde::Deserialize<'de> for CharacterUseMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = CharacterUseMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("character_use payload")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut meta = CharacterUseMeta::default();
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    match key.as_ref() {
                        "contextual" => {
                            let ctx = map.next_value::<ContextualMeta>()?;
                            meta.contextual_is_object = ctx.is_object;
                            meta.is_before_action = ctx.is_before_action;
                        }
                        "image_inputs" => {
                            meta.has_image_inputs = map.next_value::<NonEmptySeq>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(meta)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(CharacterUseMeta::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(CharacterUseMeta::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct IsBoolFalse(bool);

impl<'de> serde::Deserialize<'de> for IsBoolFalse {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = IsBoolFalse;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(!v))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsBoolFalse(false))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(IsBoolFalse(false))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(IsBoolFalse(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct OutcomeMeta {
    elapsed_milliseconds: Value,
    failure: Value,
}

impl<'de> serde::Deserialize<'de> for OutcomeMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = OutcomeMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut meta = OutcomeMeta::default();
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    match key.as_ref() {
                        "elapsed_milliseconds" => {
                            meta.elapsed_milliseconds = map.next_value::<Value>()?;
                        }
                        "failure" => {
                            meta.failure = map.next_value::<Value>()?;
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(meta)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(OutcomeMeta::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(OutcomeMeta::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ExecutionFormatMeta(Option<Value>);

impl<'de> serde::Deserialize<'de> for ExecutionFormatMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ExecutionFormatMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut format = None;
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    if key.as_ref() == "format" {
                        format = Some(map.next_value::<Value>()?);
                    } else {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(ExecutionFormatMeta(format))
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(ExecutionFormatMeta(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(ExecutionFormatMeta(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Streaming projection for generic historical `tool_result` objects during
/// Phase-2 backfill, skipping large `text`/`matches`/`records`/`schemas`
/// payloads via `IgnoredAny`.
#[derive(Default)]
struct GenericToolResultMeta {
    error: Value,
    dispatched_is_false: bool,
    success_is_false: bool,
    outcome: OutcomeMeta,
    program: Value,
    execution_format: Option<Value>,
    format: Option<Value>,
}

impl<'de> serde::Deserialize<'de> for GenericToolResultMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = GenericToolResultMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("generic tool result payload")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut meta = GenericToolResultMeta::default();
                while let Some(BorrowedKey(key)) = map.next_key::<BorrowedKey<'de>>()? {
                    match key.as_ref() {
                        "error" => meta.error = map.next_value::<Value>()?,
                        "dispatched" => meta.dispatched_is_false = map.next_value::<IsBoolFalse>()?.0,
                        "success" => meta.success_is_false = map.next_value::<IsBoolFalse>()?.0,
                        "outcome" => meta.outcome = map.next_value::<OutcomeMeta>()?,
                        "program" => meta.program = map.next_value::<Value>()?,
                        "execution" => {
                            meta.execution_format = map.next_value::<ExecutionFormatMeta>()?.0;
                        }
                        "format" => meta.format = Some(map.next_value::<Value>()?),
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(meta)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(GenericToolResultMeta::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(GenericToolResultMeta::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

fn clip_arguments(input: &Value) -> Option<Vec<String>> {
    let list = input
        .get("arguments")
        .or_else(|| input.get("args"))
        .and_then(Value::as_array)?;
    let clipped: Vec<String> = list
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|arg| clip_target(arg, 48))
        .take(6)
        .collect();
    (!clipped.is_empty()).then_some(clipped)
}

fn clip_target(raw: &str, max_chars: usize) -> Option<String> {
    let mut cleaned = String::new();
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                cleaned.push(' ');
                prev_ws = true;
            }
        } else {
            cleaned.push(ch);
            prev_ws = false;
        }
    }
    if cleaned.is_empty() {
        return None;
    }
    let mut chars = cleaned.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let mut out: String = truncated
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        Some(out)
    } else {
        Some(truncated)
    }
}

fn first_non_empty_str<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        input
            .get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn extract_workspace_open_target(input: &Value) -> Option<String> {
    if let Some(path) = first_non_empty_str(input, &["path", "source"]) {
        return clip_target(path, 96);
    }
    let paths = input.get("paths").and_then(Value::as_array)?;
    let mut first: Option<&str> = None;
    let mut count = 0usize;
    for entry in paths {
        let p = entry
            .as_str()
            .or_else(|| entry.get("path").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(p) = p {
            if first.is_none() {
                first = Some(p);
            }
            count += 1;
        }
    }
    let first = first?;
    if count > 1 {
        clip_target(&format!("{first} (+{})", count - 1), 96)
    } else {
        clip_target(first, 96)
    }
}

fn extract_command_target(input: &Value) -> Option<String> {
    let base = first_non_empty_str(input, &["program", "command", "installation"])?;
    let args = input
        .get("arguments")
        .or_else(|| input.get("args"))
        .and_then(Value::as_array);
    let first_arg = args.and_then(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|a| !a.is_empty())
    });
    match first_arg {
        Some(arg) => {
            let short = clip_target(arg, 44)?;
            clip_target(&format!("{base} {short}"), 96)
        }
        None => clip_target(base, 96),
    }
}

fn extract_effect_target(tool: &str, input: &Value) -> Option<String> {
    match tool {
        "workspace.write"
        | "workspace.edit"
        | "workspace.read"
        | "asset.save"
        | "asset.register"
        | "asset.import"
        | "asset.organize"
        | "image.read" => first_non_empty_str(input, &["path", "source", "host_path", "reference"])
            .and_then(|s| clip_target(s, 96)),
        "workspace.open" => extract_workspace_open_target(input),
        "workspace.list" => {
            first_non_empty_str(input, &["directory", "path"]).and_then(|s| clip_target(s, 96))
        }
        "workspace.find" | "workspace.search" | "asset.find" | "asset.search" => {
            first_non_empty_str(input, &["query", "pattern", "path_prefix", "reference"])
                .and_then(|s| clip_target(s, 96))
        }
        "command.local" | "command.run" | "host.start" => extract_command_target(input),
        "web.fetch" | "web.search" | "web.browse" => {
            first_non_empty_str(input, &["url", "query"]).and_then(|s| clip_target(s, 96))
        }
        "message.send" | "peer.message" => {
            first_non_empty_str(input, &["to"]).and_then(|s| clip_target(s, 96))
        }
        "peer.invite" => {
            first_non_empty_str(input, &["persona"]).and_then(|s| clip_target(s, 96))
        }
        "geometry.render"
        | "geometry.inspect_stl"
        | "geometry.profile_stl"
        | "image.render_svg" => {
            first_non_empty_str(input, &["reference", "path"]).and_then(|s| clip_target(s, 96))
        }
        t if t.starts_with("document.") => {
            first_non_empty_str(input, &["reference", "path"]).and_then(|s| clip_target(s, 96))
        }
        "compute.run" | "compute.inspect" => {
            first_non_empty_str(input, &["program", "reference"]).and_then(|s| clip_target(s, 96))
        }
        _ => first_non_empty_str(
            input,
            &[
                "path",
                "source",
                "reference",
                "url",
                "query",
                "pattern",
                "to",
                "program",
                "command",
                "directory",
                "title",
                "persona",
            ],
        )
        .and_then(|s| clip_target(s, 96)),
    }
}

fn format_utc_timestamp(unix_secs: i64) -> Option<String> {
    // Match SQLite `strftime('%Y-%m-%d %H:%M:%S UTC', ?1, 'unixepoch')` for years 0000..=9999.
    if !(-62_167_219_200..=253_402_300_799).contains(&unix_secs) {
        return None;
    }
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    Some(format!(
        "{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02} UTC"
    ))
}

fn row_bytes<'a>(r: &'a rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<&'a [u8]>> {
    match r.get_ref(idx)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        rusqlite::types::ValueRef::Blob(b) | rusqlite::types::ValueRef::Text(b) => Ok(Some(b)),
        other => Err(rusqlite::Error::InvalidColumnType(
            idx,
            idx.to_string(),
            other.data_type(),
        )),
    }
}

/// Desktop read-only fast JSON decoder skipping redundant pure-Rust SHA-256
/// re-hashing during bulk Phase-2 historical backfill.
fn decode_fast_json(bytes: &[u8]) -> neural::Result<Value> {
    Ok(serde_json::from_slice(bytes)?)
}

fn read_fast_json(db: &Connection, digest: &str) -> neural::Result<Value> {
    let mut stmt = db.prepare_cached("SELECT bytes FROM objects WHERE digest=?1")?;
    let parsed: Option<neural::Result<Value>> = stmt
        .query_row([digest], |r| Ok(row_bytes(r, 0)?.map(decode_fast_json)))
        .optional()?
        .flatten();
    parsed.ok_or_else(|| neural::failure(format!("Missing retained object: object:{digest}")))?
}

fn parse_exact_handle(handle: &str) -> neural::Result<(&str, &str, i64)> {
    let (kind, rest) = handle
        .split_once(':')
        .ok_or_else(|| neural::failure("reference requires kind:id@revision"))?;
    let (id, revision) = rest
        .rsplit_once('@')
        .ok_or_else(|| neural::failure("reference requires an exact revision"))?;
    let revision: i64 = revision.parse()?;
    Ok((kind, id, revision))
}

fn cached_asset_path(cache: Option<&SnapshotCache>, handle: &str) -> Option<(String, Value)> {
    let cache = cache?;
    let (kind, id, revision) = parse_exact_handle(handle).ok()?;
    if kind != "asset" {
        return None;
    }
    if let Some(meta) = cache.assets.get(&(id.to_owned(), revision)) {
        return Some((format!("asset:{id}@{revision}"), meta.path.clone()));
    }
    if let Some(rec) = cache.historical_assets.get(handle) {
        return Some((rec.reference.handle(), rec.body["path"].clone()));
    }
    None
}

fn read_fast_asset_path(db: &Connection, handle: &str) -> neural::Result<(String, Value)> {
    let (kind, id, revision) = parse_exact_handle(handle)?;
    let mut stmt = db.prepare_cached(
        "SELECT v.digest,o.bytes
         FROM versions v LEFT JOIN objects o ON o.digest=v.digest
         WHERE v.kind=?1 AND v.id=?2 AND v.revision=?3",
    )?;
    let parsed: Option<(String, Option<neural::Result<Value>>)> = stmt
        .query_row(rusqlite::params![kind, id, revision], |r| {
            let digest: String = r.get(0)?;
            let body = row_bytes(r, 1)?.map(decode_fast_json);
            Ok((digest, body))
        })
        .optional()?;
    let (digest, body) = parsed.ok_or_else(|| {
        neural::failure(format!(
            "No retained version matches exact reference {handle}; copy its observed handle or search its path/cues"
        ))
    })?;
    let mut body = body.ok_or_else(|| {
        neural::failure(format!("Missing retained object: object:{digest}"))
    })??;
    Ok((format!("{kind}:{id}@{revision}"), body["path"].take()))
}

fn decode_verified_json(digest: &str, bytes: Option<Vec<u8>>) -> neural::Result<Value> {
    let bytes = bytes
        .ok_or_else(|| neural::failure(format!("Missing retained object: object:{digest}")))?;
    if ai_personas::store::sha256_bytes(&bytes) != digest {
        return Err(neural::failure("retained object digest mismatch"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn read_verified_json(db: &Connection, digest: &str) -> neural::Result<Value> {
    let mut stmt = db.prepare_cached("SELECT bytes FROM objects WHERE digest=?1")?;
    let bytes: Option<Vec<u8>> = stmt
        .query_row([digest], |r| r.get::<_, Vec<u8>>(0))
        .optional()?;
    decode_verified_json(digest, bytes)
}

fn read_exact_record(db: &Connection, handle: &str) -> neural::Result<store::Record> {
    let (kind, rest) = handle
        .split_once(':')
        .ok_or_else(|| neural::failure("reference requires kind:id@revision"))?;
    let (id, revision) = rest
        .rsplit_once('@')
        .ok_or_else(|| neural::failure("reference requires an exact revision"))?;
    let revision: i64 = revision.parse()?;
    let mut stmt = db.prepare_cached(
        "SELECT v.digest,o.bytes
         FROM versions v LEFT JOIN objects o ON o.digest=v.digest
         WHERE v.kind=?1 AND v.id=?2 AND v.revision=?3",
    )?;
    let (digest, bytes) = stmt
        .query_row(rusqlite::params![kind, id, revision], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
        })
        .optional()?
        .ok_or_else(|| {
            neural::failure(format!(
                "No retained version matches exact reference {handle}; copy its observed handle or search its path/cues"
            ))
        })?;
    let body = decode_verified_json(&digest, bytes)?;
    Ok(store::Record {
        reference: store::Reference {
            kind: kind.into(),
            id: id.into(),
            revision,
            digest,
        },
        body,
    })
}

fn standard_contract() -> &'static FeatureContract {
    static CONTRACT: OnceLock<FeatureContract> = OnceLock::new();
    CONTRACT.get_or_init(FeatureContract::standard)
}

/// Walk the `predecessor` digest chain on a cache miss to locate the genesis
/// Epoch 1 package and evaluate its unknown-input baseline once. Returns
/// `(None, None)` when the persona is still on Epoch 1 or no verified genesis
/// can be reached within the hop guard.
fn resolve_epoch1(
    db: &Connection,
    contract: &FeatureContract,
    cache: &SnapshotCache,
    actor: &str,
    model_digest: &str,
    prev_digest: Option<&str>,
    previous: Option<&ModelPackage>,
) -> (Option<ModelPackage>, Option<Evaluation>) {
    let (Some(prev_digest), Some(prev_model)) = (prev_digest, previous) else {
        return (None, None);
    };
    if prev_digest == model_digest {
        return (None, None);
    }
    if let Some(prev_entry) = cache
        .characters
        .get(&(actor.to_owned(), prev_digest.to_owned()))
    {
        let prev_cached = &prev_entry.character;
        if prev_cached.model.predecessor.is_none() {
            return (
                Some(prev_cached.model.clone()),
                Some(prev_cached.baseline.clone()),
            );
        }
        if prev_entry.full {
            if let (Some(e1), Some(e1_base)) = (&prev_cached.epoch1, &prev_cached.epoch1_baseline) {
                return (Some(e1.clone()), Some(e1_base.clone()));
            }
        }
    }
    const MAX_PREDECESSOR_HOPS: usize = 64;
    let mut visited = BTreeSet::new();
    visited.insert(model_digest.to_owned());
    visited.insert(prev_digest.to_owned());
    let mut current = prev_model.clone();
    // `model -> previous` is hop 1; step at most MAX_PREDECESSOR_HOPS - 1 more times.
    for _ in 1..MAX_PREDECESSOR_HOPS {
        let Some(next_digest) = current.predecessor.as_deref() else {
            return match current.evaluate(contract, &Appraisal::default()) {
                Ok(baseline) => (Some(current), Some(baseline)),
                Err(_) => (None, None),
            };
        };
        if !visited.insert(next_digest.to_owned()) {
            return (None, None);
        }
        if let Some(entry) = cache
            .characters
            .get(&(actor.to_owned(), next_digest.to_owned()))
        {
            let cached = &entry.character;
            if cached.model.predecessor.is_none() {
                return (Some(cached.model.clone()), Some(cached.baseline.clone()));
            }
            if entry.full {
                if let (Some(e1), Some(e1_base)) = (&cached.epoch1, &cached.epoch1_baseline) {
                    return (Some(e1.clone()), Some(e1_base.clone()));
                }
            }
            current = cached.model.clone();
            continue;
        }
        let Ok(package) = store::object::<ModelPackage>(db, next_digest) else {
            return (None, None);
        };
        if package.validate(contract).is_err()
            || package.persona != actor
            || package.digest().ok().as_deref() != Some(next_digest)
        {
            return (None, None);
        }
        current = package;
    }
    if current.predecessor.is_none() {
        return match current.evaluate(contract, &Appraisal::default()) {
            Ok(baseline) => (Some(current), Some(baseline)),
            Err(_) => (None, None),
        };
    }
    (None, None)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BackfillPhase {
    #[default]
    InitialFast,
    HeavyMetadata,
    EventsAndDecisions,
    Complete,
}

/// data_version changes when another connection commits. Keep this observer
/// outside the read transaction so quiet workspaces can stay open cheaply.
#[derive(Default)]
pub(super) struct Monitor {
    root: PathBuf,
    connection: Option<Connection>,
    version: Option<i64>,
    appraisal_deadline: Option<i64>,
    cache: SnapshotCache,
    phase: BackfillPhase,
    priority: Option<BackfillPriority>,
    hydration: HydrationState,
    total_events: usize,
    loaded_events: usize,
    backfill_before_seq: i64,
    decisions_before_rowid: Option<i64>,
    decision_live_after_updated: i64,
    decision_live_after_rowid: i64,
    live_preemptions: u8,
    last_cursor: i64,
    last_active: Vec<Value>,
    last_active_effects: Vec<Value>,
    working_directory: PathBuf,
    last_toolchain_scan: Option<std::time::Instant>,
    last_toolchain: Option<ai_personas::neural::context::WorkspaceToolchain>,
    toolchain_dirty: bool,
    toolchain_result:
        Arc<Mutex<Option<(PathBuf, ai_personas::neural::context::WorkspaceToolchain)>>>,
    toolchain_in_flight: Arc<AtomicBool>,
}

pub(super) struct Refresh {
    pub runner: neural::live::RunnerObservation,
    pub snapshot: Option<Snapshot>,
    pub streams: BTreeMap<String, neural::live::Progress>,
    pub toolchain: Option<ai_personas::neural::context::WorkspaceToolchain>,
    /// Stage projection, filled in by the monitor thread after a change.
    pub stage: Option<Arc<super::stage::StageModel>>,
    /// Home index projection, filled in by the monitor thread after a change.
    #[allow(dead_code)]
    pub home_index: Option<Arc<super::home_index::Index>>,
}

impl Monitor {
    #[allow(dead_code)]
    pub fn has_pending_backfill(&self) -> bool {
        self.phase != BackfillPhase::Complete
    }

    #[allow(dead_code)]
    pub fn prioritize(&mut self, prio: BackfillPriority) {
        let pending = match prio {
            BackfillPriority::Assets => {
                self.phase == BackfillPhase::InitialFast || !self.hydration.assets_complete
            }
            BackfillPriority::FullStatus => {
                self.phase == BackfillPhase::InitialFast || !self.hydration.status_complete
            }
            BackfillPriority::Decisions => {
                self.phase == BackfillPhase::InitialFast || !self.hydration.decisions_complete
            }
            BackfillPriority::Events => {
                self.phase == BackfillPhase::InitialFast || !self.hydration.events_complete
            }
        };
        if pending {
            self.priority = Some(prio);
        }
    }

    fn reset_workspace_state(&mut self, root: &Path) {
        self.root = root.to_path_buf();
        self.connection = None;
        self.version = None;
        self.appraisal_deadline = None;
        self.cache = SnapshotCache::default();
        self.phase = BackfillPhase::InitialFast;
        self.priority = None;
        self.hydration = HydrationState::default();
        self.total_events = 0;
        self.loaded_events = 0;
        self.backfill_before_seq = 0;
        self.decisions_before_rowid = None;
        self.decision_live_after_updated = 0;
        self.decision_live_after_rowid = 0;
        self.live_preemptions = 0;
        self.last_cursor = 0;
        self.last_active.clear();
        self.last_active_effects.clear();
        self.working_directory.clear();
        self.last_toolchain_scan = None;
        self.last_toolchain = None;
        self.toolchain_dirty = false;
    }

    pub fn refresh(&mut self, root: &Path, after: i64, known: &BTreeSet<String>, active: &[Value]) -> neural::Result<Refresh> {
        if self.root.as_os_str().is_empty() {
            self.root = root.to_path_buf();
        } else if self.root != root {
            self.reset_workspace_state(root);
        }
        if self.connection.is_none() {
            let db = Connection::open_with_flags(root.join("neural.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.busy_timeout(std::time::Duration::from_secs(5))?;
            let _ = db.execute_batch(
                "PRAGMA trusted_schema = OFF;
                 PRAGMA query_only = ON;
                 PRAGMA temp_store = MEMORY;
                 PRAGMA cache_size = -65536;
                 PRAGMA mmap_size = 2147418112;",
            );
            let format: String = db.query_row(
                "SELECT value FROM metadata WHERE key='format'",
                [],
                |row| row.get(0),
            )?;
            if format != "neural-runtime-v2" {
                return Err(neural::failure("Unsupported workspace format"));
            }
            self.connection = Some(db);
        }
        let version = match self
            .connection
            .as_ref()
            .unwrap()
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
        {
            Ok(v) => v,
            Err(err) => {
                self.connection = None;
                return Err(err.into());
            }
        };
        let version_changed = self.version != Some(version);
        let deadline_reached = self.appraisal_deadline.is_some_and(|time| neural::now() >= time);
        let mut dir_changed = false;
        let snapshot = match self.phase {
            BackfillPhase::InitialFast if after == 0 => {
                let db = self.connection.as_ref().unwrap();
                let outcome = match phase0_initial_fast(db, &mut self.cache) {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        self.connection = None;
                        return Err(err);
                    }
                };
                self.total_events = outcome.total_events;
                self.loaded_events = outcome.loaded_events;
                self.backfill_before_seq = outcome.backfill_before_seq;
                self.decisions_before_rowid = None;
                self.decision_live_after_updated = outcome.decision_live_after_updated;
                self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                self.hydration = outcome.snapshot.hydration.clone();
                self.phase = BackfillPhase::HeavyMetadata;
                self.live_preemptions = 0;
                self.appraisal_deadline =
                    next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                self.version = Some(version);
                self.last_cursor = outcome.snapshot.cursor;
                self.last_active = outcome.snapshot.active.clone();
                self.last_active_effects = outcome.snapshot.active_effects.clone();
                if self.working_directory != outcome.snapshot.directory {
                    self.working_directory = outcome.snapshot.directory.clone();
                    dir_changed = true;
                }
                Some(outcome.snapshot)
            }
            BackfillPhase::InitialFast => {
                let db = self.connection.as_ref().unwrap();
                let outcome = match steady_state_snapshot(
                    db,
                    after,
                    known,
                    &mut self.cache,
                    DecisionScanMode::AllUnknown,
                    &HydrationState::complete(),
                    0,
                    0,
                    0,
                    None,
                    None,
                    false,
                ) {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        self.connection = None;
                        return Err(err);
                    }
                };
                self.decision_live_after_updated = outcome.decision_live_after_updated;
                self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                self.total_events = outcome.total_events;
                self.loaded_events = outcome.loaded_events;
                self.backfill_before_seq = outcome.backfill_before_seq;
                self.hydration = outcome.snapshot.hydration.clone();
                self.phase = BackfillPhase::Complete;
                self.priority = None;
                self.live_preemptions = 0;
                self.appraisal_deadline =
                    next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                self.version = Some(version);
                self.last_cursor = outcome.snapshot.cursor;
                self.last_active = outcome.snapshot.active.clone();
                self.last_active_effects = outcome.snapshot.active_effects.clone();
                if self.working_directory != outcome.snapshot.directory {
                    self.working_directory = outcome.snapshot.directory.clone();
                    dir_changed = true;
                }
                Some(outcome.snapshot)
            }
            BackfillPhase::HeavyMetadata => {
                let db = self.connection.as_ref().unwrap();
                let outcome = match phase1_heavy_metadata(
                    db,
                    after,
                    known,
                    version_changed,
                    self.decision_live_after_updated,
                    self.decision_live_after_rowid,
                    &self.hydration,
                    self.loaded_events,
                    self.total_events,
                    self.backfill_before_seq,
                    &mut self.cache,
                ) {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        self.connection = None;
                        return Err(err);
                    }
                };
                self.decision_live_after_updated = outcome.decision_live_after_updated;
                self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                self.loaded_events = outcome.loaded_events;
                self.total_events = outcome.total_events;
                self.backfill_before_seq = outcome.backfill_before_seq;
                self.hydration = outcome.snapshot.hydration.clone();
                if matches!(
                    self.priority,
                    Some(BackfillPriority::Assets | BackfillPriority::FullStatus)
                ) {
                    self.priority = None;
                }
                self.phase = if self.hydration.is_complete() {
                    self.priority = None;
                    BackfillPhase::Complete
                } else {
                    BackfillPhase::EventsAndDecisions
                };
                self.live_preemptions = 0;
                self.appraisal_deadline =
                    next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                self.version = Some(version);
                self.last_cursor = outcome.snapshot.cursor;
                self.last_active = outcome.snapshot.active.clone();
                self.last_active_effects = outcome.snapshot.active_effects.clone();
                if self.working_directory != outcome.snapshot.directory {
                    self.working_directory = outcome.snapshot.directory.clone();
                    dir_changed = true;
                }
                Some(outcome.snapshot)
            }
            BackfillPhase::EventsAndDecisions => {
                if self.hydration.is_complete() {
                    self.phase = BackfillPhase::Complete;
                    self.priority = None;
                    if !version_changed && !deadline_reached {
                        None
                    } else {
                        let db = self.connection.as_ref().unwrap();
                        let outcome = match steady_state_snapshot(
                            db,
                            after,
                            known,
                            &mut self.cache,
                            DecisionScanMode::Incremental {
                                after_updated: self.decision_live_after_updated,
                                after_rowid: self.decision_live_after_rowid,
                            },
                            &self.hydration,
                            self.loaded_events,
                            self.total_events,
                            self.backfill_before_seq,
                            self.decisions_before_rowid,
                            self.priority,
                            false,
                        ) {
                            Ok(outcome) => outcome,
                            Err(err) => {
                                self.connection = None;
                                return Err(err);
                            }
                        };
                        self.decision_live_after_updated = outcome.decision_live_after_updated;
                        self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                        self.loaded_events = outcome.loaded_events;
                        self.total_events = outcome.total_events;
                        self.backfill_before_seq = outcome.backfill_before_seq;
                        self.hydration = outcome.snapshot.hydration.clone();
                        self.appraisal_deadline =
                            next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                        self.version = Some(version);
                        self.last_cursor = outcome.snapshot.cursor;
                        self.last_active = outcome.snapshot.active.clone();
                        self.last_active_effects = outcome.snapshot.active_effects.clone();
                        if self.working_directory != outcome.snapshot.directory {
                            self.working_directory = outcome.snapshot.directory.clone();
                            dir_changed = true;
                        }
                        Some(outcome.snapshot)
                    }
                } else if version_changed || deadline_reached {
                    let also_backfill = self.live_preemptions >= 4;
                    let db = self.connection.as_ref().unwrap();
                    let outcome = match steady_state_snapshot(
                        db,
                        after,
                        known,
                        &mut self.cache,
                        DecisionScanMode::Incremental {
                            after_updated: self.decision_live_after_updated,
                            after_rowid: self.decision_live_after_rowid,
                        },
                        &self.hydration,
                        self.loaded_events,
                        self.total_events,
                        self.backfill_before_seq,
                        self.decisions_before_rowid,
                        self.priority,
                        also_backfill,
                    ) {
                        Ok(outcome) => outcome,
                        Err(err) => {
                            self.connection = None;
                            return Err(err);
                        }
                    };
                    self.decision_live_after_updated = outcome.decision_live_after_updated;
                    self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                    self.loaded_events = outcome.loaded_events;
                    self.total_events = outcome.total_events;
                    self.backfill_before_seq = outcome.backfill_before_seq;
                    self.decisions_before_rowid = outcome.decisions_before_rowid;
                    self.hydration = outcome.snapshot.hydration.clone();
                    if outcome.clear_priority {
                        self.priority = None;
                    }
                    if also_backfill {
                        self.live_preemptions = 0;
                    } else {
                        self.live_preemptions = self.live_preemptions.saturating_add(1);
                    }
                    if self.hydration.is_complete() {
                        self.phase = BackfillPhase::Complete;
                        self.priority = None;
                    }
                    self.appraisal_deadline =
                        next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                    self.version = Some(version);
                    self.last_cursor = outcome.snapshot.cursor;
                    self.last_active = outcome.snapshot.active.clone();
                    self.last_active_effects = outcome.snapshot.active_effects.clone();
                    if self.working_directory != outcome.snapshot.directory {
                        self.working_directory = outcome.snapshot.directory.clone();
                        dir_changed = true;
                    }
                    Some(outcome.snapshot)
                } else {
                    self.live_preemptions = 0;
                    let db = self.connection.as_ref().unwrap();
                    let outcome = match phase2_backfill_chunk(
                        db,
                        known,
                        &self.hydration,
                        self.loaded_events,
                        self.total_events,
                        self.backfill_before_seq,
                        self.decisions_before_rowid,
                        self.priority,
                        self.last_cursor,
                        &self.cache,
                        &self.last_active,
                        &self.last_active_effects,
                        &self.working_directory,
                    ) {
                        Ok(outcome) => outcome,
                        Err(err) => {
                            self.connection = None;
                            return Err(err);
                        }
                    };
                    self.loaded_events = outcome.loaded_events;
                    self.total_events = outcome.total_events;
                    self.backfill_before_seq = outcome.backfill_before_seq;
                    self.decisions_before_rowid = outcome.decisions_before_rowid;
                    self.hydration = outcome.snapshot.hydration.clone();
                    if outcome.clear_priority {
                        self.priority = None;
                    }
                    if self.hydration.is_complete() {
                        self.phase = BackfillPhase::Complete;
                        self.priority = None;
                    }
                    Some(outcome.snapshot)
                }
            }
            BackfillPhase::Complete => {
                if !version_changed && !deadline_reached {
                    None
                } else {
                    let db = self.connection.as_ref().unwrap();
                    let outcome = match steady_state_snapshot(
                        db,
                        after,
                        known,
                        &mut self.cache,
                        DecisionScanMode::Incremental {
                            after_updated: self.decision_live_after_updated,
                            after_rowid: self.decision_live_after_rowid,
                        },
                        &self.hydration,
                        self.loaded_events,
                        self.total_events,
                        self.backfill_before_seq,
                        self.decisions_before_rowid,
                        None,
                        false,
                    ) {
                        Ok(outcome) => outcome,
                        Err(err) => {
                            self.connection = None;
                            return Err(err);
                        }
                    };
                    self.decision_live_after_updated = outcome.decision_live_after_updated;
                    self.decision_live_after_rowid = outcome.decision_live_after_rowid;
                    self.loaded_events = outcome.loaded_events;
                    self.total_events = outcome.total_events;
                    self.backfill_before_seq = outcome.backfill_before_seq;
                    self.hydration = outcome.snapshot.hydration.clone();
                    self.appraisal_deadline =
                        next_appraisal_deadline(&outcome.snapshot.appraisal_provenance);
                    self.version = Some(version);
                    self.last_cursor = outcome.snapshot.cursor;
                    self.last_active = outcome.snapshot.active.clone();
                    self.last_active_effects = outcome.snapshot.active_effects.clone();
                    if self.working_directory != outcome.snapshot.directory {
                        self.working_directory = outcome.snapshot.directory.clone();
                        dir_changed = true;
                    }
                    Some(outcome.snapshot)
                }
            }
        };
        if version_changed || dir_changed {
            self.toolchain_dirty = true;
        }
        if dir_changed {
            self.last_toolchain_scan = None;
        }
        let mut toolchain = None;
        if self.working_directory.as_os_str().is_empty() {
            let empty = ai_personas::neural::context::WorkspaceToolchain::default();
            if dir_changed || self.last_toolchain.as_ref() != Some(&empty) {
                self.last_toolchain = Some(empty.clone());
                toolchain = Some(empty);
            }
            self.toolchain_dirty = false;
        } else {
            if let Ok(mut guard) = self.toolchain_result.try_lock() {
                if let Some((scanned_dir, scanned)) = guard.take() {
                    if scanned_dir == self.working_directory
                        && self.last_toolchain.as_ref() != Some(&scanned)
                    {
                        self.last_toolchain = Some(scanned.clone());
                        toolchain = Some(scanned);
                    }
                }
            }
            let should_spawn = match self.last_toolchain_scan {
                None => true,
                Some(last) => {
                    let elapsed = last.elapsed();
                    (self.toolchain_dirty && elapsed >= std::time::Duration::from_secs(5))
                        || elapsed >= std::time::Duration::from_secs(30)
                }
            };
            if should_spawn
                && self
                    .toolchain_in_flight
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                self.last_toolchain_scan = Some(std::time::Instant::now());
                self.toolchain_dirty = false;
                let dir = self.working_directory.clone();
                let slot = Arc::clone(&self.toolchain_result);
                let in_flight = Arc::clone(&self.toolchain_in_flight);
                let spawned = std::thread::Builder::new()
                    .name("toolchain-scan".into())
                    .spawn(move || {
                        let _guard = ToolchainInFlightGuard(in_flight);
                        let scanned =
                            ai_personas::neural::context::scan_workspace_toolchain(&dir)
                                .unwrap_or_default();
                        if let Ok(mut guard) = slot.lock() {
                            *guard = Some((dir, scanned));
                        }
                    });
                if spawned.is_err() {
                    self.toolchain_in_flight.store(false, Ordering::Release);
                }
            }
        }
        let calls = snapshot.as_ref().map_or(active, |s| &s.active);
        let db = self.connection.as_ref().unwrap();
        let runner = neural::live::observe_runner(root, db);
        let streams = calls.iter()
            .filter(|c| matches!(c["state"].as_str(), Some("dispatched" | "probe_dispatched")))
            .filter_map(|c| {
                let id = c["id"].as_str()?;
                let mut progress = neural::live::read(root, id)?;
                if progress.reply_draft.is_some() {
                    let (work, actor) = (c["work"].as_str()?, c["actor"].as_str()?);
                    if c["state"] != "dispatched" || c["stage"] != "ordinary"
                        || !runner.has_worker(work, actor)
                        || !matches!(store::stopped(db, work, actor), Ok(None)) {
                        progress.reply_draft = None;
                    }
                }
                Some((id.to_owned(), progress))
            }).collect();
        Ok(Refresh { snapshot, streams, runner, toolchain, stage: None, home_index: None })
    }
}

pub(crate) fn open(root: &Path) -> neural::Result<Connection> {
    let db = Connection::open_with_flags(
        root.join("neural.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let _ = db.execute_batch(
        "PRAGMA trusted_schema = OFF;
         PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16384;
         PRAGMA mmap_size = 2147418112;",
    );
    db.execute_batch("BEGIN DEFERRED")?;
    let format: String = db.query_row(
        "SELECT value FROM metadata WHERE key='format'",
        [],
        |row| row.get(0),
    )?;
    if format != "neural-runtime-v2" {
        return Err(neural::failure("Unsupported workspace format"));
    }
    Ok(db)
}
fn wake_check(db: &Connection, body: &Value) -> neural::Result<Value> {
    let part: neural::protocol::Participation = serde_json::from_value(body.clone())?;
    let source = store::wait_signal(db, &part)?;
    // Older timeline rows are cached across refreshes. Bind the link to the
    // event envelope in this read, not just to the number in the cache.
    let entry = match &source {
        Some(store::WaitSignal::Inbox { event } | store::WaitSignal::PeerPublication { event }) => {
            db.query_row("SELECT actor,target,kind,digest,invocation,created FROM events WHERE seq=?1 AND work=?2",
                rusqlite::params![event, part.work], |r| Ok(json!({"actor":r.get::<_,String>(0)?,"target":r.get::<_,String>(1)?,
                    "kind":r.get::<_,String>(2)?,"digest":r.get::<_,String>(3)?,"invocation":r.get::<_,Option<String>>(4)?,
                    "created":r.get::<_,i64>(5)?})))?
        }
        _ => Value::Null,
    };
    Ok(json!({"matched":source.is_some(), "source":source, "entry":entry}))
}

fn next_appraisal_deadline(provenance: &BTreeMap<(String, String), Value>) -> Option<i64> {
    provenance
        .values()
        .map(|p| &p["reconsideration"])
        .filter(|review| review["time_reached"] == false)
        .filter_map(|review| review["at_unix"].as_i64())
        .min()
}

fn enrich_status(db: &Connection, status: &mut Value) -> neural::Result<()> {
    provider_failures::for_holds(db, status)?;
    // Enrich the local inspector, not the participation body or the runner.
    // Use its actual arrival predicate at this same read transaction. Timers
    // and controls are independent; a match does not assert admission.
    for r in status["participation"].as_array_mut().into_iter().flatten() {
        if r["body"]["continuation"]["kind"] == "wait"
            && r["body"]["departure"].is_null()
            && r["body"]["closed_by_activity"].is_null()
            && r["body"]["declined"] == false
        {
            r["wake_check"] = wake_check(db, &r["body"])
                .unwrap_or_else(|error| json!({"error":error.to_string()}));
        }
    }
    if let Some(parts) = status["participation"]
        .as_array_mut()
        .filter(|parts| parts.len() > 1)
    {
        // A workspace-wide control can append events to every activity without
        // changing any person's participation. Read the committed revisions'
        // order once, starting from the current heads, in the same snapshot.
        let mut query = db.prepare(
            "SELECT h.id,v.rowid FROM heads h LEFT JOIN versions v USING(kind,id,revision,digest)
             WHERE h.kind='participation'",
        )?;
        let order = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<String, Option<i64>>>>()?;
        for part in parts {
            if let Some(sequence) = part["reference"]["id"]
                .as_str()
                .and_then(|id| order.get(id))
            {
                part["write_order"] = Value::from(*sequence);
            }
        }
    }
    Ok(())
}

/// Phase 0 fast status projection: one bulk `heads JOIN objects` read for core
/// operational records (including `agreement` and `agreement_position`) +
/// in-memory `outcome_ownership`/`handoffs`/`controls` + tiny `delivery_reviews`
/// and `delivery_package_reviews` + index-only counts + unfinished jobs,
/// deferring heavy `delivery_mandates`, `question_applications`, `development`,
/// and `installations` until Phase 1.
fn fast_status(db: &Connection) -> neural::Result<(Value, PathBuf)> {
    let mut personas: Vec<store::Record> = Vec::new();
    let mut work: Vec<store::Record> = Vec::new();
    let mut participation: Vec<store::Record> = Vec::new();
    let mut outcomes: Vec<store::Record> = Vec::new();
    let mut deliveries: Vec<store::Record> = Vec::new();
    let mut handoffs_raw: Vec<store::Record> = Vec::new();
    let mut control_heads: BTreeMap<String, store::Record> = BTreeMap::new();
    let mut human_requests: Vec<store::Record> = Vec::new();
    let mut human_task_roles: Vec<store::Record> = Vec::new();
    let mut acceptances: Vec<store::Record> = Vec::new();
    let mut agreements: Vec<store::Record> = Vec::new();
    let mut agreement_positions: Vec<store::Record> = Vec::new();
    let mut directory = PathBuf::new();

    {
        let mut q = db.prepare(
            "SELECT h.kind,h.id,h.revision,h.digest,o.bytes
             FROM heads h LEFT JOIN objects o ON o.digest=h.digest
             WHERE h.kind IN (
                 'persona','work','participation','outcome','delivery',
                 'handoff','control','human_request','human_task_role',
                 'acceptance','agreement','agreement_position','config'
             )
             ORDER BY h.kind,h.id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(0)?;
            let id: String = r.get(1)?;
            let revision: i64 = r.get(2)?;
            let digest: String = r.get(3)?;
            let bytes: Option<Vec<u8>> = r.get(4)?;
            let body = decode_verified_json(&digest, bytes)?;
            if kind == "config" {
                if id == "runtime" {
                    if let Some(dir) = body["working_directory"].as_str() {
                        directory = PathBuf::from(dir);
                    }
                }
                continue;
            }
            let record = store::Record {
                reference: store::Reference {
                    kind: kind.clone(),
                    id: id.clone(),
                    revision,
                    digest,
                },
                body,
            };
            match kind.as_str() {
                "persona" => personas.push(record),
                "work" => work.push(record),
                "participation" => participation.push(record),
                "outcome" => outcomes.push(record),
                "delivery" => deliveries.push(record),
                "handoff" => handoffs_raw.push(record),
                "control" => {
                    control_heads.insert(id, record);
                }
                "human_request" => human_requests.push(record),
                "human_task_role" => human_task_roles.push(record),
                "acceptance" => acceptances.push(record),
                "agreement" => agreements.push(record),
                "agreement_position" => agreement_positions.push(record),
                _ => {}
            }
        }
    }

    let mut controls = Vec::new();
    {
        let mut q = db.prepare(
            "SELECT scope,state,revision,reason,updated FROM controls ORDER BY scope",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let scope: String = r.get(0)?;
            let state: String = r.get(1)?;
            let revision: i64 = r.get(2)?;
            let reason: String = r.get(3)?;
            let updated: i64 = r.get(4)?;
            let mut value = json!({
                "scope": scope,
                "state": state,
                "revision": revision,
                "reason": reason,
                "updated": updated,
                "record": Value::Null,
                "origin": Value::Null,
            });
            if let Some(record) = control_heads.get(value["scope"].as_str().unwrap_or("")) {
                if ["scope", "state", "revision", "reason", "updated"]
                    .iter()
                    .all(|field| record.body[*field] == value[*field])
                {
                    value["record"] = json!(record.reference.handle());
                    value["origin"] = record.body["origin"].clone();
                }
            }
            controls.push(value);
        }
    }

    let counts = {
        let mut q = db.prepare("SELECT state,COUNT(*) FROM invocations GROUP BY state")?;
        let map = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        map
    };
    let effect_counts = {
        let mut q = db.prepare("SELECT state,COUNT(*) FROM outbox GROUP BY state")?;
        let map = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        map
    };

    let mut jobs = Vec::new();
    {
        let mut q = db.prepare(
            "SELECT h.id,h.revision,h.digest,o.bytes
             FROM heads h LEFT JOIN objects o ON o.digest=h.digest
             WHERE h.kind='job'
               AND o.bytes IS NOT NULL
               AND json_valid(CAST(o.bytes AS TEXT))
               AND json_extract(CAST(o.bytes AS TEXT),'$.state') IN ('running','submitted','uncertain')
             ORDER BY h.id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let revision: i64 = r.get(1)?;
            let digest: String = r.get(2)?;
            let bytes: Option<Vec<u8>> = r.get(3)?;
            let mut body = decode_verified_json(&digest, bytes)?;
            body["reference"] = json!(format!("job:{id}@{revision}"));
            jobs.push(body);
        }
    }

    let parts_by_id: HashMap<&str, &store::Record> = participation
        .iter()
        .map(|r| (r.reference.id.as_str(), r))
        .collect();
    let mut outcome_ownership = BTreeMap::new();
    for o in &outcomes {
        let b = &o.body;
        if b["owner"].is_null()
            && (b["released_by_departure"].is_string()
                || b["released_by_dissolution"].is_string())
        {
            outcome_ownership.insert(
                o.reference.handle(),
                json!({
                    "state": "unowned",
                    "follow_through_gap": false,
                    "responsible": null,
                    "original_author": b["original_author"],
                    "departure": b["released_by_departure"],
                    "dissolution": b["released_by_dissolution"],
                    "accepted_handoff": null,
                    "accepted_responsibility": null,
                }),
            );
            continue;
        }
        let (Some(w), Some(owner)) = (b["work"].as_str(), b["owner"].as_str()) else {
            return Err(neural::failure("Incomplete outcome ownership"));
        };
        if b["state"].as_str() == Some("withdrawn") {
            outcome_ownership.insert(
                o.reference.handle(),
                json!({
                    "state": "withdrawn",
                    "owner": owner,
                    "follow_through_gap": false,
                }),
            );
            continue;
        }
        let part_key = format!("{w}/{owner}");
        let member = parts_by_id.get(part_key.as_str()).copied();
        let continuation = member.and_then(|r| r.body["continuation"]["kind"].as_str());
        let unfinished = b["state"] != "claimed_complete"
            || b["remaining"]
                .as_array()
                .is_some_and(|items| !items.is_empty());
        let state = if !unfinished {
            "claimed_complete"
        } else if member.is_none_or(|r| {
            r.body["accepted"] != true
                || r.body["declined"] == true
                || r.body["departure"].is_string()
                || r.body["closed_by_activity"].is_string()
        }) || continuation == Some("stop")
        {
            "follow_through_gap"
        } else if continuation == Some("wait") {
            "waiting_owner"
        } else if continuation == Some("ready") {
            "ready_owner"
        } else {
            "follow_through_gap"
        };
        outcome_ownership.insert(
            o.reference.handle(),
            json!({
                "state": state,
                "follow_through_gap": state == "follow_through_gap",
                "responsible": owner,
                "continuation": continuation,
                "original_author": b.get("original_author").unwrap_or(&b["owner"]),
                "accepted_handoff": b["accepted_handoff"],
                "accepted_responsibility": b["accepted_responsibility"],
                "departure": b["released_by_departure"],
                "dissolution": b["released_by_dissolution"],
            }),
        );
    }

    let outcomes_by_id: HashMap<&str, &store::Record> = outcomes
        .iter()
        .map(|r| (r.reference.id.as_str(), r))
        .collect();
    let works_by_id: HashMap<&str, &store::Record> =
        work.iter().map(|r| (r.reference.id.as_str(), r)).collect();
    let mut handoffs = Vec::with_capacity(handoffs_raw.len());
    for record in handoffs_raw {
        let mut body = record.body;
        if body["state"] == "offered" {
            let outcome_id = body["outcome_id"]
                .as_str()
                .ok_or_else(|| neural::failure("Missing offered outcome"))?;
            let work_id = body["work"]
                .as_str()
                .ok_or_else(|| neural::failure("Missing handoff activity"))?;
            let head = outcomes_by_id
                .get(outcome_id)
                .ok_or_else(|| neural::failure(format!("missing outcome:{outcome_id}")))?;
            let brief = works_by_id
                .get(work_id)
                .ok_or_else(|| neural::failure(format!("missing work:{work_id}")))?;
            body["basis_current"] = json!(
                head.reference.handle() == body["outcome"]
                    && head.body["owner"] == body["from"]
                    && brief.reference.handle() == body["brief"]
            );
        }
        body["reference"] = json!(record.reference.handle());
        handoffs.push(body);
    }

    let mut delivery_reviews = BTreeMap::<String, Value>::new();
    {
        let mut q = db.prepare(
            "SELECT v.id,v.revision,v.digest,v.created,o.bytes
             FROM versions v LEFT JOIN objects o ON o.digest=v.digest
             WHERE v.kind='acceptance' ORDER BY v.rowid",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let revision: i64 = r.get(1)?;
            let digest: String = r.get(2)?;
            let created: i64 = r.get(3)?;
            let bytes: Option<Vec<u8>> = r.get(4)?;
            let review = decode_verified_json(&digest, bytes)?;
            let delivery = review["delivery"]
                .as_str()
                .ok_or_else(|| neural::failure("Review is missing its exact delivery"))?;
            let count = delivery_reviews
                .get(delivery)
                .and_then(|v| v["decision_count"].as_u64())
                .unwrap_or(0);
            delivery_reviews.insert(
                delivery.to_owned(),
                json!({
                    "reference": format!("acceptance:{id}@{revision}"),
                    "reviewer": review["user"],
                    "accepted": review["accepted"],
                    "reason": review["reason"],
                    "created": created,
                    "reviewed_brief": review["reviewed_brief"],
                    "brief_at_review": review["brief_at_review"],
                    "decision_count": count + 1,
                }),
            );
        }
    }

    let delivery_package_reviews = store::delivery_package_reviews(db)?;

    let mut status = json!({
        "format": "neural-runtime-v2",
        "personas": personas,
        "work": work,
        "participation": participation,
        "human_task_roles": human_task_roles,
        "installations": [],
        "development": [],
        "question_applications": [],
        "acceptances": acceptances,
        "delivery_reviews": delivery_reviews,
        "delivery_package_reviews": delivery_package_reviews,
        "delivery_mandates": {},
        "agreements": agreements,
        "agreement_positions": agreement_positions,
        "outcomes": outcomes,
        "outcome_ownership": outcome_ownership,
        "handoffs": handoffs,
        "deliveries": deliveries,
        "human_requests": human_requests,
        "jobs": jobs,
        "invocations": counts,
        "operations": effect_counts,
        "controls": controls,
        "meaning": "Stored activity, authored judgments and retained deliveries; not an independent quality verdict.",
    });
    enrich_status(db, &mut status)?;
    Ok((status, directory))
}

fn decode_event_row(
    db: &Connection,
    r: &rusqlite::Row<'_>,
    fast: bool,
    cache: Option<&SnapshotCache>,
) -> neural::Result<Value> {
    let seq: i64 = r.get(0)?;
    let work: String = r.get(1)?;
    let actor: String = r.get(2)?;
    let target: String = r.get(3)?;
    let kind: String = r.get(4)?;
    let digest: String = r.get(5)?;
    let created: i64 = r.get(6)?;
    let created_utc: Option<String> = r.get(7)?;
    let invocation: Option<String> = r.get(8)?;
    let bytes = row_bytes(r, 9)?.ok_or_else(|| {
        neural::failure(format!("Missing retained object: object:{digest}"))
    })?;
    if !fast && ai_personas::store::sha256_bytes(bytes) != digest {
        return Err(neural::failure("retained object digest mismatch"));
    }
    let body = decode_fast_json(bytes)?;
    let outcome = if kind == "tool_result" && body["tool"] == "document.print_html" {
        if fast {
            print_outcome_fast(db, &body)
        } else {
            print_outcome(db, seq, &body)
        }
    } else if kind == "tool_result" && body["tool"] == "human.requests" {
        if fast {
            outside_lookup_outcome_fast(db, &work, &body)
        } else {
            super::outside_lookup::outcome(db, &work, &body)
        }
    } else if kind == "tool_result" || kind == "operator_render" {
        tool_outcome(db, &body, fast, cache)?
    } else {
        Value::Null
    };
    let failed_call = if kind == "provider_failure" {
        Some(provider_failures::for_event(
            db,
            &actor,
            &work,
            &target,
            invocation.as_deref(),
            &body,
        )?)
    } else {
        None
    };
    let mut map = serde_json::Map::new();
    map.insert("event".into(), Value::from(seq));
    map.insert("work".into(), Value::from(work));
    map.insert("actor".into(), Value::from(actor));
    map.insert("target".into(), Value::from(target));
    map.insert("kind".into(), Value::from(kind));
    map.insert("body".into(), body);
    map.insert("tool_outcome".into(), outcome);
    map.insert("digest".into(), Value::from(digest));
    map.insert("created".into(), Value::from(created));
    map.insert("created_utc".into(), Value::from(created_utc));
    map.insert("invocation".into(), Value::from(invocation));
    if let Some(fc) = failed_call {
        map.insert("failed_call".into(), fc);
    }
    Ok(Value::Object(map))
}

fn load_events_newest(db: &Connection, limit: i64) -> neural::Result<Vec<Value>> {
    let mut events = Vec::new();
    let mut q = db.prepare(
        "SELECT e.seq,e.work,e.actor,e.target,e.kind,e.digest,e.created,
                strftime('%Y-%m-%d %H:%M:%S UTC',e.created,'unixepoch'),
                e.invocation,o.bytes
         FROM events e LEFT JOIN objects o ON o.digest=e.digest
         ORDER BY e.seq DESC LIMIT ?1",
    )?;
    let mut rows = q.query([limit])?;
    while let Some(r) = rows.next()? {
        events.push(decode_event_row(db, r, false, None)?);
    }
    events.reverse();
    Ok(events)
}

fn load_events_after(db: &Connection, after: i64) -> neural::Result<Vec<Value>> {
    let mut events = Vec::new();
    let mut q = db.prepare(
        "SELECT e.seq,e.work,e.actor,e.target,e.kind,e.digest,e.created,
                strftime('%Y-%m-%d %H:%M:%S UTC',e.created,'unixepoch'),
                e.invocation,o.bytes
         FROM events e LEFT JOIN objects o ON o.digest=e.digest
         WHERE e.seq>?1 ORDER BY e.seq",
    )?;
    let mut rows = q.query([after])?;
    while let Some(r) = rows.next()? {
        events.push(decode_event_row(db, r, false, None)?);
    }
    Ok(events)
}

fn load_events_before(
    db: &Connection,
    before_seq: i64,
    limit: i64,
    cache: &SnapshotCache,
) -> neural::Result<(Vec<Value>, bool)> {
    if before_seq <= 1 {
        return Ok((Vec::new(), false));
    }
    let cap = usize::try_from(limit.max(0)).unwrap_or(0);
    let mut events = Vec::with_capacity(cap);
    let mut has_more = false;
    let mut q = db.prepare_cached(
        "SELECT e.seq,e.work,e.actor,e.target,e.kind,e.digest,e.created,
                strftime('%Y-%m-%d %H:%M:%S UTC',e.created,'unixepoch'),
                e.invocation,o.bytes
         FROM events e LEFT JOIN objects o ON o.digest=e.digest
         WHERE e.seq<?1 ORDER BY e.seq DESC LIMIT ?2",
    )?;
    let mut rows = q.query(rusqlite::params![before_seq, limit + 1])?;
    while let Some(r) = rows.next()? {
        if events.len() >= cap {
            has_more = true;
            break;
        }
        events.push(decode_event_row(db, r, true, Some(cache))?);
    }
    events.reverse();
    Ok((events, has_more))
}

fn load_event_seeds(db: &Connection) -> neural::Result<EventSeeds> {
    let mut work_agg: BTreeMap<String, (usize, i64, i64)> = BTreeMap::new();
    let mut actor_agg: BTreeMap<String, (usize, i64, i64)> = BTreeMap::new();
    {
        // Single pass over `events` computing both per-work and per-actor aggregates
        // (merging what previously required two full table scans).
        let mut q = db.prepare(
            "SELECT work,actor,seq,created,invocation IS NOT NULL AND kind!='appraisal_selected'
             FROM events",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let work_str = r.get_ref(0)?.as_str()?;
            let actor_str = r.get_ref(1)?.as_str()?;
            let seq: i64 = r.get(2)?;
            let created: i64 = r.get(3)?;
            let count_actor: bool = r.get(4)?;

            if let Some((count, max_seq, max_created)) = work_agg.get_mut(work_str) {
                *count += 1;
                if seq >= *max_seq {
                    *max_seq = seq;
                    *max_created = created;
                }
            } else {
                work_agg.insert(work_str.to_owned(), (1, seq, created));
            }

            if count_actor {
                if let Some((count, max_seq, max_created)) = actor_agg.get_mut(actor_str) {
                    *count += 1;
                    if seq >= *max_seq {
                        *max_seq = seq;
                        *max_created = created;
                    }
                } else {
                    actor_agg.insert(actor_str.to_owned(), (1, seq, created));
                }
            }
        }
    }
    let mut delivery_events = Vec::new();
    {
        // Uses the `events_kind_seq(kind, seq)` index to avoid scanning all events.
        let mut q = db.prepare(
            "SELECT e.seq,e.work,e.actor,e.target,e.kind,e.digest,e.created,
                    e.invocation,o.bytes
             FROM events e LEFT JOIN objects o ON o.digest=e.digest
             WHERE e.kind IN ('delivery','delivery_check')
             ORDER BY e.seq",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let seq: i64 = r.get(0)?;
            let work: String = r.get(1)?;
            let actor: String = r.get(2)?;
            let target: String = r.get(3)?;
            let kind: String = r.get(4)?;
            let digest: String = r.get(5)?;
            let created: i64 = r.get(6)?;
            let created_utc = format_utc_timestamp(created);
            let invocation: Option<String> = r.get(7)?;
            let bytes: Option<Vec<u8>> = r.get(8)?;
            let body = decode_verified_json(&digest, bytes)?;
            delivery_events.push(json!({
                "event": seq,
                "work": work,
                "actor": actor,
                "target": target,
                "kind": kind,
                "body": body,
                "tool_outcome": Value::Null,
                "digest": digest,
                "created": created,
                "created_utc": created_utc,
                "invocation": invocation,
            }));
        }
    }
    Ok(EventSeeds {
        work_agg,
        actor_agg,
        delivery_events,
    })
}

fn read_exact_asset_joined(
    db: &Connection,
    handle: &str,
) -> neural::Result<(store::Record, i64, Option<i64>, Option<String>, bool)> {
    let (kind, rest) = handle
        .split_once(':')
        .ok_or_else(|| neural::failure("reference requires kind:id@revision"))?;
    let (id, revision) = rest
        .rsplit_once('@')
        .ok_or_else(|| neural::failure("reference requires an exact revision"))?;
    let revision: i64 = revision.parse()?;
    let mut stmt = db.prepare_cached(
        "SELECT v.digest,o.bytes,v.created,length(bo.bytes),bo.media,
                EXISTS(
                    SELECT 1 FROM heads h
                    WHERE h.kind=v.kind AND h.id=v.id
                      AND h.revision=v.revision AND h.digest=v.digest
                )
         FROM versions v
         LEFT JOIN objects o ON o.digest=v.digest
         LEFT JOIN objects bo ON bo.digest=CASE
             WHEN o.bytes IS NOT NULL
              AND json_valid(CAST(o.bytes AS TEXT))
              AND json_type(CAST(o.bytes AS TEXT),'$.blob')='text'
             THEN json_extract(CAST(o.bytes AS TEXT),'$.blob')
         END
         WHERE v.kind=?1 AND v.id=?2 AND v.revision=?3",
    )?;
    let (digest, bytes, created, size, media, is_current) = stmt
        .query_row(rusqlite::params![kind, id, revision], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<Vec<u8>>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })
        .optional()?
        .ok_or_else(|| {
            neural::failure(format!(
                "No retained version matches exact reference {handle}; copy its observed handle or search its path/cues"
            ))
        })?;
    let body = decode_verified_json(&digest, bytes)?;
    let _ = body["blob"]
        .as_str()
        .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
    Ok((
        store::Record {
            reference: store::Reference {
                kind: kind.into(),
                id: id.into(),
                revision,
                digest,
            },
            body,
        },
        created,
        size,
        media,
        is_current,
    ))
}

fn collect_cited_asset_refs(status: &Value) -> BTreeSet<String> {
    let mut refs = BTreeSet::new();
    for delivery in ["deliveries", "human_requests"]
        .iter()
        .flat_map(|key| status[*key].as_array().into_iter().flatten())
    {
        for reference in delivery["body"]["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            refs.insert(reference.to_owned());
        }
    }
    refs
}

/// Phase 0 asset load: resolve only artifacts cited by deliveries and
/// human_requests via a single joined query per cited ref so Stage Delivery
/// cards show accurate names/sizes/media on Frame 1 without loading 2,000+
/// library assets yet.
fn load_assets_delivery_only(
    db: &Connection,
    status: &Value,
    cache: &mut SnapshotCache,
) -> neural::Result<(SharedVec<Value>, u64, bool, bool)> {
    let total_asset_heads: i64 =
        db.query_row("SELECT COUNT(*) FROM heads WHERE kind='asset'", [], |r| {
            r.get(0)
        })?;
    let mut delivery_refs = BTreeSet::new();
    for delivery in status["deliveries"].as_array().into_iter().flatten() {
        for reference in delivery["body"]["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            delivery_refs.insert(reference.to_owned());
        }
    }
    let mut request_refs = BTreeSet::new();
    for req in status["human_requests"].as_array().into_iter().flatten() {
        for reference in req["body"]["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !delivery_refs.contains(reference) {
                request_refs.insert(reference.to_owned());
            }
        }
    }

    let mut assets = Vec::with_capacity(delivery_refs.len() + request_refs.len());
    let mut head_keys = Vec::new();
    let mut historical_refs = BTreeSet::new();
    let mut blob_meta = Vec::new();

    for reference in &delivery_refs {
        let (record, created, size, media, is_current) = read_exact_asset_joined(db, reference)?;
        let blob = record.body["blob"].as_str().unwrap_or("");
        if let (Some(sz), Some(med)) = (size, media.as_ref()) {
            cache.assets.insert(
                (record.reference.id.clone(), record.reference.revision),
                CachedAssetMeta {
                    blob: blob.to_owned(),
                    size: sz,
                    media: med.clone(),
                    created,
                    path: record.body["path"].clone(),
                },
            );
        }
        if is_current {
            head_keys.push((
                record.reference.id.clone(),
                record.reference.revision,
                record.reference.digest.clone(),
            ));
        } else {
            historical_refs.insert(reference.clone());
            cache
                .historical_assets
                .insert(reference.clone(), record.clone());
        }
        blob_meta.push((size, media.clone()));
        let handle = record.reference.handle();
        assets.push(json!({
            "reference": handle,
            "body": record.body,
            "size": size,
            "media": media,
            "created": created,
            "revision": record.reference.revision,
            "current": is_current,
        }));
    }
    for reference in &request_refs {
        // Phase 0 reads raw unverified human_request heads; tolerate broken refs
        // here and let Phase 1's canonical `human_requests::register::workspace`
        // report unavailable requests cleanly.
        let Ok((record, created, size, media, is_current)) = read_exact_asset_joined(db, reference)
        else {
            continue;
        };
        let blob = record.body["blob"].as_str().unwrap_or("");
        if let (Some(sz), Some(med)) = (size, media.as_ref()) {
            cache.assets.insert(
                (record.reference.id.clone(), record.reference.revision),
                CachedAssetMeta {
                    blob: blob.to_owned(),
                    size: sz,
                    media: med.clone(),
                    created,
                    path: record.body["path"].clone(),
                },
            );
        }
        if is_current {
            head_keys.push((
                record.reference.id.clone(),
                record.reference.revision,
                record.reference.digest.clone(),
            ));
        } else {
            historical_refs.insert(reference.clone());
            cache
                .historical_assets
                .insert(reference.clone(), record.clone());
        }
        blob_meta.push((size, media.clone()));
        let handle = record.reference.handle();
        assets.push(json!({
            "reference": handle,
            "body": record.body,
            "size": size,
            "media": media,
            "created": created,
            "revision": record.reference.revision,
            "current": is_current,
        }));
    }

    assets.sort_by_key(|a| std::cmp::Reverse(a["created"].as_i64().unwrap_or(0)));
    let complete = total_asset_heads == 0;
    if complete {
        cache.asset_heads_complete = true;
    }
    let sig = AssetsSignature {
        complete,
        heads: head_keys,
        historical_refs,
        blob_meta,
    };
    cache.assets_version = cache.assets_version.wrapping_add(1).max(1);
    cache.cached_assets = SharedVec::from_vec(assets);
    cache.assets_signature = Some(sig);
    Ok((
        cache.cached_assets.clone(),
        cache.assets_version,
        complete,
        true,
    ))
}

/// Phase 1 / steady-state full asset load with single-JOIN cold path,
/// signature-based `Arc::clone` memoization on unchanged commits, and
/// single-JOIN incremental fetch for changed heads/blobs.
fn load_assets_full(
    db: &Connection,
    status: &Value,
    cache: &mut SnapshotCache,
) -> neural::Result<(SharedVec<Value>, u64, bool)> {
    let cited_refs = collect_cited_asset_refs(status);

    if cache.asset_heads_complete {
        let mut head_keys = Vec::new();
        let mut current_handles = HashSet::new();
        {
            let mut q = db.prepare(
                "SELECT id,revision,digest FROM heads WHERE kind='asset' ORDER BY id",
            )?;
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                let id: String = r.get(0)?;
                let revision: i64 = r.get(1)?;
                let digest: String = r.get(2)?;
                current_handles.insert(format!("asset:{id}@{revision}"));
                head_keys.push((id, revision, digest));
            }
        }
        let historical_only: BTreeSet<String> = cited_refs
            .into_iter()
            .filter(|r| !current_handles.contains(r))
            .collect();

        if let Some(sig) = cache.assets_signature.as_ref() {
            if sig.complete
                && sig.heads == head_keys
                && sig.historical_refs == historical_only
                && !sig.has_missing_blob()
            {
                return Ok((cache.cached_assets.clone(), cache.assets_version, false));
            }
        }

        let mut assets = Vec::with_capacity(head_keys.len() + historical_only.len());
        let mut blob_meta = Vec::with_capacity(head_keys.len() + historical_only.len());
        let mut active_asset_head_keys = BTreeSet::new();
        let mut active_asset_keys = BTreeSet::new();
        let mut active_historical_assets = BTreeSet::new();

        for (id, revision, digest) in &head_keys {
            let head_key = (id.clone(), *revision, digest.clone());
            let asset_key = (id.clone(), *revision);
            let (body, size, media, created) = if let Some(cached_body) =
                cache.asset_heads.get(&head_key).cloned()
            {
                let blob = cached_body["blob"]
                    .as_str()
                    .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
                if let Some(meta) = cache
                    .assets
                    .get(&asset_key)
                    .filter(|entry| entry.blob == blob)
                {
                    (
                        cached_body,
                        Some(meta.size),
                        Some(meta.media.clone()),
                        meta.created,
                    )
                } else {
                    let mut stmt = db.prepare_cached(
                        "SELECT v.created,length(bo.bytes),bo.media
                         FROM versions v
                         LEFT JOIN objects bo ON bo.digest=?3
                         WHERE v.kind='asset' AND v.id=?1 AND v.revision=?2",
                    )?;
                    let (created, size, media): (i64, Option<i64>, Option<String>) = stmt
                        .query_row(rusqlite::params![id, revision, blob], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                        })?;
                    if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                        cache.assets.insert(
                            asset_key.clone(),
                            CachedAssetMeta {
                                blob: blob.to_owned(),
                                size: sz,
                                media: med.clone(),
                                created,
                                path: cached_body["path"].clone(),
                            },
                        );
                    }
                    (cached_body, size, media, created)
                }
            } else {
                let mut stmt = db.prepare_cached(
                    "SELECT o.bytes,v.created,length(bo.bytes),bo.media
                     FROM versions v
                     LEFT JOIN objects o ON o.digest=?3
                     LEFT JOIN objects bo ON bo.digest=CASE
                         WHEN o.bytes IS NOT NULL
                          AND json_valid(CAST(o.bytes AS TEXT))
                          AND json_type(CAST(o.bytes AS TEXT),'$.blob')='text'
                         THEN json_extract(CAST(o.bytes AS TEXT),'$.blob')
                     END
                     WHERE v.kind='asset' AND v.id=?1 AND v.revision=?2",
                )?;
                let (bytes, created, size, media): (
                    Option<Vec<u8>>,
                    i64,
                    Option<i64>,
                    Option<String>,
                ) = stmt.query_row(rusqlite::params![id, revision, digest], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                let body = decode_verified_json(digest, bytes)?;
                let blob = body["blob"]
                    .as_str()
                    .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
                cache.asset_heads.insert(head_key.clone(), body.clone());
                if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                    cache.assets.insert(
                        asset_key.clone(),
                        CachedAssetMeta {
                            blob: blob.to_owned(),
                            size: sz,
                            media: med.clone(),
                            created,
                            path: body["path"].clone(),
                        },
                    );
                }
                (body, size, media, created)
            };
            active_asset_head_keys.insert(head_key);
            active_asset_keys.insert(asset_key);
            blob_meta.push((size, media.clone()));
            let handle = format!("asset:{id}@{revision}");
            assets.push(json!({
                "reference": handle,
                "body": body,
                "size": size,
                "media": media,
                "created": created,
                "revision": revision,
                "current": true,
            }));
        }

        for reference in &historical_only {
            let (record, size, media, created) = if let Some(cached_rec) =
                cache.historical_assets.get(reference).cloned()
            {
                let blob = cached_rec.body["blob"]
                    .as_str()
                    .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
                let key = (cached_rec.reference.id.clone(), cached_rec.reference.revision);
                if let Some(meta) = cache.assets.get(&key).filter(|entry| entry.blob == blob) {
                    (
                        cached_rec,
                        Some(meta.size),
                        Some(meta.media.clone()),
                        meta.created,
                    )
                } else {
                    let (rec, created, size, media, _) = read_exact_asset_joined(db, reference)?;
                    let blob = rec.body["blob"].as_str().unwrap_or("");
                    if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                        cache.assets.insert(
                            (rec.reference.id.clone(), rec.reference.revision),
                            CachedAssetMeta {
                                blob: blob.to_owned(),
                                size: sz,
                                media: med.clone(),
                                created,
                                path: rec.body["path"].clone(),
                            },
                        );
                    }
                    (rec, size, media, created)
                }
            } else {
                let (rec, created, size, media, _) = read_exact_asset_joined(db, reference)?;
                let blob = rec.body["blob"].as_str().unwrap_or("");
                cache
                    .historical_assets
                    .insert(reference.clone(), rec.clone());
                if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                    cache.assets.insert(
                        (rec.reference.id.clone(), rec.reference.revision),
                        CachedAssetMeta {
                            blob: blob.to_owned(),
                            size: sz,
                            media: med.clone(),
                            created,
                            path: rec.body["path"].clone(),
                        },
                    );
                }
                (rec, size, media, created)
            };
            active_historical_assets.insert(reference.clone());
            active_asset_keys.insert((record.reference.id.clone(), record.reference.revision));
            blob_meta.push((size, media.clone()));
            let handle = record.reference.handle();
            assets.push(json!({
                "reference": handle,
                "body": record.body,
                "size": size,
                "media": media,
                "created": created,
                "revision": record.reference.revision,
                "current": false,
            }));
        }

        cache
            .asset_heads
            .retain(|key, _| active_asset_head_keys.contains(key));
        cache
            .historical_assets
            .retain(|reference, _| active_historical_assets.contains(reference));
        cache
            .assets
            .retain(|key, _| active_asset_keys.contains(key));
        assets.sort_by_key(|a| std::cmp::Reverse(a["created"].as_i64().unwrap_or(0)));
        let new_sig = AssetsSignature {
            complete: true,
            heads: head_keys,
            historical_refs: historical_only,
            blob_meta,
        };
        if cache.assets_signature.as_ref() == Some(&new_sig) {
            return Ok((cache.cached_assets.clone(), cache.assets_version, false));
        }
        cache.assets_version = cache.assets_version.wrapping_add(1).max(1);
        cache.cached_assets = SharedVec::from_vec(assets);
        cache.assets_signature = Some(new_sig);
        return Ok((cache.cached_assets.clone(), cache.assets_version, true));
    }

    // Cold single-JOIN bulk load (Phase 1): replaces 4,000+ N+1 queries with 1 query.
    let mut head_keys = Vec::new();
    let mut current_handles = HashSet::new();
    let mut assets = Vec::new();
    let mut blob_meta = Vec::new();
    let mut active_asset_head_keys = BTreeSet::new();
    let mut active_asset_keys = BTreeSet::new();
    {
        let mut q = db.prepare(
            "SELECT h.id,h.revision,h.digest,o.bytes,v.created,length(bo.bytes),bo.media
             FROM heads h
             LEFT JOIN objects o ON o.digest=h.digest
             LEFT JOIN versions v ON v.kind=h.kind AND v.id=h.id AND v.revision=h.revision
             LEFT JOIN objects bo ON bo.digest=CASE
                 WHEN o.bytes IS NOT NULL
                  AND json_valid(CAST(o.bytes AS TEXT))
                  AND json_type(CAST(o.bytes AS TEXT),'$.blob')='text'
                 THEN json_extract(CAST(o.bytes AS TEXT),'$.blob')
             END
             WHERE h.kind='asset'
             ORDER BY h.id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let revision: i64 = r.get(1)?;
            let digest: String = r.get(2)?;
            let bytes: Option<Vec<u8>> = r.get(3)?;
            let created: i64 = r
                .get::<_, Option<i64>>(4)?
                .ok_or_else(|| neural::failure("Asset head is missing its version record"))?;
            let size: Option<i64> = r.get(5)?;
            let media: Option<String> = r.get(6)?;
            let body = decode_verified_json(&digest, bytes)?;
            let blob = body["blob"]
                .as_str()
                .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
            let head_key = (id.clone(), revision, digest.clone());
            let asset_key = (id.clone(), revision);
            cache.asset_heads.insert(head_key.clone(), body.clone());
            if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                cache.assets.insert(
                    asset_key.clone(),
                    CachedAssetMeta {
                        blob: blob.to_owned(),
                        size: sz,
                        media: med.clone(),
                        created,
                        path: body["path"].clone(),
                    },
                );
            }
            active_asset_head_keys.insert(head_key.clone());
            active_asset_keys.insert(asset_key);
            let handle = format!("asset:{id}@{revision}");
            current_handles.insert(handle.clone());
            head_keys.push(head_key);
            blob_meta.push((size, media.clone()));
            assets.push(json!({
                "reference": handle,
                "body": body,
                "size": size,
                "media": media,
                "created": created,
                "revision": revision,
                "current": true,
            }));
        }
    }

    let historical_only: BTreeSet<String> = cited_refs
        .into_iter()
        .filter(|r| !current_handles.contains(r))
        .collect();
    let mut active_historical_assets = BTreeSet::new();
    for reference in &historical_only {
        let (record, size, media, created) = if let Some(cached_rec) =
            cache.historical_assets.get(reference).cloned()
        {
            let blob = cached_rec.body["blob"]
                .as_str()
                .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
            let key = (cached_rec.reference.id.clone(), cached_rec.reference.revision);
            if let Some(meta) = cache.assets.get(&key).filter(|entry| entry.blob == blob) {
                (
                    cached_rec,
                    Some(meta.size),
                    Some(meta.media.clone()),
                    meta.created,
                )
            } else {
                let (rec, created, size, media, _) = read_exact_asset_joined(db, reference)?;
                let blob = rec.body["blob"].as_str().unwrap_or("");
                if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                    cache.assets.insert(
                        (rec.reference.id.clone(), rec.reference.revision),
                        CachedAssetMeta {
                            blob: blob.to_owned(),
                            size: sz,
                            media: med.clone(),
                            created,
                            path: rec.body["path"].clone(),
                        },
                    );
                }
                (rec, size, media, created)
            }
        } else {
            let (rec, created, size, media, _) = read_exact_asset_joined(db, reference)?;
            let blob = rec.body["blob"].as_str().unwrap_or("");
            cache
                .historical_assets
                .insert(reference.clone(), rec.clone());
            if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                cache.assets.insert(
                    (rec.reference.id.clone(), rec.reference.revision),
                    CachedAssetMeta {
                        blob: blob.to_owned(),
                        size: sz,
                        media: med.clone(),
                        created,
                        path: rec.body["path"].clone(),
                    },
                );
            }
            (rec, size, media, created)
        };
        active_historical_assets.insert(reference.clone());
        active_asset_keys.insert((record.reference.id.clone(), record.reference.revision));
        blob_meta.push((size, media.clone()));
        let handle = record.reference.handle();
        assets.push(json!({
            "reference": handle,
            "body": record.body,
            "size": size,
            "media": media,
            "created": created,
            "revision": record.reference.revision,
            "current": false,
        }));
    }

    cache.asset_heads_complete = true;
    cache
        .asset_heads
        .retain(|key, _| active_asset_head_keys.contains(key));
    cache
        .historical_assets
        .retain(|reference, _| active_historical_assets.contains(reference));
    cache
        .assets
        .retain(|key, _| active_asset_keys.contains(key));
    assets.sort_by_key(|a| std::cmp::Reverse(a["created"].as_i64().unwrap_or(0)));
    let new_sig = AssetsSignature {
        complete: true,
        heads: head_keys,
        historical_refs: historical_only,
        blob_meta,
    };
    if cache.assets_signature.as_ref() == Some(&new_sig) {
        return Ok((cache.cached_assets.clone(), cache.assets_version, false));
    }
    cache.assets_version = cache.assets_version.wrapping_add(1).max(1);
    cache.cached_assets = SharedVec::from_vec(assets);
    cache.assets_signature = Some(new_sig);
    Ok((cache.cached_assets.clone(), cache.assets_version, true))
}

fn open_work_ids(status: &Value) -> HashSet<&str> {
    status["work"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["body"]["phase"] != "dissolved")
        .filter_map(|w| w["body"]["id"].as_str())
        .collect()
}

fn load_characters_and_recovery(
    db: &Connection,
    status: &Value,
    cache: &mut SnapshotCache,
    fast_only: bool,
) -> neural::Result<(BTreeMap<String, Character>, BTreeMap<String, Value>, bool)> {
    let mut characters = BTreeMap::new();
    let mut active_character_keys = BTreeSet::new();
    let mut inference_recovery = BTreeMap::new();
    let personas = status["personas"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let active_personas: Option<HashSet<&str>> = if fast_only && personas.len() > 24 {
        let open_works = open_work_ids(status);
        let set: HashSet<&str> = status["participation"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| {
                p["body"]["work"]
                    .as_str()
                    .is_some_and(|w| open_works.contains(w))
            })
            .filter_map(|p| p["body"]["persona"].as_str())
            .collect();
        (!set.is_empty()).then_some(set)
    } else {
        None
    };

    let mut all_complete = true;
    for p in personas {
        let actor = p["body"]["id"].as_str().unwrap_or("");
        if let Some(recovery) = neural::recovery::pending(db, actor)? {
            inference_recovery.insert(actor.to_owned(), recovery);
        }
        if let Some(digest) = p["body"]["model"].as_str() {
            if let Some(filter) = active_personas.as_ref() {
                if !filter.contains(actor) {
                    all_complete = false;
                    continue;
                }
            }
            let key = (actor.to_owned(), digest.to_owned());
            let character = if fast_only {
                if let Some(cached) = cache.characters.get(&key) {
                    if !cached.full {
                        all_complete = false;
                    }
                    cached.character.clone()
                } else {
                    all_complete = false;
                    let contract = standard_contract();
                    let model: ModelPackage = store::object(db, digest)?;
                    let baseline = model
                        .evaluate(contract, &Appraisal::default())
                        .map_err(neural::failure)?;
                    if model.persona != actor {
                        return Err(neural::failure(
                            "Character package owner or fingerprint differs",
                        ));
                    }
                    let built = Character {
                        model,
                        previous: None,
                        numerical: String::new(),
                        baseline,
                        epoch1: None,
                        epoch1_baseline: None,
                    };
                    cache.characters.insert(
                        key.clone(),
                        CachedCharacterEntry {
                            character: built.clone(),
                            full: false,
                        },
                    );
                    built
                }
            } else if let Some(cached) = cache.characters.get(&key).filter(|entry| entry.full) {
                cached.character.clone()
            } else {
                let contract = standard_contract();
                let (model, baseline) = if let Some(partial) = cache.characters.get(&key) {
                    let m = partial.character.model.clone();
                    let b = partial.character.baseline.clone();
                    if m.persona != actor || m.digest().map_err(neural::failure)? != digest {
                        return Err(neural::failure(
                            "Character package owner or fingerprint differs",
                        ));
                    }
                    (m, b)
                } else {
                    let model: ModelPackage = store::object(db, digest)?;
                    let baseline = model
                        .evaluate(contract, &Appraisal::default())
                        .map_err(neural::failure)?;
                    if model.persona != actor || model.digest().map_err(neural::failure)? != digest
                    {
                        return Err(neural::failure(
                            "Character package owner or fingerprint differs",
                        ));
                    }
                    (model, baseline)
                };
                let previous = model
                    .predecessor
                    .as_deref()
                    .map(|prev_digest| -> neural::Result<_> {
                        if let Some(prev_cached) =
                            cache.characters.get(&(actor.to_owned(), prev_digest.to_owned()))
                        {
                            return Ok(prev_cached.character.model.clone());
                        }
                        let package: ModelPackage = store::object(db, prev_digest)?;
                        package.validate(contract).map_err(neural::failure)?;
                        if package.persona != actor
                            || package.digest().map_err(neural::failure)? != prev_digest
                        {
                            return Err(neural::failure(
                                "Predecessor is not an exact model of this persona",
                            ));
                        }
                        Ok(package)
                    })
                    .transpose()?;
                let (epoch1, epoch1_baseline) = resolve_epoch1(
                    db,
                    contract,
                    cache,
                    actor,
                    digest,
                    model.predecessor.as_deref(),
                    previous.as_ref(),
                );
                let numerical = model.numerical_digest(contract).map_err(neural::failure)?;
                let built = Character {
                    model,
                    previous,
                    numerical,
                    baseline,
                    epoch1,
                    epoch1_baseline,
                };
                cache.characters.insert(
                    key.clone(),
                    CachedCharacterEntry {
                        character: built.clone(),
                        full: true,
                    },
                );
                built
            };
            active_character_keys.insert(key);
            characters.insert(actor.to_owned(), character);
        }
    }
    if !fast_only {
        cache
            .characters
            .retain(|key, _| active_character_keys.contains(key));
        all_complete = true;
    }
    Ok((characters, inference_recovery, all_complete))
}

fn load_evaluations(
    db: &Connection,
    status: &Value,
    cache: &mut SnapshotCache,
    open_works_only: bool,
) -> neural::Result<(BTreeMap<String, Evaluation>, BTreeMap<(String, String), Value>)> {
    let open_works = open_works_only.then(|| open_work_ids(status));
    let dissolved_works: HashMap<&str, (i64, &str)> = if open_works_only {
        HashMap::new()
    } else {
        status["work"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["body"]["phase"] == "dissolved")
            .filter_map(|w| {
                let id = w["body"]["id"].as_str()?;
                let rev = w["reference"]["revision"].as_i64()?;
                let digest = w["reference"]["digest"].as_str()?;
                Some((id, (rev, digest)))
            })
            .collect()
    };
    let persona_models: HashMap<&str, Option<&str>> = if dissolved_works.is_empty() {
        HashMap::new()
    } else {
        status["personas"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let id = p["body"]["id"].as_str()?;
                Some((id, p["body"]["model"].as_str()))
            })
            .collect()
    };
    let now = neural::now();
    let mut evaluations = BTreeMap::new();
    let mut appraisal_provenance = BTreeMap::new();
    let mut active_dissolved_keys = BTreeSet::new();
    for p in status["participation"].as_array().into_iter().flatten() {
        if let Some(open) = open_works.as_ref() {
            if !p["body"]["work"]
                .as_str()
                .is_some_and(|w| open.contains(w))
            {
                continue;
            }
        }
        if let Some(reference) = p["body"]["last_evaluation"].as_str() {
            if let Some(digest) = reference.strip_prefix("object:") {
                let evaluation = if let Some(cached) = cache.evaluations.get(reference) {
                    cached.clone()
                } else {
                    let loaded: Evaluation = store::object(db, digest)?;
                    cache
                        .evaluations
                        .insert(reference.to_owned(), loaded.clone());
                    loaded
                };
                let work_id = p["body"]["work"].as_str().unwrap_or("");
                let persona_id = p["body"]["persona"].as_str().unwrap_or("");
                let dissolved_key = dissolved_works.get(work_id).and_then(|&(w_rev, w_dig)| {
                    let p_rev = p["reference"]["revision"].as_i64()?;
                    let p_dig = p["reference"]["digest"].as_str()?;
                    let model = persona_models
                        .get(persona_id)
                        .copied()
                        .flatten()
                        .map(str::to_owned);
                    Some(DissolvedProvenanceKey {
                        work_revision: w_rev,
                        work_digest: w_dig.to_owned(),
                        part_revision: p_rev,
                        part_digest: p_dig.to_owned(),
                        persona_model: model,
                        last_evaluation: reference.to_owned(),
                    })
                });
                if let Some(ref dkey) = dissolved_key {
                    let pair = (work_id.to_owned(), persona_id.to_owned());
                    active_dissolved_keys.insert(pair.clone());
                    if let Some(cached) = cache.dissolved_provenance.get(&pair) {
                        if &cached.key == dkey && cached.reconsider_at.is_none_or(|at| now < at) {
                            if let Some(prov) = cached.provenance.as_ref() {
                                appraisal_provenance.insert(pair, prov.clone());
                            }
                            evaluations.insert(reference.into(), evaluation);
                            continue;
                        }
                    }
                }
                let participation: neural::protocol::Participation =
                    serde_json::from_value(p["body"].clone())?;
                let observed = neural::context::appraisal_context(db, &participation)?;
                let selected = &observed["contextual"];
                let origin = if selected["provenance"].is_object() {
                    Some(selected["provenance"].clone())
                } else {
                    neural::context::appraisal_provenance(
                        db,
                        &participation.work,
                        &participation.persona,
                        reference,
                        participation.turn,
                    )?
                };
                let mut computed_prov = None;
                let mut reconsider_at = None;
                if let Some(mut provenance) = origin {
                    provenance["basis"] = observed["basis"].clone();
                    provenance["correspondence"] = selected["correspondence"].clone();
                    provenance["changed_dependencies"] = selected["changed_dependencies"].clone();
                    let review = match selected.get("reconsideration") {
                        Some(current) => Some(("reconsideration", current.clone())),
                        None => evaluation
                            .appraisal
                            .reconsideration
                            .as_ref()
                            .map(|rule| {
                                serde_json::to_value(rule)
                                    .map(|v| ("recorded_reconsideration", v))
                            })
                            .transpose()?,
                    };
                    if let Some((key, mut review)) = review {
                        if let Some(deadline) = review["at_unix"].as_i64() {
                            if key == "reconsideration" {
                                reconsider_at = Some(deadline);
                            }
                            if let Some(utc) = format_utc_timestamp(deadline) {
                                review["at_utc"] = json!(utc);
                            }
                        }
                        provenance[key] = review;
                    }
                    computed_prov = Some(provenance.clone());
                    appraisal_provenance
                        .insert((participation.work.clone(), participation.persona.clone()), provenance);
                }
                if let Some(dkey) = dissolved_key {
                    cache.dissolved_provenance.insert(
                        (participation.work, participation.persona),
                        CachedDissolvedProvenance {
                            key: dkey,
                            provenance: computed_prov,
                            reconsider_at,
                        },
                    );
                }
                evaluations.insert(reference.into(), evaluation);
            }
        }
    }
    if !open_works_only {
        cache
            .evaluations
            .retain(|reference, _| evaluations.contains_key(reference));
        cache
            .dissolved_provenance
            .retain(|pair, _| active_dissolved_keys.contains(pair));
    }
    Ok((evaluations, appraisal_provenance))
}

fn load_candidates_and_assessments(
    db: &Connection,
    cache: &mut SnapshotCache,
) -> neural::Result<(Vec<Value>, Vec<Value>)> {
    let mut candidates = Vec::new();
    let mut active_candidate_keys = BTreeSet::new();
    {
        let mut candidate_heads = db.prepare(
            "SELECT id,revision,digest FROM heads WHERE kind='candidate' ORDER BY id",
        )?;
        for row in candidate_heads.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, revision, digest) = row?;
            let key = (id.clone(), revision, digest.clone());
            let entry = if let Some(cached) = cache.candidates.get(&key) {
                cached.clone()
            } else {
                let body = read_verified_json(db, &digest)?;
                let built = json!({
                    "reference": format!("candidate:{id}@{revision}"),
                    "body": body,
                });
                cache.candidates.insert(key.clone(), built.clone());
                built
            };
            active_candidate_keys.insert(key);
            candidates.push(entry);
        }
    }
    cache
        .candidates
        .retain(|key, _| active_candidate_keys.contains(key));
    let mut assessments = Vec::new();
    let mut active_assessment_keys = BTreeSet::new();
    {
        let mut assessment_heads = db.prepare(
            "SELECT h.id,h.revision,h.digest FROM heads h JOIN versions v
             ON (h.kind,h.id,h.revision)=(v.kind,v.id,v.revision)
             WHERE h.kind='assessment' ORDER BY v.created DESC,v.rowid DESC",
        )?;
        for row in assessment_heads.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, revision, digest) = row?;
            let key = (id.clone(), revision, digest.clone());
            let entry = if let Some(cached) = cache.assessments.get(&key) {
                cached.clone()
            } else {
                let body = read_verified_json(db, &digest)?;
                let mut cases = Vec::new();
                let mut max_projection: Option<u64> = None;
                for case in body["observations"].as_array().into_iter().flatten() {
                    let arms = case["arms"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|arm| {
                            let outputs = arm["evaluation"]["outputs"].as_object().map(|axes| {
                                axes.iter()
                                    .map(|(name, axis)| (name.clone(), axis["value"].clone()))
                                    .collect::<serde_json::Map<_, _>>()
                            });
                            json!({
                                "arm": arm["arm"],
                                "response": arm["response"],
                                "state": arm["state"],
                                "error": arm["error"],
                                "outputs": outputs,
                                "option_inclinations": arm["option_inclinations"],
                                "receipt": arm["receipt"],
                            })
                        })
                        .collect::<Vec<_>>();
                    let case_projection = case["replay_projection"]
                        .as_u64()
                        .or_else(|| case["origin"]["replay_projection"].as_u64())
                        .or_else(|| matched_replay_projection(db, &case["matched_input"]))
                        .or_else(|| {
                            case["arms"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find_map(|arm| {
                                    matched_replay_projection(db, &arm["matched_input"])
                                })
                        });
                    if let Some(proj) = case_projection {
                        max_projection = Some(max_projection.map_or(proj, |cur| cur.max(proj)));
                    }
                    cases.push(json!({
                        "origin": case["origin"],
                        "situation": case["probe"]["situation"],
                        "matched_input": case["matched_input"],
                        "replay_projection": case_projection,
                        "image_count": case["image_count"],
                        "arms": arms,
                    }));
                }
                let replay_projection = body["replay_projection"]
                    .as_u64()
                    .or_else(|| matched_replay_projection(db, &body["matched_input"]))
                    .or(max_projection);
                let built = json!({
                    "reference": format!("assessment:{id}@{revision}"),
                    "owner": body["owner"],
                    "kind": body["comparison_kind"],
                    "candidate": body["candidate"],
                    "completed": body["completed"],
                    "interruption": body["interruption"],
                    "replay_projection": replay_projection,
                    "cases": cases,
                });
                cache.assessments.insert(key.clone(), built.clone());
                built
            };
            active_assessment_keys.insert(key);
            assessments.push(entry);
        }
    }
    cache
        .assessments
        .retain(|key, _| active_assessment_keys.contains(key));
    Ok((candidates, assessments))
}

fn project_decision_row(
    db: &Connection,
    r: &rusqlite::Row<'_>,
    fast: bool,
) -> neural::Result<Value> {
    let invocation: String = r.get(0)?;
    let actor: String = r.get(1)?;
    let work: String = r.get(2)?;
    let response: String = r.get(3)?;
    let request: String = r.get(4)?;
    let accepted: i64 = r.get(5)?;
    let order: i64 = r.get(6)?;
    let accepted_utc: Option<String> = r.get(7)?;
    let cu_rev: Option<i64> = r.get(9)?;
    let cu_digest: Option<String> = r.get(10)?;

    let response_bytes = row_bytes(r, 8)?.ok_or_else(|| {
        neural::failure(format!("Missing retained object: object:{response}"))
    })?;
    if !fast && ai_personas::store::sha256_bytes(response_bytes) != response {
        return Err(neural::failure("retained object digest mismatch"));
    }
    let mut decision = decode_fast_json(response_bytes)?;
    let operations: Vec<Value> = match decision.get_mut("operations").map(Value::take) {
        Some(Value::Array(ops)) => ops
            .into_iter()
            .filter_map(|mut op| {
                let keep = matches!(
                    op["tool"].as_str(),
                    Some(
                        "development.update"
                            | "development.close"
                            | "persona.initialize"
                            | "persona.evaluate"
                            | "persona.paths"
                            | "persona.replay_input"
                            | "persona.patch"
                            | "persona.assess"
                    )
                );
                if !keep {
                    return None;
                }
                let mut entry = serde_json::Map::new();
                entry.insert("id".into(), op["id"].take());
                entry.insert("tool".into(), op["tool"].take());
                Some(Value::Object(entry))
            })
            .collect(),
        _ => Vec::new(),
    };

    let (character_use, basis, has_image_inputs, is_before_action) =
        if let (Some(rev), Some(digest)) = (cu_rev, cu_digest) {
            let bytes = row_bytes(r, 11)?.ok_or_else(|| {
                neural::failure(format!("Missing retained object: object:{digest}"))
            })?;
            if !fast && ai_personas::store::sha256_bytes(bytes) != digest {
                return Err(neural::failure("retained object digest mismatch"));
            }
            let meta: CharacterUseMeta = serde_json::from_slice(bytes)?;
            (
                Some(format!("character_use:{invocation}@{rev}")),
                Some(if meta.contextual_is_object {
                    "contextual"
                } else {
                    "baseline"
                }),
                meta.has_image_inputs,
                meta.is_before_action,
            )
        } else {
            (None, None, false, false)
        };

    // Screen on the cheap, already-loaded receipt. Do not identify a
    // follow-up from this pointer alone or assume it is the next row.
    // Skip expensive `provider_evidence::accepted(..., true)` on historical
    // bulk backfill (unused by Stage).
    let pre_action = if !fast && is_before_action {
        match neural::character_paths::pre_action_source(db, &actor, &work, &invocation) {
            Ok(Some(source)) => json!({"source":source}),
            Ok(None) => Value::Null,
            Err(error) => json!({"error":error.to_string()}),
        }
    } else {
        Value::Null
    };
    let maintenance = decision["persona_maintenance"].take();
    let deferred_questions = if maintenance["kind"] == "defer" {
        neural::development::deferred_revisions(db, &invocation)?
    } else {
        Vec::new()
    };
    let trial: Option<Value> = if maintenance["kind"] == "trial" {
        let mut stmt = db.prepare_cached(
            "SELECT digest FROM events WHERE invocation=?1 AND work=?2 AND actor=?3 AND target=actor AND kind='personal_trial_proposed'",
        )?;
        let digest: Option<String> = stmt
            .query_row(rusqlite::params![invocation, work, actor], |r| r.get(0))
            .optional()?;
        digest
            .map(|d| {
                if fast {
                    read_fast_json(db, &d)
                } else {
                    store::object(db, &d)
                }
            })
            .transpose()?
    } else {
        None
    };
    let character_stance = match decision.get_mut("character_stance").map(Value::take) {
        Some(v) if v.is_object() => v,
        _ => Value::Null,
    };
    let judgment = decision["work"].take();
    let continuation = decision["continuation"].take();
    let behavior = decision["behavior"].take();
    let next_model = decision["next_model"].take();
    let next_appraisal = decision["next_context"]["appraisal"].take();

    let mut map = serde_json::Map::new();
    map.insert("character_use".into(), Value::from(character_use));
    map.insert("basis".into(), Value::from(basis));
    map.insert("has_image_inputs".into(), Value::from(has_image_inputs));
    map.insert("deferred_questions".into(), Value::Array(deferred_questions));
    map.insert("trial".into(), trial.unwrap_or(Value::Null));
    map.insert("invocation".into(), Value::from(invocation));
    map.insert("actor".into(), Value::from(actor));
    map.insert("work".into(), Value::from(work));
    map.insert("accepted".into(), Value::from(accepted));
    map.insert("accepted_utc".into(), Value::from(accepted_utc));
    map.insert("order".into(), Value::from(order));
    map.insert("response".into(), Value::from(format!("object:{response}")));
    map.insert("request".into(), Value::from(format!("object:{request}")));
    map.insert("judgment".into(), judgment);
    map.insert("continuation".into(), continuation);
    map.insert("maintenance".into(), maintenance);
    map.insert("behavior".into(), behavior);
    map.insert("next_model".into(), next_model);
    map.insert("next_appraisal".into(), next_appraisal);
    map.insert("pre_action".into(), pre_action);
    map.insert("operations".into(), Value::Array(operations));
    map.insert("character_stance".into(), character_stance);
    Ok(Value::Object(map))
}

fn load_decisions_chunk(
    db: &Connection,
    before_rowid: Option<i64>,
    limit: i64,
    known_decisions: &BTreeSet<String>,
    extra_seen: Option<&HashSet<String>>,
) -> neural::Result<(Vec<Value>, Option<i64>, bool)> {
    if before_rowid.is_some_and(|r| r <= 1) {
        return Ok((Vec::new(), before_rowid, false));
    }
    let cap = usize::try_from(limit.max(0)).unwrap_or(0);
    let mut decisions = Vec::with_capacity(cap);
    let mut min_rowid: Option<i64> = None;
    let mut has_more = false;
    let mut scanned = 0usize;

    let sql = if before_rowid.is_some() {
        "SELECT i.id,i.actor,i.work,i.response,i.snapshot,i.updated,i.rowid,
                strftime('%Y-%m-%d %H:%M:%S UTC',i.updated,'unixepoch'),
                ro.bytes,cu.revision,cu.digest,cuo.bytes
         FROM invocations i
         LEFT JOIN objects ro ON ro.digest=i.response
         LEFT JOIN heads cu ON cu.kind='character_use' AND cu.id=i.id
         LEFT JOIN objects cuo ON cuo.digest=cu.digest
         WHERE i.state='accepted' AND i.rowid<?1
         ORDER BY i.rowid DESC LIMIT ?2"
    } else {
        "SELECT i.id,i.actor,i.work,i.response,i.snapshot,i.updated,i.rowid,
                strftime('%Y-%m-%d %H:%M:%S UTC',i.updated,'unixepoch'),
                ro.bytes,cu.revision,cu.digest,cuo.bytes
         FROM invocations i
         LEFT JOIN objects ro ON ro.digest=i.response
         LEFT JOIN heads cu ON cu.kind='character_use' AND cu.id=i.id
         LEFT JOIN objects cuo ON cuo.digest=cu.digest
         WHERE i.state='accepted'
         ORDER BY i.rowid DESC LIMIT ?1"
    };
    let mut stmt = db.prepare_cached(sql)?;
    let mut rows = if let Some(before) = before_rowid {
        stmt.query(rusqlite::params![before, limit + 1])?
    } else {
        stmt.query(rusqlite::params![limit + 1])?
    };
    while let Some(r) = rows.next()? {
        if scanned >= cap {
            has_more = true;
            break;
        }
        scanned += 1;
        let invocation: String = r.get(0)?;
        let order: i64 = r.get(6)?;
        min_rowid = Some(min_rowid.map_or(order, |cur| cur.min(order)));
        if known_decisions.contains(&invocation)
            || extra_seen.is_some_and(|seen| seen.contains(&invocation))
        {
            continue;
        }
        decisions.push(project_decision_row(db, r, true)?);
    }
    decisions.reverse();
    Ok((decisions, min_rowid, has_more))
}

fn load_decisions_live(
    db: &Connection,
    after_updated: i64,
    after_rowid: i64,
    known_decisions: &BTreeSet<String>,
) -> neural::Result<(Vec<Value>, i64, i64)> {
    let mut max_updated = after_updated;
    let mut max_rowid = after_rowid;
    let mut decisions = Vec::new();
    let mut stmt = db.prepare(
        "SELECT i.id,i.actor,i.work,i.response,i.snapshot,i.updated,i.rowid,
                strftime('%Y-%m-%d %H:%M:%S UTC',i.updated,'unixepoch'),
                ro.bytes,cu.revision,cu.digest,cuo.bytes
         FROM invocations i
         LEFT JOIN objects ro ON ro.digest=i.response
         LEFT JOIN heads cu ON cu.kind='character_use' AND cu.id=i.id
         LEFT JOIN objects cuo ON cuo.digest=cu.digest
         WHERE i.rowid IN (
             SELECT rowid FROM invocations WHERE state='accepted' AND updated>=?1
             UNION
             SELECT rowid FROM invocations WHERE state='accepted' AND rowid>?2
         )
         ORDER BY i.updated,i.rowid",
    )?;
    let mut rows = stmt.query(rusqlite::params![after_updated, after_rowid])?;
    while let Some(r) = rows.next()? {
        let invocation: String = r.get(0)?;
        let accepted: i64 = r.get(5)?;
        let order: i64 = r.get(6)?;
        max_updated = max_updated.max(accepted);
        max_rowid = max_rowid.max(order);
        if known_decisions.contains(&invocation) {
            continue;
        }
        decisions.push(project_decision_row(db, r, false)?);
    }
    Ok((decisions, max_updated, max_rowid))
}

fn load_decisions_all_unknown(
    db: &Connection,
    known_decisions: &BTreeSet<String>,
) -> neural::Result<(Vec<Value>, i64, i64)> {
    let mut max_updated = 0_i64;
    let mut max_rowid = 0_i64;
    let mut decisions = Vec::new();
    let mut stmt = db.prepare(
        "SELECT i.id,i.actor,i.work,i.response,i.snapshot,i.updated,i.rowid,
                strftime('%Y-%m-%d %H:%M:%S UTC',i.updated,'unixepoch'),
                ro.bytes,cu.revision,cu.digest,cuo.bytes
         FROM invocations i
         LEFT JOIN objects ro ON ro.digest=i.response
         LEFT JOIN heads cu ON cu.kind='character_use' AND cu.id=i.id
         LEFT JOIN objects cuo ON cuo.digest=cu.digest
         WHERE i.state='accepted'
         ORDER BY i.updated,i.rowid",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let invocation: String = r.get(0)?;
        let accepted: i64 = r.get(5)?;
        let order: i64 = r.get(6)?;
        max_updated = max_updated.max(accepted);
        max_rowid = max_rowid.max(order);
        if known_decisions.contains(&invocation) {
            continue;
        }
        decisions.push(project_decision_row(db, r, false)?);
    }
    Ok((decisions, max_updated, max_rowid))
}

fn load_active_calls(
    db: &Connection,
    cache: &mut SnapshotCache,
) -> neural::Result<(Vec<Value>, Vec<Value>)> {
    let mut q = db.prepare(
        "SELECT i.id,i.actor,i.work,i.state,i.created,i.updated,i.snapshot
        FROM invocations i
        WHERE i.state IN ('prepared','dispatched','responded','probe_prepared','probe_dispatched','uncertain')
        ORDER BY i.created,i.rowid",
    )?;
    let calls = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut active = Vec::new();
    let mut uncertain_calls = Vec::new();
    let mut active_snap_keys: HashSet<(String, String)> = HashSet::with_capacity(calls.len());
    for (id, actor, work, state, created, updated, snapshot_digest) in calls {
        let key = (id.clone(), snapshot_digest.clone());
        if !cache.active_snap_meta.contains_key(&key) {
            let mut obj_stmt = db.prepare_cached("SELECT bytes FROM objects WHERE digest=?1")?;
            let Some(bytes): Option<Vec<u8>> = obj_stmt
                .query_row([&snapshot_digest], |r| r.get::<_, Vec<u8>>(0))
                .optional()?
            else {
                continue;
            };
            let meta = serde_json::from_slice::<SnapPayloadMeta>(&bytes).unwrap_or_default();
            let base_stage = if meta.purpose.as_deref() == Some("pre_decision_appraisal") {
                "appraisal"
            } else if meta.source_invocation_is_str {
                "assessment"
            } else if meta.context_recovery_is_obj {
                "context_recovery"
            } else if matches!(meta.model, ModelField::Str) {
                "ordinary"
            } else if matches!(meta.model, ModelField::Null) {
                "initialization"
            } else {
                "unknown"
            };
            let persona_revision = if meta.invocation.as_deref() == Some(id.as_str())
                && meta.actor.as_deref() == Some(actor.as_str())
                && meta.work.as_deref() == Some(work.as_str())
            {
                meta.persona_revision
            } else {
                None
            };
            if cache.active_snap_meta.len() >= MAX_ACTIVE_SNAP_META {
                cache
                    .active_snap_meta
                    .retain(|existing, _| active_snap_keys.contains(existing));
                if cache.active_snap_meta.len() >= MAX_ACTIVE_SNAP_META {
                    if let Some(evict) = cache.active_snap_meta.keys().next().cloned() {
                        cache.active_snap_meta.remove(&evict);
                    }
                }
            }
            cache.active_snap_meta.insert(
                key.clone(),
                CachedActiveSnapMeta {
                    base_stage: base_stage.to_owned(),
                    persona_revision,
                    prepared_selection: None,
                },
            );
        }
        active_snap_keys.insert(key.clone());
        let cached = cache.active_snap_meta.get_mut(&key).unwrap();
        let stage = if cached.base_stage == "appraisal" {
            "appraisal"
        } else if state.starts_with("probe_") {
            "assessment"
        } else {
            cached.base_stage.as_str()
        };
        let mut call = json!({
            "id": id,
            "actor": actor,
            "work": work,
            "state": state,
            "created": created,
            "updated": updated,
            "stage": stage,
        });
        if call["state"] == "uncertain" {
            uncertain_calls.push(call);
            continue;
        }
        // Never substitute the current persona settings or infer an assessment
        // arm's selection from its owner's latest ordinary decision.
        if let Some(rev) = cached.persona_revision {
            let selection = cached.prepared_selection.get_or_insert_with(|| {
                let reference = format!("persona:{actor}@{rev}");
                let person = read_exact_record(db, &reference).ok()?;
                if person.body["id"] != actor {
                    return None;
                }
                let provider = &person.body["provider"];
                Some(json!({
                    "source": reference,
                    "model": provider["model"],
                    "effort": provider["effort"],
                    "transport_profile": provider["evidence"]["transport_profile"],
                }))
            });
            if let Some(sel) = selection {
                call["prepared_selection"] = sel.clone();
            }
        }
        active.push(call);
    }
    if cache.active_snap_meta.len() > MAX_ACTIVE_SNAP_META {
        cache
            .active_snap_meta
            .retain(|existing, _| active_snap_keys.contains(existing));
        while cache.active_snap_meta.len() > MAX_ACTIVE_SNAP_META {
            if let Some(evict) = cache.active_snap_meta.keys().next().cloned() {
                cache.active_snap_meta.remove(&evict);
            } else {
                break;
            }
        }
    }
    Ok((active, uncertain_calls))
}

fn load_active_effects(db: &Connection, status: &Value) -> neural::Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT o.id,o.actor,o.work,o.state,o.operation,o.ordinal,o.invocation,i.id,i.updated FROM outbox o
         LEFT JOIN invocations i ON i.id=o.invocation AND i.actor=o.actor AND i.work=o.work AND i.state='accepted'
         WHERE o.state IN ('pending','dispatched','uncertain') ORDER BY o.rowid",
    )?;
    let effects = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<i64>>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut active_effects = Vec::new();
    for (id, actor, work, state, digest, ordinal, invocation, choice, accepted) in effects {
        let operation = read_verified_json(db, &digest)?;
        let tool = operation["tool"].as_str().unwrap_or("");
        let input = &operation["input"];
        let mut effect = json!({
            "id": id,
            "actor": actor,
            "work": work,
            "state": state,
            "tool": operation["tool"],
            "operation": format!("object:{digest}"),
            "ordinal": ordinal,
            "invocation": invocation,
        });
        if let Some(target) = extract_effect_target(tool, input) {
            effect["target"] = json!(target);
        }
        if let Some(arguments) = clip_arguments(input) {
            effect["arguments"] = json!(arguments);
        }
        if let Some(at) = accepted {
            effect["accepted_at"] = json!(at);
        }
        if tool == "command.local" {
            if let (Some(call), Some(at), Some(program)) =
                (choice, accepted, input["program"].as_str())
            {
                // This is the persona's accepted request. It may be queued behind
                // another effect; the decision time is not the process start time.
                effect["foreground"] = json!({
                    "decision": format!("experience:{call}@1"),
                    "accepted_at": at,
                    "program": program,
                    "directory": input["directory"].as_str().unwrap_or("scratch"),
                    "timeout_seconds": input["timeout_seconds"],
                });
            }
        }
        active_effects.push(effect);
    }
    for job in status["jobs"].as_array().into_iter().flatten() {
        let state = match job["state"].as_str() {
            Some("submitted") => "pending",
            Some("running") => "dispatched",
            Some("uncertain") => "uncertain",
            _ => continue,
        };
        let mut effect = json!({
            "id": job["reference"],
            "actor": job["owner"],
            "work": job["work"],
            "state": state,
            "tool": "host.start (background)",
            "operation": job["input"],
            "job": job["reference"],
            "started": job["started"],
            "cancellation": job["cancellation"],
        });
        if let Some(inv) = job.get("invocation").filter(|v| !v.is_null()) {
            effect["invocation"] = inv.clone();
        }
        let target = extract_effect_target("host.start", &job["input"])
            .or_else(|| extract_effect_target("host.start", job));
        if let Some(target) = target {
            effect["target"] = json!(target);
        }
        if let Some(arguments) =
            clip_arguments(&job["input"]).or_else(|| clip_arguments(job))
        {
            effect["arguments"] = json!(arguments);
        }
        if let Some(started) = job["started"].as_i64() {
            effect["accepted_at"] = json!(started);
        }
        active_effects.push(effect);
    }
    Ok(active_effects)
}

struct Phase0Outcome {
    snapshot: Snapshot,
    total_events: usize,
    loaded_events: usize,
    backfill_before_seq: i64,
    decision_live_after_updated: i64,
    decision_live_after_rowid: i64,
}

fn phase0_initial_fast(
    db: &Connection,
    cache: &mut SnapshotCache,
) -> neural::Result<Phase0Outcome> {
    let tx = ReadTxGuard::begin(db)?;
    let (status, directory) = fast_status(db)?;
    let (active, uncertain_calls) = load_active_calls(db, cache)?;
    let active_effects = load_active_effects(db, &status)?;
    let cursor: i64 = db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?;
    let total_events: usize = db
        .query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))?
        .max(0) as usize;
    let events = load_events_newest(db, INITIAL_EVENT_WINDOW)?;
    let loaded_events = events.len();
    let oldest_loaded_seq = events
        .first()
        .and_then(|e| e["event"].as_i64())
        .unwrap_or(0);
    let events_complete = loaded_events >= total_events || oldest_loaded_seq <= 1;
    let seeds = load_event_seeds(db)?;
    let (assets, assets_version, assets_complete, assets_replaced) =
        load_assets_delivery_only(db, &status, cache)?;
    let (characters, inference_recovery, characters_complete) =
        load_characters_and_recovery(db, &status, cache, true)?;
    let (evaluations, appraisal_provenance) = load_evaluations(db, &status, cache, true)?;
    let has_any_accepted: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM invocations WHERE state='accepted')",
        [],
        |r| r.get(0),
    )?;
    let decision_live_after_updated: i64 = db.query_row(
        "SELECT COALESCE(MAX(updated),0) FROM invocations WHERE state='accepted'",
        [],
        |r| r.get(0),
    )?;
    let decision_live_after_rowid: i64 = db.query_row(
        "SELECT COALESCE(MAX(rowid),0) FROM invocations",
        [],
        |r| r.get(0),
    )?;
    tx.commit()?;

    let hydration = HydrationState {
        status_complete: false,
        assets_complete,
        characters_complete,
        decisions_complete: !has_any_accepted,
        events_complete,
        loaded_events,
        total_events,
        oldest_loaded_seq,
    };
    Ok(Phase0Outcome {
        snapshot: Snapshot {
            status,
            events,
            older_events: Vec::new(),
            event_seeds: Some(seeds),
            hydration,
            is_backfill_only: false,
            assets_replaced,
            cursor,
            assets,
            assets_version,
            characters,
            evaluations,
            appraisal_provenance,
            candidates: Vec::new(),
            assessments: Vec::new(),
            character_decisions: Vec::new(),
            active,
            uncertain_calls,
            inference_recovery,
            active_effects,
            directory,
        },
        total_events,
        loaded_events,
        backfill_before_seq: oldest_loaded_seq,
        decision_live_after_updated,
        decision_live_after_rowid,
    })
}

struct Phase1Outcome {
    snapshot: Snapshot,
    decision_live_after_updated: i64,
    decision_live_after_rowid: i64,
    loaded_events: usize,
    total_events: usize,
    backfill_before_seq: i64,
}

fn harvest_status_records(
    status: &Value,
    head_records: &mut HashMap<(String, String, i64, String), store::Record>,
) {
    for key in [
        "personas",
        "work",
        "participation",
        "human_task_roles",
        "installations",
        "development",
        "acceptances",
        "agreements",
        "agreement_positions",
        "outcomes",
        "deliveries",
    ] {
        for item in status[key].as_array().into_iter().flatten() {
            if let Ok(record) = serde_json::from_value::<store::Record>(item.clone()) {
                let k = (
                    record.reference.kind.clone(),
                    record.reference.id.clone(),
                    record.reference.revision,
                    record.reference.digest.clone(),
                );
                head_records.insert(k, record);
            }
        }
    }
}

/// Steady-state status loader that caches verified head records by `(kind, id, revision, digest)`
/// and memoizes expensive `delivery_mandates`, `delivery_reviews`, `delivery_package_reviews`,
/// `human_requests`, and `question_applications` projections across rapid commits.
fn load_status_cached(
    db: &Connection,
    cache: &mut SnapshotCache,
) -> neural::Result<(Value, PathBuf)> {
    let mut all_heads: Vec<(String, String, i64, String)> = Vec::new();
    let mut delivery_sig: Vec<(String, i64, String)> = Vec::new();
    let mut work_rev_sig: Vec<(String, i64)> = Vec::new();
    let mut package_review_sig: Vec<(String, i64, String)> = Vec::new();
    let mut hr_heads_sig: Vec<(String, i64, String)> = Vec::new();
    let mut dev_heads_sig: Vec<(String, i64, String)> = Vec::new();
    {
        let mut q = db.prepare(
            "SELECT kind,id,revision,digest FROM heads
             WHERE kind IN (
                 'persona','work','participation','human_task_role','installation',
                 'development','acceptance','agreement','agreement_position',
                 'outcome','delivery','handoff','job','control','human_request',
                 'package_review','config'
             )
             ORDER BY kind,id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(0)?;
            let id: String = r.get(1)?;
            let revision: i64 = r.get(2)?;
            let digest: String = r.get(3)?;
            match kind.as_str() {
                "delivery" => delivery_sig.push((id.clone(), revision, digest.clone())),
                "work" => work_rev_sig.push((id.clone(), revision)),
                "package_review" => package_review_sig.push((id.clone(), revision, digest.clone())),
                "human_request" => hr_heads_sig.push((id.clone(), revision, digest.clone())),
                "development" => dev_heads_sig.push((id.clone(), revision, digest.clone())),
                _ => {}
            }
            all_heads.push((kind, id, revision, digest));
        }
    }

    let hr_versions_max_rowid: i64 = db.query_row(
        "SELECT COALESCE(MAX(rowid),0) FROM versions WHERE kind='human_request'",
        [],
        |r| r.get(0),
    )?;
    // Five O(log N) covering-index MAX lookups on `events_kind_seq(kind, seq)`.
    let hr_events_max_seq: i64 = db.query_row(
        "SELECT MAX(s) FROM (
             SELECT COALESCE(MAX(seq),0) AS s FROM events WHERE kind='human_request'
             UNION ALL SELECT COALESCE(MAX(seq),0) FROM events WHERE kind='human_request_packet'
             UNION ALL SELECT COALESCE(MAX(seq),0) FROM events WHERE kind='human_request_withdrawn'
             UNION ALL SELECT COALESCE(MAX(seq),0) FROM events WHERE kind='human_request_progress'
             UNION ALL SELECT COALESCE(MAX(seq),0) FROM events WHERE kind='user_message'
         )",
        [],
        |r| r.get(0),
    )?;
    let qu_max_rowid: i64 = db.query_row(
        "SELECT COALESCE(MAX(rowid),0) FROM versions WHERE kind='question_use'",
        [],
        |r| r.get(0),
    )?;
    let cursor: i64 = if qu_max_rowid == 0 {
        0
    } else {
        db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?
    };
    let acceptance_sig: (i64, i64) = db.query_row(
        "SELECT COUNT(*),COALESCE(MAX(rowid),0) FROM versions WHERE kind='acceptance'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    let hr_key = (hr_heads_sig, hr_versions_max_rowid, hr_events_max_seq);
    let qa_key = (qu_max_rowid, dev_heads_sig, cursor);
    let hr_hit = cache.status_parts.human_requests_key.as_ref() == Some(&hr_key);
    let qa_hit = qu_max_rowid == 0 || cache.status_parts.question_apps_key.as_ref() == Some(&qa_key);

    if !hr_hit || !qa_hit {
        let status = store::status(db)?;
        let sp = &mut cache.status_parts;
        sp.human_requests = status["human_requests"].clone();
        sp.unavailable_human_requests = status.get("unavailable_human_requests").cloned();
        sp.human_requests_key = Some(hr_key);
        sp.question_applications = status["question_applications"].clone();
        sp.question_apps_key = Some(qa_key);
        sp.delivery_mandates = status["delivery_mandates"].clone();
        sp.delivery_mandates_key = Some((delivery_sig.clone(), work_rev_sig));
        sp.delivery_reviews = status["delivery_reviews"].clone();
        sp.delivery_reviews_key = Some(acceptance_sig);
        sp.delivery_package_reviews = status["delivery_package_reviews"].clone();
        sp.delivery_package_reviews_key = Some((package_review_sig, delivery_sig));
        harvest_status_records(&status, &mut sp.head_records);
        let directory = if let Some(cfg) = store::head(db, "config", "runtime")? {
            let dir = cfg.body["working_directory"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_default();
            let k = (
                cfg.reference.kind.clone(),
                cfg.reference.id.clone(),
                cfg.reference.revision,
                cfg.reference.digest.clone(),
            );
            sp.head_records.insert(k, cfg);
            dir
        } else {
            PathBuf::new()
        };
        return Ok((status, directory));
    }

    let mut personas: Vec<store::Record> = Vec::new();
    let mut work: Vec<store::Record> = Vec::new();
    let mut participation: Vec<store::Record> = Vec::new();
    let mut human_task_roles: Vec<store::Record> = Vec::new();
    let mut installations: Vec<store::Record> = Vec::new();
    let mut development: Vec<store::Record> = Vec::new();
    let mut acceptances: Vec<store::Record> = Vec::new();
    let mut agreements: Vec<store::Record> = Vec::new();
    let mut agreement_positions: Vec<store::Record> = Vec::new();
    let mut outcomes: Vec<store::Record> = Vec::new();
    let mut deliveries: Vec<store::Record> = Vec::new();
    let mut handoffs_raw: Vec<store::Record> = Vec::new();
    let mut jobs_raw: Vec<store::Record> = Vec::new();
    let mut control_heads: BTreeMap<String, store::Record> = BTreeMap::new();
    let mut directory = PathBuf::new();
    let mut active_head_keys: HashSet<(String, String, i64, String)> =
        HashSet::with_capacity(all_heads.len());

    for (kind, id, revision, digest) in all_heads {
        if kind == "human_request" || kind == "package_review" {
            continue;
        }
        if kind == "config" && id != "runtime" {
            continue;
        }
        let key = (kind.clone(), id.clone(), revision, digest.clone());
        let record = if let Some(cached) = cache.status_parts.head_records.get(&key) {
            cached.clone()
        } else {
            let body = read_verified_json(db, &digest)?;
            let built = store::Record {
                reference: store::Reference {
                    kind: kind.clone(),
                    id: id.clone(),
                    revision,
                    digest,
                },
                body,
            };
            cache.status_parts.head_records.insert(key.clone(), built.clone());
            built
        };
        active_head_keys.insert(key);
        match kind.as_str() {
            "config" => {
                if let Some(dir) = record.body["working_directory"].as_str() {
                    directory = PathBuf::from(dir);
                }
            }
            "persona" => personas.push(record),
            "work" => work.push(record),
            "participation" => participation.push(record),
            "human_task_role" => human_task_roles.push(record),
            "installation" => installations.push(record),
            "development" => development.push(record),
            "acceptance" => acceptances.push(record),
            "agreement" => agreements.push(record),
            "agreement_position" => agreement_positions.push(record),
            "outcome" => outcomes.push(record),
            "delivery" => deliveries.push(record),
            "handoff" => handoffs_raw.push(record),
            "job" => jobs_raw.push(record),
            "control" => {
                control_heads.insert(id, record);
            }
            _ => {}
        }
    }
    cache
        .status_parts
        .head_records
        .retain(|k, _| active_head_keys.contains(k));

    let mut controls = Vec::new();
    {
        let mut q = db.prepare(
            "SELECT scope,state,revision,reason,updated FROM controls ORDER BY scope",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let scope: String = r.get(0)?;
            let state: String = r.get(1)?;
            let revision: i64 = r.get(2)?;
            let reason: String = r.get(3)?;
            let updated: i64 = r.get(4)?;
            let mut value = json!({
                "scope": scope,
                "state": state,
                "revision": revision,
                "reason": reason,
                "updated": updated,
                "record": Value::Null,
                "origin": Value::Null,
            });
            if let Some(record) = control_heads.get(value["scope"].as_str().unwrap_or("")) {
                if ["scope", "state", "revision", "reason", "updated"]
                    .iter()
                    .all(|field| record.body[*field] == value[*field])
                {
                    value["record"] = json!(record.reference.handle());
                    value["origin"] = record.body["origin"].clone();
                }
            }
            controls.push(value);
        }
    }

    let counts = {
        let mut q = db.prepare("SELECT state,COUNT(*) FROM invocations GROUP BY state")?;
        let map = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        map
    };
    let effect_counts = {
        let mut q = db.prepare("SELECT state,COUNT(*) FROM outbox GROUP BY state")?;
        let map = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        map
    };

    let parts_by_id: HashMap<&str, &store::Record> = participation
        .iter()
        .map(|r| (r.reference.id.as_str(), r))
        .collect();
    let mut outcome_ownership = BTreeMap::new();
    for o in &outcomes {
        let b = &o.body;
        if b["owner"].is_null()
            && (b["released_by_departure"].is_string()
                || b["released_by_dissolution"].is_string())
        {
            outcome_ownership.insert(
                o.reference.handle(),
                json!({
                    "state": "unowned",
                    "follow_through_gap": false,
                    "responsible": null,
                    "original_author": b["original_author"],
                    "departure": b["released_by_departure"],
                    "dissolution": b["released_by_dissolution"],
                    "accepted_handoff": null,
                    "accepted_responsibility": null,
                }),
            );
            continue;
        }
        let (Some(w), Some(owner)) = (b["work"].as_str(), b["owner"].as_str()) else {
            return Err(neural::failure("Incomplete outcome ownership"));
        };
        let part_key = format!("{w}/{owner}");
        let member = parts_by_id.get(part_key.as_str()).copied();
        let continuation = member.and_then(|r| r.body["continuation"]["kind"].as_str());
        let pending_resume = member.is_some_and(|r| !r.body["pending_resume"].is_null());
        let unfinished = b["state"] != "withdrawn"
            && (b["state"] != "claimed_complete"
                || b["remaining"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty()));
        let state = if b["state"] == "withdrawn" {
            "withdrawn"
        } else if !unfinished {
            "claimed_complete"
        } else if member.is_none_or(|r| {
            r.body["accepted"] != true
                || r.body["declined"] == true
                || r.body["departure"].is_string()
                || r.body["closed_by_activity"].is_string()
        }) || (continuation == Some("stop") && !pending_resume)
        {
            "follow_through_gap"
        } else if continuation == Some("ready")
            || (pending_resume && matches!(continuation, Some("wait" | "stop")))
        {
            "ready_owner"
        } else if continuation == Some("wait") {
            "waiting_owner"
        } else {
            "follow_through_gap"
        };
        outcome_ownership.insert(
            o.reference.handle(),
            json!({
                "state": state,
                "follow_through_gap": state == "follow_through_gap",
                "responsible": owner,
                "continuation": continuation,
                "original_author": b.get("original_author").unwrap_or(&b["owner"]),
                "accepted_handoff": b["accepted_handoff"],
                "accepted_responsibility": b["accepted_responsibility"],
                "departure": b["released_by_departure"],
                "dissolution": b["released_by_dissolution"],
            }),
        );
    }

    let outcomes_by_id: HashMap<&str, &store::Record> = outcomes
        .iter()
        .map(|r| (r.reference.id.as_str(), r))
        .collect();
    let works_by_id: HashMap<&str, &store::Record> =
        work.iter().map(|r| (r.reference.id.as_str(), r)).collect();
    let mut handoffs = Vec::with_capacity(handoffs_raw.len());
    for record in handoffs_raw {
        let mut body = record.body;
        if body["state"] == "offered" {
            let outcome_id = body["outcome_id"]
                .as_str()
                .ok_or_else(|| neural::failure("Missing offered outcome"))?;
            let work_id = body["work"]
                .as_str()
                .ok_or_else(|| neural::failure("Missing handoff activity"))?;
            let head = outcomes_by_id
                .get(outcome_id)
                .ok_or_else(|| neural::failure(format!("missing outcome:{outcome_id}")))?;
            let brief = works_by_id
                .get(work_id)
                .ok_or_else(|| neural::failure(format!("missing work:{work_id}")))?;
            body["basis_current"] = json!(
                head.reference.handle() == body["outcome"]
                    && head.body["owner"] == body["from"]
                    && brief.reference.handle() == body["brief"]
            );
        }
        body["reference"] = json!(record.reference.handle());
        handoffs.push(body);
    }

    let jobs: Vec<Value> = jobs_raw
        .into_iter()
        .map(|record| {
            let mut body = record.body;
            body["reference"] = json!(record.reference.handle());
            body
        })
        .collect();

    let mandates_key = (delivery_sig.clone(), work_rev_sig);
    let delivery_mandates = if cache.status_parts.delivery_mandates_key.as_ref() == Some(&mandates_key) {
        cache.status_parts.delivery_mandates.clone()
    } else {
        let fresh = json!(store::delivery_mandates(db, None)?);
        cache.status_parts.delivery_mandates = fresh.clone();
        cache.status_parts.delivery_mandates_key = Some(mandates_key);
        fresh
    };

    let delivery_reviews = if cache.status_parts.delivery_reviews_key == Some(acceptance_sig) {
        cache.status_parts.delivery_reviews.clone()
    } else {
        let fresh = json!(store::delivery_reviews(db)?);
        cache.status_parts.delivery_reviews = fresh.clone();
        cache.status_parts.delivery_reviews_key = Some(acceptance_sig);
        fresh
    };

    let pkg_reviews_key = (package_review_sig, delivery_sig);
    let delivery_package_reviews =
        if cache.status_parts.delivery_package_reviews_key.as_ref() == Some(&pkg_reviews_key) {
            cache.status_parts.delivery_package_reviews.clone()
        } else {
            let fresh = json!(store::delivery_package_reviews(db)?);
            cache.status_parts.delivery_package_reviews = fresh.clone();
            cache.status_parts.delivery_package_reviews_key = Some(pkg_reviews_key);
            fresh
        };

    let question_applications = if qu_max_rowid == 0 {
        json!([])
    } else {
        cache.status_parts.question_applications.clone()
    };

    let mut status = json!({
        "format": "neural-runtime-v2",
        "personas": personas,
        "work": work,
        "participation": participation,
        "human_task_roles": human_task_roles,
        "installations": installations,
        "development": development,
        "question_applications": question_applications,
        "acceptances": acceptances,
        "delivery_reviews": delivery_reviews,
        "delivery_package_reviews": delivery_package_reviews,
        "delivery_mandates": delivery_mandates,
        "agreements": agreements,
        "agreement_positions": agreement_positions,
        "outcomes": outcomes,
        "outcome_ownership": outcome_ownership,
        "handoffs": handoffs,
        "deliveries": deliveries,
        "human_requests": cache.status_parts.human_requests.clone(),
        "jobs": jobs,
        "invocations": counts,
        "operations": effect_counts,
        "controls": controls,
        "meaning": "Stored activity, authored judgments and retained deliveries; not an independent quality verdict.",
    });
    if let Some(unavailable) = cache.status_parts.unavailable_human_requests.as_ref() {
        status["unavailable_human_requests"] = unavailable.clone();
    }
    Ok((status, directory))
}

#[allow(clippy::too_many_arguments)]
fn phase1_heavy_metadata(
    db: &Connection,
    after: i64,
    known_decisions: &BTreeSet<String>,
    version_changed: bool,
    decision_live_after_updated: i64,
    decision_live_after_rowid: i64,
    prior_hydration: &HydrationState,
    prior_loaded_events: usize,
    prior_total_events: usize,
    prior_before_seq: i64,
    cache: &mut SnapshotCache,
) -> neural::Result<Phase1Outcome> {
    let tx = ReadTxGuard::begin(db)?;
    let (mut status, directory) = load_status_cached(db, cache)?;
    enrich_status(db, &mut status)?;
    let events = load_events_after(db, after)?;
    let cursor: i64 = db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?;
    let (assets, assets_version, assets_replaced) = load_assets_full(db, &status, cache)?;
    let (characters, inference_recovery, _) =
        load_characters_and_recovery(db, &status, cache, false)?;
    let (evaluations, appraisal_provenance) = load_evaluations(db, &status, cache, false)?;
    let (candidates, assessments) = load_candidates_and_assessments(db, cache)?;
    let (character_decisions, next_updated, next_rowid) = if version_changed {
        load_decisions_live(
            db,
            decision_live_after_updated,
            decision_live_after_rowid,
            known_decisions,
        )?
    } else {
        (
            Vec::new(),
            decision_live_after_updated,
            decision_live_after_rowid,
        )
    };
    let (active, uncertain_calls) = load_active_calls(db, cache)?;
    let active_effects = load_active_effects(db, &status)?;
    tx.commit()?;

    let loaded_events = prior_loaded_events + events.len();
    let total_events = (prior_total_events + events.len()).max(loaded_events);
    let backfill_before_seq = if prior_before_seq == 0 {
        events
            .first()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0)
    } else {
        prior_before_seq
    };
    let hydration = HydrationState {
        status_complete: true,
        assets_complete: true,
        characters_complete: true,
        decisions_complete: prior_hydration.decisions_complete,
        events_complete: prior_hydration.events_complete,
        loaded_events,
        total_events,
        oldest_loaded_seq: backfill_before_seq,
    };

    Ok(Phase1Outcome {
        snapshot: Snapshot {
            status,
            events,
            older_events: Vec::new(),
            event_seeds: None,
            hydration,
            is_backfill_only: false,
            assets_replaced,
            cursor,
            assets,
            assets_version,
            characters,
            evaluations,
            appraisal_provenance,
            candidates,
            assessments,
            character_decisions,
            active,
            uncertain_calls,
            inference_recovery,
            active_effects,
            directory,
        },
        decision_live_after_updated: next_updated,
        decision_live_after_rowid: next_rowid,
        loaded_events,
        total_events,
        backfill_before_seq,
    })
}

struct BackfillChunkOutcome {
    snapshot: Snapshot,
    loaded_events: usize,
    total_events: usize,
    backfill_before_seq: i64,
    decisions_before_rowid: Option<i64>,
    clear_priority: bool,
}

fn choose_backfill_decisions(
    hydration: &HydrationState,
    priority: Option<BackfillPriority>,
) -> bool {
    match priority {
        Some(BackfillPriority::Decisions) if !hydration.decisions_complete => true,
        Some(BackfillPriority::Events) if !hydration.events_complete => false,
        _ => hydration.events_complete && !hydration.decisions_complete,
    }
}

#[allow(clippy::too_many_arguments)]
fn phase2_backfill_chunk(
    db: &Connection,
    known_decisions: &BTreeSet<String>,
    prior_hydration: &HydrationState,
    prior_loaded_events: usize,
    prior_total_events: usize,
    prior_before_seq: i64,
    prior_decisions_before_rowid: Option<i64>,
    priority: Option<BackfillPriority>,
    last_cursor: i64,
    cache: &SnapshotCache,
    last_active: &[Value],
    last_active_effects: &[Value],
    working_directory: &Path,
) -> neural::Result<BackfillChunkOutcome> {
    let tx = ReadTxGuard::begin(db)?;
    let mut hydration = prior_hydration.clone();
    let mut loaded_events = prior_loaded_events;
    let mut total_events = prior_total_events;
    let mut backfill_before_seq = prior_before_seq;
    let mut decisions_before_rowid = prior_decisions_before_rowid;
    let mut older_events = Vec::new();
    let mut character_decisions = Vec::new();
    let mut clear_priority = false;

    if choose_backfill_decisions(&hydration, priority) {
        let (chunk, min_rowid, has_more) = load_decisions_chunk(
            db,
            decisions_before_rowid,
            BACKFILL_DECISION_CHUNK,
            known_decisions,
            None,
        )?;
        character_decisions = chunk;
        if let Some(min_id) = min_rowid {
            decisions_before_rowid = Some(min_id);
        }
        if !has_more || min_rowid.is_none_or(|id| id <= 1) {
            hydration.decisions_complete = true;
            if priority == Some(BackfillPriority::Decisions) {
                clear_priority = true;
            }
        }
    } else if !hydration.events_complete {
        let (chunk, has_more) =
            load_events_before(db, backfill_before_seq, BACKFILL_EVENT_CHUNK, cache)?;
        let oldest = chunk
            .first()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0);
        loaded_events += chunk.len();
        total_events = total_events.max(loaded_events);
        if oldest > 0 {
            backfill_before_seq = oldest;
        }
        if !has_more || oldest <= 1 || chunk.is_empty() {
            hydration.events_complete = true;
            if priority == Some(BackfillPriority::Events) {
                clear_priority = true;
            }
        }
        older_events = chunk;
    }
    tx.commit()?;

    hydration.loaded_events = loaded_events;
    hydration.total_events = total_events;
    hydration.oldest_loaded_seq = backfill_before_seq;

    Ok(BackfillChunkOutcome {
        snapshot: Snapshot {
            status: Value::Null,
            events: Vec::new(),
            older_events,
            event_seeds: None,
            hydration,
            is_backfill_only: true,
            assets_replaced: false,
            cursor: last_cursor,
            assets: cache.cached_assets.clone(),
            assets_version: cache.assets_version,
            characters: BTreeMap::new(),
            evaluations: BTreeMap::new(),
            appraisal_provenance: BTreeMap::new(),
            candidates: Vec::new(),
            assessments: Vec::new(),
            character_decisions,
            active: last_active.to_vec(),
            uncertain_calls: Vec::new(),
            inference_recovery: BTreeMap::new(),
            active_effects: last_active_effects.to_vec(),
            directory: working_directory.to_path_buf(),
        },
        loaded_events,
        total_events,
        backfill_before_seq,
        decisions_before_rowid,
        clear_priority,
    })
}

enum DecisionScanMode {
    AllUnknown,
    Incremental { after_updated: i64, after_rowid: i64 },
}

struct SteadyOutcome {
    snapshot: Snapshot,
    decision_live_after_updated: i64,
    decision_live_after_rowid: i64,
    loaded_events: usize,
    total_events: usize,
    backfill_before_seq: i64,
    decisions_before_rowid: Option<i64>,
    clear_priority: bool,
}

#[allow(clippy::too_many_arguments)]
fn steady_state_snapshot(
    db: &Connection,
    after: i64,
    known_decisions: &BTreeSet<String>,
    cache: &mut SnapshotCache,
    decision_mode: DecisionScanMode,
    prior_hydration: &HydrationState,
    prior_loaded_events: usize,
    prior_total_events: usize,
    prior_before_seq: i64,
    prior_decisions_before_rowid: Option<i64>,
    priority: Option<BackfillPriority>,
    also_backfill: bool,
) -> neural::Result<SteadyOutcome> {
    let tx = ReadTxGuard::begin(db)?;
    let (mut status, directory) = load_status_cached(db, cache)?;
    enrich_status(db, &mut status)?;
    // Each new tool result is verified once, then reduced to outcome metadata.
    // Keep commands, log bodies and provider payloads out of the activity feed.
    let events = load_events_after(db, after)?;
    if !events.is_empty() && !cache.dissolved_provenance.is_empty() {
        let touched: HashSet<&str> = events
            .iter()
            .filter_map(|e| e["work"].as_str())
            .collect();
        if !touched.is_empty() {
            cache
                .dissolved_provenance
                .retain(|(work, _), _| !touched.contains(work.as_str()));
        }
    }
    let cursor: i64 = db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?;
    let (assets, assets_version, assets_replaced) = load_assets_full(db, &status, cache)?;
    let (characters, inference_recovery, _) =
        load_characters_and_recovery(db, &status, cache, false)?;
    let (evaluations, appraisal_provenance) = load_evaluations(db, &status, cache, false)?;
    let (candidates, assessments) = load_candidates_and_assessments(db, cache)?;

    let (mut character_decisions, next_updated, next_rowid) = match decision_mode {
        DecisionScanMode::AllUnknown => load_decisions_all_unknown(db, known_decisions)?,
        DecisionScanMode::Incremental {
            after_updated,
            after_rowid,
        } => load_decisions_live(db, after_updated, after_rowid, known_decisions)?,
    };

    let mut hydration = prior_hydration.clone();
    hydration.status_complete = true;
    hydration.assets_complete = true;
    hydration.characters_complete = true;

    let (mut loaded_events, mut total_events, mut backfill_before_seq) =
        if matches!(decision_mode, DecisionScanMode::AllUnknown) {
            let total: usize = db
                .query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))?
                .max(0) as usize;
            let oldest: i64 =
                db.query_row("SELECT COALESCE(MIN(seq),0) FROM events", [], |r| r.get(0))?;
            hydration.decisions_complete = true;
            hydration.events_complete = true;
            (total, total, oldest)
        } else {
            let loaded = prior_loaded_events + events.len();
            let total = (prior_total_events + events.len()).max(loaded);
            let before = if prior_before_seq == 0 {
                events
                    .first()
                    .and_then(|e| e["event"].as_i64())
                    .unwrap_or(0)
            } else {
                prior_before_seq
            };
            (loaded, total, before)
        };

    let mut decisions_before_rowid = prior_decisions_before_rowid;
    let mut older_events = Vec::new();
    let mut clear_priority = false;
    if also_backfill && !hydration.is_complete() {
        if choose_backfill_decisions(&hydration, priority) {
            let live_seen: HashSet<String> = character_decisions
                .iter()
                .filter_map(|d| d["invocation"].as_str().map(str::to_owned))
                .collect();
            let (mut chunk, min_rowid, has_more) = load_decisions_chunk(
                db,
                decisions_before_rowid,
                BACKFILL_DECISION_CHUNK,
                known_decisions,
                Some(&live_seen),
            )?;
            character_decisions.append(&mut chunk);
            if let Some(min_id) = min_rowid {
                decisions_before_rowid = Some(min_id);
            }
            if !has_more || min_rowid.is_none_or(|id| id <= 1) {
                hydration.decisions_complete = true;
                if priority == Some(BackfillPriority::Decisions) {
                    clear_priority = true;
                }
            }
        } else if !hydration.events_complete {
            let (chunk, has_more) =
                load_events_before(db, backfill_before_seq, BACKFILL_EVENT_CHUNK, cache)?;
            let oldest = chunk
                .first()
                .and_then(|e| e["event"].as_i64())
                .unwrap_or(0);
            loaded_events += chunk.len();
            total_events = total_events.max(loaded_events);
            if oldest > 0 {
                backfill_before_seq = oldest;
            }
            if !has_more || oldest <= 1 || chunk.is_empty() {
                hydration.events_complete = true;
                if priority == Some(BackfillPriority::Events) {
                    clear_priority = true;
                }
            }
            older_events = chunk;
        }
    }

    let (active, uncertain_calls) = load_active_calls(db, cache)?;
    let active_effects = load_active_effects(db, &status)?;
    tx.commit()?;

    hydration.loaded_events = loaded_events;
    hydration.total_events = total_events;
    hydration.oldest_loaded_seq = backfill_before_seq;

    Ok(SteadyOutcome {
        snapshot: Snapshot {
            status,
            events,
            older_events,
            event_seeds: None,
            hydration,
            is_backfill_only: false,
            assets_replaced,
            cursor,
            assets,
            assets_version,
            characters,
            evaluations,
            appraisal_provenance,
            candidates,
            assessments,
            character_decisions,
            active,
            uncertain_calls,
            inference_recovery,
            active_effects,
            directory,
        },
        decision_live_after_updated: next_updated,
        decision_live_after_rowid: next_rowid,
        loaded_events,
        total_events,
        backfill_before_seq,
        decisions_before_rowid,
        clear_priority,
    })
}

fn matched_replay_projection(db: &Connection, value: &Value) -> Option<u64> {
    if let Some(proj) = value["replay_projection"].as_u64() {
        return Some(proj);
    }
    let digest = value.as_str()?.strip_prefix("object:")?;
    read_verified_json(db, digest)
        .ok()
        .and_then(|shared| shared["replay_projection"].as_u64())
}

/// Read the actual decision and explicitly linked responses only when the
/// operator opens an encounter. These later records never enter a probe.
pub(super) fn comparison_encounter(root: &Path, decision: &str, matched: Option<&str>) -> neural::Result<Value> {
    let db = open(root)?;
    let actual = neural::context::read(&db, decision, None, None)?;
    let record = &actual["record"];
    let read_events = |list: &Value| -> neural::Result<Vec<Value>> {
        list.as_array().into_iter().flatten().map(|item| {
            let reference = item["experience"].as_str().ok_or_else(||neural::failure("Missing exchange reference"))?;
            let event = neural::context::read(&db, reference, None, None)?;
            Ok(event["record"].clone())
        }).collect()
    };
    let shared = matched.map(|reference| {
        let digest = reference.strip_prefix("object:").ok_or_else(||neural::failure("Missing matched input digest"))?;
        store::object::<Value>(&db, digest)
    }).transpose()?.unwrap_or_default();
    let replay_projection = shared["replay_projection"].as_u64();
    Ok(json!({"actor":record["actor"],"work":record["body"]["work"],"situation":shared["data"]["situation"],
        "images":shared["image_blobs"],"replay_projection":replay_projection,
        "decision":decision,"receipt":record["provider_receipt"],"outgoing":read_events(&record["outgoing"])?,
        "feedback":read_events(&actual["linked_responses_now"])?}))
}

fn print_outcome(db: &Connection, sequence: i64, body: &Value) -> Value {
    match neural::html_print::event_result(db, sequence) {
        Ok(result) if result["success"] == true => {
            let pages = result["page_count"].as_u64().unwrap_or(0);
            json!({"label":format!("Printed HTML · {}", super::counted(pages, "page", "pages")),
                "problem":false, "pdf":result["reference"], "result":body["result"]})
        }
        Ok(result) => {
            let label = if result["dispatched"] == false { "Superseded before dispatch" }
                else if result["cancelled"] == true { "Print cancelled" }
                else { "Print layout failed" };
            json!({"label":label, "problem":true, "error":result.get("error").or(result.get("reason")), "result":body["result"]})
        }
        Err(reason) => json!({"label":"Unverified print receipt", "problem":true, "error":reason.to_string()}),
    }
}

fn print_outcome_fast(db: &Connection, body: &Value) -> Value {
    let result = body["result"]
        .as_str()
        .and_then(|r| r.strip_prefix("object:"))
        .map(|digest| read_fast_json(db, digest));
    match result {
        Some(Ok(mut result)) if result["success"] == true => {
            let pages = result["page_count"].as_u64().unwrap_or(0);
            let mut map = serde_json::Map::new();
            map.insert(
                "label".into(),
                Value::from(format!(
                    "Printed HTML · {}",
                    super::counted(pages, "page", "pages")
                )),
            );
            map.insert("problem".into(), Value::Bool(false));
            map.insert("pdf".into(), result["reference"].take());
            map.insert("result".into(), body["result"].clone());
            Value::Object(map)
        }
        Some(Ok(mut result)) => {
            let label = if result["dispatched"] == false {
                "Superseded before dispatch"
            } else if result["cancelled"] == true {
                "Print cancelled"
            } else {
                "Print layout failed"
            };
            let error = result
                .get_mut("error")
                .map(Value::take)
                .or_else(|| result.get_mut("reason").map(Value::take))
                .unwrap_or(Value::Null);
            let mut map = serde_json::Map::new();
            map.insert("label".into(), Value::from(label));
            map.insert("problem".into(), Value::Bool(true));
            map.insert("error".into(), error);
            map.insert("result".into(), body["result"].clone());
            Value::Object(map)
        }
        Some(Err(reason)) => json!({
            "label": "Unverified print receipt",
            "problem": true,
            "error": reason.to_string(),
        }),
        None => json!({
            "label": "Unverified print receipt",
            "problem": true,
            "error": "Tool result has no exact reference",
        }),
    }
}

fn outside_lookup_outcome_fast(db: &Connection, work: &str, body: &Value) -> Value {
    let reference = body["result"].as_str().filter(|r| r.starts_with("object:"));
    let saved = reference
        .and_then(|r| r.strip_prefix("object:"))
        .and_then(|digest| read_fast_json(db, digest).ok());
    if let Some(page) = saved {
        if let Some(rows) = neural::human_requests::entries_at_lookup(work, &page) {
            let count = rows.len();
            let unknown = page["status_unavailable_count"].as_u64().unwrap_or(0);
            let mut label = format!(
                "{} on page",
                super::counted(count as u64, "entry", "entries")
            );
            if unknown > 0 {
                label.push_str(&format!(" · {unknown} unknown"));
            }
            let mut map = serde_json::Map::new();
            map.insert("label".into(), Value::from(label));
            map.insert("problem".into(), Value::Bool(unknown > 0));
            map.insert("register_page".into(), page);
            map.insert("result".into(), Value::from(reference));
            return Value::Object(map);
        }
    }
    json!({
        "label": "Saved page unavailable",
        "problem": true,
        "result": reference,
    })
}

fn is_special_outcome_tool(tool: &str) -> bool {
    matches!(
        tool,
        "asset.read"
            | "persona.read"
            | "command.install"
            | "web.fetch"
            | "workspace.bundle"
            | "workspace.open"
            | "workspace.write"
            | "workspace.edit"
            | "command.run"
            | "command.local"
            | "geometry.install"
            | "document.render_pdf"
            | "geometry.render"
            | "geometry.inspect_stl"
            | "compute.inspect"
            | "compute.run"
            | "host.start"
            | "host.cancel"
            | "host.command"
            | "asset.save"
            | "asset.register"
            | "asset.import"
            | "asset.organize"
    )
}

fn generic_tool_outcome_fast(
    db: &Connection,
    reference: &str,
    digest: &str,
) -> neural::Result<Value> {
    let mut stmt = db.prepare_cached("SELECT bytes FROM objects WHERE digest=?1")?;
    let parsed: Option<neural::Result<GenericToolResultMeta>> = stmt
        .query_row([digest], |r| {
            Ok(row_bytes(r, 0)?.map(|b| Ok(serde_json::from_slice::<GenericToolResultMeta>(b)?)))
        })
        .optional()?
        .flatten();
    let meta = parsed
        .ok_or_else(|| neural::failure(format!("Missing retained object: object:{digest}")))??;
    let (label, problem) = if meta.error.is_string() {
        ("Failed", true)
    } else if meta.dispatched_is_false && meta.success_is_false {
        ("Superseded before dispatch", false)
    } else {
        ("Recorded", false)
    };
    let mut map = serde_json::Map::new();
    map.insert("label".into(), Value::from(label));
    map.insert("problem".into(), Value::Bool(problem));
    map.insert(
        "elapsed_milliseconds".into(),
        meta.outcome.elapsed_milliseconds,
    );
    map.insert("failure".into(), meta.outcome.failure);
    map.insert("error".into(), meta.error);
    map.insert("result".into(), Value::from(reference));
    map.insert("program".into(), meta.program);
    map.insert(
        "program_format".into(),
        meta.execution_format
            .or(meta.format)
            .unwrap_or(Value::Null),
    );
    Ok(Value::Object(map))
}

fn tool_outcome(
    db: &Connection,
    body: &Value,
    fast: bool,
    cache: Option<&SnapshotCache>,
) -> neural::Result<Value> {
    let reference = body["result"]
        .as_str()
        .ok_or_else(|| neural::failure("Tool result has no exact reference"))?;
    let digest = reference
        .strip_prefix("object:")
        .ok_or_else(|| neural::failure("Tool result reference is not immutable"))?;
    let tool = body["tool"].as_str().unwrap_or("");
    if fast && !is_special_outcome_tool(tool) {
        return generic_tool_outcome_fast(db, reference, digest);
    }
    let stored = if fast {
        read_fast_json(db, digest)?
    } else {
        read_verified_json(db, digest)?
    };
    let result=if body["origin"]=="operator" && body["tool"]=="geometry.render" {&stored["result"]} else {&stored};
    let outcome = &result["outcome"];
    let (label, problem) = if result["error"].is_string() {
        ("Failed".to_owned(), true)
    } else if result["dispatched"] == false && result["success"] == false {
        ("Superseded before dispatch".to_owned(), false)
    } else if matches!(body["tool"].as_str(), Some("asset.read" | "persona.read")) {
        (read_result::label(result).unwrap_or_else(|| "Recorded".into()), false)
    } else if body["tool"] == "command.install" {
        (format!("Available · {}", result["record"]["name"].as_str().unwrap_or("command")),false)
    } else if body["tool"] == "web.fetch" {
        let status = result["http_status"].as_u64().map_or_else(|| "No HTTP status".into(), |n| format!("HTTP {n}"));
        let format = result["observed_signature"].as_str().map_or_else(|| "unrecognized header".into(), str::to_uppercase);
        let label = if result["body_complete"] != true {
            format!("{status} · no complete response")
        } else if let Some(expected) = result["expected_signature"].as_str().filter(|_| result["signature_matches"] == false) {
            format!("{status} · {format} (expected {})", expected.to_uppercase())
        } else {
            format!("{status} · {format}")
        };
        (label, result["success"] != true)
    } else if body["tool"] == "web.search" {
        let count = result["result_count"].as_u64().unwrap_or(0);
        let query = result["query"]
            .as_str()
            .map(str::trim)
            .filter(|q| !q.is_empty());
        let label = if result["bot_challenge_detected"] == true {
            "Search blocked by anti-bot challenge".to_owned()
        } else if result["success"] == true {
            let results_text = super::counted(count, "result", "results");
            if let Some(q) = query {
                let short: String = q.chars().take(48).collect();
                let ellipsis = if q.chars().count() > 48 { "…" } else { "" };
                format!("Search · \"{short}{ellipsis}\" ({results_text})")
            } else {
                format!("{results_text} returned")
            }
        } else {
            "Search failed".to_owned()
        };
        (label, result["success"] != true)
    } else if body["tool"] == "web.browse" {
        let status = result["http_status"]
            .as_u64()
            .map_or_else(|| "Loaded".into(), |n| format!("HTTP {n}"));
        let title = result["title"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let links = result["link_count"].as_u64().unwrap_or(0);
        let label = if result["bot_challenge_detected"] == true {
            format!("{status} · anti-bot challenge")
        } else if let Some(title) = title {
            let short: String = title.chars().take(48).collect();
            format!("{status} · {short} ({links} links)")
        } else {
            format!("{status} · {links} links")
        };
        (label, result["success"] != true)
    } else if body["tool"] == "workspace.bundle" && result["reference"].is_string() {
        (format!("Captured ZIP · {}", super::counted(result["members"].as_u64().unwrap_or(0), "file", "files")), false)
    } else if body["tool"] == "workspace.open" && result["view"].is_string() {
        let count = result["files"].as_array().map_or(0, Vec::len);
        (if count == 0 { "Closed working sources".into() } else {
            format!("Kept {} for later decisions", super::counted(count as u64, "source", "sources"))
        }, false)
    } else if body["tool"] == "workspace.write" {
        let verb = if result["created_or_updated"] == "updated" {
            "Updated"
        } else {
            "Wrote"
        };
        let path = result["path"].as_str().filter(|p| !p.is_empty());
        let label = match (path, result["bytes"].as_u64()) {
            (Some(path), Some(bytes)) => format!("{verb} {path} ({})", super::size(bytes)),
            (Some(path), None) => format!("{verb} {path}"),
            (None, Some(bytes)) => format!("{verb} file ({})", super::size(bytes)),
            (None, None) => format!("{verb} file"),
        };
        (label, result["success"] == false)
    } else if body["tool"] == "workspace.edit" {
        let path = result["path"].as_str().filter(|p| !p.is_empty());
        let detail = match (result["replacements"].as_u64(), result["bytes"].as_u64()) {
            (Some(n), Some(bytes)) => Some(format!(
                "{}, {}",
                super::counted(n, "replacement", "replacements"),
                super::size(bytes)
            )),
            (Some(n), None) => Some(super::counted(n, "replacement", "replacements")),
            (None, Some(bytes)) => Some(super::size(bytes)),
            (None, None) => None,
        };
        let label = match (path, detail) {
            (Some(path), Some(detail)) => format!("Edited {path} ({detail})"),
            (Some(path), None) => format!("Edited {path}"),
            (None, Some(detail)) => format!("Edited file ({detail})"),
            (None, None) => "Edited file".to_owned(),
        };
        (label, result["success"] == false)
    } else if matches!(body["tool"].as_str(), Some("command.run" | "command.local")) {
        let run=&result["result"];
        let label=match (run["error"].as_str(),run["exit_code"].as_i64(),run["outputs_complete"].as_bool()) {
            (Some(error),_,_)=>error.to_owned(),
            (_,Some(code),Some(false))=>format!("Exit {code} · missing output"),
            (_,Some(code),_)=>format!("Exit {code}"),
            _ if run["signal"].is_i64()=>format!("Signal {}", run["signal"]),
            _=>"Command outcome unavailable".into(),
        };
        let label = if run["host"]["directory_mode"] == "workspace" { format!("Shared project · {label}") } else { label };
        (label,run["success"]!=true)
    } else if body["tool"] == "geometry.install" {
        (if result["already_installed"]==true { "Compiler already installed" } else { "Compiler installed" }.to_owned(), false)
    } else if body["tool"] == "document.render_pdf" {
        match (result["success"].as_bool(), result["page"].as_u64(), result["page_count"].as_u64()) {
            (Some(true), Some(page), Some(count)) if page > 0 && page <= count =>
                (format!("Rendered PDF page {page} of {count}"), false),
            _ => ("PDF page unavailable".into(), true),
        }
    } else if body["tool"] == "geometry.render" {
        if result["success"]!=true { ("Render failed".to_owned(),true) }
        else if result["warnings"].as_array().is_some_and(|warnings|!warnings.is_empty()) { ("Rendered with warnings".to_owned(),true) }
        else { ("Mesh rendered".to_owned(),false) }
    } else if body["tool"] == "geometry.inspect_stl" {
        ("Mesh measured".to_owned(),false)
    } else if body["tool"] == "compute.inspect" && result["executed"]==false {
        ("Interface inspected".to_owned(), false)
    } else if body["tool"] == "compute.run" {
        match outcome["succeeded"].as_bool() {
            Some(true) => ("Computation completed".to_owned(), false),
            Some(false) => (outcome["failure"].as_str().unwrap_or("Computation failed").replace('_', " "), true),
            None => ("Computation outcome unavailable".to_owned(), true),
        }
    } else if body["tool"] == "host.start" && result["submitted"] == true {
        ("Job submitted".to_owned(), false)
    } else if body["tool"] == "host.cancel" && result["cancellation_requested"] == true {
        ("Cancellation requested".to_owned(), false)
    } else if body["tool"] != "host.command" && !(body["tool"] == "host.start" && body["phase"] == "terminal") {
        ("Recorded".to_owned(), false)
    } else if outcome["timed_out"] == true {
        ("Timed out".to_owned(), true)
    } else if !outcome["runtime_control_observation"].is_null() {
        ("Canceled by control".to_owned(), false)
    } else if outcome["failure"].is_string() {
        ("Could not complete".to_owned(), true)
    } else if let Some(signal) = outcome["signal"].as_i64() {
        (format!("Signal {signal}"), true)
    } else if let Some(code) = outcome["exit_code"].as_i64() {
        (
            format!("Exit {code}"),
            code != 0 || outcome["succeeded"] == false,
        )
    } else if outcome["process_started"] == false {
        ("Did not start".to_owned(), true)
    } else {
        ("Outcome unavailable".to_owned(), true)
    };
    let mut projection=json!({"label":label,"problem":problem,"elapsed_milliseconds":outcome["elapsed_milliseconds"],"failure":outcome["failure"],"error":result["error"],"result":reference,
        "program":result["program"],"program_format":result["execution"].get("format").or_else(||result.get("format"))});
    if matches!(body["tool"].as_str(), Some("asset.save" | "asset.register" | "asset.import" | "asset.organize")) {
        if let Some(handle) = result["reference"].as_str().filter(|r| r.starts_with("asset:")) {
            if let Some((canonical, path)) = cached_asset_path(cache, handle) {
                projection["file_reference"] = Value::from(canonical);
                projection["file_path"] = path;
            } else if fast {
                let (canonical, path) = read_fast_asset_path(db, handle)?;
                projection["file_reference"] = Value::from(canonical);
                projection["file_path"] = path;
            } else {
                let file = read_exact_record(db, handle)?;
                projection["file_reference"] = json!(file.reference.handle());
                projection["file_path"] = file.body["path"].clone();
            }
        }
    }
    if body["tool"]=="workspace.bundle" && result["reference"].is_string() {
        projection["captured_zip"]=result["reference"].clone();
        projection["member_manifest"]=result["manifest"].clone();
    }
    if body["tool"]=="workspace.open" && !problem {
        projection["project_view"]=result["view"].clone();
        projection["open_sources"]=result["files"].clone();
    }
    if matches!(body["tool"].as_str(), Some("workspace.write" | "workspace.edit")) && !problem {
        if let Some(path) = result["path"].as_str().filter(|p| !p.is_empty()) {
            projection["file_path"] = json!(path);
        }
        if let Some(object) = result["object"].as_str().filter(|r| r.starts_with("object:")) {
            projection["file_reference"] = json!(object);
            projection["object"] = json!(object);
        }
        for key in ["bytes", "sha256", "created_or_updated", "replacements"] {
            if !result[key].is_null() {
                projection[key] = result[key].clone();
            }
        }
    }
    if body["tool"] == "web.fetch" {
        for key in ["requested_url", "final_url", "content_type", "received_bytes", "failure"] {
            projection[key] = result[key].clone();
        }
        if result["body_complete"] == true {
            projection["retrieved_object"] = result["reference"].clone();
        }
    }
    if body["tool"] == "web.search" {
        for key in ["query", "engine", "result_count", "bot_challenge_detected"] {
            if !result[key].is_null() {
                projection[key] = result[key].clone();
            }
        }
        if result["reference"].is_string() {
            projection["retrieved_object"] = result["reference"].clone();
        }
    }
    if body["tool"] == "web.browse" {
        for key in [
            "requested_url",
            "final_url",
            "title",
            "http_status",
            "text_bytes",
            "link_count",
            "screenshot_reference",
            "bot_challenge_detected",
        ] {
            if !result[key].is_null() {
                projection[key] = result[key].clone();
            }
        }
        if result["reference"].is_string() {
            projection["retrieved_object"] = result["reference"].clone();
        }
    }
    if matches!(body["tool"].as_str(), Some("command.run" | "command.local")) {
        let run = &result["result"];
        projection["receipt"] = result["receipt"].clone();
        if let Some(launcher) = run["host"].get("launcher") {
            projection["local_launcher"] = launcher.clone();
        }
        if let Some(mode) = run["host"].get("directory_mode") {
            projection["directory_mode"] = mode.clone();
        }
        if run["host"]["directory_mode"] == "workspace"
            && run["files_supplied"]
                .as_object()
                .is_some_and(|m| !m.is_empty())
        {
            projection["project_inputs"] = run["files_supplied"].clone();
        }
        for key in [
            "installation",
            "argv0",
            "arguments",
            "started",
            "finished",
            "success",
            "receiving",
            "exit_code",
            "signal",
            "timed_out",
            "cancelled",
            "process_started",
            "error",
            "stdout",
            "stderr",
            "outputs",
            "missing_outputs",
        ] {
            projection[key] = run[key].clone();
        }
        projection["program"] = run["argv0"].clone();
        if projection["elapsed_milliseconds"].is_null() {
            if let (Some(started), Some(finished)) =
                (run["started"].as_i64(), run["finished"].as_i64())
            {
                projection["elapsed_milliseconds"] =
                    json!(((finished - started).max(0) * 1000) as u64);
            }
        }
    } else if body["tool"] == "host.command"
        || (body["tool"] == "host.start" && body["phase"] == "terminal")
    {
        for key in ["exit_code", "signal", "timed_out", "process_started"] {
            if !outcome[key].is_null() {
                projection[key] = outcome[key].clone();
            }
        }
        if !outcome["succeeded"].is_null() {
            projection["success"] = outcome["succeeded"].clone();
        }
        if let Some(dir) = outcome
            .get("working_directory")
            .filter(|v| !v.is_null())
            .or_else(|| result.get("working_directory").filter(|v| !v.is_null()))
        {
            projection["working_directory"] = dir.clone();
        }
        let input = &result["input"];
        if let Some(cmd) = result
            .get("command")
            .filter(|v| !v.is_null())
            .or_else(|| input.get("command").filter(|v| !v.is_null()))
        {
            projection["command"] = cmd.clone();
        }
        if let Some(argv0) = result
            .get("argv0")
            .filter(|v| !v.is_null())
            .or_else(|| input.get("argv0").filter(|v| !v.is_null()))
            .or_else(|| result.get("program").filter(|v| !v.is_null()))
            .or_else(|| input.get("program").filter(|v| !v.is_null()))
        {
            projection["argv0"] = argv0.clone();
            if projection["program"].is_null() {
                projection["program"] = argv0.clone();
            }
        }
        if let Some(args) = result
            .get("arguments")
            .filter(|v| !v.is_null())
            .or_else(|| input.get("arguments").filter(|v| !v.is_null()))
            .or_else(|| result.get("args").filter(|v| !v.is_null()))
            .or_else(|| input.get("args").filter(|v| !v.is_null()))
        {
            projection["arguments"] = args.clone();
        }
        for stream in ["stdout", "stderr"] {
            let cap = &outcome[stream];
            let raw = &result["raw_logs"][stream];
            if cap.is_object() || raw.is_object() {
                let mut summary = serde_json::Map::new();
                if let Some(bytes) = cap
                    .get("bytes_observed")
                    .and_then(Value::as_u64)
                    .or_else(|| raw.get("bytes").and_then(Value::as_u64))
                {
                    summary.insert("bytes".into(), json!(bytes));
                    summary.insert("bytes_observed".into(), json!(bytes));
                }
                if let Some(complete) = cap.get("capture_complete").and_then(Value::as_bool) {
                    summary.insert("capture_complete".into(), json!(complete));
                }
                if let Some(obj) = raw
                    .get("reference")
                    .or_else(|| raw.get("object"))
                    .and_then(Value::as_str)
                {
                    summary.insert("object".into(), json!(obj));
                }
                if !summary.is_empty() {
                    projection[stream] = Value::Object(summary);
                }
            }
        }
    }
    if body["tool"]=="geometry.render" {
        for key in ["source","mesh","geometry","installation","compiler_version","diagnostics","warnings","errors","parameters"] {
            projection[key]=result[key].clone();
        }
    }
    if body["tool"] == "document.render_pdf" && !problem && result["success"] == true {
        if let Some(digest) = result["image_blob"].as_str() {
            if result["reference"] == format!("object:{digest}") && result["mime"] == "image/png" {
                projection["page_image"] = result["reference"].clone();
            }
        }
    }
    Ok(projection)
}
pub(super) fn preview_bytes(db:&Connection,digest:&str)->neural::Result<(Vec<u8>,bool)> {
    let bytes=store::bytes(db,digest)?;
    match neural::provider_evidence::historical_view(db,digest,&bytes)? {
        Some(metadata)=>Ok((serde_json::to_vec_pretty(&metadata)?,true)),
        None=>Ok((bytes,false)),
    }
}

fn verify_source_file(db: &Connection, source: &str, name: &str, object: &str, length: usize) -> neural::Result<()> {
    let digest = object.strip_prefix("object:").ok_or_else(|| neural::failure("Expected an exact file object"))?;
    let contains = |files: &Value| {
        files.as_array().into_iter().flatten()
            .any(|file| file["name"] == name && file["reference"] == object
                && file["sha256"] == digest && file["bytes"].as_u64() == Some(length as u64))
    };
    let found = if source.starts_with("experience:") {
        let record = neural::context::read(db, source, None, None)?;
        let event = &record["record"];
        event["reference"] == source && event["invocation"].is_null()
            && matches!(event["kind"].as_str(), Some("user_message" | "requirements_amended"))
            && contains(&event["body"]["attachments"])
    } else {
        let record = store::exact(db, source)?;
        record.reference.handle() == source && match record.reference.kind.as_str() {
            "work" => contains(&record.body["materials"]) ||
                record.body["amendments"].as_array().into_iter().flatten()
                    .any(|change| contains(&change["attachments"])),
            "human_request" => contains(&record.body["last_report"]["attachments"]),
            "project_view" => record.body["files"].as_array().into_iter().flatten().any(|f|
                f["path"] == name && f["reference"] == object && f["bytes"].as_u64() == Some(length as u64)),
            _ => false,
        }
    };
    if !found {
        return Err(neural::failure("This revision does not contain the selected file under that name"));
    }
    Ok(())
}

pub(super) fn preview_output(root: &Path, reference: &str, output: Option<&(String,String)>) -> neural::Result<Preview> {
    let db = open(root)?;
    let (bytes, name, mut metadata) = if let Some(digest) = reference.strip_prefix("object:") {
        let (bytes, projected) = preview_bytes(&db, digest)?;
        let media:String=db.query_row("SELECT media FROM objects WHERE digest=?1",[digest],|row|row.get(0))?;
        let declared = media.split(';').next().unwrap_or_default();
        let format = if declared == "application/octet-stream" {
            neural::context::image_media(&bytes).unwrap_or(declared)
        } else { declared };
        let suffix = match format {
            "application/json"=>"json",
            "application/pdf"=>"pdf",
            "text/html" | "application/xhtml+xml"=>"html",
            "model/stl"=>"stl",
            "image/png"=>"png",
            "image/jpeg"=>"jpg",
            "image/gif"=>"gif",
            "image/webp"=>"webp",
            "text/plain"=>"txt",
            _ if bytes.len()>=84 && 84+50*u64::from(u32::from_le_bytes(bytes[80..84].try_into()?))==bytes.len() as u64=>"stl",
            _ if serde_json::from_slice::<Value>(&bytes).is_ok()=>"json",
            _=>"bin",
        };
        let mut metadata=json!({"reference":reference,"media":media,"format":suffix});
        if projected {metadata["view"]=json!("provider_receipt_metadata");}
        let name=if let Some((source,path))=output.filter(|(r,_)|
            r.starts_with("work:") || r.starts_with("experience:") || r.starts_with("human_request:") || r.starts_with("project_view:")) {
            if projected {
                return Err(neural::failure("This file is available only as a provider receipt metadata view"));
            }
            verify_source_file(&db, source, path, reference, bytes.len())?;
            metadata["path"]=json!(path);
            metadata["source_record"]=json!(source);
            metadata["bytes"]=json!(bytes.len());
            if source.starts_with("human_request:") {
                metadata["human_request"]=json!(source);
            }
            if let Some(media) = neural::context::image_media(&bytes) {
                metadata["media"]=json!(media);
                metadata["format"]=json!(media.trim_start_matches("image/"));
            } else if let Some(extension) = Path::new(path).extension().and_then(|ext| ext.to_str()) {
                metadata["format"]=json!(extension.to_ascii_lowercase());
            }
            Path::new(path).file_name().and_then(|part|part.to_str()).ok_or_else(||neural::failure("Missing attachment filename"))?.to_owned()
        } else if let Some((receipt,path))=output {
            let run=store::exact(&db,receipt)?;
            let role=["outputs","files_supplied"].into_iter().find(|&key|
                run.body[key].get(path).and_then(|file|file["object"].as_str())==Some(reference));
            if run.reference.kind!="command_run" || role.is_none() {
                return Err(neural::failure("This command receipt does not contain the selected bytes and filename"));
            }
            metadata["command_file_role"]=json!(role);
            metadata["command_name"]=run.body["argv0"].clone();
            metadata["command_origin"]=run.body["origin"].clone();
            metadata["command_actor"]=run.body["actor"].clone();
            metadata["command_exit"]=run.body["exit_code"].clone();
            metadata["path"]=json!(path);
            metadata["command_run"]=json!(receipt);
            Path::new(path).file_name().and_then(|part|part.to_str())
                .ok_or_else(||neural::failure("Command output has no filename"))?.to_owned()
        } else if projected {
            format!("receipt-{}-metadata.json", &digest[..12])
        } else {
            let name = format!("object-{}.{}",digest.chars().take(12).collect::<String>(),suffix);
            if matches!(suffix, "pdf" | "html") {
                metadata["path"] = json!(name);
            }
            name
        };
        (bytes,name,metadata)
    } else if reference.starts_with("experience:") {
        let observed = neural::context::read(&db,reference,None,None)?;
        (serde_json::to_vec_pretty(&observed["record"])?,"experience.json".into(),json!({"reference":reference,"kind":"experience"}))
    } else {
        let record = if reference.starts_with("package_review:") {
            neural::package_review::published_record(&db, reference)?
        } else { store::exact(&db, reference)? };
        if record.reference.kind == "asset" {
            let digest = record.body["blob"]
                .as_str()
                .ok_or_else(|| neural::failure("Artifact has no content"))?;
            let name = Path::new(record.body["path"].as_str().unwrap_or("artifact.bin"))
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let issued = output.filter(|(source, _)| source.starts_with("delivery:") || source.starts_with("human_request:"));
            let (bytes, projected) = if let Some((edition, path)) = issued {
                let file = neural::human_requests::Materials::open(&db, edition)?.read(reference)?;
                if file.path != *path || file.digest != digest {
                    return Err(neural::failure("The file differs from the selected package attachment."));
                }
                (file.bytes, false)
            } else { preview_bytes(&db, digest)? };
            let media: String = db.query_row("SELECT media FROM objects WHERE digest=?1", [digest], |r| r.get(0))?;
            let mut metadata=record.body;
            if let Some((edition, _)) = issued { metadata["package_edition"] = json!(edition); }
            metadata["media"] = json!(media);
            if projected { metadata["view"]=json!("provider_receipt_metadata"); }
            (bytes, name, metadata)
        } else {
            let mut metadata = json!({"reference":reference,"kind":record.reference.kind,
                "version":record.reference.revision,"record_digest":record.reference.digest,
                "owner":record.body["owner"]});
            if record.reference.kind == "job" {
                metadata["job"] = record.body.clone();
            } else if record.reference.kind == "control" {
                metadata["control"] = record.body.clone();
            }
            (
                store::bytes(&db, &record.reference.digest)?,
                format!("record-{}.json", &record.reference.digest[..12]),
                metadata,
            )
        }
    };
    db.execute_batch("COMMIT")?;
    let digest = ai_personas::store::sha256_bytes(&bytes);
    let directory = Arc::new(
        tempfile::Builder::new()
            .prefix("personas-preview-")
            .tempdir()?,
    );
    let name = if name.is_empty() { "artifact.bin" } else { &name };
    // A display/export name is not an original path or a source record. A
    // bare object, in particular, need not have had any filename in the input.
    metadata["preview_file"] = json!({"name":name,"sha256":digest});
    let path = directory.path().join(name);
    std::fs::write(&path, &bytes)?;
    Ok(Preview {
        directory,
        path,
        digest,
        metadata,
    })
}
