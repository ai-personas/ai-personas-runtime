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
    pub cursor: i64,
    pub assets: Vec<Value>,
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
}

const MAX_ACTIVE_SNAP_META: usize = 64;

#[derive(Clone)]
struct CachedActiveSnapMeta {
    base_stage: String,
    persona_revision: Option<i64>,
    prepared_selection: Option<Option<Value>>,
}

#[derive(Default)]
struct SnapshotCache {
    characters: BTreeMap<(String, String), Character>,
    evaluations: BTreeMap<String, Evaluation>,
    assets: BTreeMap<(String, i64), CachedAssetMeta>,
    asset_heads: BTreeMap<(String, i64, String), Value>,
    historical_assets: BTreeMap<String, store::Record>,
    assessments: BTreeMap<(String, i64, String), Value>,
    active_snap_meta: HashMap<(String, String), CachedActiveSnapMeta>,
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
        "web.fetch" | "web.search" => {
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

fn read_head_record(
    db: &Connection,
    kind: &str,
    id: &str,
) -> neural::Result<Option<store::Record>> {
    let mut stmt = db.prepare_cached(
        "SELECT h.revision,h.digest,o.bytes
         FROM heads h LEFT JOIN objects o ON o.digest=h.digest
         WHERE h.kind=?1 AND h.id=?2",
    )?;
    let row = stmt
        .query_row(rusqlite::params![kind, id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<Vec<u8>>>(2)?,
            ))
        })
        .optional()?;
    row.map(|(revision, digest, bytes)| -> neural::Result<store::Record> {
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
    })
    .transpose()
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
    if let Some(prev_cached) = cache
        .characters
        .get(&(actor.to_owned(), prev_digest.to_owned()))
    {
        if prev_cached.model.predecessor.is_none() {
            return (
                Some(prev_cached.model.clone()),
                Some(prev_cached.baseline.clone()),
            );
        }
        if let (Some(e1), Some(e1_base)) = (&prev_cached.epoch1, &prev_cached.epoch1_baseline) {
            return (Some(e1.clone()), Some(e1_base.clone()));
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
        if let Some(cached) = cache
            .characters
            .get(&(actor.to_owned(), next_digest.to_owned()))
        {
            if cached.model.predecessor.is_none() {
                return (Some(cached.model.clone()), Some(cached.baseline.clone()));
            }
            if let (Some(e1), Some(e1_base)) = (&cached.epoch1, &cached.epoch1_baseline) {
                return (Some(e1.clone()), Some(e1_base.clone()));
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

/// data_version changes when another connection commits. Keep this observer
/// outside the read transaction so quiet workspaces can stay open cheaply.
#[derive(Default)]
pub(super) struct Monitor {
    connection: Option<Connection>,
    version: Option<i64>,
    appraisal_deadline: Option<i64>,
    cache: SnapshotCache,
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
}

impl Monitor {
    pub fn refresh(&mut self, root: &Path, after: i64, known: &BTreeSet<String>, active: &[Value]) -> neural::Result<Refresh> {
        if self.connection.is_none() {
            let db = Connection::open_with_flags(root.join("neural.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.busy_timeout(std::time::Duration::from_secs(5))?;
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
        let snapshot = if !version_changed && !deadline_reached {
            None
        } else {
            let db = self.connection.as_ref().unwrap();
            let fresh = match snapshot_with_cache(db, after, known, &mut self.cache) {
                Ok(fresh) => fresh,
                Err(err) => {
                    self.connection = None;
                    return Err(err);
                }
            };
            self.appraisal_deadline = fresh.appraisal_provenance.values()
                .map(|provenance| &provenance["reconsideration"])
                .filter(|review| review["time_reached"] == false)
                .filter_map(|review| review["at_unix"].as_i64())
                .min();
            self.version = Some(version);
            if self.working_directory != fresh.directory {
                self.working_directory = fresh.directory.clone();
                dir_changed = true;
            }
            Some(fresh)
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
        Ok(Refresh { snapshot, streams, runner, toolchain, stage: None })
    }
}

pub(crate) fn open(root: &Path) -> neural::Result<Connection> {
    store::open_inspection(root)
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

fn snapshot_with_cache(
    db: &Connection,
    after: i64,
    known_decisions: &BTreeSet<String>,
    cache: &mut SnapshotCache,
) -> neural::Result<Snapshot> {
    let tx = ReadTxGuard::begin(db)?;
    let mut status = store::status(db)?;
    provider_failures::for_holds(db, &mut status)?;
    // Enrich the local inspector, not the participation body or the runner.
    // Use its actual arrival predicate at this same read transaction. Timers
    // and controls are independent; a match does not assert admission.
    for r in status["participation"].as_array_mut().into_iter().flatten() {
        if r["body"]["continuation"]["kind"] == "wait" && r["body"]["departure"].is_null()
            && r["body"]["closed_by_activity"].is_null() && r["body"]["declined"] == false {
            r["wake_check"] = wake_check(db, &r["body"]).unwrap_or_else(|error| json!({"error":error.to_string()}));
        }
    }
    if let Some(parts) = status["participation"].as_array_mut().filter(|parts| parts.len() > 1) {
        // A workspace-wide control can append events to every activity without
        // changing any person's participation. Read the committed revisions'
        // order once, starting from the current heads, in the same snapshot.
        let mut query = db.prepare(
            "SELECT h.id,v.rowid FROM heads h LEFT JOIN versions v USING(kind,id,revision,digest)
             WHERE h.kind='participation'",
        )?;
        let order = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<String, Option<i64>>>>()?;
        for part in parts {
            if let Some(sequence) = part["reference"]["id"].as_str().and_then(|id| order.get(id)) {
                part["write_order"] = Value::from(*sequence);
            }
        }
    }
    let mut events = Vec::new();
    // Each new tool result is verified once, then reduced to outcome metadata.
    // Keep commands, log bodies and provider payloads out of the activity feed.
    {
        let mut q = db.prepare(
            "SELECT e.seq,e.work,e.actor,e.target,e.kind,e.digest,e.created,strftime('%Y-%m-%d %H:%M:%S UTC',e.created,'unixepoch'),e.invocation,o.bytes
             FROM events e LEFT JOIN objects o ON o.digest=e.digest
             WHERE e.seq>?1 ORDER BY e.seq",
        )?;
        let mut rows = q.query([after])?;
        while let Some(r) = rows.next()? {
            let seq: i64 = r.get(0)?;
            let work: String = r.get(1)?;
            let actor: String = r.get(2)?;
            let target: String = r.get(3)?;
            let kind: String = r.get(4)?;
            let digest: String = r.get(5)?;
            let created: i64 = r.get(6)?;
            let created_utc: Option<String> = r.get(7)?;
            let invocation: Option<String> = r.get(8)?;
            let bytes: Option<Vec<u8>> = r.get(9)?;
            let body = decode_verified_json(&digest, bytes)?;
            let outcome = if kind == "tool_result" && body["tool"] == "document.print_html" {
                print_outcome(&db, seq, &body)
            } else if kind == "tool_result" && body["tool"] == "human.requests" {
                super::outside_lookup::outcome(&db, &work, &body)
            } else if kind == "tool_result" || kind == "operator_render" {
                tool_outcome(&db, &body)?
            } else {
                Value::Null
            };
            let mut event = json!({"event":seq,"work":work,"actor":actor,"target":target,"kind":kind,"body":body,"tool_outcome":outcome,"digest":digest,"created":created,"created_utc":created_utc,"invocation":invocation});
            if kind == "provider_failure" {
                event["failed_call"] = provider_failures::for_event(&db, &actor, &work, &target, invocation.as_deref(), &body)?;
            }
            events.push(event);
        }
    }
    let cursor = db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?;
    let mut assets = Vec::new();
    let mut heads = Vec::new();
    let mut active_asset_head_keys = BTreeSet::new();
    if cache.asset_heads.is_empty() {
        let mut q = db.prepare(
            "SELECT h.id,h.revision,h.digest,o.bytes
             FROM heads h LEFT JOIN objects o ON o.digest=h.digest
             WHERE h.kind='asset' ORDER BY h.id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let revision: i64 = r.get(1)?;
            let digest: String = r.get(2)?;
            let bytes: Option<Vec<u8>> = r.get(3)?;
            let body = decode_verified_json(&digest, bytes)?;
            let key = (id.clone(), revision, digest.clone());
            cache.asset_heads.insert(key.clone(), body.clone());
            active_asset_head_keys.insert(key);
            heads.push(store::Record {
                reference: store::Reference {
                    kind: "asset".into(),
                    id,
                    revision,
                    digest,
                },
                body,
            });
        }
    } else {
        let mut q = db.prepare(
            "SELECT id,revision,digest FROM heads WHERE kind='asset' ORDER BY id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let revision: i64 = r.get(1)?;
            let digest: String = r.get(2)?;
            let key = (id.clone(), revision, digest.clone());
            let body = if let Some(cached) = cache.asset_heads.get(&key) {
                cached.clone()
            } else {
                let loaded = read_verified_json(&db, &digest)?;
                cache.asset_heads.insert(key.clone(), loaded.clone());
                loaded
            };
            active_asset_head_keys.insert(key);
            heads.push(store::Record {
                reference: store::Reference {
                    kind: "asset".into(),
                    id,
                    revision,
                    digest,
                },
                body,
            });
        }
    }
    cache
        .asset_heads
        .retain(|key, _| active_asset_head_keys.contains(key));
    let current: BTreeSet<_> = heads.iter().map(|a| a.reference.handle()).collect();
    let mut retained = heads;
    let mut included = current.clone();
    let mut active_historical_assets = BTreeSet::new();
    for delivery in ["deliveries", "human_requests"].iter().flat_map(|key| status[*key].as_array().into_iter().flatten()) {
        for reference in delivery["body"]["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if included.insert(reference.to_owned()) {
                let record = if let Some(cached) = cache.historical_assets.get(reference) {
                    cached.clone()
                } else {
                    let loaded = read_exact_record(&db, reference)?;
                    cache
                        .historical_assets
                        .insert(reference.to_owned(), loaded.clone());
                    loaded
                };
                active_historical_assets.insert(reference.to_owned());
                retained.push(record);
            }
        }
    }
    cache
        .historical_assets
        .retain(|reference, _| active_historical_assets.contains(reference));
    let mut active_asset_keys = BTreeSet::new();
    let mut asset_queries: Option<(rusqlite::Statement<'_>, rusqlite::Statement<'_>)> = None;
    for asset in retained {
        let blob = asset.body["blob"]
            .as_str()
            .ok_or_else(|| neural::failure("Artifact has no retained content"))?;
        let key = (asset.reference.id.clone(), asset.reference.revision);
        let (size, media, created) = if let Some(cached) = cache
            .assets
            .get(&key)
            .filter(|entry| entry.blob == blob)
        {
            (Some(cached.size), Some(cached.media.clone()), cached.created)
        } else {
            let (obj_q, ver_q) = match &mut asset_queries {
                Some(pair) => pair,
                None => asset_queries.insert((
                    db.prepare("SELECT length(bytes),media FROM objects WHERE digest=?1")?,
                    db.prepare("SELECT created FROM versions WHERE kind='asset' AND id=?1 AND revision=?2")?,
                )),
            };
            // The registration still exists if its file is missing. Don't lose the
            // rest of the workspace (including runner observations) with that file.
            let (size, media) = obj_q
                .query_row([blob], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .optional()?
                .unzip();
            let created: i64 = ver_q.query_row(
                rusqlite::params![&asset.reference.id, asset.reference.revision],
                |r| r.get(0),
            )?;
            if let (Some(sz), Some(med)) = (size, media.as_ref()) {
                cache.assets.insert(
                    key.clone(),
                    CachedAssetMeta {
                        blob: blob.to_owned(),
                        size: sz,
                        media: med.clone(),
                        created,
                    },
                );
            }
            (size, media, created)
        };
        active_asset_keys.insert(key);
        let handle = asset.reference.handle();
        let is_current = current.contains(&handle);
        assets.push(json!({"reference":handle,"body":asset.body,"size":size,"media":media,"created":created,"revision":asset.reference.revision,"current":is_current}));
    }
    drop(asset_queries);
    cache.assets.retain(|key, _| active_asset_keys.contains(key));
    assets.sort_by_key(|a| std::cmp::Reverse(a["created"].as_i64().unwrap_or(0)));
    let mut characters = BTreeMap::new();
    let mut active_character_keys = BTreeSet::new();
    let mut inference_recovery = BTreeMap::new();
    for p in status["personas"].as_array().into_iter().flatten() {
        let actor = p["body"]["id"].as_str().unwrap_or("");
        if let Some(recovery) = neural::recovery::pending(&db, actor)? {
            inference_recovery.insert(actor.to_owned(), recovery);
        }
        if let Some(digest) = p["body"]["model"].as_str() {
            let key = (actor.to_owned(), digest.to_owned());
            let character = if let Some(cached) = cache.characters.get(&key) {
                cached.clone()
            } else {
                let contract = standard_contract();
                let model: ModelPackage = store::object(&db, digest)?;
                let baseline = model
                    .evaluate(contract, &Appraisal::default())
                    .map_err(neural::failure)?;
                if model.persona != actor || model.digest().map_err(neural::failure)? != digest {
                    return Err(neural::failure("Character package owner or fingerprint differs"));
                }
                let previous = model.predecessor.as_deref().map(|prev_digest| -> neural::Result<_> {
                    if let Some(prev_cached) = cache.characters.get(&(actor.to_owned(), prev_digest.to_owned())) {
                        return Ok(prev_cached.model.clone());
                    }
                    let package: ModelPackage = store::object(&db, prev_digest)?;
                    package.validate(contract).map_err(neural::failure)?;
                    if package.persona != actor || package.digest().map_err(neural::failure)? != prev_digest {
                        return Err(neural::failure("Predecessor is not an exact model of this persona"));
                    }
                    Ok(package)
                }).transpose()?;
                let (epoch1, epoch1_baseline) = resolve_epoch1(
                    &db,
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
                cache.characters.insert(key.clone(), built.clone());
                built
            };
            active_character_keys.insert(key);
            characters.insert(actor.to_owned(), character);
        }
    }
    cache.characters.retain(|key, _| active_character_keys.contains(key));
    let mut evaluations = BTreeMap::new();
    let mut appraisal_provenance = BTreeMap::new();
    for p in status["participation"].as_array().into_iter().flatten() {
        if let Some(reference) = p["body"]["last_evaluation"].as_str() {
            if let Some(digest) = reference.strip_prefix("object:") {
                let evaluation = if let Some(cached) = cache.evaluations.get(reference) {
                    cached.clone()
                } else {
                    let loaded: Evaluation = store::object(&db, digest)?;
                    cache.evaluations.insert(reference.to_owned(), loaded.clone());
                    loaded
                };
                let participation: neural::protocol::Participation =
                    serde_json::from_value(p["body"].clone())?;
                let observed=neural::context::appraisal_context(&db,&participation)?;
                let selected=&observed["contextual"];
                let origin=if selected["provenance"].is_object() {Some(selected["provenance"].clone())}
                    else {neural::context::appraisal_provenance(&db,&participation.work,&participation.persona,reference,participation.turn)?};
                if let Some(mut provenance)=origin {
                    provenance["basis"]=observed["basis"].clone();
                    provenance["correspondence"]=selected["correspondence"].clone();
                    provenance["changed_dependencies"]=selected["changed_dependencies"].clone();
                    let review = match selected.get("reconsideration") {
                        Some(current) => Some(("reconsideration", current.clone())),
                        None => evaluation.appraisal.reconsideration.as_ref()
                            .map(|rule| serde_json::to_value(rule).map(|v| ("recorded_reconsideration", v)))
                            .transpose()?,
                    };
                    if let Some((key, mut review)) = review {
                        if let Some(deadline) = review["at_unix"].as_i64() {
                            let utc: Option<String> = db.query_row(
                                "SELECT strftime('%Y-%m-%d %H:%M:%S UTC',?1,'unixepoch')",
                                [deadline], |r| r.get(0),
                            )?;
                            if let Some(utc) = utc { review["at_utc"] = json!(utc); }
                        }
                        provenance[key] = review;
                    }
                    appraisal_provenance
                        .insert((participation.work, participation.persona), provenance);
                }
                evaluations.insert(reference.into(), evaluation);
            }
        }
    }
    cache.evaluations.retain(|reference, _| evaluations.contains_key(reference));
    let candidates = store::list(&db, "candidate")?
        .into_iter()
        .map(|r| json!({"reference":r.reference.handle(),"body":r.body}))
        .collect();
    let mut assessments = Vec::new();
    let mut active_assessment_keys = BTreeSet::new();
    {
        let mut assessment_heads = db.prepare("SELECT h.id,h.revision,h.digest FROM heads h JOIN versions v
            ON (h.kind,h.id,h.revision)=(v.kind,v.id,v.revision) WHERE h.kind='assessment' ORDER BY v.created DESC,v.rowid DESC")?;
        for row in assessment_heads.query_map([], |r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?)))? {
            let (id,revision,digest) = row?;
            let key = (id.clone(), revision, digest.clone());
            let entry = if let Some(cached) = cache.assessments.get(&key) {
                cached.clone()
            } else {
                let body = read_verified_json(&db, &digest)?;
                let mut cases = Vec::new();
                let mut max_projection: Option<u64> = None;
                for case in body["observations"].as_array().into_iter().flatten() {
                    let arms=case["arms"].as_array().into_iter().flatten().map(|arm|{
                        let outputs=arm["evaluation"]["outputs"].as_object().map(|axes|axes.iter()
                            .map(|(name,axis)|(name.clone(),axis["value"].clone())).collect::<serde_json::Map<_,_>>());
                        json!({"arm":arm["arm"],"response":arm["response"],"state":arm["state"],"error":arm["error"],
                            "outputs":outputs,"option_inclinations":arm["option_inclinations"],"receipt":arm["receipt"]})
                    }).collect::<Vec<_>>();
                    let case_projection = case["replay_projection"]
                        .as_u64()
                        .or_else(|| case["origin"]["replay_projection"].as_u64())
                        .or_else(|| matched_replay_projection(&db, &case["matched_input"]))
                        .or_else(|| {
                            case["arms"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find_map(|arm| matched_replay_projection(&db, &arm["matched_input"]))
                        });
                    if let Some(proj) = case_projection {
                        max_projection = Some(max_projection.map_or(proj, |cur| cur.max(proj)));
                    }
                    cases.push(json!({"origin":case["origin"],"situation":case["probe"]["situation"],"matched_input":case["matched_input"],
                        "replay_projection":case_projection,"image_count":case["image_count"],"arms":arms}));
                }
                let replay_projection = body["replay_projection"]
                    .as_u64()
                    .or_else(|| matched_replay_projection(&db, &body["matched_input"]))
                    .or(max_projection);
                let built = json!({"reference":format!("assessment:{id}@{revision}"),"owner":body["owner"],"kind":body["comparison_kind"],
                    "candidate":body["candidate"],"completed":body["completed"],"interruption":body["interruption"],
                    "replay_projection":replay_projection,"cases":cases});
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
    // Completion can arrive out of dispatch order, including decisions that
    // emit no events. Inspect accepted headers and project each unseen response
    // once; an event or dispatch cursor would lose late/tool-free decisions.
    let mut character_decisions = Vec::new();
    let mut decisions = db.prepare(
        "SELECT id,actor,work,response,snapshot,updated,rowid,strftime('%Y-%m-%d %H:%M:%S UTC',updated,'unixepoch') FROM invocations WHERE state='accepted' ORDER BY updated,rowid",
    )?;
    let rows = decisions.query_map([], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
        row.get::<_, String>(3)?, row.get::<_, String>(4)?, row.get::<_, i64>(5)?,
        row.get::<_, i64>(6)?, row.get::<_, Option<String>>(7)?,
    )))?;
    for row in rows {
        let (invocation, actor, work, response, request, accepted, order, accepted_utc) = row?;
        if known_decisions.contains(&invocation) { continue; }
        let decision = read_verified_json(&db, &response)?;
        let operations: Vec<Value> = decision["operations"].as_array().into_iter().flatten()
            .filter(|op| matches!(op["tool"].as_str(), Some("development.update" | "development.close" | "persona.initialize" | "persona.evaluate" | "persona.paths" | "persona.replay_input" | "persona.patch" | "persona.assess")))
            .map(|op| json!({"id":op["id"],"tool":op["tool"]})).collect();
        let usage = read_head_record(&db, "character_use", &invocation)?;
        // Screen on the cheap, already-loaded receipt. Do not identify a
        // follow-up from this pointer alone or assume it is the next row.
        let pre_action = if usage.as_ref().is_some_and(|r| r.body["contextual"]["provenance"]["method"] == "before_action") {
            match neural::character_paths::pre_action_source(&db, &actor, &work, &invocation) {
                Ok(Some(source)) => json!({"source":source}),
                Ok(None) => Value::Null,
                Err(error) => json!({"error":error.to_string()}),
            }
        } else { Value::Null };
        let has_image_inputs = usage.as_ref().is_some_and(|r| r.body["image_inputs"].as_array().is_some_and(|v| !v.is_empty()));
        let basis = usage.as_ref().map(|r| if r.body["contextual"].is_object() { "contextual" } else { "baseline" });
        let character_use = usage.map(|r|r.reference.handle());
        let deferred_questions = if decision["persona_maintenance"]["kind"] == "defer" {
            neural::development::deferred_revisions(&db,&invocation)?
        } else { Vec::new() };
        let trial: Option<Value> = if decision["persona_maintenance"]["kind"] == "trial" {
            let digest: Option<String> = db.query_row("SELECT digest FROM events WHERE invocation=?1 AND work=?2 AND actor=?3 AND target=actor AND kind='personal_trial_proposed'", rusqlite::params![invocation,work,actor], |r| r.get(0)).optional()?;
            digest.map(|d| store::object(&db,&d)).transpose()?
        } else { None };
        let character_stance = decision
            .get("character_stance")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(Value::Null);
        let entry = json!({"character_use":character_use,"basis":basis,"has_image_inputs":has_image_inputs,"deferred_questions":deferred_questions,"trial":trial,
            "invocation":invocation,"actor":actor,"work":work,"accepted":accepted,"accepted_utc":accepted_utc,"order":order,
            "response":format!("object:{response}"),"request":format!("object:{request}"),
            "judgment":decision["work"],"continuation":decision["continuation"],
            "maintenance":decision["persona_maintenance"],"behavior":decision["behavior"],"next_model":decision["next_model"],
            "next_appraisal":decision["next_context"]["appraisal"],"pre_action":pre_action,
            "operations":operations,"character_stance":character_stance,
        });
        character_decisions.push(entry);
    }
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
    let mut q = db.prepare(
        "SELECT o.id,o.actor,o.work,o.state,o.operation,o.ordinal,i.id,i.updated FROM outbox o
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
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<i64>>(7)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut active_effects = Vec::new();
    for (id, actor, work, state, digest, ordinal, choice, accepted) in effects {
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
        });
        if let Some(target) = extract_effect_target(tool, input) {
            effect["target"] = json!(target);
        }
        if let Some(at) = accepted {
            effect["accepted_at"] = json!(at);
        }
        if tool == "command.local" {
            if let (Some(call), Some(at), Some(program)) = (choice, accepted, input["program"].as_str()) {
                // This is the persona's accepted request. It may be queued behind
                // another effect; the decision time is not the process start time.
                effect["foreground"] = json!({"decision":format!("experience:{call}@1"),"accepted_at":at,
                    "program":program,"directory":input["directory"].as_str().unwrap_or("scratch"),
                    "timeout_seconds":input["timeout_seconds"]});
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
        let mut effect = json!({"id":job["reference"],"actor":job["owner"],"work":job["work"],
            "state":state,"tool":"host.start (background)","operation":job["input"],
            "job":job["reference"],"started":job["started"],"cancellation":job["cancellation"]});
        let target = extract_effect_target("host.start", &job["input"])
            .or_else(|| extract_effect_target("host.start", job));
        if let Some(target) = target {
            effect["target"] = json!(target);
        }
        if let Some(started) = job["started"].as_i64() {
            effect["accepted_at"] = json!(started);
        }
        active_effects.push(effect);
    }
    let directory = store::head(db, "config", "runtime")?
        .and_then(|r| r.body["working_directory"].as_str().map(PathBuf::from))
        .unwrap_or_default();
    tx.commit()?;
    Ok(Snapshot {
        status,
        events,
        cursor,
        assets,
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

fn tool_outcome(db: &Connection, body: &Value) -> neural::Result<Value> {
    let reference = body["result"]
        .as_str()
        .ok_or_else(|| neural::failure("Tool result has no exact reference"))?;
    let digest = reference
        .strip_prefix("object:")
        .ok_or_else(|| neural::failure("Tool result reference is not immutable"))?;
    let stored = read_verified_json(db, digest)?;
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
            let file = read_exact_record(db, handle)?;
            projection["file_reference"] = json!(file.reference.handle());
            projection["file_path"] = file.body["path"].clone();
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
    if matches!(body["tool"].as_str(), Some("command.run" | "command.local")) {
        projection["receipt"]=result["receipt"].clone();
        if let Some(launcher) = result["result"]["host"].get("launcher") {
            projection["local_launcher"] = launcher.clone();
        }
        if result["result"]["host"]["directory_mode"] == "workspace" && result["result"]["files_supplied"].as_object().is_some_and(|m| !m.is_empty()) {
            projection["project_inputs"] = result["result"]["files_supplied"].clone();
        }
        for key in ["installation","program","exit_code","signal","timed_out","cancelled","process_started","error","stdout","stderr","outputs","missing_outputs"] {
            projection[key]=result["result"][key].clone();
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
