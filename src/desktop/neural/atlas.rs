//! Character Atlas is a read-only ensemble view. Adopted models and portrait
//! architecture summaries are loaded in one fast desktop SQLite pass and cached
//! by persona identity digests so preset/slider probes evaluate purely in memory.
use super::*;
use crate::desktop::flow::FlowLedger;
use ai_personas::{
    neural::{
        protocol::Persona,
        revision_uses::atlas::{self as model, Atlas, Values},
    },
    persona_model::{Appraisal, FeatureValue, ModelPackage},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    collections::HashMap,
    path::Path,
    sync::{mpsc::TryRecvError, OnceLock},
};
mod portrait;

fn standard_contract() -> &'static FeatureContract {
    static CONTRACT: OnceLock<FeatureContract> = OnceLock::new();
    CONTRACT.get_or_init(FeatureContract::standard)
}

#[derive(Clone, PartialEq)]
struct Key {
    identities: Vec<String>,
    inputs: Values,
    decision: Option<String>,
}

struct LoadedProfile {
    label: String,
    identity: String,
    origin: String,
    seed: String,
    seed_author: String,
}

impl LoadedProfile {
    fn to_profile(&self) -> model::Profile {
        model::Profile {
            label: self.label.clone(),
            identity: self.identity.clone(),
            origin: self.origin.clone(),
            seed: self.seed.clone(),
            seed_author: self.seed_author.clone(),
        }
    }
}

struct LoadedEpoch {
    epoch: u64,
    kind: String,
    change: String,
    decision: String,
    reason: String,
    package: String,
    numerical: String,
    model: Arc<ModelPackage>,
}

enum LoadedPersonaReading {
    Pending {
        profile: LoadedProfile,
    },
    Available {
        profile: LoadedProfile,
        epochs: Vec<LoadedEpoch>,
    },
    Unavailable {
        reason: String,
    },
}

struct LoadedPersona {
    owner: String,
    reading: LoadedPersonaReading,
}

struct LoadedAtlasModels {
    identities: Vec<String>,
    contract_digest: String,
    people: Vec<LoadedPersona>,
    arch_by_package: BTreeMap<String, portrait::ArchSummary>,
}

struct LoadReply {
    models: Option<LoadedAtlasModels>,
    extra_arch: BTreeMap<String, portrait::ArchSummary>,
    resolved_inputs: Values,
    auto_label: Option<&'static str>,
    result: Result<Atlas, String>,
}

fn open_atlas_db(root: &Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(
        root.join("neural.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16384; BEGIN DEFERRED;",
    )
    .map_err(|e| e.to_string())?;
    let format: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key='format'",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if format != "neural-runtime-v2" {
        return Err("Unsupported workspace format".into());
    }
    Ok(db)
}

fn decode_verified_bytes(digest: &str, bytes: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let bytes = bytes.ok_or_else(|| format!("Missing retained object: object:{digest}"))?;
    if ai_personas::store::sha256_bytes(&bytes) != digest {
        return Err("retained object digest mismatch".into());
    }
    Ok(bytes)
}

fn read_verified_object_bytes(db: &Connection, digest: &str) -> Result<Vec<u8>, String> {
    let mut stmt = db
        .prepare_cached("SELECT bytes FROM objects WHERE digest=?1")
        .map_err(|e| e.to_string())?;
    let bytes: Option<Vec<u8>> = stmt
        .query_row([digest], |r| r.get::<_, Vec<u8>>(0))
        .optional()
        .map_err(|e| e.to_string())?;
    decode_verified_bytes(digest, bytes)
}

fn load_or_get_package(
    db: &Connection,
    digest: &str,
    owner: &str,
    contract: &FeatureContract,
    packages: &mut HashMap<String, (Arc<ModelPackage>, String)>,
    arch_by_package: &mut BTreeMap<String, portrait::ArchSummary>,
) -> Result<(Arc<ModelPackage>, String), String> {
    if let Some((pkg, numerical)) = packages.get(digest) {
        if pkg.persona != owner {
            return Err("Choose a canonical character package owned by this persona".into());
        }
        return Ok((Arc::clone(pkg), numerical.clone()));
    }
    let bytes = read_verified_object_bytes(db, digest)?;
    let pkg: ModelPackage = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if pkg.persona != owner || pkg.digest()? != digest {
        return Err("Choose a canonical character package owned by this persona".into());
    }
    let numerical = pkg.numerical_digest(contract)?;
    let arch = portrait::ArchSummary::from_package(&pkg, contract);
    let pkg = Arc::new(pkg);
    packages.insert(digest.to_owned(), (Arc::clone(&pkg), numerical.clone()));
    arch_by_package.insert(format!("object:{digest}"), arch);
    Ok((pkg, numerical))
}

fn collect_missing_arch(
    db: &Connection,
    report: &Atlas,
    contract: &FeatureContract,
    cached_arch: Option<&BTreeMap<String, portrait::ArchSummary>>,
    known_arch_packages: &BTreeSet<String>,
) -> BTreeMap<String, portrait::ArchSummary> {
    let mut extra = BTreeMap::new();
    for entry in &report.people {
        let model::Reading::Available { epochs, .. } = &entry.reading else {
            continue;
        };
        for ep in epochs {
            if cached_arch.is_some_and(|m| m.contains_key(&ep.package))
                || known_arch_packages.contains(&ep.package)
                || extra.contains_key(&ep.package)
            {
                continue;
            }
            let Some(digest) = ep.package.strip_prefix("object:") else {
                continue;
            };
            let Ok(bytes) = read_verified_object_bytes(db, digest) else {
                continue;
            };
            let Ok(pkg) = serde_json::from_slice::<ModelPackage>(&bytes) else {
                continue;
            };
            if pkg.persona == entry.owner && pkg.digest().ok().as_deref() == Some(digest) {
                extra.insert(
                    ep.package.clone(),
                    portrait::ArchSummary::from_package(&pkg, contract),
                );
            }
        }
    }
    extra
}

struct PersonaHeadRow {
    id: String,
    head_rev: i64,
    head_digest: String,
    head_bytes: Option<Vec<u8>>,
    version_head_digest: Option<String>,
    origin_digest: Option<String>,
    origin_bytes: Option<Vec<u8>>,
}

struct ModelChangeRow {
    seq: i64,
    digest: String,
    invocation: Option<String>,
}

impl LoadedAtlasModels {
    fn load(
        db: &Connection,
        identities: Vec<String>,
        contract: &FeatureContract,
    ) -> Result<Self, String> {
        let contract_digest = contract.digest()?;

        // 1. Fetch all persona heads + origin revision 1 in a single pass.
        let persona_rows: Vec<PersonaHeadRow> = {
            let mut stmt = db
                .prepare(
                    "SELECT
                        h.id,
                        h.revision,
                        h.digest,
                        ho.bytes,
                        v_head.digest,
                        v_orig.digest,
                        oo.bytes
                     FROM heads h
                     LEFT JOIN objects ho ON ho.digest = h.digest
                     LEFT JOIN versions v_head
                        ON v_head.kind = 'persona' AND v_head.id = h.id AND v_head.revision = h.revision
                     LEFT JOIN versions v_orig
                        ON v_orig.kind = 'persona' AND v_orig.id = h.id AND v_orig.revision = 1
                     LEFT JOIN objects oo ON oo.digest = v_orig.digest
                     WHERE h.kind = 'persona'
                     ORDER BY h.id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(PersonaHeadRow {
                        id: r.get(0)?,
                        head_rev: r.get(1)?,
                        head_digest: r.get(2)?,
                        head_bytes: r.get(3)?,
                        version_head_digest: r.get(4)?,
                        origin_digest: r.get(5)?,
                        origin_bytes: r.get(6)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?
        };

        // 2. Fetch all model_changed events across ALL personas in ONE events scan.
        let mut changes_by_actor: BTreeMap<String, Vec<ModelChangeRow>> = BTreeMap::new();
        {
            let mut stmt = db
                .prepare(
                    "SELECT seq, actor, digest, invocation FROM events WHERE kind='model_changed' ORDER BY actor, seq ASC",
                )
                .map_err(|e| e.to_string())?;
            let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
            while let Some(r) = rows.next().map_err(|e| e.to_string())? {
                let seq: i64 = r.get(0).map_err(|e| e.to_string())?;
                let actor: String = r.get(1).map_err(|e| e.to_string())?;
                let digest: String = r.get(2).map_err(|e| e.to_string())?;
                let invocation: Option<String> = r.get(3).map_err(|e| e.to_string())?;
                changes_by_actor.entry(actor).or_default().push(ModelChangeRow {
                    seq,
                    digest,
                    invocation,
                });
            }
        }

        // 3. Verify each persona's profile & epoch history, reading each distinct
        //    ModelPackage ONCE and precomputing numerical_digest + ArchSummary ONCE.
        let mut packages: HashMap<String, (Arc<ModelPackage>, String)> = HashMap::new();
        let mut arch_by_package: BTreeMap<String, portrait::ArchSummary> = BTreeMap::new();
        let mut people = Vec::with_capacity(persona_rows.len());

        for row in persona_rows {
            let owner = row.id.clone();
            let reading = Self::build_persona_reading(
                db,
                row,
                changes_by_actor.get(&owner).map(Vec::as_slice).unwrap_or(&[]),
                contract,
                &mut packages,
                &mut arch_by_package,
            )
            .unwrap_or_else(|reason| LoadedPersonaReading::Unavailable { reason });
            people.push(LoadedPersona { owner, reading });
        }

        Ok(Self {
            identities,
            contract_digest,
            people,
            arch_by_package,
        })
    }

    fn build_persona_reading(
        db: &Connection,
        row: PersonaHeadRow,
        changes: &[ModelChangeRow],
        contract: &FeatureContract,
        packages: &mut HashMap<String, (Arc<ModelPackage>, String)>,
        arch_by_package: &mut BTreeMap<String, portrait::ArchSummary>,
    ) -> Result<LoadedPersonaReading, String> {
        let head_bytes = decode_verified_bytes(&row.head_digest, row.head_bytes)?;
        let now: Persona = serde_json::from_slice(&head_bytes).map_err(|e| e.to_string())?;
        let orig_digest = row.origin_digest.ok_or_else(|| {
            format!(
                "No retained version matches exact reference persona:{}@1",
                row.id
            )
        })?;
        let orig_bytes = decode_verified_bytes(&orig_digest, row.origin_bytes)?;
        let seed: Persona = serde_json::from_slice(&orig_bytes).map_err(|e| e.to_string())?;

        if row.version_head_digest.as_deref() != Some(row.head_digest.as_str())
            || now.id != row.id
            || seed.id != row.id
            || seed.epoch != 0
            || seed.model.is_some()
            || seed.seed != now.seed
            || seed.seed_author != now.seed_author
        {
            return Err("Identity or starting profile differs from its retained record".into());
        }

        let profile = LoadedProfile {
            label: now.label,
            identity: format!("persona:{}@{}", row.id, row.head_rev),
            origin: format!("persona:{}@1", row.id),
            seed: seed.seed,
            seed_author: seed.seed_author,
        };

        let mut epochs = Vec::with_capacity(changes.len());
        let mut previous: Option<String> = None;
        for change in changes {
            let call = change
                .invocation
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Model switch lacks invocation".to_owned())?;
            let event_bytes = read_verified_object_bytes(db, &change.digest)?;
            let event: Value = serde_json::from_slice(&event_bytes).map_err(|e| e.to_string())?;

            let epoch = epochs.len() as u64 + 1;
            if event["epoch"].as_u64() != Some(epoch) {
                return Err("Model switches do not form one continuous adoption history".into());
            }
            if let Some(prev_val) = event.get("previous_package") {
                let matches = match previous.as_deref() {
                    Some(prev) => prev_val.as_str() == Some(prev),
                    None => prev_val.is_null(),
                };
                if !matches {
                    return Err("Model switches do not form one continuous adoption history".into());
                }
            }
            let model_digest = event["model"]
                .as_str()
                .ok_or_else(|| "Missing activated character".to_owned())?;
            let choice = &event["choice"];
            let kind = match choice["kind"].as_str() {
                Some("activate") => {
                    let expected_matches = match (choice.get("expected_model"), previous.as_deref()) {
                        (Some(v), Some(p)) => v.as_str() == Some(p),
                        (Some(v), None) => v.is_null(),
                        (None, None) => true,
                        (None, Some(_)) => false,
                    };
                    if !expected_matches {
                        return Err(
                            "Model switches do not form one continuous adoption history".into(),
                        );
                    }
                    if previous.is_none() {
                        "initial_activation"
                    } else {
                        "activation"
                    }
                }
                Some("rollback") => {
                    if previous.is_none()
                        || choice["expected_model"].as_str() != previous.as_deref()
                        || choice["model"].as_str() != Some(model_digest)
                    {
                        return Err(
                            "Model switches do not form one continuous adoption history".into(),
                        );
                    }
                    "rollback"
                }
                _ => {
                    return Err(
                        "The accepted model choice does not establish this transition".into(),
                    );
                }
            };
            let reason = choice["reason"]
                .as_str()
                .ok_or_else(|| "Model switch lacks reason".to_owned())?
                .to_owned();

            let (pkg, numerical) = load_or_get_package(
                db,
                model_digest,
                &row.id,
                contract,
                packages,
                arch_by_package,
            )?;
            if let Some(recorded_num) = event.get("numerical").and_then(Value::as_str) {
                if recorded_num != numerical.as_str() {
                    return Err(
                        "Model change numerical fingerprints differ from the retained packages"
                            .into(),
                    );
                }
            }

            epochs.push(LoadedEpoch {
                epoch,
                kind: kind.to_owned(),
                change: format!("experience:event-{}@1", change.seq),
                decision: format!("experience:{call}@1"),
                reason,
                package: format!("object:{model_digest}"),
                numerical,
                model: pkg,
            });
            previous = Some(model_digest.to_owned());
        }

        if now.model != previous || now.epoch != epochs.len() as u64 {
            return Err("Active identity differs from its recorded model switches".into());
        }

        Ok(if epochs.is_empty() {
            LoadedPersonaReading::Pending { profile }
        } else {
            LoadedPersonaReading::Available { profile, epochs }
        })
    }

    fn evaluate(&self, inputs: &Values) -> Result<Atlas, String> {
        let contract = standard_contract();
        let appraisal = Appraisal {
            features: inputs
                .iter()
                .map(|(axis, value)| {
                    (
                        axis.clone(),
                        FeatureValue {
                            value: Some(*value),
                            interpretation: "Operator comparison input".into(),
                            evidence: vec![],
                        },
                    )
                })
                .collect(),
            reconsideration: None,
        };
        appraisal.validate(contract)?;

        let mut people = Vec::with_capacity(self.people.len());
        let mut eval_cache: HashMap<&str, Values> = HashMap::new();
        for person in &self.people {
            let reading = match &person.reading {
                LoadedPersonaReading::Pending { profile } => model::Reading::Pending {
                    profile: profile.to_profile(),
                },
                LoadedPersonaReading::Unavailable { reason } => model::Reading::Unavailable {
                    reason: reason.clone(),
                },
                LoadedPersonaReading::Available { profile, epochs } => {
                    let mut out_epochs = Vec::with_capacity(epochs.len());
                    let mut failure_reason = None;
                    for ep in epochs {
                        let inclinations =
                            if let Some(cached) = eval_cache.get(ep.package.as_str()) {
                                cached.clone()
                            } else {
                                match ep.model.evaluate(contract, &appraisal) {
                                    Ok(eval) => {
                                        let vals = eval.inclinations();
                                        eval_cache.insert(ep.package.as_str(), vals.clone());
                                        vals
                                    }
                                    Err(err) => {
                                        failure_reason = Some(err);
                                        break;
                                    }
                                }
                            };
                        out_epochs.push(model::Epoch {
                            epoch: ep.epoch,
                            kind: ep.kind.clone(),
                            change: ep.change.clone(),
                            decision: ep.decision.clone(),
                            reason: ep.reason.clone(),
                            package: ep.package.clone(),
                            numerical: ep.numerical.clone(),
                            inclinations,
                        });
                    }
                    match failure_reason {
                        Some(reason) => model::Reading::Unavailable { reason },
                        None => model::Reading::Available {
                            profile: profile.to_profile(),
                            epochs: out_epochs,
                        },
                    }
                }
            };
            people.push(model::Entry {
                owner: person.owner.clone(),
                reading,
            });
        }

        Ok(Atlas {
            inputs: inputs.clone(),
            contract: self.contract_digest.clone(),
            source: None,
            people,
            scope: "Local forward arithmetic on one shared input, not an observed decision, quality score or evidence of beneficial maturation.",
        })
    }

    fn evaluate_for_inputs(
        &self,
        inputs: &Values,
        should_auto_probe: bool,
    ) -> (Values, Option<&'static str>, Result<Atlas, String>) {
        match self.evaluate(inputs) {
            Err(error) => (inputs.clone(), None, Err(error)),
            Ok(base_report) => {
                let mut chosen: Option<(Values, &'static str, Atlas, usize, f64)> = None;
                if should_auto_probe {
                    let (has_evolved, base_rev, base_delta) =
                        atlas_evolution_signal(&base_report);
                    if has_evolved && base_rev == 0 && base_delta < 1e-4_f64 {
                        for preset in SCENARIO_PRESETS.iter().skip(1) {
                            let pv = preset_values(preset.inputs);
                            if let Ok(probe_report) = self.evaluate(&pv) {
                                let (_, rev, max_d) = atlas_evolution_signal(&probe_report);
                                if max_d >= 1e-4_f64 {
                                    let better = match &chosen {
                                        None => true,
                                        Some((_, _, _, best_rev, best_d)) => {
                                            rev > *best_rev
                                                || (rev == *best_rev
                                                    && max_d > *best_d + 1e-4_f64)
                                        }
                                    };
                                    if better {
                                        chosen = Some((
                                            pv,
                                            preset.label,
                                            probe_report,
                                            rev,
                                            max_d,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some((best_inputs, best_label, best_report, _, _)) = chosen {
                    (best_inputs, Some(best_label), Ok(best_report))
                } else {
                    (inputs.clone(), None, Ok(base_report))
                }
            }
        }
    }
}

#[derive(Clone)]
struct PairTension {
    a: usize,
    b: usize,
    mean_l1: Option<f64>,
    common_axes: usize,
    total_axes: usize,
    opposing_count: usize,
    top_axes: Vec<(usize, String, f64, f64, f64)>,
}

struct CachedPairMatrix {
    report_generation: u64,
    member_sig: Vec<(String, u64)>,
    pairs: Vec<PairTension>,
}

#[derive(Default)]
pub(super) struct Panel {
    loaded: Option<Key>,
    result: Option<Result<Atlas, String>>,
    report_generation: u64,
    models_cache: Option<LoadedAtlasModels>,
    extra_arch: BTreeMap<String, portrait::ArchSummary>,
    pending: Option<(Key, bool, mpsc::Receiver<LoadReply>)>,
    inputs: Values,
    draft: Values,
    decision: Option<String>,
    editing: bool,
    input_axis: usize,
    focus: usize,
    hidden: BTreeSet<String>,
    people_filter: String,
    // Absence follows the active epoch, including after a live switch.
    epochs: BTreeMap<String, u64>,
    // Once the operator picks a preset, edits inputs, or opens a recorded decision,
    // never override their situation automatically.
    user_selected_situation: bool,
    auto_probed_identities: Option<Vec<String>>,
    auto_preset_label: Option<&'static str>,
    // Optional clickable pair spotlight from the Ensemble Temperament Tension Matrix.
    spotlight_pair: Option<(String, String)>,
    // Transient hover cross-highlight from the Tension Matrix (never locks spotlight).
    hovered_matrix_pair: Option<(String, String)>,
    // Memoized pairwise L1 divergence matrix keyed by report generation + visible epochs.
    pair_matrix_cache: Option<CachedPairMatrix>,
}

enum Action {
    Profile(String),
    Generation(String, String),
    Inspect(String),
}

impl App {
    pub(super) fn character_atlas(&mut self, ui: &mut Ui) {
        let people = self.snapshot.status["personas"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let action = egui::ScrollArea::vertical()
            .id_salt("character-atlas")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.atlas
                    .show(ui, &self.root, people, &self.home_index, &self.flow_ledger)
            })
            .inner;
        match action {
            Some(Action::Profile(id)) => self.show_person(&id),
            Some(Action::Generation(owner, change)) => {
                self.open_generation(ui.ctx(), owner, change, None)
            }
            Some(Action::Inspect(reference)) => self.open_resource(ui.ctx(), reference),
            None => {}
        }
    }
}

impl Panel {
    pub(super) fn use_decision(&mut self, decision: String, owner: String, epoch: u64) {
        self.hidden.remove(&owner);
        self.epochs.insert(owner, epoch);
        self.decision = Some(decision);
        self.inputs.clear();
        self.draft.clear();
        self.editing = false;
        self.user_selected_situation = true;
        self.auto_preset_label = None;
    }

    fn poll_pending(&mut self, identities: &[String]) {
        let Some((loading, did_auto_probe, rx)) = &self.pending else {
            return;
        };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Disconnected) => LoadReply {
                models: None,
                extra_arch: BTreeMap::new(),
                resolved_inputs: loading.inputs.clone(),
                auto_label: None,
                result: Err("The character history reader stopped.".into()),
            },
            Err(TryRecvError::Empty) => return,
        };
        let loading = loading.clone();
        let did_auto_probe = *did_auto_probe;
        self.pending = None;

        if loading.identities == identities {
            if let Some(mut models) = reply.models {
                models.arch_by_package.extend(reply.extra_arch);
                self.models_cache = Some(models);
                self.extra_arch.clear();
            } else if !reply.extra_arch.is_empty() {
                if let Some(models) = self
                    .models_cache
                    .as_mut()
                    .filter(|m| m.identities == identities)
                {
                    models.arch_by_package.extend(reply.extra_arch);
                } else {
                    self.extra_arch = reply.extra_arch;
                }
            }
        }

        let same_request = loading.identities == identities
            && loading.decision == self.decision
            && loading.inputs == self.inputs;
        if same_request {
            if did_auto_probe {
                self.auto_probed_identities = Some(loading.identities.clone());
            }
            if reply.auto_label.is_some() && self.user_selected_situation {
                return;
            }
            if let Some(label) = reply.auto_label {
                self.inputs = reply.resolved_inputs.clone();
                self.draft = reply.resolved_inputs.clone();
                self.auto_preset_label = Some(label);
            }
            self.loaded = Some(Key {
                identities: loading.identities,
                inputs: reply.resolved_inputs,
                decision: loading.decision,
            });
            self.result = Some(reply.result);
            self.report_generation = self.report_generation.wrapping_add(1);
        } else if loading.identities == identities && self.decision.is_none() {
            // Re-evaluate immediately in memory if the operator switched presets while
            // the initial single-pass model load was in flight.
            if let Some(models) = self
                .models_cache
                .as_ref()
                .filter(|m| m.identities == identities)
            {
                let should_auto_probe = self.inputs.is_empty()
                    && !self.user_selected_situation
                    && self.auto_probed_identities.as_deref() != Some(identities);
                let (resolved_inputs, auto_label, result) =
                    models.evaluate_for_inputs(&self.inputs, should_auto_probe);
                if should_auto_probe {
                    self.auto_probed_identities = Some(identities.to_vec());
                }
                if let Some(label) = auto_label {
                    self.inputs = resolved_inputs.clone();
                    self.draft = resolved_inputs.clone();
                    self.auto_preset_label = Some(label);
                }
                self.loaded = Some(Key {
                    identities: identities.to_vec(),
                    inputs: resolved_inputs,
                    decision: None,
                });
                self.result = Some(result);
                self.report_generation = self.report_generation.wrapping_add(1);
            }
        }
    }

    fn ensure_loaded(&mut self, ctx: &egui::Context, root: &Path, key: Key) {
        if self.loaded.as_ref() == Some(&key) {
            return;
        }
        if key.decision.is_none() {
            if let Some(models) = self
                .models_cache
                .as_ref()
                .filter(|m| m.identities == key.identities)
            {
                self.pending = None;
                let should_auto_probe = key.inputs.is_empty()
                    && !self.user_selected_situation
                    && self.auto_probed_identities.as_ref() != Some(&key.identities);
                let (resolved_inputs, auto_label, result) =
                    models.evaluate_for_inputs(&key.inputs, should_auto_probe);
                if should_auto_probe {
                    self.auto_probed_identities = Some(key.identities.clone());
                }
                if let Some(label) = auto_label {
                    self.inputs = resolved_inputs.clone();
                    self.draft = resolved_inputs.clone();
                    self.auto_preset_label = Some(label);
                    ctx.request_repaint();
                }
                self.loaded = Some(Key {
                    identities: key.identities,
                    inputs: resolved_inputs,
                    decision: None,
                });
                self.result = Some(result);
                self.report_generation = self.report_generation.wrapping_add(1);
                return;
            }
            if self
                .pending
                .as_ref()
                .is_some_and(|(k, _, _)| k.decision.is_none() && k.identities == key.identities)
            {
                return;
            }
        }
        if self.pending.as_ref().is_some_and(|(k, _, _)| k == &key) {
            return;
        }
        self.result = None;
        self.report_generation = self.report_generation.wrapping_add(1);
        self.loaded = None;
        let should_auto_probe = key.decision.is_none()
            && key.inputs.is_empty()
            && !self.user_selected_situation
            && self.auto_probed_identities.as_ref() != Some(&key.identities);
        let need_models_cache = self
            .models_cache
            .as_ref()
            .is_none_or(|m| m.identities != key.identities);
        let known_arch_packages: BTreeSet<String> = if need_models_cache {
            BTreeSet::new()
        } else {
            self.models_cache
                .as_ref()
                .map(|m| m.arch_by_package.keys().cloned().collect())
                .unwrap_or_default()
        };
        let (tx, rx) = mpsc::channel();
        let (root, ctx, inputs) = (root.to_owned(), ctx.clone(), key.inputs.clone());
        let decision = key.decision.clone();
        let identities = key.identities.clone();
        self.pending = Some((key, should_auto_probe, rx));
        std::thread::spawn(move || {
            let contract = standard_contract();
            let reply = match open_atlas_db(&root) {
                Err(error) => LoadReply {
                    models: None,
                    extra_arch: BTreeMap::new(),
                    resolved_inputs: inputs,
                    auto_label: None,
                    result: Err(error),
                },
                Ok(db) => match decision {
                    Some(reference) => {
                        let cached_models = if need_models_cache {
                            LoadedAtlasModels::load(&db, identities, contract).ok()
                        } else {
                            None
                        };
                        let result = model::from_decision(&db, &[], &reference)
                            .map_err(|e| e.to_string());
                        let extra_arch = match &result {
                            Ok(report) => collect_missing_arch(
                                &db,
                                report,
                                contract,
                                cached_models.as_ref().map(|m| &m.arch_by_package),
                                &known_arch_packages,
                            ),
                            Err(_) => BTreeMap::new(),
                        };
                        LoadReply {
                            models: cached_models,
                            extra_arch,
                            resolved_inputs: inputs,
                            auto_label: None,
                            result,
                        }
                    }
                    None => match LoadedAtlasModels::load(&db, identities, contract) {
                        Err(error) => LoadReply {
                            models: None,
                            extra_arch: BTreeMap::new(),
                            resolved_inputs: inputs,
                            auto_label: None,
                            result: Err(error),
                        },
                        Ok(models) => {
                            let (resolved_inputs, auto_label, result) =
                                models.evaluate_for_inputs(&inputs, should_auto_probe);
                            LoadReply {
                                models: Some(models),
                                extra_arch: BTreeMap::new(),
                                resolved_inputs,
                                auto_label,
                                result,
                            }
                        }
                    },
                },
            };
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        people: &[Value],
        works: &home_index::Index,
        flow: &FlowLedger,
    ) -> Option<Action> {
        let mut action = None;
        let contract = standard_contract();
        let p = theme::palette(ui);
        let identities: Vec<String> = people
            .iter()
            .map(|person| s(&person["reference"], "digest").to_owned())
            .collect();
        self.poll_pending(&identities);

        let (persona_total, evolved_total) = match self.result.as_ref() {
            Some(Ok(report)) => {
                let total = report.people.len();
                let ev = report
                    .people
                    .iter()
                    .filter(|entry| {
                        matches!(
                            &entry.reading,
                            model::Reading::Available { epochs, .. }
                                if epochs.len() > 1 && epochs.last().is_some_and(|e| e.epoch > 1)
                        )
                    })
                    .count();
                (total, ev)
            }
            _ => {
                let total = people.len();
                let ev = people
                    .iter()
                    .filter(|pr| pr["body"]["epoch"].as_u64().is_some_and(|ep| ep > 1))
                    .count();
                (total, ev)
            }
        };

        let focus = self.focus.min(contract.outputs.len().saturating_sub(1));
        self.focus = focus;
        let hidden_count = people
            .iter()
            .filter(|person| self.hidden.contains(s(&person["body"], "id")))
            .count();
        let picker_label = if hidden_count > 0 {
            format!(
                "People ({}/{})…",
                people.len().saturating_sub(hidden_count),
                people.len()
            )
        } else {
            "Choose people…".to_owned()
        };

        // Row 1: Compact Blender-grade Observatory Masthead (<= 34px)
        let draw_ensemble_pill = |ui: &mut Ui| {
            let gold_ink = p.ink(p.amber);
            let hover = if persona_total == 0 {
                "No personas adopted in this workspace yet.".to_owned()
            } else {
                format!(
                    "{} in this workspace · {} adopted an Epoch 2+ model",
                    counted(persona_total as u64, "persona", "personas"),
                    counted(evolved_total as u64, "persona has", "personas have")
                )
            };
            egui::Frame::new()
                .fill(p.header)
                .stroke(Stroke::new(1.0_f32, p.border.gamma_multiply(0.70_f32)))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if persona_total > 0 && evolved_total > 0 {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{} evolved",
                                        number(evolved_total as u64)
                                    ))
                                    .monospace()
                                    .size(11.0_f32)
                                    .strong()
                                    .color(gold_ink),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new("·")
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(counted(
                                    persona_total as u64,
                                    "persona",
                                    "personas",
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                    });
                })
                .response
                .on_hover_text(hover);
        };
        let draw_people_menu = |ui: &mut Ui, panel: &mut Self| {
            egui::containers::menu::MenuButton::new(picker_label.as_str())
                .config(
                    egui::containers::menu::MenuConfig::new()
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                )
                .ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut panel.people_filter)
                            .hint_text("Find name or ID")
                            .desired_width(180.0_f32),
                    );
                    ui.horizontal(|ui| {
                        if ui.small_button("Show everyone").clicked() {
                            panel.hidden.clear();
                        }
                        if ui.small_button("Clear selection").clicked() {
                            panel.hidden.extend(
                                people.iter().map(|pr| s(&pr["body"], "id").to_owned()),
                            );
                        }
                    });
                    let find = panel.people_filter.to_lowercase();
                    egui::ScrollArea::vertical()
                        .id_salt("atlas-choose-people")
                        .max_height(240.0_f32)
                        .show(ui, |ui| {
                            for person in people {
                                let b = &person["body"];
                                let id = s(b, "id");
                                let name = s(b, "label");
                                let label = if name.trim().is_empty() { id } else { name };
                                if !find.is_empty()
                                    && !id.to_lowercase().contains(&find)
                                    && !label.to_lowercase().contains(&find)
                                {
                                    continue;
                                }
                                ui.push_id(id, |ui| {
                                    let mut shown = !panel.hidden.contains(id);
                                    if ui
                                        .checkbox(&mut shown, label)
                                        .on_hover_text(id)
                                        .changed()
                                    {
                                        if shown {
                                            panel.hidden.remove(id);
                                        } else {
                                            panel.hidden.insert(id.into());
                                        }
                                    }
                                });
                            }
                        });
                });
        };
        let draw_spotlight_combo = |ui: &mut Ui, panel: &mut Self| {
            let focus_meaning = contract
                .outputs
                .get(panel.focus)
                .map(|a| a.meaning.as_str())
                .unwrap_or("");
            let focus_name = contract
                .outputs
                .get(panel.focus)
                .map(|a| title(&a.id))
                .unwrap_or_default();
            egui::ComboBox::from_id_salt("output-axis")
                .width(118.0_f32)
                .selected_text(focus_name)
                .show_ui(ui, |ui| {
                    for (index, axis) in contract.outputs.iter().enumerate() {
                        ui.selectable_value(&mut panel.focus, index, title(&axis.id))
                            .on_hover_text(&axis.meaning);
                    }
                })
                .response
                .on_hover_text(focus_meaning);
        };
        let draw_spotlight_label = |ui: &mut Ui, panel: &Self| {
            let focus_meaning = contract
                .outputs
                .get(panel.focus)
                .map(|a| a.meaning.as_str())
                .unwrap_or("");
            ui.label(RichText::new("Spotlight").small().color(p.muted))
                .on_hover_text(focus_meaning);
        };

        let avail_top = ui.available_width();
        if avail_top >= 820.0_f32 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                ui.spacing_mut().interact_size.y = 22.0_f32;
                ui.label(design::display("Character Atlas", 24.0_f32).color(p.text));
                if avail_top >= 960.0_f32 {
                    eyebrow(ui, "Observatory");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.spacing_mut().interact_size.y = 22.0_f32;
                    draw_people_menu(ui, self);
                    draw_spotlight_combo(ui, self);
                    draw_spotlight_label(ui, self);
                    draw_ensemble_pill(ui);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0_f32;
                ui.label(design::display("Character Atlas", 24.0_f32).color(p.text));
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.spacing_mut().interact_size.y = 22.0_f32;
                draw_ensemble_pill(ui);
                draw_spotlight_label(ui, self);
                draw_spotlight_combo(ui, self);
                draw_people_menu(ui, self);
            });
        }

        // Row 2: Compact Dual-Purpose Situation Synth Bar (<= 34px)
        ui.add_space(3.0_f32);
        self.controls(ui, contract);

        let key = Key {
            identities: identities.clone(),
            inputs: self.inputs.clone(),
            decision: self.decision.clone(),
        };
        self.ensure_loaded(ui.ctx(), root, key);
        let active_key = Key {
            identities,
            inputs: self.inputs.clone(),
            decision: self.decision.clone(),
        };
        ui.add_space(4.0_f32);
        // Never show the old chart under the label of a new situation.
        if self.loaded.as_ref() != Some(&active_key) {
            design::state_card(
                ui,
                design::StateKind::Loading,
                "Checking adopted models…",
                "Evaluating adopted character models for the active situation.",
                |_| {},
            );
            return action;
        }
        let report = match self.result.as_ref()? {
            Err(error) => {
                design::state_card(
                    ui,
                    design::StateKind::Error,
                    "Unable to inspect Character Atlas",
                    error,
                    |ui| {
                        if ui
                            .button("Retry")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.loaded = None;
                            self.models_cache = None;
                            self.extra_arch.clear();
                        }
                    },
                );
                return action;
            }
            Ok(data) => data,
        };
        if let Some(source) = &report.source {
            let owner_label = people
                .iter()
                .find(|p| s(&p["body"], "id") == source.owner.as_str())
                .map(|p| s(&p["body"], "label").trim())
                .filter(|label| !label.is_empty())
                .unwrap_or(source.owner.as_str());
            ui.horizontal_wrapped(|ui| {
                eyebrow(ui, "Received input");
                ui.strong(format!(
                    "{owner_label} · epoch {} · {}",
                    source.epoch,
                    title(&source.basis)
                ));
                if ui
                    .link("Recorded choice")
                    .on_hover_text(&source.decision)
                    .clicked()
                {
                    action = Some(Action::Inspect(source.decision.clone()));
                }
                if ui
                    .link("Provider receipt")
                    .on_hover_text(&source.provider_receipt)
                    .clicked()
                {
                    action = Some(Action::Inspect(source.provider_receipt.clone()));
                }
            });
            if let Some(work) = works.activity(&source.work) {
                ui.small(excerpt(&work.title, 120))
                    .on_hover_text(&work.title);
            }
            let inputs = if report.inputs.is_empty() {
                "All inputs unknown".into()
            } else {
                report
                    .inputs
                    .iter()
                    .map(|(id, v)| format!("{} {v:+.2}", title(id)))
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            };
            ui.label(inputs);
            ui.small("Only the source persona at the named epoch received this input in that decision. Other portraits are local comparisons.");
            ui.add_space(6.0_f32);
        }
        let visible: Vec<_> = report
            .people
            .iter()
            .filter(|e| !self.hidden.contains(&e.owner))
            .collect();
        if visible.is_empty() {
            let (empty_title, empty_detail) = if report.people.is_empty() {
                (
                    "No personas yet",
                    "Open the command palette (⌘K → New persona…) to add a starting profile.",
                )
            } else {
                (
                    "No portraits selected",
                    "Every adopted persona is currently hidden from this Atlas view.",
                )
            };
            design::state_card(ui, design::StateKind::Empty, empty_title, empty_detail, |ui| {
                if !report.people.is_empty()
                    && ui
                        .button("Show everyone")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.hidden.clear();
                }
            });
            return action;
        }
        // Ensemble Constellation Observatory + Bipolar Divergence Tension Gauges
        let constellation: Vec<ConstellationSeries<'_>> = visible
            .iter()
            .filter_map(|entry| {
                let model::Reading::Available { profile, epochs } = &entry.reading else {
                    return None;
                };
                let first = epochs.first()?;
                let chosen = self
                    .epochs
                    .get(&entry.owner)
                    .copied()
                    .and_then(|n| epochs.iter().find(|e| e.epoch == n))
                    .or_else(|| epochs.last())?;
                let evolved = epochs.len() > 1 && chosen.epoch > first.epoch;
                let has_e1_ghost = evolved
                    && first.package != chosen.package
                    && !first.inclinations.is_empty();
                let e1_ghost = has_e1_ghost.then_some(&first.inclinations);
                let mut shifts: Vec<ConstellationShift> = if has_e1_ghost {
                    contract
                        .outputs
                        .iter()
                        .enumerate()
                        .filter_map(|(axis_idx, axis)| {
                            let v1 = first.inclinations.get(&axis.id).copied()?;
                            let vn = chosen.inclinations.get(&axis.id).copied()?;
                            let delta = vn - v1;
                            (v1.is_finite()
                                && vn.is_finite()
                                && delta.is_finite()
                                && delta.abs() >= 1e-4_f64)
                                .then_some(ConstellationShift {
                                    axis_idx,
                                    v1,
                                    vn,
                                    reversed: v1 * vn < 0.0_f64,
                                })
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                shifts.sort_by(|a, b| {
                    b.reversed
                        .cmp(&a.reversed)
                        .then_with(|| (b.vn - b.v1).abs().total_cmp(&(a.vn - a.v1).abs()))
                });
                Some(ConstellationSeries {
                    owner: entry.owner.as_str(),
                    name: profile.label.as_str(),
                    hue: persona_color(&entry.owner),
                    epoch: chosen.epoch,
                    first_epoch: first.epoch,
                    evolved,
                    values: &chosen.inclinations,
                    e1_ghost,
                    shifts,
                })
            })
            .collect();
        let pair_valid = self.spotlight_pair.as_ref().is_none_or(|(a, b)| {
            a != b
                && constellation.iter().any(|s| s.owner == a.as_str())
                && constellation.iter().any(|s| s.owner == b.as_str())
        });
        if !pair_valid {
            self.spotlight_pair = None;
        }
        let hover_pair_valid = self.hovered_matrix_pair.as_ref().is_none_or(|(a, b)| {
            a != b
                && constellation.iter().any(|s| s.owner == a.as_str())
                && constellation.iter().any(|s| s.owner == b.as_str())
        });
        if !hover_pair_valid {
            self.hovered_matrix_pair = None;
        }
        if constellation.len() >= 2 && !contract.outputs.is_empty() {
            let p = theme::palette(ui);
            let dark = ui.visuals().dark_mode;
            let mut focus = self
                .focus
                .min(contract.outputs.len().saturating_sub(1));
            let evolved = collect_evolved(&visible, &self.epochs, contract);
            let baseline_probe = report.inputs.is_empty() && report.source.is_none();

            // Memoized pairwise L1 divergence matrix keyed by report generation + visible member epochs.
            let total_axes = contract.outputs.len();
            let member_sig: Vec<(String, u64)> = constellation
                .iter()
                .map(|s| (s.owner.to_owned(), s.epoch))
                .collect();
            let cache_hit = self.pair_matrix_cache.as_ref().is_some_and(|c| {
                c.report_generation == self.report_generation && c.member_sig == member_sig
            });
            if !cache_hit {
                let mut computed: Vec<PairTension> = Vec::with_capacity(
                    (constellation.len() * constellation.len().saturating_sub(1)) / 2,
                );
                for i in 0..constellation.len() {
                    for j in (i + 1)..constellation.len() {
                        let mut l1_sum = 0.0_f64;
                        let mut common_axes = 0usize;
                        let mut opposing_count = 0usize;
                        let mut axis_deltas: Vec<(usize, String, f64, f64, f64)> =
                            Vec::with_capacity(total_axes);
                        for (ax_idx, ax) in contract.outputs.iter().enumerate() {
                            let (Some(&vi), Some(&vj)) = (
                                constellation[i].values.get(&ax.id),
                                constellation[j].values.get(&ax.id),
                            ) else {
                                continue;
                            };
                            if !vi.is_finite() || !vj.is_finite() {
                                continue;
                            }
                            let diff = (vi - vj).abs();
                            l1_sum += diff;
                            common_axes += 1;
                            if vi * vj < 0.0_f64 && diff >= 0.25_f64 {
                                opposing_count += 1;
                            }
                            axis_deltas.push((ax_idx, ax.id.clone(), vi, vj, diff));
                        }
                        let mean_l1 = (common_axes > 0).then(|| l1_sum / common_axes as f64);
                        axis_deltas.sort_by(|a, b| b.4.total_cmp(&a.4));
                        axis_deltas.truncate(3);
                        computed.push(PairTension {
                            a: i,
                            b: j,
                            mean_l1,
                            common_axes,
                            total_axes,
                            opposing_count,
                            top_axes: axis_deltas,
                        });
                    }
                }
                self.pair_matrix_cache = Some(CachedPairMatrix {
                    report_generation: self.report_generation,
                    member_sig,
                    pairs: computed,
                });
            }
            let pairs: &[PairTension] = self
                .pair_matrix_cache
                .as_ref()
                .map(|c| c.pairs.as_slice())
                .unwrap_or(&[]);

            let (l1_total, valid_pairs) = pairs.iter().fold((0.0_f64, 0usize), |(s, c), pt| {
                if let Some(v) = pt.mean_l1 {
                    (s + v, c + 1)
                } else {
                    (s, c)
                }
            });
            let ensemble_mean_l1 = (valid_pairs > 0).then(|| l1_total / valid_pairs as f64);
            let peak_pair_idx = pairs
                .iter()
                .enumerate()
                .filter_map(|(idx, pt)| pt.mean_l1.map(|v| (idx, v)))
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(idx, _)| idx);
            let resolve_pair = |pair: Option<&(String, String)>| -> Option<(usize, usize)> {
                let (a_id, b_id) = pair?;
                let ia = constellation.iter().position(|s| s.owner == a_id.as_str())?;
                let ib = constellation.iter().position(|s| s.owner == b_id.as_str())?;
                Some(if ia < ib { (ia, ib) } else { (ib, ia) })
            };
            let locked_pair_indices = resolve_pair(self.spotlight_pair.as_ref());
            let hovered_pair_indices = resolve_pair(self.hovered_matrix_pair.as_ref());
            let active_pair_indices = hovered_pair_indices.or(locked_pair_indices);
            let is_transient_hover_spotlight =
                hovered_pair_indices.is_some() && hovered_pair_indices != locked_pair_indices;
            let pair_filter_active = active_pair_indices.is_some() && constellation.len() > 2;
            let radar_pair = if pair_filter_active || hovered_pair_indices.is_some() {
                active_pair_indices
            } else {
                None
            };
            let opposition_axis_idx: Option<usize> = radar_pair.and_then(|(ia, ib)| {
                pairs
                    .iter()
                    .find(|pt| pt.a == ia && pt.b == ib)
                    .and_then(|pt| pt.top_axes.first().map(|t| t.0))
            });
            let spread_member_indices: Vec<usize> = match active_pair_indices {
                Some((ia, ib)) if constellation.len() > 2 || hovered_pair_indices.is_some() => {
                    vec![ia, ib]
                }
                _ => (0..constellation.len()).collect(),
            };

            let mut reversed_axes = vec![false; contract.outputs.len()];
            for &si in &spread_member_indices {
                for sh in &constellation[si].shifts {
                    if sh.reversed && sh.axis_idx < reversed_axes.len() {
                        reversed_axes[sh.axis_idx] = true;
                    }
                }
            }
            let mut spreads: Vec<SpreadRow<'_>> = contract
                .outputs
                .iter()
                .enumerate()
                .filter_map(|(idx, axis)| {
                    let mut hi = ("", p.muted, f64::NEG_INFINITY, usize::MAX);
                    let mut lo = ("", p.muted, f64::INFINITY, usize::MAX);
                    let mut finite_count = 0usize;
                    for &si in &spread_member_indices {
                        let s = &constellation[si];
                        let Some(&v) = s.values.get(&axis.id) else {
                            continue;
                        };
                        if !v.is_finite() {
                            continue;
                        }
                        finite_count += 1;
                        if v > hi.2 {
                            hi = (s.name, s.hue, v, si);
                        }
                        if v < lo.2 {
                            lo = (s.name, s.hue, v, si);
                        }
                    }
                    if finite_count < 2 || !hi.2.is_finite() || !lo.2.is_finite() {
                        return None;
                    }
                    let spread = hi.2 - lo.2;
                    if !spread.is_finite() {
                        return None;
                    }
                    let mut beads: Vec<(Color32, f64)> =
                        Vec::with_capacity(spread_member_indices.len());
                    for &si in &spread_member_indices {
                        let s = &constellation[si];
                        if si != lo.3 && si != hi.3 {
                            if let Some(&v) = s.values.get(&axis.id).filter(|v| v.is_finite()) {
                                beads.push((s.hue, v));
                            }
                        }
                    }
                    if lo.3 < constellation.len() {
                        beads.push((lo.1, lo.2));
                    }
                    if hi.3 < constellation.len() && hi.3 != lo.3 {
                        beads.push((hi.1, hi.2));
                    }
                    Some(SpreadRow {
                        axis_idx: idx,
                        id: axis.id.as_str(),
                        meaning: axis.meaning.as_str(),
                        spread,
                        hi_name: hi.0,
                        hi_hue: hi.1,
                        hi_v: hi.2,
                        lo_name: lo.0,
                        lo_hue: lo.1,
                        lo_v: lo.2,
                        has_reversal: reversed_axes.get(idx).copied().unwrap_or(false),
                        beads,
                    })
                })
                .collect();
            spreads.sort_by(|a, b| b.spread.total_cmp(&a.spread));
            let mut next_pair_action: Option<Option<(String, String)>> = None;
            let mut matrix_hovered_owners: Option<(String, String)> = None;

            card(ui)
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        eyebrow(ui, "Ensemble constellation observatory");
                        for (si, s) in constellation.iter().enumerate() {
                            let member_state = radar_pair.map(|(a, b)| si == a || si == b);
                            paint_observatory_identity_chip(ui, s, member_state);
                        }
                        if !report.inputs.is_empty() {
                            if let Some(auto_label) =
                                self.auto_preset_label.filter(|_| report.source.is_none())
                            {
                                paint_auto_probe_badge(ui, auto_label);
                            } else {
                                theme::badge(ui, "Contextual probe", TEAL);
                            }
                            let active_inputs = input_label(&report.inputs).replace("  ·  ", " · ");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt(&active_inputs, 96))
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            )
                            .on_hover_text(&active_inputs);
                        } else if report.source.is_none() {
                            design::pill_tag(ui, "Baseline · all unknown", p.accent, false, true)
                                .on_hover_text(
                                    "All situational inputs are unknown; every portrait reflects its baseline model.",
                                );
                        }
                    });
                    ui.add_space(3.0_f32);

                    let draw_radar = |ui: &mut Ui, focus: &mut usize| {
                        let canvas_w = ui.available_width().min(420.0_f32);
                        let has_e1_ghost = constellation.iter().any(|s| s.e1_ghost.is_some());
                        // Header sub-row keeps −1 · 0 · +1 and E1 legends completely clear of the 6 o'clock spoke label.
                        ui.scope(|ui| {
                            ui.set_max_width(canvas_w);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(
                                    RichText::new("Scale −1 · 0 · +1")
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(p.muted),
                                );
                                if has_e1_ghost {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new("┄ E1 baseline · ↷ E1→Now")
                                                    .monospace()
                                                    .size(10.0_f32)
                                                    .color(p.muted),
                                            );
                                        },
                                    );
                                }
                            });
                        });
                        ui.add_space(2.0_f32);
                        let canvas_h = 208.0_f32;
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(canvas_w, canvas_h),
                            egui::Sense::click(),
                        );
                        let painter = ui.painter_at(rect);
                        let center = rect.center();
                        let radius = ((canvas_w.min(canvas_h) * 0.5_f32) - 34.0_f32)
                            .clamp(44.0_f32, 66.0_f32);
                        let n = contract.outputs.len().max(1);
                        let axis_at = |pos: egui::Pos2| -> Option<usize> {
                            let delta = pos - center;
                            if delta.length() < 12.0_f32 {
                                return None;
                            }
                            let raw = delta.y.atan2(delta.x) + std::f32::consts::FRAC_PI_2;
                            let norm = raw.rem_euclid(std::f32::consts::TAU);
                            Some(
                                ((norm / std::f32::consts::TAU) * n as f32).round() as usize % n,
                            )
                        };
                        let hover_axis = resp.hover_pos().and_then(axis_at);
                        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
                            if let Some(idx) = axis_at(pos) {
                                *focus = idx;
                            }
                        }
                        paint_constellation_observatory(
                            &painter,
                            rect,
                            center,
                            radius,
                            contract,
                            &constellation,
                            &reversed_axes,
                            radar_pair,
                            opposition_axis_idx,
                            *focus,
                            hover_axis,
                            p,
                            dark,
                        );
                        let accent_ink = p.ink(theme::ACCENT);
                        let gold_ink = p.ink(p.amber);
                        let teal_ink = p.ink(TEAL);
                        if let Some(idx) = hover_axis {
                            let ax = &contract.outputs[idx];
                            let mut ranked: Vec<(&str, Color32, u64, u64, Option<f64>, Option<f64>)> =
                                constellation
                                    .iter()
                                    .map(|s| {
                                        let v = s
                                            .values
                                            .get(&ax.id)
                                            .copied()
                                            .filter(|v| v.is_finite());
                                        let e1_val = s.e1_ghost.and_then(|m| {
                                            m.get(&ax.id).copied().filter(|v| v.is_finite())
                                        });
                                        (s.name, s.hue, s.epoch, s.first_epoch, v, e1_val)
                                    })
                                    .collect();
                            ranked.sort_by(|a, b| match (a.4, b.4) {
                                (Some(va), Some(vb)) => vb.total_cmp(&va),
                                (Some(_), None) => std::cmp::Ordering::Less,
                                (None, Some(_)) => std::cmp::Ordering::Greater,
                                (None, None) => std::cmp::Ordering::Equal,
                            });
                            let finite_vals: Vec<f64> =
                                ranked.iter().filter_map(|r| r.4).collect();
                            let axis_spread = if finite_vals.len() >= 2 {
                                Some(finite_vals[0] - finite_vals[finite_vals.len() - 1])
                            } else {
                                None
                            };
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_ui(|ui| {
                                    ui.strong(title(&ax.id));
                                    ui.small(&ax.meaning);
                                    ui.add_space(4.0_f32);
                                    for &(name, hue, ep, first_ep, v_opt, e1_val) in &ranked {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                            ui.label(
                                                RichText::new(format!("{name} (E{ep})"))
                                                    .small()
                                                    .strong()
                                                    .color(p.ink(hue)),
                                            );
                                            match v_opt {
                                                Some(v) => {
                                                    if let Some(v1) = e1_val
                                                        .filter(|&v1| (v - v1).abs() >= 1e-4_f64)
                                                    {
                                                        let delta = v - v1;
                                                        if v1 * v < 0.0_f64 {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "E{first_ep} {v1:+.2} → {v:+.2} ↔"
                                                                ))
                                                                .monospace()
                                                                .size(11.0_f32)
                                                                .strong()
                                                                .color(gold_ink),
                                                            );
                                                        } else {
                                                            let shift_ink = if delta >= 0.0_f64 {
                                                                teal_ink
                                                            } else {
                                                                accent_ink
                                                            };
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "E{first_ep} {v1:+.2} → {v:+.2}"
                                                                ))
                                                                .monospace()
                                                                .size(11.0_f32)
                                                                .color(p.text),
                                                            );
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "({delta:+.2})"
                                                                ))
                                                                .monospace()
                                                                .size(10.5_f32)
                                                                .color(shift_ink),
                                                            );
                                                        }
                                                    } else {
                                                        ui.monospace(format!("{v:+.2}"));
                                                    }
                                                }
                                                None => {
                                                    ui.label(
                                                        RichText::new("—")
                                                            .monospace()
                                                            .size(11.0_f32)
                                                            .color(p.muted),
                                                    );
                                                }
                                            }
                                        });
                                    }
                                    ui.add_space(3.0_f32);
                                    let spread_str = axis_spread
                                        .map(|d| format!("Spread Δ {d:.2}"))
                                        .unwrap_or_else(|| "Spread —".to_owned());
                                    ui.small(format!(
                                        "{spread_str} · Click to spotlight across portraits"
                                    ));
                                });
                        }
                        ui.add_space(3.0_f32);
                        let focus_axis = &contract.outputs[*focus];
                        ui.scope(|ui| {
                            ui.spacing_mut().interact_size.y = 16.0_f32;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "Spotlight · {}",
                                            title(&focus_axis.id)
                                        ))
                                        .small()
                                        .strong()
                                        .color(accent_ink),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_text(&focus_axis.meaning);
                                for s in &constellation {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new("·")
                                                .small()
                                                .color(p.muted),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    let v_txt = match s
                                        .values
                                        .get(&focus_axis.id)
                                        .copied()
                                        .filter(|v| v.is_finite())
                                    {
                                        Some(v) => format!("{} {v:+.2}", s.name),
                                        None => format!("{} —", s.name),
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(v_txt)
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(p.ink(s.hue)),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                }
                            });
                        });
                        if !evolved.is_empty() {
                            ui.add_space(2.0_f32);
                            draw_evolution_callout(ui, canvas_w, &evolved, baseline_probe, focus);
                        }
                    };
                    let draw_spread = |ui: &mut Ui,
                                       focus: &mut usize,
                                       next_pair: &mut Option<Option<(String, String)>>| {
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 2.0_f32);
                                if let Some((ia, ib)) = radar_pair {
                                    let tag = if is_transient_hover_spotlight {
                                        "Preview"
                                    } else {
                                        "Pair separation"
                                    };
                                    ui.strong(format!(
                                        "{tag} · {} ↔ {}",
                                        constellation[ia].name, constellation[ib].name
                                    ));
                                    if locked_pair_indices.is_some()
                                        && ui
                                            .small_button("Show all")
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(
                                                "Clear pair spotlight and show full ensemble",
                                            )
                                            .clicked()
                                    {
                                        *next_pair = Some(None);
                                    }
                                } else {
                                    ui.strong("Widest trait separation on this situation");
                                    ui.label(
                                        RichText::new("Max − Min · click to spotlight")
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    );
                                }
                            });
                            let teal_ink = p.ink(TEAL);
                            let accent_ink = p.ink(theme::ACCENT);
                            for spread_row in spreads.iter().take(4) {
                                let axis_idx = spread_row.axis_idx;
                                let ax = spread_row.id;
                                let meaning = spread_row.meaning;
                                let spread = spread_row.spread;
                                ui.push_id(axis_idx, |ui| {
                                    let selected = *focus == axis_idx;
                                    let fill = if selected {
                                        p.panel.lerp_to_gamma(
                                            teal_ink,
                                            if dark { 0.13_f32 } else { 0.07_f32 },
                                        )
                                    } else {
                                        p.field
                                    };
                                    let row_title_col = if selected {
                                        p.ink_on(TEAL, fill)
                                    } else {
                                        p.ink_on(p.text, fill)
                                    };
                                    let row_gold_ink = p.ink_on(p.amber, fill);
                                    let edge = if selected {
                                        teal_ink.gamma_multiply(0.65_f32)
                                    } else {
                                        p.border.gamma_multiply(0.60_f32)
                                    };
                                    let row = egui::Frame::new()
                                        .fill(fill)
                                        .stroke(Stroke::new(1.0_f32, edge))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin {
                                            left: 10,
                                            right: 10,
                                            top: 2,
                                            bottom: 2,
                                        })
                                        .show(ui, |ui| {
                                            let row_w =
                                                (ui.available_width() - 2.0_f32).max(0.0_f32);
                                            ui.set_min_width(row_w);
                                            ui.spacing_mut().item_spacing.y = 1.0_f32;
                                            ui.spacing_mut().interact_size.y = 15.0_f32;
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(title(ax))
                                                            .size(12.5_f32)
                                                            .strong()
                                                            .color(row_title_col),
                                                    )
                                                    .wrap_mode(egui::TextWrapMode::Extend)
                                                    .selectable(false),
                                                );
                                                if spread_row.has_reversal {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new("↔")
                                                                .monospace()
                                                                .size(11.0_f32)
                                                                .strong()
                                                                .color(row_gold_ink),
                                                        )
                                                        .wrap_mode(egui::TextWrapMode::Extend)
                                                        .selectable(false),
                                                    );
                                                }
                                                if selected {
                                                    let spot_fill =
                                                        accent_ink.gamma_multiply(0.12_f32);
                                                    let spot_ink = p.ink_on(
                                                        theme::ACCENT,
                                                        fill.blend(spot_fill),
                                                    );
                                                    egui::Frame::new()
                                                        .fill(spot_fill)
                                                        .stroke(Stroke::new(
                                                            0.75_f32,
                                                            accent_ink.gamma_multiply(0.35_f32),
                                                        ))
                                                        .corner_radius(4)
                                                        .inner_margin(egui::Margin::symmetric(5, 0))
                                                        .show(ui, |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new("SPOTLIGHT")
                                                                        .monospace()
                                                                        .size(10.0_f32)
                                                                        .strong()
                                                                        .color(spot_ink),
                                                                )
                                                                .wrap_mode(
                                                                    egui::TextWrapMode::Extend,
                                                                )
                                                                .selectable(false),
                                                            );
                                                        });
                                                }
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let delta_fill =
                                                            teal_ink.gamma_multiply(0.10_f32);
                                                        let delta_ink = p.ink_on(
                                                            TEAL,
                                                            fill.blend(delta_fill),
                                                        );
                                                        egui::Frame::new()
                                                            .fill(delta_fill)
                                                            .stroke(Stroke::new(
                                                                0.75_f32,
                                                                teal_ink.gamma_multiply(0.28_f32),
                                                            ))
                                                            .corner_radius(5)
                                                            .inner_margin(egui::Margin::symmetric(
                                                                6, 0,
                                                            ))
                                                            .show(ui, |ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(format!(
                                                                            "Δ {spread:.2}"
                                                                        ))
                                                                        .monospace()
                                                                        .size(11.0_f32)
                                                                        .strong()
                                                                        .color(delta_ink),
                                                                    )
                                                                    .wrap_mode(
                                                                        egui::TextWrapMode::Extend,
                                                                    )
                                                                    .selectable(false),
                                                                );
                                                            });
                                                    },
                                                );
                                            });

                                            let lo_ink = p.ink_on(spread_row.lo_hue, fill);
                                            let hi_ink = p.ink_on(spread_row.hi_hue, fill);
                                            if row_w >= 296.0_f32 {
                                                let side_w = (row_w * 0.25_f32)
                                                    .clamp(74.0_f32, 148.0_f32);
                                                let gap_x = 6.0_f32;
                                                let track_w = (row_w
                                                    - side_w * 2.0_f32
                                                    - gap_x * 2.0_f32)
                                                    .max(72.0_f32);
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = gap_x;
                                                    ui.spacing_mut().interact_size.y = 14.0_f32;
                                                    let (left_rect, _) = ui.allocate_exact_size(
                                                        egui::vec2(side_w, 14.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    paint_gauge_endpoint(
                                                        ui,
                                                        left_rect,
                                                        spread_row.lo_name,
                                                        spread_row.lo_v,
                                                        lo_ink,
                                                        true,
                                                    );
                                                    let (track_rect, _) = ui.allocate_exact_size(
                                                        egui::vec2(track_w, 14.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    paint_bipolar_tension_track(
                                                        ui.painter(),
                                                        track_rect,
                                                        fill,
                                                        spread_row.lo_v,
                                                        lo_ink,
                                                        spread_row.hi_v,
                                                        hi_ink,
                                                        &spread_row.beads,
                                                        p,
                                                        dark,
                                                    );
                                                    let (right_rect, _) = ui.allocate_exact_size(
                                                        egui::vec2(side_w, 14.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    paint_gauge_endpoint(
                                                        ui,
                                                        right_rect,
                                                        spread_row.hi_name,
                                                        spread_row.hi_v,
                                                        hi_ink,
                                                        false,
                                                    );
                                                });
                                            } else {
                                                let (track_rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(row_w.max(40.0_f32), 15.0_f32),
                                                    egui::Sense::hover(),
                                                );
                                                paint_bipolar_tension_track(
                                                    ui.painter(),
                                                    track_rect,
                                                    fill,
                                                    spread_row.lo_v,
                                                    lo_ink,
                                                    spread_row.hi_v,
                                                    hi_ink,
                                                    &spread_row.beads,
                                                    p,
                                                    dark,
                                                );
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().interact_size.y = 15.0_f32;
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{} {:+.2}",
                                                                excerpt(spread_row.lo_name, 10),
                                                                spread_row.lo_v
                                                            ))
                                                            .monospace()
                                                            .size(11.0_f32)
                                                            .color(lo_ink),
                                                        )
                                                        .wrap_mode(egui::TextWrapMode::Extend)
                                                        .selectable(false),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(format!(
                                                                        "{} {:+.2}",
                                                                        excerpt(
                                                                            spread_row.hi_name,
                                                                            10
                                                                        ),
                                                                        spread_row.hi_v
                                                                    ))
                                                                    .monospace()
                                                                    .size(11.0_f32)
                                                                    .color(hi_ink),
                                                                )
                                                                .wrap_mode(
                                                                    egui::TextWrapMode::Extend,
                                                                )
                                                                .selectable(false),
                                                            );
                                                        },
                                                    );
                                                });
                                            }
                                        })
                                        .response;
                                    let mut hover_lines = vec![
                                        meaning.to_owned(),
                                        format!(
                                            "{}: {:+.3}  ·  {}: {:+.3}  (Δ {:.3})",
                                            spread_row.lo_name,
                                            spread_row.lo_v,
                                            spread_row.hi_name,
                                            spread_row.hi_v,
                                            spread
                                        ),
                                    ];
                                    if spread_row.has_reversal {
                                        for s in &constellation {
                                            if let Some(sh) = s
                                                .shifts
                                                .iter()
                                                .find(|sh| sh.axis_idx == axis_idx && sh.reversed)
                                            {
                                                hover_lines.push(format!(
                                                    "Polarity reversal · {}: E{} {:+.2} → E{} {:+.2} ↔",
                                                    s.name,
                                                    s.first_epoch,
                                                    sh.v1,
                                                    s.epoch,
                                                    sh.vn
                                                ));
                                            }
                                        }
                                    }
                                    hover_lines.push(format!(
                                        "Click to spotlight {} across every portrait below",
                                        title(ax)
                                    ));
                                    let button = ui
                                        .interact(
                                            row.rect,
                                            ui.id().with("spread-axis"),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(hover_lines.join("\n"));
                                    button.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::SelectableLabel,
                                            true,
                                            selected,
                                            title(ax),
                                        )
                                    });
                                    if button.hovered() || button.has_focus() {
                                        ui.painter().rect_stroke(
                                            row.rect,
                                            6.0_f32,
                                            Stroke::new(
                                                1.2_f32,
                                                if selected { teal_ink } else { p.accent },
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    if selected {
                                        let r = row.rect;
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_max(
                                                egui::pos2(r.left() + 1.5_f32, r.top() + 3.5_f32),
                                                egui::pos2(
                                                    r.left() + 4.0_f32,
                                                    r.bottom() - 3.5_f32,
                                                ),
                                            ),
                                            1.5_f32,
                                            teal_ink,
                                        );
                                    }
                                    if button.clicked() {
                                        *focus = axis_idx;
                                    }
                                });
                            }
                            ui.add_space(1.0_f32);
                            let footer_note = if let Some((ia, ib)) = active_pair_indices {
                                let pair_opt = pairs.iter().find(|pt| pt.a == ia && pt.b == ib);
                                let l1_note = match pair_opt.and_then(|pt| pt.mean_l1) {
                                    Some(l1) => {
                                        let cov = pair_opt
                                            .filter(|pt| pt.common_axes < pt.total_axes)
                                            .map(|pt| {
                                                format!(
                                                    " across {}/{} axes",
                                                    pt.common_axes, pt.total_axes
                                                )
                                            })
                                            .unwrap_or_default();
                                        format!("mean L1 {l1:.2}/axis{cov}")
                                    }
                                    None => "no common finite axes".to_owned(),
                                };
                                if is_transient_hover_spotlight {
                                    format!(
                                        "Previewing {} ↔ {} ({l1_note}) · click cell to lock",
                                        constellation[ia].name, constellation[ib].name
                                    )
                                } else {
                                    format!(
                                        "Spotlighting {} ↔ {} ({l1_note}) · click cell or Clear to restore",
                                        constellation[ia].name, constellation[ib].name
                                    )
                                }
                            } else if let Some(mean) = ensemble_mean_l1 {
                                format!(
                                    "Mean pairwise L1 {mean:.2}/axis across {} · click any matrix cell to spotlight a pair.",
                                    counted(valid_pairs as u64, "pair", "pairs")
                                )
                            } else {
                                "No common finite output axes available to compare pairs yet."
                                    .to_owned()
                            };
                            ui.add(
                                egui::Label::new(RichText::new(footer_note.as_str()).small())
                                    .truncate(),
                            )
                            .on_hover_text(footer_note);
                        });
                    };
                    let avail = ui.available_width();
                    if avail >= 1240.0_f32 {
                        let gap = 10.0_f32;
                        let usable = (avail - gap * 2.0_f32).max(900.0_f32);
                        let radar_w = (usable * 0.34_f32).clamp(320.0_f32, 420.0_f32);
                        let matrix_w = (usable * 0.30_f32).clamp(276.0_f32, 370.0_f32);
                        let spread_w = (usable - radar_w - matrix_w).max(300.0_f32);
                        let prev_x = ui.spacing().item_spacing.x;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| {
                                ui.set_width(radar_w);
                                ui.spacing_mut().item_spacing.x = prev_x;
                                draw_radar(ui, &mut focus);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(spread_w);
                                ui.spacing_mut().item_spacing.x = prev_x;
                                draw_spread(ui, &mut focus, &mut next_pair_action);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(matrix_w);
                                ui.spacing_mut().item_spacing.x = prev_x;
                                matrix_hovered_owners = paint_tension_matrix_panel(
                                    ui,
                                    &constellation,
                                    pairs,
                                    flow,
                                    peak_pair_idx,
                                    locked_pair_indices,
                                    &mut focus,
                                    &mut next_pair_action,
                                    p,
                                    dark,
                                );
                            });
                        });
                    } else if avail >= 720.0_f32 {
                        let gap = 12.0_f32;
                        let radar_w = (avail * 0.42_f32).clamp(310.0_f32, 410.0_f32);
                        let right_w = (avail - radar_w - gap).max(260.0_f32);
                        let prev_x = ui.spacing().item_spacing.x;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| {
                                ui.set_width(radar_w);
                                ui.spacing_mut().item_spacing.x = prev_x;
                                draw_radar(ui, &mut focus);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(right_w);
                                ui.spacing_mut().item_spacing.x = prev_x;
                                draw_spread(ui, &mut focus, &mut next_pair_action);
                            });
                        });
                        ui.add_space(6.0_f32);
                        matrix_hovered_owners = paint_tension_matrix_panel(
                            ui,
                            &constellation,
                            pairs,
                            flow,
                            peak_pair_idx,
                            locked_pair_indices,
                            &mut focus,
                            &mut next_pair_action,
                            p,
                            dark,
                        );
                    } else {
                        draw_radar(ui, &mut focus);
                        ui.add_space(8.0_f32);
                        draw_spread(ui, &mut focus, &mut next_pair_action);
                        ui.add_space(6.0_f32);
                        matrix_hovered_owners = paint_tension_matrix_panel(
                            ui,
                            &constellation,
                            pairs,
                            flow,
                            peak_pair_idx,
                            locked_pair_indices,
                            &mut focus,
                            &mut next_pair_action,
                            p,
                            dark,
                        );
                    }
                });
            self.focus = focus;
            if let Some(pair_update) = next_pair_action {
                self.spotlight_pair = pair_update;
            }
            if matrix_hovered_owners != self.hovered_matrix_pair {
                self.hovered_matrix_pair = matrix_hovered_owners;
                ui.ctx().request_repaint();
            }
            ui.add_space(3.0_f32);
        }
        ui.horizontal_wrapped(|ui| {
            eyebrow(ui, "Model signatures");
            ui.small(
                "Hollow marks: first model   ·   Solid stems & marks: chosen epoch   ·   Scale: −1 to +1",
            );
            if constellation.len() < 2 {
                if !report.inputs.is_empty() {
                    if let Some(auto_label) =
                        self.auto_preset_label.filter(|_| report.source.is_none())
                    {
                        paint_auto_probe_badge(ui, auto_label);
                    }
                } else if report.source.is_none() {
                    design::pill_tag(ui, "Baseline · all unknown", p.accent, false, true);
                }
            }
            if let Some((ref a, ref b)) = self.spotlight_pair {
                let name_a = visible
                    .iter()
                    .find(|e| e.owner == *a)
                    .and_then(|e| match &e.reading {
                        model::Reading::Available { profile, .. }
                        | model::Reading::Pending { profile } => Some(profile.label.as_str()),
                        model::Reading::Unavailable { .. } => None,
                    })
                    .unwrap_or(a.as_str());
                let name_b = visible
                    .iter()
                    .find(|e| e.owner == *b)
                    .and_then(|e| match &e.reading {
                        model::Reading::Available { profile, .. }
                        | model::Reading::Pending { profile } => Some(profile.label.as_str()),
                        model::Reading::Unavailable { .. } => None,
                    })
                    .unwrap_or(b.as_str());
                theme::badge(
                    ui,
                    &format!("Pair spotlight · {name_a} ↔ {name_b}"),
                    p.amber,
                );
            }
        });
        ui.add_space(2.0_f32);
        let arch_by_package = self
            .models_cache
            .as_ref()
            .filter(|m| m.identities == active_key.identities)
            .map(|m| &m.arch_by_package)
            .unwrap_or(&self.extra_arch);
        let cols = ((ui.available_width() / 410.0_f32).floor() as usize)
            .clamp(1, 3)
            .min(visible.len().max(1));
        for group in visible.chunks(cols) {
            ui.columns(cols, |columns| {
                for (entry, column) in group.iter().zip(columns) {
                    column.push_id(&entry.owner, |ui| {
                        let selected = self.epochs.get(&entry.owner).copied();
                        let pair_spotlight = self.spotlight_pair.as_ref().map(|(a, b)| {
                            if visible.len() > 2 {
                                entry.owner == *a || entry.owner == *b
                            } else {
                                true
                            }
                        });
                        let (choice, result) = portrait::show(
                            ui,
                            entry,
                            persona_color(&entry.owner),
                            contract,
                            arch_by_package,
                            &report.inputs,
                            &mut self.focus,
                            selected,
                            report.source.as_ref(),
                            pair_spotlight,
                        );
                        if let Some(epoch) = choice {
                            self.epochs.insert(entry.owner.clone(), epoch);
                        } else {
                            self.epochs.remove(&entry.owner);
                        }
                        if result.is_some() {
                            action = result;
                        }
                    });
                }
            });
            ui.add_space(8.0_f32);
        }
        ui.small("These are inclinations, not measures of skill or improvement. To compare a situation someone actually encountered, choose Inspect decisions → Use situation in Atlas.");
        action
    }

    fn controls(&mut self, ui: &mut Ui, contract: &FeatureContract) {
        let p = theme::palette(ui);
        card(ui)
            .fill(p.header)
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(9, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0_f32;

                let is_custom = self.decision.is_none()
                    && !SCENARIO_PRESETS
                        .iter()
                        .any(|preset| matches_preset(&self.inputs, preset.inputs));

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.spacing_mut().interact_size.y = 20.0_f32;
                    eyebrow(ui, "Situation");
                    if self.decision.is_some() {
                        theme::badge(ui, "Recorded decision", theme::ACCENT);
                        if ui.small_button("Return to all unknown").clicked() {
                            self.decision = None;
                            self.inputs.clear();
                            self.draft.clear();
                            self.editing = false;
                            self.user_selected_situation = true;
                            self.auto_preset_label = None;
                        }
                    } else {
                        for preset in SCENARIO_PRESETS {
                            let active = self.decision.is_none()
                                && matches_preset(&self.inputs, preset.inputs);
                            let auto_note = if active && self.auto_preset_label == Some(preset.label)
                            {
                                "\nAuto-selected on open to reveal active E1 → E2 shifts (baseline had Δ 0.00). Click All unknown anytime to inspect baseline."
                            } else {
                                ""
                            };
                            let hover = if preset.inputs.is_empty() {
                                format!("{}{auto_note}", preset.summary)
                            } else {
                                let detail = preset
                                    .inputs
                                    .iter()
                                    .map(|&(id, v)| format!("{} {v:+.2}", title(id)))
                                    .collect::<Vec<_>>()
                                    .join("  ·  ");
                                format!("{detail}\n{}{auto_note}", preset.summary)
                            };
                            if ui
                                .add(egui::Button::selectable(active, preset.label).small())
                                .on_hover_text(hover)
                                .clicked()
                            {
                                self.decision = None;
                                self.inputs = preset_values(preset.inputs);
                                self.draft = self.inputs.clone();
                                self.editing = false;
                                self.user_selected_situation = true;
                                self.auto_preset_label = None;
                            }
                        }
                        if is_custom {
                            let custom_text = input_label(&self.inputs);
                            theme::badge(ui, &excerpt(&custom_text, 34), TEAL);
                        }
                        let edit_label = if self.editing {
                            "Close editor"
                        } else {
                            "Edit inputs…"
                        };
                        if ui.small_button(edit_label).clicked() {
                            self.editing = !self.editing;
                            self.draft = self.inputs.clone();
                        }
                    }
                });

                // Collapsible custom input editor (only when opened)
                if self.editing && self.decision.is_none() && !contract.inputs.is_empty() {
                    ui.add_space(4.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                            let input_axis = self
                                .input_axis
                                .min(contract.inputs.len().saturating_sub(1));
                            self.input_axis = input_axis;

                            if !self.draft.is_empty() {
                                let mut remove_key: Option<String> = None;
                                let mut focus_key: Option<String> = None;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    for (key_id, &val) in &self.draft {
                                        let tone = if val < 0.0_f64 { theme::ACCENT } else { TEAL };
                                        let chip_fill = p.wash(tone);
                                        let chip_ink = p.ink_on(tone, chip_fill);
                                        let chip_border = p.border_for(tone);
                                        let chip_name = title(key_id);
                                        let is_editing = contract
                                            .inputs
                                            .get(self.input_axis)
                                            .is_some_and(|a| a.id == *key_id);
                                        egui::Frame::new()
                                            .fill(chip_fill)
                                            .stroke(Stroke::new(
                                                if is_editing { 1.25_f32 } else { 0.85_f32 },
                                                if is_editing { chip_ink } else { chip_border },
                                            ))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                                    let lbl_resp = ui
                                                        .add(
                                                            egui::Label::new(
                                                                RichText::new(format!(
                                                                    "{chip_name} {val:+.2}"
                                                                ))
                                                                .monospace()
                                                                .size(11.0_f32)
                                                                .strong()
                                                                .color(chip_ink),
                                                            )
                                                            .wrap_mode(egui::TextWrapMode::Extend)
                                                            .selectable(false)
                                                            .sense(egui::Sense::click()),
                                                        )
                                                        .on_hover_cursor(
                                                            egui::CursorIcon::PointingHand,
                                                        )
                                                        .on_hover_text(format!(
                                                            "Edit {chip_name} ({val:+.2})"
                                                        ));
                                                    if lbl_resp.clicked() {
                                                        focus_key = Some(key_id.clone());
                                                    }
                                                    let rm_resp = ui
                                                        .add(
                                                            egui::Label::new(
                                                                RichText::new("×")
                                                                    .size(12.0_f32)
                                                                    .strong()
                                                                    .color(chip_ink),
                                                            )
                                                            .wrap_mode(egui::TextWrapMode::Extend)
                                                            .selectable(false)
                                                            .sense(egui::Sense::click()),
                                                        )
                                                        .on_hover_cursor(
                                                            egui::CursorIcon::PointingHand,
                                                        )
                                                        .on_hover_text(format!(
                                                            "Remove {chip_name} (mark unknown)"
                                                        ));
                                                    if rm_resp.clicked() {
                                                        remove_key = Some(key_id.clone());
                                                    }
                                                });
                                            });
                                    }
                                });
                                if let Some(key_id) = focus_key {
                                    if let Some(pos) =
                                        contract.inputs.iter().position(|a| a.id == key_id)
                                    {
                                        self.input_axis = pos;
                                    }
                                }
                                if let Some(key_id) = remove_key {
                                    self.draft.remove(&key_id);
                                }
                                ui.add_space(6.0_f32);
                            }

                            let axis = &contract.inputs[self.input_axis];
                            let id = axis.id.clone();
                            let axis_name = title(&id);
                            let axis_meaning = axis.meaning.clone();
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                egui::ComboBox::from_id_salt("input-axis")
                                    .selected_text(&axis_name)
                                    .show_ui(ui, |ui| {
                                        for (index, item) in contract.inputs.iter().enumerate() {
                                            let suffix = self
                                                .draft
                                                .get(&item.id)
                                                .map(|v| format!(" ({v:+.2})"))
                                                .unwrap_or_default();
                                            ui.selectable_value(
                                                &mut self.input_axis,
                                                index,
                                                format!("{}{suffix}", title(&item.id)),
                                            )
                                            .on_hover_text(&item.meaning);
                                        }
                                    });
                                if self.draft.contains_key(&id) {
                                    if ui
                                        .small_button("Mark unknown")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.draft.remove(&id);
                                    }
                                } else if ui
                                    .small_button("Set 0.00")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.draft.insert(id.clone(), 0.0_f64);
                                }
                            });
                            ui.add_space(4.0_f32);
                            let mut fader_val = self.draft.get(&id).map(|&v| v as f32);
                            let fader_tone = if fader_val.is_some_and(|v| v < 0.0_f32) {
                                theme::ACCENT
                            } else {
                                TEAL
                            };
                            if design::bipolar_fader(
                                ui,
                                ("atlas-input-fader", id.as_str()),
                                &mut fader_val,
                                &axis_name,
                                fader_tone,
                            ) {
                                match fader_val {
                                    Some(v) => {
                                        self.draft.insert(id.clone(), f64::from(v));
                                    }
                                    None => {
                                        self.draft.remove(&id);
                                    }
                                }
                            }
                            ui.small(&axis_meaning);
                            ui.add_space(6.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                if theme::primary_btn(ui, "Apply situation").clicked() {
                                    self.inputs = self.draft.clone();
                                    self.editing = false;
                                    self.user_selected_situation = true;
                                    self.auto_preset_label = None;
                                }
                                if !self.draft.is_empty()
                                    && ui
                                        .small_button("Clear draft")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    self.draft.clear();
                                }
                                ui.small(
                                    RichText::new(if self.draft.is_empty() {
                                        "Baseline · all inputs unknown".to_owned()
                                    } else {
                                        format!(
                                            "{} staged",
                                            counted(self.draft.len() as u64, "input", "inputs")
                                        )
                                    })
                                    .color(p.muted),
                                );
                            });
                        });
                }
            });
    }
}

/// Measure real `E1 -> En` divergence across adopted models in an Atlas snapshot
/// using strict distinct-package gating (zero fabrication).
fn atlas_evolution_signal(report: &Atlas) -> (bool, usize, f64) {
    let mut has_evolved_distinct = false;
    let mut reversals = 0usize;
    let mut max_abs_delta = 0.0_f64;
    for entry in &report.people {
        let model::Reading::Available { epochs, .. } = &entry.reading else {
            continue;
        };
        if epochs.len() <= 1 {
            continue;
        }
        let Some(first) = epochs.first() else {
            continue;
        };
        let Some(last) = epochs.last() else {
            continue;
        };
        if last.epoch <= first.epoch
            || first.package == last.package
            || first.inclinations.is_empty()
        {
            continue;
        }
        has_evolved_distinct = true;
        for (axis, &v1) in &first.inclinations {
            let Some(&vn) = last.inclinations.get(axis) else {
                continue;
            };
            if !v1.is_finite() || !vn.is_finite() {
                continue;
            }
            let delta = (vn - v1).abs();
            if delta >= 1e-4_f64 {
                if delta > max_abs_delta {
                    max_abs_delta = delta;
                }
                if v1 * vn < 0.0_f64 {
                    reversals += 1;
                }
            }
        }
    }
    (has_evolved_distinct, reversals, max_abs_delta)
}

struct ScenarioPreset {
    label: &'static str,
    summary: &'static str,
    inputs: &'static [(&'static str, f64)],
}

const SCENARIO_PRESETS: &[ScenarioPreset] = &[
    ScenarioPreset {
        label: "All unknown",
        summary: "Baseline · every situational input left unknown",
        inputs: &[],
    },
    ScenarioPreset {
        label: "High ambiguity + consequence",
        summary: "Unclear brief with high stakes — reveals nonlinear contextual character evolution",
        inputs: &[("ambiguity", 0.85_f64), ("consequence", 0.85_f64)],
    },
    ScenarioPreset {
        label: "Evidence conflict + criticism",
        summary: "Conflicting findings and contrary peer feedback",
        inputs: &[("evidence_conflict", 0.80_f64), ("criticism", 0.70_f64)],
    },
    ScenarioPreset {
        label: "Urgency + peer relevance",
        summary: "Time-pressured step where an available peer can help",
        inputs: &[("urgency", 0.80_f64), ("peer_relevance", 0.80_f64)],
    },
    ScenarioPreset {
        label: "Tense affect (VAD)",
        summary: "Unpleasant, high-arousal, low-control affective state — probes VAD-wired models",
        inputs: &[
            ("valence", -0.60_f64),
            ("arousal", 0.80_f64),
            ("dominance", -0.40_f64),
        ],
    },
];

fn preset_values(items: &[(&str, f64)]) -> Values {
    items.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
}

fn matches_preset(values: &Values, items: &[(&str, f64)]) -> bool {
    values.len() == items.len()
        && items
            .iter()
            .all(|&(k, v)| values.get(k).is_some_and(|x| (*x - v).abs() < 1e-6_f64))
}

fn input_label(values: &Values) -> String {
    if values.is_empty() {
        return "All inputs unknown".into();
    }
    values
        .iter()
        .map(|(id, value)| format!("{} {value:+.2}", title(id)))
        .collect::<Vec<_>>()
        .join("  ·  ")
}

#[derive(Clone, Copy)]
struct RadarShift<'a> {
    idx: usize,
    id: &'a str,
    meaning: &'a str,
    v1: f64,
    vn: f64,
    delta: f64,
    reversed: bool,
}

struct EvolvedPersona<'a> {
    name: &'a str,
    hue: Color32,
    first_epoch: u64,
    chosen_epoch: u64,
    same_package: bool,
    same_numerical: bool,
    shifts: Vec<RadarShift<'a>>,
    total_reversals: usize,
    max_abs_delta: f64,
}

fn collect_evolved<'a>(
    visible: &[&'a model::Entry],
    pinned_epochs: &BTreeMap<String, u64>,
    contract: &'a FeatureContract,
) -> Vec<EvolvedPersona<'a>> {
    let mut evolved: Vec<EvolvedPersona<'a>> = visible
        .iter()
        .filter_map(|entry| {
            let model::Reading::Available { profile, epochs } = &entry.reading else {
                return None;
            };
            let first = epochs.first()?;
            let chosen = pinned_epochs
                .get(&entry.owner)
                .copied()
                .and_then(|n| epochs.iter().find(|e| e.epoch == n))
                .or_else(|| epochs.last())?;
            if epochs.len() <= 1 || chosen.epoch <= first.epoch {
                return None;
            }
            let distinct_pkg = first.package != chosen.package && !first.inclinations.is_empty();
            let mut shifts: Vec<RadarShift<'a>> = if distinct_pkg {
                contract
                    .outputs
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, axis)| {
                        let v1 = first.inclinations.get(&axis.id).copied()?;
                        let vn = chosen.inclinations.get(&axis.id).copied()?;
                        let delta = vn - v1;
                        (v1.is_finite()
                            && vn.is_finite()
                            && delta.is_finite()
                            && delta.abs() >= 1e-4_f64)
                            .then_some(RadarShift {
                                idx,
                                id: axis.id.as_str(),
                                meaning: axis.meaning.as_str(),
                                v1,
                                vn,
                                delta,
                                reversed: v1 * vn < 0.0_f64,
                            })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            shifts.sort_by(|a, b| b.delta.abs().total_cmp(&a.delta.abs()));
            let total_reversals = shifts.iter().filter(|s| s.reversed).count();
            let max_abs_delta = shifts
                .first()
                .map(|s| s.delta.abs())
                .unwrap_or(0.0_f64);
            Some(EvolvedPersona {
                name: profile.label.as_str(),
                hue: persona_color(&entry.owner),
                first_epoch: first.epoch,
                chosen_epoch: chosen.epoch,
                same_package: first.package == chosen.package,
                same_numerical: first.numerical == chosen.numerical,
                shifts,
                total_reversals,
                max_abs_delta,
            })
        })
        .collect();
    evolved.sort_by(|a, b| {
        b.max_abs_delta
            .total_cmp(&a.max_abs_delta)
            .then_with(|| b.total_reversals.cmp(&a.total_reversals))
            .then_with(|| b.chosen_epoch.cmp(&a.chosen_epoch))
    });
    evolved
}

fn draw_evolution_callout(
    ui: &mut Ui,
    max_w: f32,
    evolved: &[EvolvedPersona<'_>],
    baseline_probe: bool,
    focus: &mut usize,
) {
    let Some(lead) = evolved.first() else {
        return;
    };
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let tint_base = p.ink(if lead.total_reversals > 0 {
        p.amber
    } else {
        TEAL
    });
    let has_shifts = !lead.shifts.is_empty();
    let fill = if has_shifts {
        p.panel
            .lerp_to_gamma(tint_base, if dark { 0.10_f32 } else { 0.06_f32 })
    } else {
        p.field
    };
    let gold_ink = p.ink_on(p.amber, fill);
    let teal_ink = p.ink_on(TEAL, fill);
    let accent_ink = if lead.total_reversals > 0 {
        gold_ink
    } else {
        teal_ink
    };
    let card_muted = p.ink_on(p.muted, fill);
    let border = if has_shifts {
        accent_ink.gamma_multiply(if dark { 0.44_f32 } else { 0.38_f32 })
    } else {
        p.border.gamma_multiply(0.70_f32)
    };

    let frame_resp = ui
        .scope(|ui| {
            ui.set_max_width(max_w);
            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, border))
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 8,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    let content_w = ui.available_width().max(0.0_f32);
                    ui.set_min_width(content_w);
                    let inner_w = (content_w - 1.0_f32).max(0.0_f32);
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    ui.spacing_mut().interact_size.y = 15.0_f32;

                    let display_name = excerpt(lead.name, 16);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        let name_resp = ui.add(
                            egui::Label::new(
                                RichText::new(display_name.as_str())
                                    .size(11.5_f32)
                                    .strong()
                                    .color(p.ink_on(lead.hue, fill)),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                        if display_name != lead.name {
                            name_resp.on_hover_text(lead.name);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "E{} → E{}",
                                    lead.first_epoch, lead.chosen_epoch
                                ))
                                .monospace()
                                .size(10.5_f32)
                                .strong()
                                .color(accent_ink),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new("on this situation")
                                    .size(11.0_f32)
                                    .color(card_muted),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                if evolved.len() > 1 {
                                    let others = &evolved[1..];
                                    let hover = others
                                        .iter()
                                        .map(|ev| {
                                            if ev.shifts.is_empty() {
                                                format!(
                                                    "{} (E{} → E{}): no shift on this situation",
                                                    ev.name, ev.first_epoch, ev.chosen_epoch
                                                )
                                            } else {
                                                let summary = ev
                                                    .shifts
                                                    .iter()
                                                    .take(2)
                                                    .map(|sh| {
                                                        if sh.reversed {
                                                            format!(
                                                                "{} {:+.2} → {:+.2} ↔",
                                                                title(sh.id),
                                                                sh.v1,
                                                                sh.vn
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} {:+.2}",
                                                                title(sh.id),
                                                                sh.delta
                                                            )
                                                        }
                                                    })
                                                    .collect::<Vec<_>>()
                                                    .join(" · ");
                                                format!(
                                                    "{} (E{} → E{}): {summary}",
                                                    ev.name, ev.first_epoch, ev.chosen_epoch
                                                )
                                            }
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("+{}", others.len()))
                                                .monospace()
                                                .size(10.0_f32)
                                                .color(card_muted),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend)
                                        .selectable(false),
                                    )
                                    .on_hover_text(hover);
                                }
                                if lead.total_reversals > 0 {
                                    let rev_text = if evolved.len() > 1 || inner_w < 320.0_f32 {
                                        format!("↔ {}", lead.total_reversals)
                                    } else {
                                        format!(
                                            "↔ {}",
                                            counted(
                                                lead.total_reversals as u64,
                                                "reversal",
                                                "reversals"
                                            )
                                        )
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(rev_text)
                                                .monospace()
                                                .size(10.0_f32)
                                                .strong()
                                                .color(gold_ink),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend)
                                        .selectable(false),
                                    )
                                    .on_hover_text(format!(
                                        "{} reversed sign between E{} and E{} on this situation",
                                        counted(
                                            lead.total_reversals as u64,
                                            "inclination axis",
                                            "inclination axes"
                                        ),
                                        lead.first_epoch,
                                        lead.chosen_epoch
                                    ));
                                }
                            },
                        );
                    });

                    if lead.shifts.is_empty() {
                        let note = if lead.same_package {
                            "Rolled back to the E1 package · Δ 0.00"
                        } else if lead.same_numerical {
                            "Same numerical parameters as E1 · Δ 0.00"
                        } else if baseline_probe {
                            "Δ 0.00 at baseline · pick a preset above to probe shifts"
                        } else {
                            "No output shift on this situation · Δ 0.00"
                        };
                        ui.add(
                            egui::Label::new(RichText::new(note).size(11.0_f32).color(card_muted))
                                .wrap_mode(egui::TextWrapMode::Truncate)
                                .selectable(false),
                        )
                        .on_hover_text(note);
                        return;
                    }

                    let measure = |ui: &Ui, rt: &RichText| -> egui::Vec2 {
                        egui::WidgetText::from(rt.clone())
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Extend),
                                f32::INFINITY,
                                egui::FontSelection::Default,
                            )
                            .size()
                    };

                    struct MeasuredShift<'a> {
                        shift: RadarShift<'a>,
                        tone_ink: Color32,
                        name_rt: RichText,
                        val_rt: RichText,
                        token_size: egui::Vec2,
                    }

                    let candidates: Vec<MeasuredShift<'_>> = lead
                        .shifts
                        .iter()
                        .take(3)
                        .map(|&shift| {
                            let tone_ink = if shift.reversed {
                                gold_ink
                            } else if shift.delta >= 0.0_f64 {
                                teal_ink
                            } else {
                                p.ink_on(theme::ACCENT, fill)
                            };
                            let name_rt = RichText::new(title(shift.id))
                                .size(11.0_f32)
                                .strong()
                                .color(tone_ink);
                            let val_str = if shift.reversed {
                                format!("{:+.2} → {:+.2} ↔", shift.v1, shift.vn)
                            } else {
                                let arrow = if shift.delta >= 0.0_f64 { "↑" } else { "↓" };
                                format!("{arrow}{:+.2}", shift.delta)
                            };
                            let val_rt = if shift.reversed {
                                RichText::new(val_str)
                                    .monospace()
                                    .size(10.0_f32)
                                    .strong()
                                    .color(tone_ink)
                            } else {
                                RichText::new(val_str)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(tone_ink)
                            };
                            let name_sz = measure(ui, &name_rt);
                            let val_sz = measure(ui, &val_rt);
                            let token_size = egui::vec2(
                                name_sz.x + 3.0_f32 + val_sz.x + 1.0_f32,
                                name_sz.y.max(val_sz.y),
                            );
                            MeasuredShift {
                                shift,
                                tone_ink,
                                name_rt,
                                val_rt,
                                token_size,
                            }
                        })
                        .collect();

                    let item_gap = 4.0_f32;
                    let sep_rt = RichText::new("·")
                        .size(11.0_f32)
                        .color(card_muted);
                    let sep_total = measure(ui, &sep_rt).x + item_gap * 2.0_f32;

                    let visible_count = if candidates.len() >= 3 {
                        let w3 = candidates[0].token_size.x
                            + sep_total
                            + candidates[1].token_size.x
                            + sep_total
                            + candidates[2].token_size.x;
                        if w3 <= inner_w { 3 } else { 2 }
                    } else {
                        candidates.len()
                    };

                    let remaining = lead.shifts.len().saturating_sub(visible_count);
                    let more_rt = (remaining > 0).then(|| {
                        RichText::new(format!("+{remaining}"))
                            .monospace()
                            .size(10.0_f32)
                            .color(card_muted)
                    });
                    let more_w = more_rt
                        .as_ref()
                        .map(|rt| measure(ui, rt).x)
                        .unwrap_or(0.0_f32);

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(item_gap, 2.0_f32);
                        let mut line_w = 0.0_f32;
                        for (i, item) in candidates.iter().take(visible_count).enumerate() {
                            if i > 0 {
                                let needed = sep_total + item.token_size.x;
                                if line_w + needed <= inner_w {
                                    ui.add(
                                        egui::Label::new(sep_rt.clone())
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(false),
                                    );
                                    line_w += sep_total;
                                } else {
                                    ui.end_row();
                                    line_w = 0.0_f32;
                                }
                            }
                            let selected = *focus == item.shift.idx;
                            let token_resp = ui
                                .allocate_ui_with_layout(
                                    item.token_size,
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0_f32;
                                        ui.add(
                                            egui::Label::new(item.name_rt.clone())
                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(item.val_rt.clone())
                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                .selectable(false),
                                        );
                                    },
                                )
                                .response;
                            line_w += item.token_size.x;
                            let hover_text = if item.shift.reversed {
                                format!(
                                    "{}\nPolarity reversal · E{}: {:+.3} → E{}: {:+.3} (Δ {:+.3})\nClick to spotlight on radar & portraits",
                                    item.shift.meaning,
                                    lead.first_epoch,
                                    item.shift.v1,
                                    lead.chosen_epoch,
                                    item.shift.vn,
                                    item.shift.delta
                                )
                            } else {
                                format!(
                                    "{}\nE{}: {:+.3} → E{}: {:+.3} (Δ {:+.3})\nClick to spotlight on radar & portraits",
                                    item.shift.meaning,
                                    lead.first_epoch,
                                    item.shift.v1,
                                    lead.chosen_epoch,
                                    item.shift.vn,
                                    item.shift.delta
                                )
                            };
                            let hit = ui
                                .interact(
                                    token_resp.rect.expand2(egui::vec2(2.0_f32, 1.0_f32)),
                                    ui.id().with(("radar-evo-shift", item.shift.idx)),
                                    egui::Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(hover_text);
                            hit.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    selected,
                                    title(item.shift.id),
                                )
                            });
                            if selected || hit.hovered() || hit.has_focus() {
                                let r = token_resp.rect;
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(r.left(), r.bottom() + 0.5_f32),
                                        egui::pos2(r.right(), r.bottom() + 0.5_f32),
                                    ],
                                    Stroke::new(
                                        if selected { 1.5_f32 } else { 1.0_f32 },
                                        if selected {
                                            item.tone_ink
                                        } else {
                                            item.tone_ink.gamma_multiply(0.65_f32)
                                        },
                                    ),
                                );
                            }
                            if hit.clicked() {
                                *focus = item.shift.idx;
                            }
                        }
                        if let Some(rt) = more_rt {
                            if line_w + item_gap + more_w <= inner_w {
                                let more_hover = lead
                                    .shifts
                                    .iter()
                                    .skip(visible_count)
                                    .map(|sh| {
                                        if sh.reversed {
                                            format!(
                                                "{}: {:+.2} → {:+.2} ↔ (Δ {:+.2})",
                                                title(sh.id),
                                                sh.v1,
                                                sh.vn,
                                                sh.delta
                                            )
                                        } else {
                                            format!(
                                                "{}: {:+.2} → {:+.2} (Δ {:+.2})",
                                                title(sh.id),
                                                sh.v1,
                                                sh.vn,
                                                sh.delta
                                            )
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                ui.add(
                                    egui::Label::new(rt)
                                        .wrap_mode(egui::TextWrapMode::Extend)
                                        .selectable(false),
                                )
                                .on_hover_text(more_hover);
                            }
                        }
                    });
                })
                .response
        })
        .inner;

    if has_shifts && frame_resp.rect.height() > 12.0_f32 {
        let r = frame_resp.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(r.left() + 1.5_f32, r.top() + 5.0_f32),
                egui::pos2(r.left() + 4.0_f32, r.bottom() - 5.0_f32),
            ),
            1.5_f32,
            accent_ink,
        );
    }
}

/// Neutral `0.0` equilibrium ring fraction matching `0.14 + 0.86 * 0.5`.
const RADAR_ZERO_RATIO: f32 = 0.57_f32;

#[derive(Clone, Copy)]
struct ConstellationShift {
    axis_idx: usize,
    v1: f64,
    vn: f64,
    reversed: bool,
}

struct ConstellationSeries<'a> {
    owner: &'a str,
    name: &'a str,
    hue: Color32,
    epoch: u64,
    first_epoch: u64,
    evolved: bool,
    values: &'a Values,
    e1_ghost: Option<&'a Values>,
    shifts: Vec<ConstellationShift>,
}

fn canonical_pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_owned(), b.to_owned())
    } else {
        (b.to_owned(), a.to_owned())
    }
}

struct SpreadRow<'a> {
    axis_idx: usize,
    id: &'a str,
    meaning: &'a str,
    spread: f64,
    hi_name: &'a str,
    hi_hue: Color32,
    hi_v: f64,
    lo_name: &'a str,
    lo_hue: Color32,
    lo_v: f64,
    has_reversal: bool,
    beads: Vec<(Color32, f64)>,
}

fn observatory_axis_label(id: &str, compact: bool) -> &str {
    if compact {
        match id {
            "exploration" => "Expl",
            "verification" => "Verf",
            "clarification" => "Clar",
            "collaboration" => "Coll",
            "challenge" => "Chal",
            "revision" => "Rev",
            "integration" => "Intg",
            "persistence" => "Pers",
            "initiative" => "Init",
            "warmth" => "Warm",
            "assertiveness" => "Asst",
            "detail" => "Det",
            other => other,
        }
    } else {
        match id {
            "exploration" => "Explore",
            "verification" => "Verify",
            "clarification" => "Clarify",
            "collaboration" => "Collab",
            "challenge" => "Challenge",
            "revision" => "Revise",
            "integration" => "Integrate",
            "persistence" => "Persist",
            "initiative" => "Initiative",
            "warmth" => "Warmth",
            "assertiveness" => "Assert",
            "detail" => "Detail",
            other => other,
        }
    }
}

fn observatory_label_align(dir: egui::Vec2) -> egui::Align2 {
    if dir.x.abs() < 0.22_f32 {
        if dir.y < 0.0_f32 {
            egui::Align2::CENTER_BOTTOM
        } else {
            egui::Align2::CENTER_TOP
        }
    } else if dir.x > 0.0_f32 {
        if dir.y < -0.75_f32 {
            egui::Align2::LEFT_BOTTOM
        } else if dir.y > 0.75_f32 {
            egui::Align2::LEFT_TOP
        } else {
            egui::Align2::LEFT_CENTER
        }
    } else if dir.y < -0.75_f32 {
        egui::Align2::RIGHT_BOTTOM
    } else if dir.y > 0.75_f32 {
        egui::Align2::RIGHT_TOP
    } else {
        egui::Align2::RIGHT_CENTER
    }
}

/// Atomic high-contrast pill labelling an auto-selected high-divergence probe
/// directly at the point of reading without altering Situation preset labels.
fn paint_auto_probe_badge(ui: &mut Ui, preset_label: &str) {
    let p = theme::palette(ui);
    let tint = p.ink(p.amber);
    let fill = tint.gamma_multiply(0.12_f32);
    let ink = p.ink_on(p.amber, fill);
    let galley = egui::WidgetText::from(
        RichText::new("Auto-selected probe")
            .size(12.0_f32)
            .strong()
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.0_f32, 2.0_f32);
    let size = egui::vec2(
        galley.size().x.ceil() + pad.x * 2.0_f32,
        galley.size().y.ceil() + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        6.0_f32,
        fill,
        Stroke::new(0.75_f32, tint.gamma_multiply(0.36_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    resp.on_hover_text(format!(
        "Auto-selected high-divergence probe ({preset_label})\nPicked on open because the All unknown baseline had Δ 0.00 for evolved models.\nClick All unknown in the Situation bar anytime to inspect the baseline."
    ));
}

/// Painted Observatory Identity Chip showing each persona's constellation sigil,
/// epoch state, and polarity-reversal count with zero fabrication.
fn paint_observatory_identity_chip(
    ui: &mut Ui,
    s: &ConstellationSeries<'_>,
    pair_member: Option<bool>,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let dimmed = pair_member == Some(false);
    let highlighted = pair_member == Some(true);
    let raw_ink = p.ink(s.hue);
    let rev_count = s.shifts.iter().filter(|sh| sh.reversed).count();
    let has_ghost = s.e1_ghost.is_some();

    let fill = p.panel.lerp_to_gamma(
        raw_ink,
        if highlighted {
            if dark { 0.16_f32 } else { 0.10_f32 }
        } else if dimmed {
            0.03_f32
        } else if dark {
            0.11_f32
        } else {
            0.065_f32
        },
    );
    let ink = if dimmed {
        p.ink_on(p.muted, fill)
    } else {
        p.ink_on(s.hue, fill)
    };
    let tag_ink = p.ink_on(p.muted, fill);
    let rev_ink = if dimmed {
        p.ink_on(p.muted, fill)
    } else {
        p.ink_on(p.amber, fill)
    };
    let edge = if highlighted {
        raw_ink.gamma_multiply(if dark { 0.80_f32 } else { 0.70_f32 })
    } else if dimmed {
        p.border.gamma_multiply(0.55_f32)
    } else {
        raw_ink.gamma_multiply(if dark { 0.46_f32 } else { 0.38_f32 })
    };

    let hover = if has_ghost {
        if s.shifts.is_empty() {
            format!(
                "{} · E{} → E{}\nDistinct package from E1 · no output shift on this situation",
                s.name, s.first_epoch, s.epoch
            )
        } else if rev_count > 0 {
            format!(
                "{} · E{} → E{}\n{} shifted · {} reversed sign · dashed contour shows E{}",
                s.name,
                s.first_epoch,
                s.epoch,
                counted(s.shifts.len() as u64, "axis", "axes"),
                counted(rev_count as u64, "axis", "axes"),
                s.first_epoch
            )
        } else {
            format!(
                "{} · E{} → E{}\n{} shifted · dashed contour shows E{}",
                s.name,
                s.first_epoch,
                s.epoch,
                counted(s.shifts.len() as u64, "axis", "axes"),
                s.first_epoch
            )
        }
    } else if s.evolved {
        format!(
            "{} · Epoch {}\nSame package as E{} (rolled back)",
            s.name, s.epoch, s.first_epoch
        )
    } else {
        format!("{} · Epoch {}\nOrigin model", s.name, s.epoch)
    };

    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.95_f32, edge))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let (swatch_rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0_f32, 12.0_f32), egui::Sense::hover());
                let painter = ui.painter();
                let c = swatch_rect.center();
                if has_ghost {
                    widgets::paint_dashed_circle(
                        painter,
                        c,
                        5.1_f32,
                        Stroke::new(0.95_f32, ink.gamma_multiply(0.72_f32)),
                        8,
                    );
                    painter.circle_filled(c, 3.3_f32, ink.gamma_multiply(0.24_f32));
                    painter.circle_filled(c, 2.3_f32, ink);
                } else {
                    painter.circle_stroke(
                        c,
                        4.8_f32,
                        Stroke::new(0.95_f32, ink.gamma_multiply(0.55_f32)),
                    );
                    painter.circle_filled(c, 2.6_f32, ink);
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(s.name)
                            .size(11.5_f32)
                            .strong()
                            .color(ink),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
                );
                let epoch_tag = if has_ghost {
                    format!("E{}→E{}", s.first_epoch, s.epoch)
                } else {
                    format!("E{}", s.epoch)
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(epoch_tag)
                            .monospace()
                            .size(10.0_f32)
                            .color(tag_ink),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
                );
                if rev_count > 0 {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("↔{rev_count}"))
                                .monospace()
                                .size(10.0_f32)
                                .strong()
                                .color(rev_ink),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                    );
                }
            });
        })
        .response
        .on_hover_text(hover);
}

/// 8-Layer Ensemble Constellation Observatory painted with vector instrumentation
/// and GPU `egui::Mesh` radial-gradient faceted polygons with honest missing-axis gaps.
#[allow(clippy::too_many_arguments)]
fn paint_constellation_observatory(
    painter: &egui::Painter,
    rect: egui::Rect,
    center: egui::Pos2,
    radius: f32,
    contract: &FeatureContract,
    constellation: &[ConstellationSeries<'_>],
    reversed_axes: &[bool],
    active_pair: Option<(usize, usize)>,
    opposition_axis_idx: Option<usize>,
    focus: usize,
    hover_axis: Option<usize>,
    p: theme::Palette,
    dark: bool,
) {
    let n = contract.outputs.len();
    if n == 0 || rect.width() <= 8.0_f32 || rect.height() <= 8.0_f32 {
        return;
    }
    let focus_idx = focus.min(n.saturating_sub(1));
    let accent_ink = p.ink(theme::ACCENT);
    let rev_ink = p.ink(p.amber);

    // ── Layer 1: Recessed Studio observatory plate + calm specimen chrome ──
    let plate_fill = if dark { p.field } else { p.canvas };
    let dial_well = p.plinth;
    let plate_border = if dark {
        p.border.gamma_multiply(0.88_f32)
    } else {
        p.border.lerp_to_gamma(p.muted, 0.24_f32)
    };
    painter.rect_filled(rect, 8.0_f32, plate_fill);
    painter.rect_stroke(
        rect,
        8.0_f32,
        Stroke::new(1.0_f32, plate_border),
        egui::StrokeKind::Inside,
    );
    design::specimen_card_chrome(painter, rect, 8.0_f32, None, p, dark);
    painter.circle_filled(center, radius + 3.5_f32, dial_well);

    let dir_for = |i: usize| -> egui::Vec2 {
        let angle =
            std::f32::consts::TAU * (i as f32) / (n as f32) - std::f32::consts::FRAC_PI_2;
        egui::vec2(angle.cos(), angle.sin())
    };
    let norm_for = |val: f64| -> f32 {
        let clamped = if val.is_finite() {
            (val as f32).clamp(-1.0_f32, 1.0_f32)
        } else {
            0.0_f32
        };
        (clamped + 1.0_f32) * 0.5_f32
    };
    let point_for = |i: usize, val: f64| -> egui::Pos2 {
        let r = radius * (0.14_f32 + 0.86_f32 * norm_for(val));
        center + dir_for(i) * r
    };

    // ── Layer 2: 5 calibrated rings + 36 vernier rim ticks + dashed 0.0 meridian + mono scale ──
    let spoke_stroke = if dark {
        Stroke::new(0.65_f32, p.border.gamma_multiply(0.54_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.22_f32))
    };
    for i in 0..n {
        let dir = dir_for(i);
        painter.line_segment(
            [center + dir * (radius * 0.14_f32), center + dir * radius],
            spoke_stroke,
        );
    }

    let ring_stroke = if dark {
        Stroke::new(0.65_f32, p.border.gamma_multiply(0.50_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.22_f32))
    };
    let rim_stroke = Stroke::new(
        1.05_f32,
        if dark {
            p.border.lerp_to_gamma(p.muted, 0.24_f32)
        } else {
            p.border.lerp_to_gamma(p.muted, 0.36_f32)
        },
    );
    for ratio in [0.14_f32, 0.355_f32, 0.785_f32] {
        painter.circle_stroke(center, radius * ratio, ring_stroke);
    }
    painter.circle_stroke(center, radius, rim_stroke);

    let zero_ring_stroke = Stroke::new(
        1.05_f32,
        p.muted.gamma_multiply(if dark { 0.58_f32 } else { 0.68_f32 }),
    );
    widgets::paint_dashed_circle(
        painter,
        center,
        radius * RADAR_ZERO_RATIO,
        zero_ring_stroke,
        36,
    );

    // 36 calibrated vernier rim ticks (every 10°; every 3rd aligns with an axis spoke)
    let major_tick = Stroke::new(
        1.0_f32,
        p.muted.gamma_multiply(if dark { 0.62_f32 } else { 0.68_f32 }),
    );
    let minor_tick = Stroke::new(
        0.7_f32,
        p.muted.gamma_multiply(if dark { 0.34_f32 } else { 0.38_f32 }),
    );
    for t in 0..36usize {
        let angle =
            std::f32::consts::TAU * (t as f32) / 36.0_f32 - std::f32::consts::FRAC_PI_2;
        let dir = egui::vec2(angle.cos(), angle.sin());
        if t % 3 == 0 {
            painter.line_segment(
                [center + dir * radius, center + dir * (radius + 4.0_f32)],
                major_tick,
            );
        } else {
            painter.line_segment(
                [
                    center + dir * (radius - 1.5_f32),
                    center + dir * (radius + 1.8_f32),
                ],
                minor_tick,
            );
        }
    }

    // Quiet "0" meridian index on the 0.0 equilibrium ring between 12 and 1 o'clock (-75°)
    let zero_angle = (-75.0_f32).to_radians();
    let zero_lbl_pos = center
        + egui::vec2(zero_angle.cos(), zero_angle.sin()) * (radius * RADAR_ZERO_RATIO + 6.0_f32);
    painter.text(
        zero_lbl_pos,
        egui::Align2::CENTER_CENTER,
        "0",
        FontId::monospace(10.0_f32),
        p.muted,
    );

    // Precompute chosen coordinates strictly over finite axes (zero synthetic 0.0 substitution).
    let series_pts: Vec<(Color32, Vec<Option<f64>>, Vec<Option<egui::Pos2>>)> = constellation
        .iter()
        .map(|s| {
            let ink = p.ink(s.hue);
            let vals: Vec<Option<f64>> = contract
                .outputs
                .iter()
                .map(|a| s.values.get(&a.id).copied().filter(|v| v.is_finite()))
                .collect();
            let pts: Vec<Option<egui::Pos2>> = vals
                .iter()
                .enumerate()
                .map(|(i, v)| v.map(|val| point_for(i, val)))
                .collect();
            (ink, vals, pts)
        })
        .collect();

    // ── Layer 3: Epoch 1 Dashed Ghost Contours (ONLY when E > E1 && distinct package) ──
    let is_dimmed = |si: usize| -> bool {
        active_pair.is_some_and(|(a, b)| si != a && si != b)
    };
    for (si, s) in constellation.iter().enumerate() {
        let Some(ghost) = s.e1_ghost else {
            continue;
        };
        let dim_mult = if is_dimmed(si) { 0.28_f32 } else { 1.0_f32 };
        let (ink, cur_vals, _) = &series_pts[si];
        let e1_vals: Vec<Option<f64>> = contract
            .outputs
            .iter()
            .map(|a| ghost.get(&a.id).copied().filter(|v| v.is_finite()))
            .collect();
        let e1_pts: Vec<Option<egui::Pos2>> = e1_vals
            .iter()
            .enumerate()
            .map(|(i, v)| v.map(|val| point_for(i, val)))
            .collect();
        if e1_pts.iter().filter(|p| p.is_some()).count() >= 2 {
            let ghost_stroke = Stroke::new(
                1.15_f32,
                ink.gamma_multiply((if dark { 0.56_f32 } else { 0.52_f32 }) * dim_mult),
            );
            for i in 0..n {
                let next = (i + 1) % n;
                if let (Some(pa), Some(pb)) = (e1_pts[i], e1_pts[next]) {
                    painter.extend(egui::Shape::dashed_line(&[pa, pb], ghost_stroke, 3.5_f32, 2.5_f32));
                }
            }
            for i in 0..n {
                if let (Some(pt), Some(v1), Some(vn)) = (e1_pts[i], e1_vals[i], cur_vals[i]) {
                    if (vn - v1).abs() >= 1e-4_f64 {
                        painter.circle_filled(pt, 1.8_f32, dial_well);
                        painter.circle_stroke(
                            pt,
                            1.8_f32,
                            Stroke::new(0.95_f32, ink.gamma_multiply(0.62_f32 * dim_mult)),
                        );
                    }
                }
            }
        }
    }

    // ── Layer 4: GPU egui::Mesh radial-gradient polygons + contour with honest dashed gaps ──
    let density = (2.0_f32 / (constellation.len().max(2) as f32)).sqrt();
    let draw_order: Vec<usize> = (0..series_pts.len())
        .filter(|&si| is_dimmed(si))
        .chain((0..series_pts.len()).filter(|&si| !is_dimmed(si)))
        .collect();
    for &si in &draw_order {
        let (ink, vals, pts) = &series_pts[si];
        let dimmed = is_dimmed(si);
        let mesh_mult = if dimmed { 0.22_f32 } else { 1.0_f32 };
        let line_mult = if dimmed { 0.26_f32 } else { 1.0_f32 };
        let line_w = if active_pair.is_some() && !dimmed {
            2.15_f32
        } else if dimmed {
            1.2_f32
        } else {
            1.85_f32
        };
        let valid_indices: Vec<usize> = pts
            .iter()
            .enumerate()
            .filter_map(|(i, pt)| pt.map(|_| i))
            .collect();
        if valid_indices.len() >= 2 {
            let mut mesh = egui::Mesh::default();
            let center_alpha = if dark { 0.045_f32 } else { 0.035_f32 } * density * mesh_mult;
            mesh.colored_vertex(center, ink.gamma_multiply(center_alpha));
            let mut vmap = vec![0u32; n];
            for &idx in &valid_indices {
                if let (Some(pt), Some(val)) = (pts[idx], vals[idx]) {
                    let norm = norm_for(val);
                    let rim_alpha = if dark {
                        0.13_f32 + 0.14_f32 * norm
                    } else {
                        0.095_f32 + 0.115_f32 * norm
                    } * density
                        * mesh_mult;
                    vmap[idx] = mesh.vertices.len() as u32;
                    mesh.colored_vertex(pt, ink.gamma_multiply(rim_alpha));
                }
            }
            for i in 0..n {
                let next = (i + 1) % n;
                if pts[i].is_some() && pts[next].is_some() {
                    mesh.add_triangle(0, vmap[i], vmap[next]);
                }
            }
            if !mesh.indices.is_empty() {
                painter.add(mesh);
            }

            let halo_stroke = Stroke::new(
                3.0_f32,
                ink.gamma_multiply(if dark { 0.15_f32 } else { 0.10_f32 }),
            );
            let core_stroke = Stroke::new(line_w, ink.gamma_multiply(line_mult));
            let gap_stroke = Stroke::new(1.0_f32, ink.gamma_multiply(0.32_f32 * line_mult));
            for k in 0..valid_indices.len() {
                let i0 = valid_indices[k];
                let i1 = valid_indices[(k + 1) % valid_indices.len()];
                let (Some(p0), Some(p1)) = (pts[i0], pts[i1]) else {
                    continue;
                };
                if (i0 + 1) % n == i1 {
                    if !dimmed {
                        painter.line_segment([p0, p1], halo_stroke);
                    }
                    painter.line_segment([p0, p1], core_stroke);
                } else {
                    painter.extend(egui::Shape::dashed_line(&[p0, p1], gap_stroke, 2.5_f32, 3.2_f32));
                }
            }
        }
    }

    // ── Layer 4.5: Dashed Opposition Chord on Highest-Divergence Axis for Spotlighted Pair ──
    if let (Some((ia, ib)), Some(op_ax)) = (active_pair, opposition_axis_idx) {
        if ia < series_pts.len() && ib < series_pts.len() && op_ax < n {
            if let (Some(pa), Some(pb)) = (series_pts[ia].2[op_ax], series_pts[ib].2[op_ax]) {
                if pa.distance(pb) >= 4.0_f32 {
                    painter.line_segment(
                        [pa, pb],
                        Stroke::new(
                            4.0_f32,
                            rev_ink.gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 }),
                        ),
                    );
                    painter.extend(egui::Shape::dashed_line(
                        &[pa, pb],
                        Stroke::new(1.7_f32, rev_ink),
                        4.0_f32,
                        2.5_f32,
                    ));
                    for end in [pa, pb] {
                        let r = 3.2_f32;
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                egui::pos2(end.x, end.y - r),
                                egui::pos2(end.x + r, end.y),
                                egui::pos2(end.x, end.y + r),
                                egui::pos2(end.x - r, end.y),
                            ],
                            dial_well,
                            Stroke::new(1.25_f32, rev_ink),
                        ));
                    }
                }
            }
        }
    }

    // ── Layer 5: Curved Bezier E1 → Current Trajectory Arrows on top 2–3 highest-|Δ| axes ──
    let max_traj = if active_pair.is_some() { 3usize } else { 2usize };
    for (si, s) in constellation.iter().enumerate() {
        if s.e1_ghost.is_none() || s.epoch <= s.first_epoch || is_dimmed(si) {
            continue;
        }
        let series_ink = p.ink(s.hue);
        let mut ranked_shifts: Vec<ConstellationShift> = s
            .shifts
            .iter()
            .copied()
            .filter(|sh| sh.axis_idx < n && sh.v1.is_finite() && sh.vn.is_finite())
            .collect();
        ranked_shifts.sort_by(|a, b| {
            b.reversed
                .cmp(&a.reversed)
                .then_with(|| (b.vn - b.v1).abs().total_cmp(&(a.vn - a.v1).abs()))
        });
        for sh in ranked_shifts.into_iter().take(max_traj) {
            let from = point_for(sh.axis_idx, sh.v1);
            let to = point_for(sh.axis_idx, sh.vn);
            let is_rev = sh.reversed || (sh.v1 * sh.vn < 0.0_f64);
            let arrow_col = if is_rev { rev_ink } else { series_ink };

            // Hollow origin halo at E1 coordinate
            painter.circle_filled(from, 3.4_f32, arrow_col.gamma_multiply(0.22_f32));
            painter.circle_filled(from, 2.0_f32, dial_well);
            painter.circle_stroke(from, 2.0_f32, Stroke::new(1.2_f32, arrow_col));

            if is_rev {
                // Polarity-reversal halo on destination + 0.0 meridian crossing marker
                let zero_pt = center + dir_for(sh.axis_idx) * (radius * RADAR_ZERO_RATIO);
                painter.circle_filled(zero_pt, 1.8_f32, rev_ink);
                painter.circle_filled(
                    to,
                    6.4_f32,
                    rev_ink.gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 }),
                );
                painter.circle_stroke(to, 4.4_f32, Stroke::new(1.25_f32, rev_ink));
            }

            let delta_vec = to - from;
            let len = delta_vec.length();
            if len >= 5.0_f32 {
                let spoke_dir = dir_for(sh.axis_idx);
                let perp = egui::vec2(-spoke_dir.y, spoke_dir.x);
                let side = if sh.vn >= sh.v1 { 1.0_f32 } else { -1.0_f32 };
                let bow = (len * 0.36_f32).clamp(7.0_f32, 18.0_f32) * side;
                let c1 = from + delta_vec * 0.33_f32 + perp * bow;
                let c2 = from + delta_vec * 0.67_f32 + perp * bow;

                const STEPS: usize = 14;
                let mut curve_pts = Vec::with_capacity(STEPS + 1);
                for st in 0..=STEPS {
                    let t = st as f32 / STEPS as f32;
                    let u = 1.0_f32 - t;
                    let x = u * u * u * from.x
                        + 3.0_f32 * u * u * t * c1.x
                        + 3.0_f32 * u * t * t * c2.x
                        + t * t * t * to.x;
                    let y = u * u * u * from.y
                        + 3.0_f32 * u * u * t * c1.y
                        + 3.0_f32 * u * t * t * c2.y
                        + t * t * t * to.y;
                    curve_pts.push(egui::pos2(x, y));
                }
                painter.add(egui::Shape::line(
                    curve_pts.clone(),
                    Stroke::new(2.8_f32, dial_well.gamma_multiply(0.72_f32)),
                ));
                painter.add(egui::Shape::line(
                    curve_pts,
                    Stroke::new(if is_rev { 1.6_f32 } else { 1.35_f32 }, arrow_col),
                ));

                // Tangent-aligned arrowhead arriving at `to`
                let end_tang = to - c2;
                let tlen = end_tang.length();
                if tlen > 1e-4_f32 {
                    let tdir = end_tang / tlen;
                    let tperp = egui::vec2(-tdir.y, tdir.x);
                    let tip = to - tdir * 2.4_f32;
                    let head_len = 5.4_f32.min(len * 0.44_f32);
                    let head_w = 2.8_f32;
                    let wing_l = tip - tdir * head_len + tperp * head_w;
                    let wing_r = tip - tdir * head_len - tperp * head_w;
                    painter.add(egui::Shape::convex_polygon(
                        vec![tip, wing_l, wing_r],
                        arrow_col,
                        Stroke::NONE,
                    ));
                }
            }
        }
    }

    // ── Layer 6: Glowing constellation vertex beads ──
    let glint_col = if dark {
        Color32::from_rgba_unmultiplied(255, 252, 246, 195)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 190)
    };
    for &si in &draw_order {
        let (ink, _, pts) = &series_pts[si];
        let dimmed = is_dimmed(si);
        for (i, pt_opt) in pts.iter().enumerate() {
            let Some(&pt) = pt_opt.as_ref() else {
                continue;
            };
            if dimmed {
                painter.circle_filled(pt, 1.6_f32, ink.gamma_multiply(0.30_f32));
                continue;
            }
            let is_focus = i == focus_idx;
            let halo_r = if is_focus { 5.0_f32 } else { 3.6_f32 };
            let cut_r = if is_focus { 3.5_f32 } else { 2.7_f32 };
            let core_r = if is_focus { 2.8_f32 } else { 2.1_f32 };
            painter.circle_filled(
                pt,
                halo_r,
                ink.gamma_multiply(if dark { 0.28_f32 } else { 0.20_f32 }),
            );
            painter.circle_filled(pt, cut_r, dial_well);
            painter.circle_filled(pt, core_r, *ink);
            painter.circle_filled(
                pt + egui::vec2(-0.55_f32, -0.55_f32),
                0.75_f32,
                glint_col,
            );
        }
    }

    // ── Layer 7: Synchronized spotlight spoke + hover preview spoke + center pivot ──
    if let Some(h_idx) = hover_axis.filter(|&i| i != focus_idx && i < n) {
        let h_dir = dir_for(h_idx);
        let h_rim = center + h_dir * radius;
        painter.line_segment(
            [center, center + h_dir * (radius + 3.5_f32)],
            Stroke::new(1.1_f32, p.muted.gamma_multiply(0.70_f32)),
        );
        painter.circle_stroke(h_rim, 2.5_f32, Stroke::new(1.0_f32, p.muted));
    }

    let focus_dir = dir_for(focus_idx);
    let focus_rim = center + focus_dir * radius;
    let focus_tip = center + focus_dir * (radius + 4.5_f32);
    painter.line_segment(
        [center, focus_tip],
        Stroke::new(3.6_f32, accent_ink.gamma_multiply(0.18_f32)),
    );
    painter.line_segment([center, focus_tip], Stroke::new(1.55_f32, accent_ink));
    painter.circle_filled(focus_rim, 2.5_f32, dial_well);
    painter.circle_stroke(focus_rim, 2.8_f32, Stroke::new(1.35_f32, accent_ink));
    for (_, _, pts) in &series_pts {
        if let Some(Some(pt)) = pts.get(focus_idx) {
            painter.circle_stroke(
                *pt,
                4.8_f32,
                Stroke::new(1.15_f32, accent_ink.gamma_multiply(0.85_f32)),
            );
        }
    }
    painter.circle_filled(center, 2.8_f32, dial_well);
    painter.circle_stroke(
        center,
        2.8_f32,
        Stroke::new(1.0_f32, p.muted.gamma_multiply(0.70_f32)),
    );
    painter.circle_filled(center, 1.25_f32, accent_ink);

    // ── Layer 8: 12 calibrated rim axis labels with spotlight underline & gold reversal pips ──
    let compact_labels = rect.width() < 360.0_f32;
    for (i, axis) in contract.outputs.iter().enumerate() {
        let dir = dir_for(i);
        let is_focus = i == focus_idx;
        let is_hover = hover_axis == Some(i);
        let is_reversed = reversed_axes.get(i).copied().unwrap_or(false);

        if is_reversed {
            let pip_c = center + dir * (radius + 4.5_f32);
            let r = 2.2_f32;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(pip_c.x, pip_c.y - r),
                    egui::pos2(pip_c.x + r, pip_c.y),
                    egui::pos2(pip_c.x, pip_c.y + r),
                    egui::pos2(pip_c.x - r, pip_c.y),
                ],
                rev_ink,
                Stroke::NONE,
            ));
        }

        let label_pad = if dir.x.abs() < 0.22_f32 {
            8.5_f32
        } else {
            9.5_f32
        };
        let label_pos = center + dir * (radius + label_pad);
        let align = observatory_label_align(dir);
        let label_color = if is_focus {
            accent_ink
        } else if is_reversed {
            rev_ink
        } else if is_hover {
            p.text
        } else {
            p.muted
        };
        let label = observatory_axis_label(&axis.id, compact_labels);
        let text_rect = painter.text(
            label_pos,
            align,
            label,
            FontId::monospace(if is_focus { 10.5_f32 } else { 10.0_f32 }),
            label_color,
        );
        if is_focus {
            painter.line_segment(
                [
                    egui::pos2(text_rect.left(), text_rect.bottom() + 1.0_f32),
                    egui::pos2(text_rect.right(), text_rect.bottom() + 1.0_f32),
                ],
                Stroke::new(1.3_f32, accent_ink),
            );
        }
    }
}

/// Paint `{name} {value:+.2}` cleanly on either side of a bipolar tension track,
/// keeping the tabular monospace value untruncated while ellipsizing long names gracefully.
fn paint_gauge_endpoint(
    ui: &Ui,
    rect: egui::Rect,
    name: &str,
    value: f64,
    ink: Color32,
    align_right: bool,
) {
    if rect.width() <= 4.0_f32 {
        return;
    }
    let gap = 4.0_f32;
    let val_rt = RichText::new(format!("{value:+.2}"))
        .monospace()
        .size(11.0_f32)
        .strong()
        .color(ink);
    let val_galley = egui::WidgetText::from(val_rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let val_w = val_galley.size().x;
    let val_h = val_galley.size().y;
    let max_name_w = (rect.width() - val_w - gap).max(0.0_f32);
    let painter = ui.painter_at(rect);
    let cy = rect.center().y;

    if max_name_w < 12.0_f32 {
        let vx = if align_right {
            (rect.right() - val_w).max(rect.left())
        } else {
            rect.left()
        };
        painter.galley(egui::pos2(vx, cy - val_h * 0.5_f32), val_galley, ink);
        return;
    }

    let name_rt = RichText::new(name).size(11.5_f32).strong().color(ink);
    let name_galley = egui::WidgetText::from(name_rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_name_w,
        egui::FontSelection::Default,
    );
    let name_w = name_galley.size().x;
    let name_h = name_galley.size().y;
    let total_w = name_w + gap + val_w;
    let start_x = if align_right {
        (rect.right() - total_w).max(rect.left())
    } else {
        rect.left()
    };
    painter.galley(
        egui::pos2(start_x, cy - name_h * 0.5_f32),
        name_galley,
        ink,
    );
    painter.galley(
        egui::pos2(start_x + name_w + gap, cy - val_h * 0.5_f32),
        val_galley,
        ink,
    );
}

/// Full-span Bipolar Divergence Tension Track:
/// recessed trough + `0.0` meridian diamond + horizontal `egui::Mesh` gradient tension span
/// (`lo_ink → hi_ink`) + all-persona haloed beads.
#[allow(clippy::too_many_arguments)]
fn paint_bipolar_tension_track(
    painter: &egui::Painter,
    rect: egui::Rect,
    row_fill: Color32,
    lo_v: f64,
    lo_ink: Color32,
    hi_v: f64,
    hi_ink: Color32,
    beads: &[(Color32, f64)],
    p: theme::Palette,
    dark: bool,
) {
    if rect.width() <= 14.0_f32 || rect.height() <= 6.0_f32 {
        return;
    }
    let pad_x = 6.0_f32;
    let x0 = rect.left() + pad_x;
    let x1 = (rect.right() - pad_x).max(x0 + 1.0_f32);
    let cy = rect.center().y;
    let x_for = |v: f64| -> f32 {
        let clamped = if v.is_finite() {
            (v as f32).clamp(-1.0_f32, 1.0_f32)
        } else {
            0.0_f32
        };
        let t = (clamped + 1.0_f32) * 0.5_f32;
        egui::lerp(x0..=x1, t)
    };
    let x_zero = x_for(0.0_f64);

    // 1. Recessed instrument trough + subtle calibrated quarter ticks
    let trough = egui::Rect::from_min_max(
        egui::pos2(x0, cy - 3.0_f32),
        egui::pos2(x1, cy + 3.0_f32),
    );
    let trough_fill = p.plinth;
    let trough_edge = p.border.gamma_multiply(if dark { 0.85_f32 } else { 0.95_f32 });
    painter.rect_filled(trough, 3.0_f32, trough_fill);
    painter.rect_stroke(
        trough,
        3.0_f32,
        Stroke::new(0.8_f32, trough_edge),
        egui::StrokeKind::Inside,
    );

    let tick_col = p.border.gamma_multiply(if dark { 0.72_f32 } else { 0.85_f32 });
    for &(tick_v, half_h) in &[
        (-1.0_f64, 4.2_f32),
        (-0.5_f64, 2.4_f32),
        (0.5_f64, 2.4_f32),
        (1.0_f64, 4.2_f32),
    ] {
        let tx = x_for(tick_v);
        painter.line_segment(
            [egui::pos2(tx, cy - half_h), egui::pos2(tx, cy + half_h)],
            Stroke::new(0.8_f32, tick_col),
        );
    }

    // 2. 0.0 equilibrium meridian hairline + diamond
    let zero_col = p.muted.gamma_multiply(if dark { 0.68_f32 } else { 0.78_f32 });
    painter.line_segment(
        [egui::pos2(x_zero, cy - 6.2_f32), egui::pos2(x_zero, cy + 6.2_f32)],
        Stroke::new(0.9_f32, zero_col),
    );
    let dr = 3.2_f32;
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(x_zero, cy - dr),
            egui::pos2(x_zero + dr, cy),
            egui::pos2(x_zero, cy + dr),
            egui::pos2(x_zero - dr, cy),
        ],
        row_fill,
        Stroke::new(1.0_f32, zero_col),
    ));

    // 3. Horizontal egui::Mesh gradient tension span (lo_ink → hi_ink)
    let x_lo = x_for(lo_v);
    let x_hi = x_for(hi_v);
    if x_hi - x_lo >= 1.5_f32 {
        let mut glow = egui::Mesh::default();
        let glow_alpha = if dark { 0.20_f32 } else { 0.13_f32 };
        let g_lo = lo_ink.gamma_multiply(glow_alpha);
        let g_hi = hi_ink.gamma_multiply(glow_alpha);
        glow.colored_vertex(egui::pos2(x_lo, cy - 4.2_f32), g_lo);
        glow.colored_vertex(egui::pos2(x_hi, cy - 4.2_f32), g_hi);
        glow.colored_vertex(egui::pos2(x_hi, cy + 4.2_f32), g_hi);
        glow.colored_vertex(egui::pos2(x_lo, cy + 4.2_f32), g_lo);
        glow.add_triangle(0, 1, 2);
        glow.add_triangle(0, 2, 3);
        painter.add(glow);

        let mut bar = egui::Mesh::default();
        let bar_alpha = if dark { 0.88_f32 } else { 0.80_f32 };
        let c_lo = lo_ink.gamma_multiply(bar_alpha);
        let c_hi = hi_ink.gamma_multiply(bar_alpha);
        bar.colored_vertex(egui::pos2(x_lo, cy - 2.1_f32), c_lo);
        bar.colored_vertex(egui::pos2(x_hi, cy - 2.1_f32), c_hi);
        bar.colored_vertex(egui::pos2(x_hi, cy + 2.1_f32), c_hi);
        bar.colored_vertex(egui::pos2(x_lo, cy + 2.1_f32), c_lo);
        bar.add_triangle(0, 1, 2);
        bar.add_triangle(0, 2, 3);
        painter.add(bar);

        if lo_v * hi_v < 0.0_f64 {
            painter.line_segment(
                [egui::pos2(x_zero, cy - 2.5_f32), egui::pos2(x_zero, cy + 2.5_f32)],
                Stroke::new(1.1_f32, row_fill.gamma_multiply(0.85_f32)),
            );
        }
    }

    // 4. All-persona haloed beads (interior personas first, extreme endpoints crisp on top)
    let glint_col = if dark {
        Color32::from_rgba_unmultiplied(255, 252, 246, 200)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 195)
    };
    let count = beads.len();
    for (idx, &(raw_hue, val)) in beads.iter().enumerate() {
        if !val.is_finite() {
            continue;
        }
        let bead_ink = p.ink(raw_hue);
        let pos = egui::pos2(x_for(val), cy);
        let is_endpoint = idx + 2 >= count;
        let core_r = if is_endpoint { 3.5_f32 } else { 2.7_f32 };
        painter.circle_filled(
            pos,
            core_r + 2.2_f32,
            bead_ink.gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 }),
        );
        painter.circle_filled(pos, core_r + 1.1_f32, row_fill);
        painter.circle_filled(pos, core_r, bead_ink);
        if is_endpoint {
            painter.circle_filled(
                pos + egui::vec2(-0.8_f32, -0.8_f32),
                0.85_f32,
                glint_col,
            );
        }
    }
}

fn tension_heat_colors(
    mean_l1: f64,
    dial_well: Color32,
    p: theme::Palette,
    dark: bool,
) -> (Color32, Color32, Color32) {
    let t = (mean_l1 / 1.0_f64).clamp(0.0_f64, 1.0_f64) as f32;
    let low_col = p.ink(TEAL);
    let mid_col = p.ink(p.amber);
    let high_col = p.ink(theme::ACCENT);
    let heat_hue = if t < 0.40_f32 {
        let u = t / 0.40_f32;
        low_col.lerp_to_gamma(mid_col, u)
    } else {
        let u = (t - 0.40_f32) / 0.60_f32;
        mid_col.lerp_to_gamma(high_col, u)
    };
    let fill_alpha = if dark {
        0.14_f32 + 0.30_f32 * t
    } else {
        0.12_f32 + 0.24_f32 * t
    };
    let fill = dial_well.lerp_to_gamma(heat_hue, fill_alpha);
    let border = p.border.lerp_to_gamma(
        heat_hue,
        if dark {
            0.34_f32 + 0.42_f32 * t
        } else {
            0.32_f32 + 0.40_f32 * t
        },
    );
    let text = p.ink_on(p.text, fill);
    (fill, border, text)
}

fn paint_tension_scale_legend(ui: &mut Ui, p: theme::Palette, dark: bool) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(86.0_f32, 15.0_f32), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let cy = rect.center().y;
    painter.text(
        egui::pos2(rect.left(), cy),
        egui::Align2::LEFT_CENTER,
        "0",
        FontId::monospace(10.0_f32),
        p.muted,
    );
    painter.text(
        egui::pos2(rect.right(), cy),
        egui::Align2::RIGHT_CENTER,
        "1+",
        FontId::monospace(10.0_f32),
        p.muted,
    );
    let bar = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 12.0_f32, cy - 3.0_f32),
        egui::pos2(rect.right() - 18.0_f32, cy + 3.0_f32),
    );
    if bar.width() > 6.0_f32 {
        let mid_x = bar.center().x;
        let alpha = if dark { 0.80_f32 } else { 0.86_f32 };
        let c0 = p.ink(TEAL).gamma_multiply(alpha * 0.78_f32);
        let c1 = p.ink(p.amber).gamma_multiply(alpha);
        let c2 = p.ink(theme::ACCENT).gamma_multiply(alpha);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(egui::pos2(bar.left(), bar.top()), c0);
        mesh.colored_vertex(egui::pos2(mid_x, bar.top()), c1);
        mesh.colored_vertex(egui::pos2(bar.right(), bar.top()), c2);
        mesh.colored_vertex(egui::pos2(bar.left(), bar.bottom()), c0);
        mesh.colored_vertex(egui::pos2(mid_x, bar.bottom()), c1);
        mesh.colored_vertex(egui::pos2(bar.right(), bar.bottom()), c2);
        mesh.add_triangle(0, 1, 4);
        mesh.add_triangle(0, 4, 3);
        mesh.add_triangle(1, 2, 5);
        mesh.add_triangle(1, 5, 4);
        painter.add(mesh);
        painter.rect_stroke(
            bar,
            2.0_f32,
            Stroke::new(0.7_f32, p.border.gamma_multiply(0.75_f32)),
            egui::StrokeKind::Inside,
        );
    }
    resp.on_hover_text("Mean pairwise L1 inclination divergence per axis (0.0 = identical, 1.0+ = strong opposition)");
}

/// Compact painted Ensemble Temperament Tension Matrix: symmetric pairwise L1
/// divergence heatmap across active personas, with transient hover cross-highlighting
/// and `FlowLedger` inter-persona exchange pips. Returns hovered pair owner IDs.
#[allow(clippy::too_many_arguments)]
fn paint_tension_matrix_panel(
    ui: &mut Ui,
    constellation: &[ConstellationSeries<'_>],
    pairs: &[PairTension],
    flow: &FlowLedger,
    peak_pair_idx: Option<usize>,
    active_pair_indices: Option<(usize, usize)>,
    focus: &mut usize,
    next_pair_action: &mut Option<Option<(String, String)>>,
    p: theme::Palette,
    dark: bool,
) -> Option<(String, String)> {
    if constellation.len() < 2 || pairs.is_empty() {
        return None;
    }
    let gold_ink = p.ink(p.amber);
    let accent_ink = p.ink(theme::ACCENT);
    let mut hovered_pair_owners: Option<(String, String)> = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 2.0_f32);
            ui.strong("Tension matrix");
            if active_pair_indices.is_some() {
                if ui
                    .small_button("Clear ×")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Clear pair spotlight")
                    .clicked()
                {
                    *next_pair_action = Some(None);
                }
            } else {
                paint_tension_scale_legend(ui, p, dark);
            }
        });

        // Select up to 6 personas to keep heatmap cells crisp & legible at 1440×900.
        let mut matrix_indices: Vec<usize> = if constellation.len() <= 6 {
            (0..constellation.len()).collect()
        } else {
            let mut max_div: Vec<(usize, f64)> = (0..constellation.len())
                .map(|i| {
                    let peak = pairs
                        .iter()
                        .filter(|pt| pt.a == i || pt.b == i)
                        .filter_map(|pt| pt.mean_l1)
                        .fold(0.0_f64, f64::max);
                    (i, peak)
                })
                .collect();
            max_div.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut picked: Vec<usize> = max_div.into_iter().take(6).map(|(i, _)| i).collect();
            if let Some((ia, ib)) = active_pair_indices {
                for idx in [ia, ib] {
                    if !picked.contains(&idx) {
                        if let Some(last) = picked.last_mut() {
                            *last = idx;
                        }
                    }
                }
            }
            picked.sort_unstable();
            picked.dedup();
            picked
        };
        if matrix_indices.len() < 2 {
            matrix_indices = (0..constellation.len().min(2)).collect();
        }
        let m = matrix_indices.len();

        let plate_fill = if dark { p.field } else { p.canvas };
        let dial_well = p.plinth;
        let plate_border = if dark {
            p.border.gamma_multiply(0.88_f32)
        } else {
            p.border.lerp_to_gamma(p.muted, 0.24_f32)
        };

        let find_pair = |idx_a: usize, idx_b: usize| -> Option<&PairTension> {
            let (lo, hi) = if idx_a < idx_b {
                (idx_a, idx_b)
            } else {
                (idx_b, idx_a)
            };
            pairs.iter().find(|pt| pt.a == lo && pt.b == hi)
        };

        let col_hdr_h = 17.0_f32;
        let cell_gap = if m <= 4 { 3.0_f32 } else { 2.0_f32 };
        let cell_h = match m {
            2 => 34.0_f32,
            3 => 31.0_f32,
            4 => 27.0_f32,
            5 => 23.0_f32,
            _ => 20.0_f32,
        };
        let grid_h = col_hdr_h
            + (m as f32) * cell_h
            + (m.saturating_sub(1) as f32) * cell_gap
            + 2.0_f32;

        egui::Frame::new()
            .fill(plate_fill)
            .stroke(Stroke::new(1.0_f32, plate_border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(7, 5))
            .show(ui, |ui| {
                let inner_w = (ui.available_width() - 2.0_f32).max(120.0_f32);
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(inner_w, grid_h),
                    egui::Sense::click(),
                );
                let painter = ui.painter_at(rect);

                let row_lbl_w = if m <= 3 {
                    52.0_f32.min(inner_w * 0.24_f32)
                } else if m == 4 {
                    48.0_f32.min(inner_w * 0.24_f32)
                } else {
                    44.0_f32.min(inner_w * 0.22_f32)
                };
                let grid_x0 = rect.left() + row_lbl_w + 4.0_f32;
                let grid_y0 = rect.top() + col_hdr_h;
                let avail_grid_w = (rect.right() - grid_x0).max(40.0_f32);
                let cell_w = ((avail_grid_w - cell_gap * (m.saturating_sub(1) as f32))
                    / (m as f32))
                    .max(18.0_f32);

                let cell_rect = |r: usize, c: usize| -> egui::Rect {
                    let x = grid_x0 + (c as f32) * (cell_w + cell_gap);
                    let y = grid_y0 + (r as f32) * (cell_h + cell_gap);
                    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(cell_w, cell_h))
                };

                // Detect hovered or clicked off-diagonal cell.
                let hit_cell = |pos: egui::Pos2| -> Option<(usize, usize)> {
                    for r in 0..m {
                        for c in 0..m {
                            if r != c && cell_rect(r, c).contains(pos) {
                                let ia = matrix_indices[r];
                                let ib = matrix_indices[c];
                                return Some(if ia < ib { (ia, ib) } else { (ib, ia) });
                            }
                        }
                    }
                    None
                };
                let hovered_pair = resp.hover_pos().and_then(hit_cell);
                if let Some((ia, ib)) = hovered_pair {
                    hovered_pair_owners = Some(canonical_pair(
                        constellation[ia].owner,
                        constellation[ib].owner,
                    ));
                }
                if let Some((ia, ib)) = resp
                    .interact_pointer_pos()
                    .filter(|_| resp.clicked())
                    .and_then(hit_cell)
                {
                    if active_pair_indices == Some((ia, ib)) {
                        *next_pair_action = Some(None);
                    } else {
                        *next_pair_action = Some(Some(canonical_pair(
                            constellation[ia].owner,
                            constellation[ib].owner,
                        )));
                        if let Some(pt) = find_pair(ia, ib) {
                            if let Some((top_ax_idx, _, _, _, _)) = pt.top_axes.first() {
                                *focus = *top_ax_idx;
                            }
                        }
                    }
                }

                // Corner subtle L1 axis stamp
                painter.text(
                    egui::pos2(rect.left() + 2.0_f32, rect.top() + col_hdr_h * 0.5_f32),
                    egui::Align2::LEFT_CENTER,
                    "L1",
                    FontId::monospace(10.0_f32),
                    p.ink_on(p.muted, plate_fill),
                );

                let max_col_chars = if cell_w >= 76.0_f32 {
                    10
                } else if cell_w >= 48.0_f32 {
                    8
                } else if cell_w >= 36.0_f32 {
                    6
                } else {
                    4
                };
                let max_row_chars = if row_lbl_w >= 44.0_f32 { 8 } else { 6 };

                // Column headers
                for (c, &ci) in matrix_indices.iter().enumerate() {
                    let s = &constellation[ci];
                    let ink = p.ink_on(s.hue, plate_fill);
                    let cx = grid_x0 + (c as f32) * (cell_w + cell_gap) + cell_w * 0.5_f32;
                    let cy = rect.top() + col_hdr_h * 0.5_f32;
                    let is_pair_col = active_pair_indices.is_some_and(|(a, b)| ci == a || ci == b);
                    let label = excerpt(s.name, max_col_chars);
                    painter.text(
                        egui::pos2(cx, cy),
                        egui::Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(if is_pair_col { 10.5_f32 } else { 10.0_f32 }),
                        ink,
                    );
                }

                // Rows & Cells
                for (r, &ri) in matrix_indices.iter().enumerate() {
                    let sr = &constellation[ri];
                    let row_ink = p.ink_on(sr.hue, plate_fill);
                    let ry = grid_y0 + (r as f32) * (cell_h + cell_gap) + cell_h * 0.5_f32;
                    painter.text(
                        egui::pos2(grid_x0 - 5.0_f32, ry),
                        egui::Align2::RIGHT_CENTER,
                        excerpt(sr.name, max_row_chars),
                        FontId::proportional(10.0_f32),
                        row_ink,
                    );

                    for (c, &ci) in matrix_indices.iter().enumerate() {
                        let cr = cell_rect(r, c);
                        if r == c {
                            painter.rect_filled(cr, 4.0_f32, dial_well);
                            painter.rect_stroke(
                                cr,
                                4.0_f32,
                                Stroke::new(0.75_f32, p.border.gamma_multiply(0.45_f32)),
                                egui::StrokeKind::Inside,
                            );
                            painter.line_segment(
                                [
                                    egui::pos2(cr.left() + 4.0_f32, cr.bottom() - 4.0_f32),
                                    egui::pos2(cr.right() - 4.0_f32, cr.top() + 4.0_f32),
                                ],
                                Stroke::new(0.7_f32, p.border.gamma_multiply(0.35_f32)),
                            );
                            let dot_x = cr.center().x - 10.5_f32;
                            if cr.width() >= 42.0_f32 {
                                painter.circle_filled(
                                    egui::pos2(dot_x, cr.center().y),
                                    2.5_f32,
                                    p.ink_on(sr.hue, dial_well),
                                );
                                painter.text(
                                    egui::pos2(dot_x + 5.5_f32, cr.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    format!("E{}", sr.epoch),
                                    FontId::monospace(10.0_f32),
                                    p.ink_on(p.muted, dial_well),
                                );
                            } else {
                                painter.circle_filled(
                                    cr.center(),
                                    2.6_f32,
                                    p.ink_on(sr.hue, dial_well),
                                );
                            }
                            continue;
                        }

                        let key_pair = if ri < ci { (ri, ci) } else { (ci, ri) };
                        let Some(pt) = find_pair(ri, ci) else {
                            continue;
                        };
                        let (fill, border, text_col, cell_label) = match pt.mean_l1 {
                            Some(l1) => {
                                let (f, b, t) = tension_heat_colors(l1, dial_well, p, dark);
                                (f, b, t, format!("{l1:.2}"))
                            }
                            None => (dial_well, p.border, p.ink_on(p.muted, dial_well), "—".to_owned()),
                        };
                        let is_selected = active_pair_indices == Some(key_pair);
                        let is_hovered = hovered_pair == Some(key_pair);

                        painter.rect_filled(cr, 4.0_f32, fill);
                        let stroke = if is_selected {
                            Stroke::new(1.7_f32, gold_ink)
                        } else if is_hovered {
                            Stroke::new(1.4_f32, accent_ink)
                        } else {
                            Stroke::new(0.85_f32, border)
                        };
                        painter.rect_stroke(cr, 4.0_f32, stroke, egui::StrokeKind::Inside);

                        let val_font = if m <= 4 { 11.0_f32 } else { 10.0_f32 };
                        painter.text(
                            cr.center(),
                            egui::Align2::CENTER_CENTER,
                            cell_label,
                            FontId::monospace(val_font),
                            text_col,
                        );
                        if pt.opposing_count > 0 {
                            let opp_ink = p.ink_on(p.amber, fill);
                            if cr.width() >= 64.0_f32 && cr.height() >= 28.0_f32 {
                                painter.text(
                                    egui::pos2(cr.right() - 4.0_f32, cr.top() + 3.0_f32),
                                    egui::Align2::RIGHT_TOP,
                                    format!("↔{}", pt.opposing_count),
                                    FontId::monospace(10.0_f32),
                                    opp_ink,
                                );
                            } else {
                                // Crisp 3px high-contrast corner diamond pip when cell < 64px wide
                                let dc = egui::pos2(cr.right() - 5.5_f32, cr.top() + 5.5_f32);
                                let dr = 3.0_f32;
                                painter.add(egui::Shape::convex_polygon(
                                    vec![
                                        egui::pos2(dc.x, dc.y - dr),
                                        egui::pos2(dc.x + dr, dc.y),
                                        egui::pos2(dc.x, dc.y + dr),
                                        egui::pos2(dc.x - dr, dc.y),
                                    ],
                                    opp_ink,
                                    Stroke::NONE,
                                ));
                            }
                        }

                        // Flow-Tension Fusion: subtle real FlowLedger traffic pip in bottom-left corner
                        let (ab, ba) = flow.pair_summary(
                            constellation[ri].owner,
                            constellation[ci].owner,
                        );
                        let flow_total =
                            ab.map_or(0, |e| e.total) + ba.map_or(0, |e| e.total);
                        if flow_total > 0 {
                            let flow_problems = ab.map_or(0, |e| e.problem_count)
                                + ba.map_or(0, |e| e.problem_count);
                            let pip_col = if flow_problems > 0 {
                                p.ink_on(p.amber, fill)
                            } else {
                                p.ink_on(TEAL, fill)
                            };
                            let pc = egui::pos2(cr.left() + 5.0_f32, cr.bottom() - 5.0_f32);
                            if flow_total >= 4 {
                                painter.circle_filled(pc, 3.3_f32, pip_col.gamma_multiply(0.28_f32));
                            }
                            painter.circle_filled(pc, 2.0_f32, pip_col);
                        }
                    }
                }

                if let Some((ia, ib)) = hovered_pair {
                    if let Some(pt) = find_pair(ia, ib) {
                        let sa = &constellation[ia];
                        let sb = &constellation[ib];
                        let mut lines = vec![format!(
                            "{} (E{}) ↔ {} (E{})",
                            sa.name, sa.epoch, sb.name, sb.epoch
                        )];
                        if let Some(l1) = pt.mean_l1 {
                            let cov = if pt.common_axes < pt.total_axes {
                                format!(" · {}/{} common axes", pt.common_axes, pt.total_axes)
                            } else {
                                String::new()
                            };
                            lines.push(format!(
                                "Mean L1 divergence: {l1:.3}/axis · {} opposing axes{cov}",
                                pt.opposing_count
                            ));
                        } else {
                            lines.push(format!(
                                "No common finite output axes (0/{})",
                                pt.total_axes
                            ));
                        }
                        let (ab, ba) = flow.pair_summary(sa.owner, sb.owner);
                        let ab_n = ab.map_or(0, |e| e.total);
                        let ba_n = ba.map_or(0, |e| e.total);
                        if ab_n + ba_n > 0 {
                            let probs = ab.map_or(0, |e| e.problem_count)
                                + ba.map_or(0, |e| e.problem_count);
                            let prob_str = if probs > 0 {
                                format!(" · ⚠ {probs} problem(s)")
                            } else {
                                String::new()
                            };
                            lines.push(format!(
                                "Recorded flow: {}→{} ({ab_n}) · {}→{} ({ba_n}){prob_str}",
                                sa.name, sb.name, sb.name, sa.name
                            ));
                        }
                        for (_, ax_id, va, vb, diff) in &pt.top_axes {
                            lines.push(format!(
                                "· {}: {} {:+.2} vs {} {:+.2} (Δ {:.2})",
                                title(ax_id),
                                sa.name,
                                va,
                                sb.name,
                                vb,
                                diff
                            ));
                        }
                        lines.push(if active_pair_indices == Some((ia, ib)) {
                            "Click to clear pair spotlight".to_owned()
                        } else {
                            "Click to spotlight this pair across radar & portraits".to_owned()
                        });
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(lines.join("\n"));
                    }
                }
            });

        // Bottom Peak / Active Pair Readout Card (fits inside Observatory vertical height!)
        let display_pair = active_pair_indices
            .and_then(|(ia, ib)| find_pair(ia, ib))
            .or_else(|| peak_pair_idx.and_then(|idx| pairs.get(idx)));
        if let Some(pt) = display_pair {
            let sa = &constellation[pt.a];
            let sb = &constellation[pt.b];
            let is_active = active_pair_indices == Some((pt.a, pt.b));
            let card_edge = if is_active {
                gold_ink.gamma_multiply(0.65_f32)
            } else {
                p.border.gamma_multiply(0.70_f32)
            };
            let card_fill = if is_active {
                p.panel
                    .lerp_to_gamma(gold_ink, if dark { 0.08_f32 } else { 0.055_f32 })
            } else {
                p.field
            };
            let card_gold = p.ink_on(p.amber, card_fill);
            let card_teal = p.ink_on(TEAL, card_fill);
            let card_accent = p.ink_on(theme::ACCENT, card_fill);
            let card_text = p.ink_on(p.text, card_fill);
            let card_muted = p.ink_on(p.muted, card_fill);
            egui::Frame::new()
                .fill(card_fill)
                .stroke(Stroke::new(1.0_f32, card_edge))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    let hdr = ui
                        .horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 2.0_f32);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if is_active { "SPOTLIGHT" } else { "PEAK" })
                                        .monospace()
                                        .size(10.0_f32)
                                        .strong()
                                        .color(if is_active { card_gold } else { card_muted }),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt(sa.name, 12))
                                        .size(11.0_f32)
                                        .strong()
                                        .color(p.ink_on(sa.hue, card_fill)),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new("↔").size(10.5_f32).color(card_muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt(sb.name, 12))
                                        .size(11.0_f32)
                                        .strong()
                                        .color(p.ink_on(sb.hue, card_fill)),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            let l1_badge = match pt.mean_l1 {
                                Some(l1) => format!("L1 {l1:.2}"),
                                None => "L1 —".to_owned(),
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(l1_badge)
                                        .monospace()
                                        .size(10.5_f32)
                                        .strong()
                                        .color(if is_active {
                                            card_gold
                                        } else if pt.mean_l1.is_some() {
                                            card_teal
                                        } else {
                                            card_muted
                                        }),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                        })
                        .response;
                    let hdr_hit = ui
                        .interact(
                            hdr.rect,
                            ui.id().with(("tension-peak-hdr", pt.a, pt.b)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(if is_active {
                            "Click to clear pair spotlight"
                        } else {
                            "Click to spotlight this pair across radar & portraits"
                        });
                    if hdr_hit.clicked() {
                        if is_active {
                            *next_pair_action = Some(None);
                        } else {
                            *next_pair_action = Some(Some(canonical_pair(sa.owner, sb.owner)));
                            if let Some((top_ax_idx, _, _, _, _)) = pt.top_axes.first() {
                                *focus = *top_ax_idx;
                            }
                        }
                    }

                    let shown_axes = if m <= 3 { 2 } else { 1 };
                    for (ax_idx, ax_id, va, vb, diff) in pt.top_axes.iter().take(shown_axes) {
                        let ax_idx = *ax_idx;
                        let va = *va;
                        let vb = *vb;
                        let diff = *diff;
                        let is_ax_focus = *focus == ax_idx;
                        let ax_row = ui
                            .horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title(ax_id))
                                            .size(10.5_f32)
                                            .color(if is_ax_focus {
                                                card_accent
                                            } else {
                                                card_text
                                            }),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("Δ{diff:.2}"))
                                                    .monospace()
                                                    .size(10.0_f32)
                                                    .strong()
                                                    .color(if va * vb < 0.0_f64 {
                                                        card_gold
                                                    } else {
                                                        card_teal
                                                    }),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("{va:+.2} / {vb:+.2}"))
                                                    .monospace()
                                                    .size(10.0_f32)
                                                    .color(card_muted),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(false),
                                        );
                                    },
                                );
                            })
                            .response;
                        if ui
                            .interact(
                                ax_row.rect,
                                ui.id().with(("tension-pair-axis", ax_idx)),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{}: {} {:+.3} vs {} {:+.3} (Δ {:.3})\nClick to spotlight axis",
                                title(ax_id),
                                sa.name,
                                va,
                                sb.name,
                                vb,
                                diff
                            ))
                            .clicked()
                        {
                            *focus = ax_idx;
                        }
                    }
                });
        }
    });
    hovered_pair_owners
}
