//! Living Ecosystem Observatory: spatial view of persona minds, live work,
//! peer collaboration flows, and produced deliverables/folders.
use super::*;
use ai_personas::{neural::store, persona_model::Evaluation};
use eframe::egui::{pos2, vec2, Pos2, Rect, Sense};
use std::path::Path;

#[derive(Clone, Debug, Default)]
struct CharacterStanceSummary {
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

#[derive(Clone, Debug)]
struct AxisPole {
    axis: String,
    value: f64,
}

#[derive(Clone, Debug)]
struct ProfileTension {
    top_axis: String,
    top_value: f64,
    bottom_axis: String,
    bottom_value: f64,
    spread: f64,
}

#[derive(Clone, Debug)]
struct RecentShift {
    axis: String,
    previous: f64,
    current: f64,
    delta: f64,
    reversed_from_previous: bool,
}

#[derive(Clone, Debug, Default)]
struct CharacterStateSummary {
    basis: String,
    dominant_poles: Vec<AxisPole>,
    restrained_poles: Vec<AxisPole>,
    profile_tensions: Vec<ProfileTension>,
    recent_shifts: Vec<RecentShift>,
}

#[derive(Clone, Debug, Default)]
struct EcosystemCheckSummary {
    total: usize,
    passed: usize,
    failed: usize,
    latest_ok: Option<bool>,
    latest_status: Option<String>,
    latest_detail: Option<String>,
}

impl EcosystemCheckSummary {
    fn all_passed(&self) -> bool {
        self.total > 0
            && self.passed == self.total
            && self.failed == 0
            && self.latest_ok == Some(true)
    }

    fn hover_line(&self) -> String {
        let mut line = format!(
            "Receiving verification: {}",
            counted(self.total as u64, "run", "runs")
        );
        if self.passed > 0 || self.failed > 0 {
            line.push_str(&format!(
                " ({} passed, {} with issues)",
                self.passed, self.failed
            ));
        }
        if let Some(detail) = &self.latest_detail {
            line.push_str(&format!("\nLatest: {detail}"));
        }
        line
    }
}

fn classify_receiving_check(check: &Value) -> (String, bool) {
    if check["timed_out"] == true {
        ("Timed out".to_owned(), false)
    } else if check["cancelled"] == true {
        ("Cancelled".to_owned(), false)
    } else if check["process_started"] != true {
        ("Did not start".to_owned(), false)
    } else if let Some(code) = check["exit_code"].as_i64() {
        let missing = check["missing_outputs"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
        let has_error = check["error"]
            .as_str()
            .is_some_and(|e| !e.trim().is_empty());
        if missing {
            (format!("Exit {code} · missing output"), false)
        } else if has_error && code == 0 {
            ("Failed".to_owned(), false)
        } else {
            let ok = code == 0 && check["success"].as_bool() != Some(false);
            (format!("Exit {code}"), ok)
        }
    } else {
        ("Interrupted".to_owned(), false)
    }
}

#[derive(Clone, Debug, Default)]
struct PersonaLiveStance {
    work: String,
    stance: Option<CharacterStanceSummary>,
    state: Option<CharacterStateSummary>,
}

#[derive(Clone, Debug, Default)]
struct EcosystemStanceCache {
    by_person: BTreeMap<String, PersonaLiveStance>,
    by_person_work: BTreeMap<(String, String), PersonaLiveStance>,
}

impl EcosystemStanceCache {
    fn for_scope(&self, person: &str, work_filter: Option<&str>) -> Option<&PersonaLiveStance> {
        match work_filter {
            Some(work) => self
                .by_person_work
                .get(&(person.to_owned(), work.to_owned())),
            None => self.by_person.get(person),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct StanceCacheKey {
    root: PathBuf,
    decision_count: usize,
    latest_decision: String,
    latest_accepted: i64,
    persona_count: usize,
}

#[derive(Clone, Debug, Default)]
struct PulseWorkspaceMeta {
    path: String,
    created_or_updated: String,
    replacements: Option<u64>,
    bytes: Option<u64>,
    error: String,
}

#[derive(Clone, PartialEq, Eq)]
struct PulseMetaScanKey {
    root: PathBuf,
    event_count: usize,
    latest_seq: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocalTab {
    NeedsHuman,
    Created,
    LiveStream,
}

#[derive(Default)]
pub(super) struct Ecosystem {
    selected_person: String,
    hovered_person: Option<String>,
    focused_resonance: Option<(String, String)>,
    activity_filter: Option<String>,
    selected_activity: Option<String>,
    focal_tab: Option<FocalTab>,
    stance_key: Option<StanceCacheKey>,
    stance_data: EcosystemStanceCache,
    stance_pending: Option<(StanceCacheKey, mpsc::Receiver<Result<EcosystemStanceCache, String>>)>,
    pulse_meta_key: Option<PulseMetaScanKey>,
    pulse_meta: BTreeMap<String, Option<PulseWorkspaceMeta>>,
    pulse_meta_pending: Option<(
        PathBuf,
        Vec<String>,
        mpsc::Receiver<Result<BTreeMap<String, Option<PulseWorkspaceMeta>>, String>>,
    )>,
}

impl Ecosystem {
    pub(super) fn activity_filter_ref(&self) -> Option<&str> {
        self.activity_filter.as_deref()
    }

    fn refresh_stances(&mut self, ctx: &egui::Context, root: &Path, key: StanceCacheKey) {
        if let Some((loading, rx)) = self.stance_pending.take() {
            match rx.try_recv() {
                Ok(Ok(cache)) => {
                    self.stance_data = cache;
                    self.stance_key = Some(loading);
                }
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.stance_key = Some(loading);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if loading == key {
                        self.stance_pending = Some((loading, rx));
                        return;
                    }
                }
            }
        }
        if self.stance_key.as_ref() == Some(&key) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let root_owned = root.to_path_buf();
        let ctx_owned = ctx.clone();
        self.stance_pending = Some((key, rx));
        std::thread::spawn(move || {
            let result = load_ecosystem_stances(&root_owned).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx_owned.request_repaint();
        });
    }

    /// Resolve file paths for `workspace.write` / `workspace.edit` tool results off
    /// the UI thread only when `tool_outcome` does not already project one.
    fn refresh_pulse_workspace_meta(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        events: &[Value],
    ) {
        if self
            .pulse_meta_key
            .as_ref()
            .is_some_and(|k| k.root.as_path() != root)
        {
            self.pulse_meta.clear();
            self.pulse_meta_key = None;
            self.pulse_meta_pending = None;
        }
        if let Some((loading_root, requested, rx)) = self.pulse_meta_pending.take() {
            match rx.try_recv() {
                Ok(Ok(loaded)) => {
                    if loading_root.as_path() == root {
                        self.pulse_meta.extend(loaded);
                    }
                }
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    if loading_root.as_path() == root {
                        for key in requested {
                            self.pulse_meta.entry(key).or_insert(None);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if loading_root.as_path() == root {
                        self.pulse_meta_pending = Some((loading_root, requested, rx));
                        return;
                    }
                }
            }
        }
        let latest_seq = events
            .last()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0);
        let key = PulseMetaScanKey {
            root: root.to_path_buf(),
            event_count: events.len(),
            latest_seq,
        };
        if self.pulse_meta_key.as_ref() == Some(&key) {
            return;
        }
        let start = match &self.pulse_meta_key {
            Some(prev)
                if prev.root.as_path() == root
                    && prev.event_count < events.len()
                    && prev.latest_seq <= latest_seq =>
            {
                prev.event_count
            }
            _ => 0,
        };
        let mut missing_set: BTreeSet<String> = BTreeSet::new();
        for ev in &events[start..] {
            if s(ev, "kind") != "tool_result" {
                continue;
            }
            if !matches!(s(&ev["body"], "tool"), "workspace.write" | "workspace.edit") {
                continue;
            }
            if pulse_inline_workspace_path(ev).is_some() {
                continue;
            }
            let Some(result_ref) = ev["tool_outcome"]["result"]
                .as_str()
                .or_else(|| ev["body"]["result"].as_str())
                .filter(|r| r.starts_with("object:"))
            else {
                continue;
            };
            if !self.pulse_meta.contains_key(result_ref) {
                missing_set.insert(result_ref.to_owned());
            }
        }
        self.pulse_meta_key = Some(key);
        if missing_set.is_empty() {
            return;
        }
        let missing: Vec<String> = missing_set.into_iter().collect();
        let (tx, rx) = mpsc::channel();
        let root_owned = root.to_path_buf();
        let refs_for_worker = missing.clone();
        let ctx_owned = ctx.clone();
        self.pulse_meta_pending = Some((root.to_path_buf(), missing, rx));
        std::thread::spawn(move || {
            let result =
                load_pulse_workspace_meta(&root_owned, &refs_for_worker).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx_owned.request_repaint();
        });
    }
}

fn pulse_inline_workspace_path(ev: &Value) -> Option<&str> {
    let outcome = &ev["tool_outcome"];
    let body = &ev["body"];
    [
        outcome["file_path"].as_str(),
        outcome["path"].as_str(),
        outcome["workspace_path"].as_str(),
        body["path"].as_str(),
        body["input"]["path"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|v| !v.is_empty())
}

fn load_pulse_workspace_meta(
    root: &Path,
    refs: &[String],
) -> ai_personas::neural::Result<BTreeMap<String, Option<PulseWorkspaceMeta>>> {
    let db = data::open(root)?;
    let mut out = BTreeMap::new();
    for reference in refs {
        let meta = reference
            .strip_prefix("object:")
            .and_then(|digest| store::object::<Value>(&db, digest).ok())
            .and_then(|obj| {
                let path = obj["path"].as_str().map(str::trim).unwrap_or("").to_owned();
                let created_or_updated = obj["created_or_updated"]
                    .as_str()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_owned();
                let replacements = obj["replacements"].as_u64();
                let bytes = obj["bytes"].as_u64();
                let error = obj["error"]
                    .as_str()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_owned();
                if path.is_empty() && error.is_empty() {
                    None
                } else {
                    Some(PulseWorkspaceMeta {
                        path,
                        created_or_updated,
                        replacements,
                        bytes,
                        error,
                    })
                }
            });
        out.insert(reference.clone(), meta);
    }
    Ok(out)
}

fn parse_string_list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_character_stance(decision: &Value) -> Option<CharacterStanceSummary> {
    let obj = decision.get("character_stance")?.as_object()?;
    let leading_drives = obj
        .get("leading_drives")
        .map(parse_string_list)
        .unwrap_or_default();
    let restrained_axes = obj
        .get("restrained_axes")
        .map(parse_string_list)
        .unwrap_or_default();
    let discretionary_effect = obj
        .get("discretionary_effect")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    if leading_drives.is_empty() && restrained_axes.is_empty() && discretionary_effect.is_empty() {
        return None;
    }
    Some(CharacterStanceSummary {
        leading_drives,
        restrained_axes,
        discretionary_effect,
    })
}

fn parse_poles(v: &Value) -> Vec<AxisPole> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let axis = item.get("axis")?.as_str()?.trim();
            let value = item.get("value")?.as_f64()?;
            if axis.is_empty() || !value.is_finite() {
                return None;
            }
            Some(AxisPole {
                axis: axis.to_owned(),
                value,
            })
        })
        .collect()
}

fn parse_tensions(v: &Value) -> Vec<ProfileTension> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let top_axis = item.get("top_axis")?.as_str()?.trim();
            let top_value = item.get("top_value")?.as_f64()?;
            let bottom_axis = item.get("bottom_axis")?.as_str()?.trim();
            let bottom_value = item.get("bottom_value")?.as_f64()?;
            let spread = item.get("spread")?.as_f64()?;
            if top_axis.is_empty()
                || bottom_axis.is_empty()
                || !top_value.is_finite()
                || !bottom_value.is_finite()
                || !spread.is_finite()
            {
                return None;
            }
            Some(ProfileTension {
                top_axis: top_axis.to_owned(),
                top_value,
                bottom_axis: bottom_axis.to_owned(),
                bottom_value,
                spread,
            })
        })
        .collect()
}

fn parse_recent_shifts(v: &Value) -> Vec<RecentShift> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let axis = item.get("axis")?.as_str()?.trim();
            let previous = item.get("previous")?.as_f64()?;
            let current = item.get("current")?.as_f64()?;
            let delta = item.get("delta")?.as_f64()?;
            if axis.is_empty()
                || !previous.is_finite()
                || !current.is_finite()
                || !delta.is_finite()
            {
                return None;
            }
            let reversed_from_previous = item
                .get("reversed_from_previous")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(RecentShift {
                axis: axis.to_owned(),
                previous,
                current,
                delta,
                reversed_from_previous,
            })
        })
        .collect()
}

fn parse_character_state(v: &Value) -> Option<CharacterStateSummary> {
    let obj = v.as_object()?;
    let basis = obj
        .get("basis")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let dominant_poles = obj
        .get("dominant_poles")
        .map(parse_poles)
        .unwrap_or_default();
    let restrained_poles = obj
        .get("restrained_poles")
        .map(parse_poles)
        .unwrap_or_default();
    let profile_tensions = obj
        .get("profile_tensions")
        .map(parse_tensions)
        .unwrap_or_default();
    let recent_shifts = obj
        .get("recent_shifts")
        .map(parse_recent_shifts)
        .unwrap_or_default();
    if dominant_poles.is_empty()
        && restrained_poles.is_empty()
        && profile_tensions.is_empty()
        && recent_shifts.is_empty()
    {
        return None;
    }
    Some(CharacterStateSummary {
        basis,
        dominant_poles,
        restrained_poles,
        profile_tensions,
        recent_shifts,
    })
}

/// Fetch each persona's latest accepted decision `character_stance` and latest
/// `character_state` (overall and per-activity) from SQLite. All v1.0 fields are
/// gracefully optional so historical pre-v1.0 records degrade without error.
fn load_ecosystem_stances(root: &Path) -> ai_personas::neural::Result<EcosystemStanceCache> {
    let db = data::open(root)?;
    let mut cache = EcosystemStanceCache::default();
    let mut stmt = db.prepare(
        "SELECT id, actor, work, response, snapshot \
         FROM invocations \
         WHERE state = 'accepted' AND response IS NOT NULL \
         ORDER BY updated DESC, rowid DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut seen_person_work: BTreeSet<(String, String)> = BTreeSet::new();
    for row in rows {
        let (invocation, actor, work, response_digest, snapshot_digest) = row?;
        let pair = (actor.clone(), work.clone());
        if seen_person_work.contains(&pair) {
            continue;
        }
        let decision: Value = match store::object(&db, &response_digest) {
            Ok(v) => v,
            Err(_) => {
                seen_person_work.insert(pair);
                continue;
            }
        };
        let stance = parse_character_stance(&decision);
        let mut state = store::head(&db, "character_use", &invocation)
            .ok()
            .flatten()
            .and_then(|rec| parse_character_state(&rec.body["character_state"]));

        if stance.is_none() || state.is_none() {
            if let Ok(snap) = store::object::<Value>(&db, &snapshot_digest) {
                let purpose = snap.get("purpose").and_then(Value::as_str);
                let is_auxiliary_snapshot = matches!(
                    purpose,
                    Some(
                        "context_recovery"
                            | "pre_decision_appraisal"
                            | "isolated_character_assessment"
                    )
                ) || snap["data"]["context_recovery"].is_object()
                    || snap["source_invocation"].is_string();
                if stance.is_none() && is_auxiliary_snapshot {
                    continue;
                }
                if state.is_none() {
                    state = parse_character_state(&snap["data"]["character_state"]);
                }
            }
        }

        seen_person_work.insert(pair.clone());
        let entry = PersonaLiveStance {
            work,
            stance,
            state,
        };
        if !cache.by_person.contains_key(&actor) {
            cache.by_person.insert(actor, entry.clone());
        }
        cache.by_person_work.insert(pair, entry);
    }
    Ok(cache)
}

#[derive(Clone)]
struct PoleChip {
    axis: String,
    value: Option<f64>,
    dominant: bool,
}

fn axis_lookup_key(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase()
}

fn short_axis_label(raw: &str) -> String {
    let key = axis_lookup_key(raw);
    match key.as_str() {
        "exploration" => "Expl".into(),
        "initiative" => "Init".into(),
        "persistence" => "Pers".into(),
        "verification" => "Verif".into(),
        "clarification" => "Clar".into(),
        "challenge" => "Chal".into(),
        "collaboration" => "Coll".into(),
        "warmth" => "Warm".into(),
        "assertiveness" => "Asst".into(),
        "detail" => "Det".into(),
        "revision" => "Rev".into(),
        "integration" => "Intg".into(),
        _ => home::short_text(&title(&key), 8),
    }
}

fn clean_zero_f64(v: f64) -> f64 {
    if v.abs() < 0.0005_f64 {
        0.0_f64
    } else {
        v
    }
}

fn basis_short_label<'a>(basis_code: &str, basis_label: &'a str) -> &'a str {
    match basis_code {
        "contextual" => "Contextual",
        "baseline" => "Baseline",
        _ => basis_label,
    }
}

fn basis_pill_text(basis_code: &str, basis_label: &str) -> String {
    if basis_code == "contextual" && basis_label != "Contextual" {
        format!("Contextual · {basis_label}")
    } else {
        basis_label.to_owned()
    }
}

/// Derive canonical dominant & restrained poles directly from `eval`, matching
/// `persona_model::projection::character_state_with_history` so cards, tooltips,
/// and Mind Inspector never contradict the active `live_eval` basis.
fn eval_pole_chips(
    eval: &Evaluation,
    max_dominant: usize,
    max_restrained: usize,
) -> (Vec<PoleChip>, Vec<PoleChip>) {
    let mut all_axes: Vec<(f64, &str)> = eval
        .outputs
        .iter()
        .filter(|(_, o)| o.value.is_finite())
        .map(|(axis, o)| (clean_zero_f64(o.value), axis.as_str()))
        .collect();
    if all_axes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mean = all_axes.iter().map(|(v, _)| *v).sum::<f64>() / all_axes.len() as f64;
    let mut all_desc = all_axes.clone();
    all_desc.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    all_axes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let all_asc = all_axes;

    let mut dominant_set: BTreeSet<&str> = BTreeSet::new();
    let dom: Vec<PoleChip> = all_desc
        .iter()
        .copied()
        .filter(|(v, _)| *v >= 0.45_f64 || (*v >= 0.20_f64 && (*v - mean) >= 0.35_f64))
        .take(max_dominant)
        .map(|(v, axis)| {
            dominant_set.insert(axis);
            PoleChip {
                axis: axis.to_owned(),
                value: Some(v),
                dominant: true,
            }
        })
        .collect();

    let rest: Vec<PoleChip> = all_asc
        .iter()
        .copied()
        .filter(|(v, axis)| {
            !dominant_set.contains(*axis) && (*v <= -0.20_f64 || (mean - *v) >= 0.35_f64)
        })
        .take(max_restrained)
        .map(|(v, axis)| PoleChip {
            axis: axis.to_owned(),
            value: Some(v),
            dominant: false,
        })
        .collect();

    (dom, rest)
}

/// Derive canonical profile tensions directly from `eval`, matching
/// `persona_model::projection::character_state_with_history` (`spread >= 0.60`).
fn eval_profile_tensions(eval: &Evaluation, max_pairs: usize) -> Vec<ProfileTension> {
    let mut all_axes: Vec<(f64, &str)> = eval
        .outputs
        .iter()
        .filter(|(_, o)| o.value.is_finite())
        .map(|(axis, o)| (clean_zero_f64(o.value), axis.as_str()))
        .collect();
    let mut all_desc = all_axes.clone();
    all_desc.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    all_axes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let all_asc = all_axes;

    let pairs = max_pairs.min(all_desc.len() / 2);
    let mut out = Vec::new();
    for i in 0..pairs {
        let (top_val, top_axis) = all_desc[i];
        let (bottom_val, bottom_axis) = all_asc[i];
        let spread = top_val - bottom_val;
        if top_axis != bottom_axis && spread >= 0.60_f64 {
            out.push(ProfileTension {
                top_axis: top_axis.to_owned(),
                top_value: top_val,
                bottom_axis: bottom_axis.to_owned(),
                bottom_value: bottom_val,
                spread,
            });
        }
    }
    out
}

fn resolve_pole_chips(
    live_stance: Option<&PersonaLiveStance>,
    live_eval: Option<&Evaluation>,
    max_dominant: usize,
    max_restrained: usize,
) -> (Vec<PoleChip>, Vec<PoleChip>) {
    if let Some(ev) = live_eval {
        return eval_pole_chips(ev, max_dominant, max_restrained);
    }
    let mut dom = Vec::new();
    let mut rest = Vec::new();
    let Some(entry) = live_stance else {
        return (dom, rest);
    };
    if let Some(state) = &entry.state {
        for pole in state.dominant_poles.iter().take(max_dominant) {
            dom.push(PoleChip {
                axis: pole.axis.clone(),
                value: Some(pole.value),
                dominant: true,
            });
        }
        for pole in state.restrained_poles.iter().take(max_restrained) {
            rest.push(PoleChip {
                axis: pole.axis.clone(),
                value: Some(pole.value),
                dominant: false,
            });
        }
    }
    if dom.is_empty() {
        if let Some(stance) = &entry.stance {
            for axis in stance.leading_drives.iter().take(max_dominant) {
                dom.push(PoleChip {
                    axis: axis.clone(),
                    value: None,
                    dominant: true,
                });
            }
        }
    }
    if rest.is_empty() {
        if let Some(stance) = &entry.stance {
            for axis in stance.restrained_axes.iter().take(max_restrained) {
                rest.push(PoleChip {
                    axis: axis.clone(),
                    value: None,
                    dominant: false,
                });
            }
        }
    }
    (dom, rest)
}

fn resolve_profile_tensions(
    live_stance: Option<&PersonaLiveStance>,
    live_eval: Option<&Evaluation>,
    max_pairs: usize,
) -> Vec<ProfileTension> {
    if let Some(ev) = live_eval {
        return eval_profile_tensions(ev, max_pairs);
    }
    live_stance
        .and_then(|ls| ls.state.as_ref())
        .map(|st| st.profile_tensions.iter().take(max_pairs).cloned().collect())
        .unwrap_or_default()
}

/// Paint crisp `↑ dominant` and `↓ restrained` micro-pills cleanly within `[start_x, max_x]`.
fn paint_card_pole_pills(
    ui: &Ui,
    painter: &egui::Painter,
    start_x: f32,
    y: f32,
    max_x: f32,
    dom: &[PoleChip],
    rest: &[PoleChip],
    dimmed: bool,
    p: theme::Palette,
) {
    // Show at most 2 crisp signature contrast poles on canvas cards (full poles live in the Docked Mind Lens).
    let mut ordered: Vec<&PoleChip> = Vec::with_capacity(2);
    if let Some(d0) = dom.first() {
        ordered.push(d0);
    }
    if let Some(r0) = rest.first() {
        ordered.push(r0);
    }
    if ordered.len() < 2 {
        if let Some(d1) = dom.get(1) {
            ordered.push(d1);
        } else if let Some(r1) = rest.get(1) {
            ordered.push(r1);
        }
    }
    if ordered.is_empty() {
        return;
    }

    let pill_h = 15.5_f32;
    let pad_x = 4.5_f32;
    let gap = 4.0_f32;
    let avail = (max_x - start_x).max(0.0_f32);
    let show_scores = avail >= 146.0_f32;
    let use_full_name = avail >= 225.0_f32 && ordered.len() <= 2;

    let mut x = start_x;
    for (idx, chip) in ordered.iter().enumerate() {
        let remaining = max_x - x;
        if remaining < 36.0_f32 {
            break;
        }
        let arrow = if chip.dominant { "↑" } else { "↓" };
        let short_name = short_axis_label(&chip.axis);
        let full_name = title(&axis_lookup_key(&chip.axis));
        let initial_label = match chip.value {
            Some(v) if show_scores => format!(
                "{arrow}{} {v:+.1}",
                if use_full_name {
                    full_name.as_str()
                } else {
                    short_name.as_str()
                }
            ),
            _ => format!(
                "{arrow}{}",
                if use_full_name {
                    full_name.as_str()
                } else {
                    short_name.as_str()
                }
            ),
        };
        let raw_col = if chip.dominant {
            TEAL
        } else {
            theme::ACCENT
        };
        let base_col = p.ink(raw_col);
        let bg = p.panel.lerp_to_gamma(
            base_col,
            if dimmed { 0.05_f32 } else { 0.13_f32 },
        );
        let fg = if dimmed {
            p.ink_on(p.muted, bg)
        } else {
            p.ink_on(raw_col, bg)
        };
        let border = if dimmed {
            base_col.gamma_multiply(0.18_f32)
        } else {
            base_col.gamma_multiply(0.36_f32)
        };

        let make_galley = |text: String| {
            egui::WidgetText::from(RichText::new(text).monospace().size(9.5_f32)).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Small,
            )
        };
        let mut galley = make_galley(initial_label);
        // Never let the first pill crowd out a companion contrast pole on wider/medium cards.
        if idx == 0 && ordered.len() >= 2 && galley.size().x + pad_x * 2.0_f32 > avail * 0.56_f32 {
            let compact_label = match chip.value {
                Some(v) if show_scores => format!("{arrow}{short_name} {v:+.1}"),
                _ => format!("{arrow}{short_name}"),
            };
            galley = make_galley(compact_label);
            if galley.size().x + pad_x * 2.0_f32 > avail * 0.56_f32 {
                galley = make_galley(format!("{arrow}{short_name}"));
            }
        }
        let mut pill_w = galley.size().x + pad_x * 2.0_f32;
        if pill_w > remaining {
            galley = make_galley(format!("{arrow}{short_name}"));
            pill_w = galley.size().x + pad_x * 2.0_f32;
            if pill_w > remaining {
                if idx > 0 {
                    break;
                }
                let max_text_w = (remaining - pad_x * 2.0_f32).max(16.0_f32);
                galley = egui::WidgetText::from(
                    RichText::new(format!("{arrow}{short_name}")).monospace().size(9.5_f32),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    max_text_w,
                    egui::TextStyle::Small,
                );
                pill_w = (galley.size().x + pad_x * 2.0_f32).min(remaining);
            }
        }
        let pr = Rect::from_min_size(pos2(x, y), vec2(pill_w, pill_h));
        painter.rect_filled(pr, 4, bg);
        painter.rect_stroke(
            pr,
            4,
            Stroke::new(0.75_f32, border),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                pr.left() + pad_x,
                pr.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            fg,
        );
        x += pill_w + gap;
    }
}

/// Paint single-line text strictly truncated to `max_w` using egui's galley clipping.
fn paint_truncated_text(
    ui: &Ui,
    painter: &egui::Painter,
    pos: Pos2,
    text: impl Into<RichText>,
    max_w: f32,
    style: egui::TextStyle,
    color: Color32,
) {
    let galley = egui::WidgetText::from(text.into()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_w.max(16.0_f32),
        style,
    );
    painter.galley(pos, galley, color);
}

/// Paint a subtle empty-state card inside an unoccupied Ecosystem canvas lane.
fn paint_empty_lane_card(
    ui: &Ui,
    painter: &egui::Painter,
    center: Pos2,
    width: f32,
    max_h: f32,
    eyebrow_txt: &str,
    body_txt: &str,
    p: theme::Palette,
) {
    let max_w = (width - 22.0_f32).max(40.0_f32);
    let body_galley = egui::WidgetText::from(RichText::new(body_txt).size(11.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        max_w,
        egui::TextStyle::Small,
    );
    let card_h = (body_galley.size().y + 38.0_f32).clamp(62.0_f32, max_h.max(62.0_f32));
    let card_rect = Rect::from_center_size(center, vec2(width, card_h));
    painter.rect_filled(card_rect, 8, p.panel.gamma_multiply(0.55_f32));
    painter.rect_stroke(
        card_rect,
        8,
        Stroke::new(1.0_f32, p.border.gamma_multiply(0.75_f32)),
        egui::StrokeKind::Inside,
    );
    paint_truncated_text(
        ui,
        painter,
        pos2(card_rect.left() + 11.0_f32, card_rect.top() + 10.0_f32),
        RichText::new(eyebrow_txt).monospace().size(9.5_f32),
        max_w,
        egui::TextStyle::Small,
        p.muted,
    );
    painter.galley(
        pos2(card_rect.left() + 11.0_f32, card_rect.top() + 26.0_f32),
        body_galley,
        p.muted,
    );
}

/// Whether an event is a room-wide persona broadcast (`kind == "message"` with `target == "*"`).
fn is_room_broadcast_message(ev: &Value) -> bool {
    let target = s(ev, "target");
    s(ev, "kind") == "message"
        && (target == "*" || (target.is_empty() && s(&ev["body"], "to") == "*"))
}

/// Render an atomic single-line pill that wraps intact inside `horizontal_wrapped`
/// and gracefully truncates if wider than the row width (never squishing vertically).
fn ui_atomic_pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    font_size: f32,
    tooltip: Option<&str>,
) {
    let pad_x = 6.0_f32;
    let pad_y = 2.0_f32;
    let clip_cap = ui.clip_rect().width().clamp(88.0_f32, 296.0_f32);
    let max_pill_w = if ui.max_rect().width().is_finite() && ui.max_rect().width() >= 88.0_f32 {
        ui.max_rect().width().min(clip_cap)
    } else {
        clip_cap
    };
    let max_text_w = (max_pill_w - pad_x * 2.0_f32).max(16.0_f32);
    let rich = RichText::new(text).monospace().size(font_size).color(fg);
    let natural = egui::WidgetText::from(rich.clone()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let clipped = natural.size().x > max_text_w;
    let galley = if clipped {
        egui::WidgetText::from(rich).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_w,
            egui::FontSelection::Default,
        )
    } else {
        natural
    };
    let desired = vec2(
        (galley.size().x + pad_x * 2.0_f32).ceil().min(max_pill_w),
        (galley.size().y + pad_y * 2.0_f32).ceil(),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0_f32, fill);
    painter.rect_stroke(
        rect,
        5.0_f32,
        Stroke::new(0.75_f32, stroke),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.left() + pad_x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
    if let Some(tip) = tooltip {
        if clipped {
            resp.on_hover_text(format!("{text}\n{tip}"));
        } else {
            resp.on_hover_text(tip);
        }
    } else if clipped {
        resp.on_hover_text(text);
    }
}

/// Crisp `↑ dominant` or `↓ restrained` micro-pill widget for Mind Inspector and tooltips.
fn ui_pole_pill(ui: &mut Ui, chip: &PoleChip, p: theme::Palette) {
    let base = if chip.dominant {
        p.ink(TEAL)
    } else {
        p.ink(theme::ACCENT)
    };
    let arrow = if chip.dominant { "↑" } else { "↓" };
    let axis_name = title(&axis_lookup_key(&chip.axis));
    let text = match chip.value {
        Some(v) => format!("{arrow} {axis_name} {v:+.2}"),
        None => format!("{arrow} {axis_name}"),
    };
    let tip = if chip.dominant {
        format!("Dominant character pole: {}", chip.axis)
    } else {
        format!("Restrained character pole: {}", chip.axis)
    };
    ui_atomic_pill(
        ui,
        &text,
        base,
        base.gamma_multiply(0.11_f32),
        base.gamma_multiply(0.32_f32),
        11.0_f32,
        Some(&tip),
    );
}

/// Semantic workbench domain color for an installed autonomous CLI executable.
fn toolchain_domain_color(tool: &str) -> Color32 {
    let base = tool
        .rsplit('/')
        .next()
        .unwrap_or(tool)
        .trim()
        .to_ascii_lowercase();
    if base.starts_with("python")
        || base.starts_with("pip")
        || base.starts_with("py")
        || matches!(
            base.as_str(),
            "uv" | "ruff"
                | "mypy"
                | "black"
                | "flake8"
                | "jupyter"
                | "ipython"
                | "conda"
                | "poetry"
                | "pdm"
                | "hatch"
                | "flask"
                | "uvicorn"
                | "gunicorn"
        )
    {
        PULSE_SKY
    } else if matches!(
        base.as_str(),
        "node"
            | "npm"
            | "npx"
            | "yarn"
            | "pnpm"
            | "bun"
            | "deno"
            | "tsc"
            | "tsx"
            | "eslint"
            | "prettier"
            | "vite"
            | "esbuild"
            | "webpack"
            | "playwright"
            | "vitest"
            | "jest"
    ) {
        PULSE_EMERALD
    } else if matches!(
        base.as_str(),
        "cargo"
            | "rustc"
            | "rustfmt"
            | "rustup"
            | "clippy"
            | "gcc"
            | "g++"
            | "clang"
            | "clang++"
            | "cmake"
            | "make"
            | "ninja"
            | "meson"
            | "lld"
            | "gdb"
            | "go"
            | "zig"
            | "maturin"
            | "pkg-config"
    ) {
        theme::ACCENT
    } else if base.starts_with("kicad")
        || base.starts_with("freecad")
        || matches!(
            base.as_str(),
            "openscad"
                | "ngspice"
                | "spice"
                | "iverilog"
                | "verilator"
                | "yosys"
                | "gerbv"
                | "gmsh"
                | "calculix"
                | "ccx"
                | "blender"
                | "meshlab"
                | "povray"
        )
    {
        PULSE_GOLD
    } else if matches!(
        base.as_str(),
        "pandoc"
            | "pdflatex"
            | "xelatex"
            | "lualatex"
            | "typst"
            | "latexmk"
            | "gs"
            | "pdftoppm"
            | "pdfinfo"
            | "mutool"
            | "convert"
            | "magick"
            | "ffmpeg"
            | "ffprobe"
            | "sox"
            | "dot"
            | "graphviz"
            | "inkscape"
            | "rsvg-convert"
            | "d2"
            | "mmdc"
    ) {
        PURPLE
    } else {
        TEAL
    }
}

/// Paint a crisp `13×13px` 6-sided machined hex-socket workbench beacon.
fn paint_hex_socket_beacon(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let center = rect.center();
    let outer_r = (rect.width().min(rect.height()) * 0.46_f32).max(3.5_f32);
    let inner_r = outer_r * 0.56_f32;
    let hex_pts = |r: f32| -> Vec<Pos2> {
        (0..6)
            .map(|k| {
                let a = (k as f32) * (std::f32::consts::TAU / 6.0_f32) - std::f32::consts::FRAC_PI_6;
                center + vec2(a.cos() * r, a.sin() * r)
            })
            .collect()
    };
    let ink = p.ink(color);
    let outer = hex_pts(outer_r);
    let inner = hex_pts(inner_r);
    let body_fill = p
        .plinth
        .lerp_to_gamma(color, if dark { 0.28_f32 } else { 0.16_f32 });
    painter.add(egui::Shape::convex_polygon(
        outer.clone(),
        body_fill,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(outer, Stroke::new(1.15_f32, ink)));
    painter.add(egui::Shape::convex_polygon(
        inner.clone(),
        p.plinth,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(
        inner,
        Stroke::new(0.7_f32, p.hairline.lerp_to_gamma(ink, 0.35_f32)),
    ));
    let pin_col = p.ink(PULSE_EMERALD);
    painter.circle_filled(center, (outer_r * 0.27_f32).max(1.3_f32), pin_col);
    if dark {
        painter.circle_filled(
            center + vec2(0.45_f32, -0.45_f32),
            0.75_f32,
            Color32::from_rgb(245, 255, 248),
        );
    }
}

/// Paint a `3px` vertical Teal → Emerald workbench spine via a 4-vertex GPU mesh.
fn paint_workbench_spine(
    painter: &egui::Painter,
    rect: Rect,
    top_col: Color32,
    bot_col: Color32,
    inset: f32,
) {
    let x0 = rect.left() + 1.5_f32;
    let x1 = x0 + 3.0_f32;
    let y0 = rect.top() + inset;
    let y1 = rect.bottom() - inset;
    if y1 <= y0 + 2.0_f32 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(pos2(x0, y0), top_col);
    mesh.colored_vertex(pos2(x1, y0), top_col);
    mesh.colored_vertex(pos2(x1, y1), bot_col);
    mesh.colored_vertex(pos2(x0, y1), bot_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    let cap_x = (x0 + x1) * 0.5_f32;
    painter.circle_filled(pos2(cap_x, y0), 1.5_f32, top_col);
    painter.circle_filled(pos2(cap_x, y1), 1.5_f32, bot_col);
}

#[derive(Clone, Copy)]
struct ToolchainChipStyle {
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    dot: Option<Color32>,
    font_size: f32,
}

fn toolchain_pill(
    ui: &mut Ui,
    text: &str,
    style: ToolchainChipStyle,
    click_id: Option<egui::Id>,
    tooltip: Option<&str>,
) -> egui::Response {
    let rich = RichText::new(text)
        .monospace()
        .size(style.font_size)
        .color(style.fg);
    let pad_l = if style.dot.is_some() { 15.0_f32 } else { 7.0_f32 };
    let pad_r = 7.0_f32;
    let pad_y = 2.5_f32;
    let clip_cap = ui.clip_rect().width().clamp(88.0_f32, 320.0_f32);
    let max_row_w = if ui.max_rect().width().is_finite() && ui.max_rect().width() >= 88.0_f32 {
        ui.max_rect().width().min(clip_cap)
    } else {
        clip_cap
    };
    let max_text_w = (max_row_w - pad_l - pad_r).max(28.0_f32);
    let natural = egui::WidgetText::from(rich.clone()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let clipped = natural.size().x > max_text_w;
    let galley = if clipped {
        egui::WidgetText::from(rich).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_w,
            egui::FontSelection::Default,
        )
    } else {
        natural
    };
    let desired = vec2(
        (galley.size().x + pad_l + pad_r).ceil().min(max_row_w),
        (galley.size().y + pad_y * 2.0_f32).ceil(),
    );
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::hover());
    if let Some(id) = click_id {
        resp = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let hovered = click_id.is_some() && (resp.hovered() || resp.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0_f32, style.fill);
    painter.rect_stroke(
        rect,
        5.0_f32,
        Stroke::new(
            if hovered { 1.0_f32 } else { 0.8_f32 },
            if hovered { style.fg } else { style.stroke },
        ),
        egui::StrokeKind::Inside,
    );
    if let Some(dot_col) = style.dot {
        let dot_c = pos2(rect.left() + 7.5_f32, rect.center().y);
        painter.circle_filled(dot_c, 3.6_f32, dot_col.gamma_multiply(0.20_f32));
        painter.circle_filled(dot_c, 2.2_f32, dot_col);
    }
    painter.galley(
        pos2(
            rect.left() + pad_l,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        style.fg,
    );
    if let Some(tip) = tooltip {
        resp = resp.on_hover_text(tip);
    } else if clipped {
        resp = resp.on_hover_text(text);
    }
    resp
}

/// Live workspace-installed autonomous toolchain strip. Renders 0px on clean workspaces.
pub(super) fn toolchain_strip(
    ui: &mut Ui,
    tc: &ai_personas::neural::context::WorkspaceToolchain,
    id_salt: &str,
    max_pills: usize,
    compact: bool,
) {
    if tc.is_empty() {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let teal = p.ink(TEAL);
    let emerald = p.ink(PULSE_EMERALD);
    let has_venv_bin = tc.directories.iter().any(|d| d == ".venv/bin");
    let visible_dirs: Vec<&str> = tc
        .directories
        .iter()
        .map(String::as_str)
        .filter(|d| !(*d == ".venv" && has_venv_bin))
        .collect();
    let count_badge = if tc.total_tools > 0 {
        counted(tc.total_tools as u64, "tool", "tools")
    } else {
        counted(visible_dirs.len() as u64, "dir", "dirs")
    };
    let env_tooltip = format!(
        "Workspace-local autonomous toolchain shared by all personas in command.local (directory: \"workspace\").\n\
         • PATH prepends .bin, .venv/bin, .local/bin, .local/usr/bin, node_modules/.bin\n\
         • VIRTUAL_ENV is set when .venv exists\n\
         • LD_LIBRARY_PATH prepends .lib, .local/lib, .local/usr/lib\n\
         Active directories: {}",
        if tc.directories.is_empty() {
            "none".to_owned()
        } else {
            tc.directories.join(", ")
        },
    );
    let expand_id = ui.id().with(("toolchain-expand", id_salt));
    let expanded = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(expand_id).unwrap_or(false));
    let cap = max_pills.max(1);
    let can_expand = tc.tools.len() > cap;
    let shown_count = if expanded || !can_expand {
        tc.tools.len()
    } else {
        cap
    };
    let hidden_count = tc.total_tools.saturating_sub(shown_count);
    let unshown_cap = tc.total_tools.saturating_sub(tc.tools.len());

    let fill = if compact { p.field } else { p.panel };
    let radius = if compact { 6.0_f32 } else { 8.0_f32 };
    let margin = if compact {
        egui::Margin {
            left: 12,
            right: 9,
            top: 7,
            bottom: 7,
        }
    } else {
        egui::Margin {
            left: 14,
            right: 12,
            top: 9,
            bottom: 9,
        }
    };

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(radius)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                let (beacon_r, beacon_resp) =
                    ui.allocate_exact_size(vec2(13.0_f32, 13.0_f32), Sense::hover());
                paint_hex_socket_beacon(ui.painter(), beacon_r, TEAL, p, dark);
                beacon_resp.on_hover_text(&env_tooltip);

                ui.label(design::caption("Autonomous toolchain", teal))
                    .on_hover_text(&env_tooltip);
                theme::badge(ui, &count_badge, TEAL);

                if !visible_dirs.is_empty() {
                    let dir_size = if compact { 9.5_f32 } else { 10.5_f32 };
                    let path_joined = visible_dirs.join(" : ");
                    let pad_x = 6.5_f32;
                    let pad_y = 2.5_f32;
                    let tag_g = egui::WidgetText::from(
                        RichText::new("PATH").monospace().size(9.0_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        48.0_f32,
                        egui::TextStyle::Small,
                    );
                    let max_rail_w = ui.max_rect().width().max(110.0_f32);
                    let prefix_w = pad_x + tag_g.size().x + 11.0_f32;
                    let max_dirs_w = (max_rail_w - prefix_w - pad_x).max(40.0_f32);
                    let dirs_g = egui::WidgetText::from(
                        RichText::new(&path_joined).monospace().size(dir_size),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        max_dirs_w,
                        egui::TextStyle::Small,
                    );
                    let rail_w = (prefix_w + dirs_g.size().x + pad_x).ceil().min(max_rail_w);
                    let rail_h = (tag_g.size().y.max(dirs_g.size().y) + pad_y * 2.0_f32).ceil();
                    let (rail_r, rail_resp) =
                        ui.allocate_exact_size(vec2(rail_w, rail_h), Sense::hover());
                    let rp = ui.painter();
                    rp.rect_filled(rail_r, 4.5_f32, if dark { p.plinth } else { p.field });
                    rp.rect_stroke(
                        rail_r,
                        4.5_f32,
                        Stroke::new(0.8_f32, p.hairline),
                        egui::StrokeKind::Inside,
                    );
                    let tag_x = rail_r.left() + pad_x;
                    let tag_w = tag_g.size().x;
                    let tag_h = tag_g.size().y;
                    rp.galley(
                        pos2(tag_x, rail_r.center().y - tag_h * 0.5_f32),
                        tag_g,
                        teal.gamma_multiply(0.88_f32),
                    );
                    let sep_x = tag_x + tag_w + 5.5_f32;
                    rp.line_segment(
                        [
                            pos2(sep_x, rail_r.top() + 3.0_f32),
                            pos2(sep_x, rail_r.bottom() - 3.0_f32),
                        ],
                        Stroke::new(0.8_f32, p.hairline),
                    );
                    let dirs_h = dirs_g.size().y;
                    rp.galley(
                        pos2(sep_x + 5.5_f32, rail_r.center().y - dirs_h * 0.5_f32),
                        dirs_g,
                        p.text.lerp_to_gamma(p.muted, 0.34_f32),
                    );
                    rail_resp.on_hover_text(&env_tooltip);
                }
            });

            if !tc.tools.is_empty() {
                ui.add_space(if compact { 5.0_f32 } else { 7.0_f32 });
                let pill_font = if compact { 10.5_f32 } else { 11.0_f32 };
                let mut toggle_clicked = false;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
                    for tool in tc.tools.iter().take(shown_count) {
                        let dom_col = p.ink(toolchain_domain_color(tool));
                        let chip_fill = p
                            .field
                            .lerp_to_gamma(dom_col, if dark { 0.10_f32 } else { 0.06_f32 });
                        let chip_stroke = p
                            .border
                            .lerp_to_gamma(dom_col, if dark { 0.40_f32 } else { 0.32_f32 });
                        let chip_fg = p
                            .text
                            .lerp_to_gamma(dom_col, if dark { 0.24_f32 } else { 0.18_f32 });
                        toolchain_pill(
                            ui,
                            tool,
                            ToolchainChipStyle {
                                fg: chip_fg,
                                fill: chip_fill,
                                stroke: chip_stroke,
                                dot: Some(dom_col),
                                font_size: pill_font,
                            },
                            None,
                            None,
                        );
                    }
                    if can_expand {
                        let toggle_label = if expanded {
                            "Show fewer".to_owned()
                        } else {
                            format!("+{hidden_count} more")
                        };
                        let toggle_tip = if expanded {
                            format!(
                                "Show first {}",
                                counted(cap as u64, "workspace tool", "workspace tools")
                            )
                        } else {
                            format!(
                                "Show all {} listed",
                                counted(tc.tools.len() as u64, "workspace tool", "workspace tools")
                            )
                        };
                        if toolchain_pill(
                            ui,
                            &toggle_label,
                            ToolchainChipStyle {
                                fg: p.text,
                                fill: p.header,
                                stroke: p.border,
                                dot: None,
                                font_size: pill_font,
                            },
                            Some(expand_id.with("toggle")),
                            Some(&toggle_tip),
                        )
                        .clicked()
                        {
                            toggle_clicked = true;
                        }
                    }
                    if (!can_expand || expanded) && unshown_cap > 0 {
                        ui.label(
                            RichText::new(format!("+{unshown_cap} additional"))
                                .monospace()
                                .size(pill_font)
                                .color(p.muted),
                        )
                        .on_hover_text(format!(
                            "Showing the first {} of {} discovered executables in this workspace",
                            tc.tools.len(),
                            tc.total_tools
                        ));
                    }
                });
                if toggle_clicked {
                    ui.ctx().data_mut(|d| d.insert_temp(expand_id, !expanded));
                }
            }
        });

    let rect = frame_resp.response.rect;
    design::specimen_card_chrome(ui.painter(), rect, radius, None, p, dark);
    let inset = 6.0_f32.min((rect.height() * 0.25_f32).max(2.0_f32));
    paint_workbench_spine(ui.painter(), rect, teal, emerald, inset);
}

/// Inner copper / plane Gerber layer extensions (`g1`, `g2`, `gp1`, `gl2`, …).
pub(super) fn is_numbered_gerber_ext(ext: &str) -> bool {
    let rest = ext
        .strip_prefix("gp")
        .or_else(|| ext.strip_prefix("gl"))
        .or_else(|| ext.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Color-coded short format tag for deliverables and artifacts.
pub(super) fn format_pill(path: &str) -> (&'static str, Color32) {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "txt" | "rst" => ("MD", TEAL),
        "py" | "rs" | "js" | "ts" | "sh" | "c" | "cpp" | "h" => ("CODE", theme::BLUE),
        "json" | "csv" | "tsv" | "yaml" | "yml" | "toml" => ("DATA", PURPLE),
        "pdf" | "html" | "htm" => ("DOC", theme::ACCENT),
        "stl" | "scad" | "obj" | "step" | "stp" | "dxf" => ("CAD", theme::GREEN),
        "gbr" | "ger" | "gerber" | "gbrjob" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo"
        | "gtp" | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" => {
            ("CAM", Color32::from_rgb(82, 206, 152))
        }
        other if is_numbered_gerber_ext(other) => ("CAM", Color32::from_rgb(82, 206, 152)),
        "kicad_sch" | "kicad_pcb" | "kicad_pro" | "kicad_mod" | "kicad_sym" | "cir" | "spice"
        | "net" => ("EDA", Color32::from_rgb(238, 178, 88)),
        "png" | "jpg" | "jpeg" | "svg" | "webp" => ("IMG", Color32::from_rgb(219, 134, 158)),
        "zip" | "tar" | "gz" => ("ZIP", Color32::from_rgb(230, 180, 96)),
        _ => ("FILE", Color32::from_rgb(160, 166, 172)),
    }
}

/// Active evaluation for a persona (latest contextual evaluation in the selected
/// or most recent activity, falling back to active baseline).
pub(super) fn persona_live_eval<'a>(
    app: &'a App,
    person: &str,
    work_filter: Option<&str>,
) -> (Option<&'a Evaluation>, Option<&'a Evaluation>, &'static str, &'static str) {
    let baseline = app.snapshot.characters.get(person).map(|c| &c.baseline);
    let parts = app.records("participation");
    let indices = app
        .home_index
        .participations
        .get(person)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for &idx in indices {
        let Some(part) = parts.get(idx).map(|r| &r["body"]) else {
            continue;
        };
        let work = s(part, "work");
        if work_filter.is_some_and(|w| w != work) {
            continue;
        }
        let prov = app
            .snapshot
            .appraisal_provenance
            .get(&(work.to_owned(), person.to_owned()));
        let basis = prov.and_then(|v| v["basis"].as_str()).unwrap_or("");
        let method = prov.and_then(|v| v["method"].as_str()).unwrap_or("");
        if basis == "contextual" {
            if let Some(eval_ref) = part["last_evaluation"].as_str() {
                if let Some(eval) = app.snapshot.evaluations.get(eval_ref) {
                    let label = if method == "pre_decision_appraisal" {
                        "Pre-decision appraisal"
                    } else {
                        "Contextual"
                    };
                    return (Some(eval), baseline, "contextual", label);
                }
            }
        }
    }
    if baseline.is_some() {
        (baseline, baseline, "baseline", "Baseline")
    } else {
        let person_running = app.snapshot.active.iter().any(|c| c["actor"] == person)
            || app
                .snapshot
                .active_effects
                .iter()
                .any(|e| e["actor"] == person && e["state"] == "dispatched")
            || match &app.runner_observation {
                ai_personas::neural::live::RunnerObservation::Observed { workers, .. } => {
                    workers.contains_key(person)
                }
                _ => false,
            };
        if person_running {
            (None, None, "pending", "Initializing")
        } else {
            (None, None, "pending", "Pending")
        }
    }
}

/// Top N strongest inclination axes for a persona, sorted by magnitude/positive drive.
pub(super) fn top_drives(eval: &Evaluation, count: usize) -> Vec<(String, f64)> {
    let mut pairs: Vec<(String, f64)> = eval
        .outputs
        .iter()
        .map(|(k, v)| (k.clone(), v.value))
        .collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
    pairs.truncate(count);
    pairs
}

/// Strongest live contextual shifts versus baseline, falling back to top baseline drives.
fn contextual_shifts(
    live: &Evaluation,
    baseline: Option<&Evaluation>,
    count: usize,
) -> Vec<(String, f64, Option<f64>)> {
    if let Some(base) = baseline {
        let mut shifts: Vec<(String, f64, f64)> = live
            .outputs
            .iter()
            .filter_map(|(k, v)| {
                let bv = base.outputs.get(k).map(|o| o.value)?;
                let delta = v.value - bv;
                (delta.abs() >= 0.005_f64).then(|| (k.clone(), v.value, delta))
            })
            .collect();
        if !shifts.is_empty() {
            shifts.sort_by(|a, b| {
                b.2.abs()
                    .total_cmp(&a.2.abs())
                    .then_with(|| b.1.total_cmp(&a.1))
            });
            shifts.truncate(count);
            return shifts
                .into_iter()
                .map(|(k, v, d)| (k, v, Some(d)))
                .collect();
        }
    }
    top_drives(live, count)
        .into_iter()
        .map(|(k, v)| (k, v, None))
        .collect()
}

/// Latest recorded continuation purpose or reason for a persona (optionally scoped to an activity).
fn persona_latest_intention<'a>(
    app: &'a App,
    person: &str,
    work_filter: Option<&str>,
) -> Option<(&'static str, &'static str, &'a str, &'a str)> {
    let parts = app.records("participation");
    let indices = app
        .home_index
        .participations
        .get(person)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for &idx in indices {
        let Some(part) = parts.get(idx).map(|r| &r["body"]) else {
            continue;
        };
        let work = s(part, "work");
        if work_filter.is_some_and(|w| w != work) {
            continue;
        }
        let cont = &part["continuation"];
        let purpose = cont["purpose"]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let reason = cont["reason"]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let state = app.home_membership_state(part);
        let (field_label, note) = match state {
            "Chose to wait" | "Stopped" | "Resume requested" => match (reason, purpose) {
                (Some(r_txt), _) => ("Recorded reason", r_txt),
                (None, Some(p_txt)) => ("Recorded purpose", p_txt),
                (None, None) => continue,
            },
            _ => match (purpose, reason) {
                (Some(p_txt), _) => ("Recorded purpose", p_txt),
                (None, Some(r_txt)) => ("Recorded reason", r_txt),
                (None, None) => continue,
            },
        };
        let work_title = app
            .home_index
            .activity(work)
            .map(|a| a.title.as_str())
            .unwrap_or(work);
        return Some((state, field_label, note, work_title));
    }
    None
}

const VAD_VALENCE_NEG: Color32 = Color32::from_rgb(122, 134, 214);
const VAD_VALENCE_POS: Color32 = Color32::from_rgb(232, 178, 86);
const VAD_AROUSAL_NEG: Color32 = Color32::from_rgb(92, 192, 186);
const VAD_AROUSAL_POS: Color32 = Color32::from_rgb(236, 124, 114);
const VAD_DOMINANCE_NEG: Color32 = Color32::from_rgb(168, 136, 224);
const VAD_DOMINANCE_POS: Color32 = Color32::from_rgb(102, 168, 236);

/// Real recorded contextual VAD features (`Some(f64)` per channel; never fabricated).
#[derive(Clone, Copy, Debug)]
struct ContextualVad {
    valence: Option<f64>,
    arousal: Option<f64>,
    dominance: Option<f64>,
}

impl ContextualVad {
    fn from_eval(eval: Option<&Evaluation>, basis_code: &str) -> Option<Self> {
        if basis_code != "contextual" {
            return None;
        }
        let ev = eval?;
        let read = |key: &str| {
            ev.appraisal
                .features
                .get(key)
                .and_then(|f| f.value)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(-1.0_f64, 1.0_f64))
        };
        let valence = read("valence");
        let arousal = read("arousal");
        let dominance = read("dominance");
        if valence.is_none() && arousal.is_none() && dominance.is_none() {
            return None;
        }
        Some(Self {
            valence,
            arousal,
            dominance,
        })
    }
}

fn vad_polarity_color(val: f64, neg: Color32, pos: Color32, p: theme::Palette) -> Color32 {
    p.ink(if val >= 0.0_f64 { pos } else { neg })
}

fn paint_arc_stroke(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    a0: f32,
    a1: f32,
    stroke: Stroke,
) {
    let span = a1 - a0;
    if radius <= 0.5_f32 || span.abs() < 1e-4_f32 {
        return;
    }
    let steps = ((radius * span.abs() / 6.0_f32).ceil() as usize).clamp(10, 64);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = a0 + span * t;
        pts.push(center + vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

/// Paint real-data-only VAD Emotional Weather bezel arcs around a persona sigil.
/// Only recorded `Some(f64)` contextual channels are painted; absent channels are omitted.
fn paint_vad_weather_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    vad: ContextualVad,
    dimmed: bool,
    p: theme::Palette,
) {
    let half_span = 0.80_f32;
    let track_col = p
        .hairline
        .gamma_multiply(if dimmed { 0.28_f32 } else { 0.68_f32 });
    let channels: [(Option<f64>, f32, Color32, Color32); 3] = [
        (
            vad.valence,
            -std::f32::consts::FRAC_PI_2,
            VAD_VALENCE_NEG,
            VAD_VALENCE_POS,
        ),
        (
            vad.arousal,
            std::f32::consts::FRAC_PI_6,
            VAD_AROUSAL_NEG,
            VAD_AROUSAL_POS,
        ),
        (
            vad.dominance,
            5.0_f32 * std::f32::consts::FRAC_PI_6,
            VAD_DOMINANCE_NEG,
            VAD_DOMINANCE_POS,
        ),
    ];
    for (opt_val, mid_a, neg_col, pos_col) in channels {
        let Some(val) = opt_val else {
            continue;
        };
        paint_arc_stroke(
            painter,
            center,
            radius,
            mid_a - half_span,
            mid_a + half_span,
            Stroke::new(0.9_f32, track_col),
        );
        let (mc, ms) = (mid_a.cos(), mid_a.sin());
        painter.line_segment(
            [
                center + vec2(mc * (radius - 1.4_f32), ms * (radius - 1.4_f32)),
                center + vec2(mc * (radius + 1.4_f32), ms * (radius + 1.4_f32)),
            ],
            Stroke::new(0.8_f32, p.muted.gamma_multiply(if dimmed { 0.30_f32 } else { 0.60_f32 })),
        );
        let col = vad_polarity_color(val, neg_col, pos_col, p)
            .gamma_multiply(if dimmed { 0.42_f32 } else { 0.94_f32 });
        let target_a = mid_a + (val as f32) * half_span;
        if val.abs() >= 0.03_f64 {
            paint_arc_stroke(
                painter,
                center,
                radius,
                mid_a,
                target_a,
                Stroke::new(2.0_f32, col),
            );
        }
        let tip = center + vec2(target_a.cos() * radius, target_a.sin() * radius);
        painter.circle_filled(tip, 1.75_f32, col);
    }
}

/// Real-data-only compact VAD Emotional Weather tri-meter for the Docked Mind Lens.
fn ui_mind_vad_strip(ui: &mut Ui, vad: ContextualVad, p: theme::Palette, dark: bool) {
    let mut rows: Vec<(&'static str, &'static str, f64, Color32, Color32, &'static str)> =
        Vec::with_capacity(3);
    if let Some(v) = vad.valence {
        rows.push((
            "V",
            "Valence",
            v,
            VAD_VALENCE_NEG,
            VAD_VALENCE_POS,
            if v >= 0.15_f64 {
                "Positive affective tone"
            } else if v <= -0.15_f64 {
                "Strained affective tone"
            } else {
                "Balanced affective tone"
            },
        ));
    }
    if let Some(a) = vad.arousal {
        rows.push((
            "A",
            "Arousal",
            a,
            VAD_AROUSAL_NEG,
            VAD_AROUSAL_POS,
            if a >= 0.15_f64 {
                "Elevated activation"
            } else if a <= -0.15_f64 {
                "Calm activation"
            } else {
                "Steady activation"
            },
        ));
    }
    if let Some(d) = vad.dominance {
        rows.push((
            "D",
            "Dominance",
            d,
            VAD_DOMINANCE_NEG,
            VAD_DOMINANCE_POS,
            if d >= 0.15_f64 {
                "High perceived agency"
            } else if d <= -0.15_f64 {
                "Receptive / constrained agency"
            } else {
                "Equilibrated agency"
            },
        ));
    }
    if rows.is_empty() {
        return;
    }

    let frame_resp = egui::Frame::new()
        .fill(if dark { p.plinth } else { p.field })
        .stroke(Stroke::new(0.9_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let box_w = ui.available_width();
            ui.set_width(box_w);
            ui.set_max_width(box_w);
            ui.horizontal(|ui| {
                ui.label(design::caption("VAD weather", p.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Recorded appraisal")
                            .monospace()
                            .size(9.0_f32)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(3.0_f32);
            let cols = rows.len().max(1);
            let col_gap = 8.0_f32;
            let col_w = ((box_w - col_gap * (cols - 1) as f32) / cols as f32).max(60.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = col_gap;
                for (short, name, val, neg_col, pos_col, desc) in rows {
                    let col = vad_polarity_color(val, neg_col, pos_col, p);
                    let tip = format!("{name}: {val:+.2} · {desc}");
                    let cell_resp = ui
                        .vertical(|ui| {
                            ui.set_width(col_w);
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(if col_w >= 110.0_f32 { name } else { short })
                                        .size(10.5_f32)
                                        .color(p.muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!("{val:+.2}"))
                                                .monospace()
                                                .size(10.0_f32)
                                                .strong()
                                                .color(col),
                                        );
                                    },
                                );
                            });
                            let (br, _) =
                                ui.allocate_exact_size(vec2(col_w, 6.0_f32), Sense::hover());
                            let bp = ui.painter();
                            bp.rect_filled(br, 3.0_f32, p.panel);
                            bp.rect_stroke(
                                br,
                                3.0_f32,
                                Stroke::new(0.6_f32, p.hairline),
                                egui::StrokeKind::Inside,
                            );
                            let mid = br.center().x;
                            let frac = (val as f32).clamp(-1.0_f32, 1.0_f32);
                            let half = col_w * 0.5_f32;
                            let fill_r = if frac >= 0.0_f32 {
                                Rect::from_min_max(
                                    pos2(mid, br.top() + 0.5_f32),
                                    pos2(mid + frac * half, br.bottom() - 0.5_f32),
                                )
                            } else {
                                Rect::from_min_max(
                                    pos2(mid + frac * half, br.top() + 0.5_f32),
                                    pos2(mid, br.bottom() - 0.5_f32),
                                )
                            };
                            if fill_r.width() >= 1.0_f32 {
                                bp.rect_filled(fill_r, 2.5_f32, col);
                            }
                            bp.vline(mid, br.y_range(), Stroke::new(1.0_f32, p.border));
                            bp.circle_filled(pos2(mid + frac * half, br.center().y), 2.0_f32, col);
                        })
                        .response;
                    cell_resp.on_hover_text(tip);
                }
            });
        })
        .response;
    design::specimen_card_chrome(ui.painter(), frame_resp.rect, 6.0_f32, None, p, dark);
}

/// Zero-banding 2-ring GPU `egui::Mesh` radial focal glow with smooth quadratic falloff.
fn paint_radial_glow_mesh(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    inner_color: Color32,
    segments: usize,
) {
    if radius <= 1.0_f32 || inner_color.a() == 0 {
        return;
    }
    let n = segments.clamp(16, 48);
    let mid_r = radius * 0.42_f32;
    let mid_color = inner_color.gamma_multiply(0.36_f32);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, inner_color);
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32;
        mesh.colored_vertex(center + vec2(a.cos() * mid_r, a.sin() * mid_r), mid_color);
    }
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32;
        mesh.colored_vertex(
            center + vec2(a.cos() * radius, a.sin() * radius),
            Color32::TRANSPARENT,
        );
    }
    let n_u32 = n as u32;
    for i in 0..n_u32 {
        let next = (i + 1) % n_u32;
        let in0 = 1 + i;
        let in1 = 1 + next;
        let out0 = 1 + n_u32 + i;
        let out1 = 1 + n_u32 + next;
        mesh.add_triangle(0, in0, in1);
        mesh.add_triangle(in0, out0, out1);
        mesh.add_triangle(in0, out1, in1);
    }
    painter.add(mesh);
}

/// Tactile physical-card elevation shadow over dark basalt or archival rag paper.
fn paint_card_shadow(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    elevated: bool,
    dark: bool,
) {
    if dark {
        painter.rect_filled(
            rect.translate(vec2(0.0_f32, if elevated { 3.0_f32 } else { 2.0_f32 }))
                .expand(if elevated { 1.1_f32 } else { 0.5_f32 }),
            radius + 1.0_f32,
            Color32::from_rgba_unmultiplied(0, 0, 0, if elevated { 76 } else { 50 }),
        );
        painter.rect_filled(
            rect.translate(vec2(0.0_f32, 1.0_f32)),
            radius,
            Color32::from_rgba_unmultiplied(0, 0, 0, if elevated { 58 } else { 38 }),
        );
    } else {
        painter.rect_filled(
            rect.translate(vec2(0.0_f32, if elevated { 3.5_f32 } else { 2.2_f32 }))
                .expand(if elevated { 1.3_f32 } else { 0.7_f32 }),
            radius + 1.0_f32,
            Color32::from_rgba_unmultiplied(36, 31, 24, if elevated { 16 } else { 10 }),
        );
        painter.rect_filled(
            rect.translate(vec2(0.0_f32, 1.0_f32)),
            radius,
            Color32::from_rgba_unmultiplied(36, 31, 24, if elevated { 20 } else { 13 }),
        );
    }
}

/// 3-tier observatory stage reticle: `96px` coordinate hairlines, `+` crosshairs,
/// 2 astrolabe horizon arcs, and 4 corner registration fiducials.
fn paint_observatory_reticle(
    painter: &egui::Painter,
    rect: Rect,
    p: theme::Palette,
    dark: bool,
) {
    let step = 96.0_f32;
    let origin_x = rect.left() + 48.0_f32;
    let origin_y = rect.top() + 42.0_f32;
    let grid_stroke = Stroke::new(
        0.65_f32,
        p.hairline.gamma_multiply(if dark { 0.44_f32 } else { 0.72_f32 }),
    );
    let cross_stroke = Stroke::new(
        0.85_f32,
        p.muted.gamma_multiply(if dark { 0.24_f32 } else { 0.28_f32 }),
    );

    let mut xs = Vec::new();
    let mut x = origin_x;
    while x < rect.right() - 12.0_f32 {
        painter.vline(x, rect.y_range(), grid_stroke);
        xs.push(x);
        x += step;
    }
    let mut ys = Vec::new();
    let mut y = origin_y;
    while y < rect.bottom() - 12.0_f32 {
        painter.hline(rect.x_range(), y, grid_stroke);
        ys.push(y);
        y += step;
    }

    // Tier 2: `+` crosshairs at every 96px intersection
    let arm = 3.5_f32;
    let inner = rect.shrink(12.0_f32);
    for &gx in &xs {
        for &gy in &ys {
            let pt = pos2(gx, gy);
            if inner.contains(pt) {
                painter.line_segment(
                    [pos2(gx - arm, gy), pos2(gx + arm, gy)],
                    cross_stroke,
                );
                painter.line_segment(
                    [pos2(gx, gy - arm), pos2(gx, gy + arm)],
                    cross_stroke,
                );
            }
        }
    }

    // Tier 3a: 2 subtle concentric astrolabe horizon arcs
    let arc_origin = pos2(rect.center().x, rect.bottom() + rect.width() * 0.44_f32);
    let r_outer = rect.width() * 0.44_f32 + rect.height() * 0.78_f32;
    let r_inner = rect.width() * 0.44_f32 + rect.height() * 0.36_f32;
    let half_w = rect.width() * 0.5_f32;
    let half_angle = (half_w / r_inner.max(1.0_f32)).clamp(0.15_f32, 0.92_f32).asin() + 0.06_f32;
    let a0 = -std::f32::consts::FRAC_PI_2 - half_angle;
    let a1 = -std::f32::consts::FRAC_PI_2 + half_angle;
    let outer_arc_col = p.amber.gamma_multiply(if dark { 0.14_f32 } else { 0.18_f32 });
    paint_arc_stroke(
        painter,
        arc_origin,
        r_outer,
        a0,
        a1,
        Stroke::new(0.85_f32, outer_arc_col),
    );
    let tick_step = 0.085_f32;
    let mut ta = a0 + tick_step * 0.5_f32;
    while ta < a1 {
        let (ca, sa) = (ta.cos(), ta.sin());
        painter.line_segment(
            [
                arc_origin + vec2(ca * (r_outer - 2.6_f32), sa * (r_outer - 2.6_f32)),
                arc_origin + vec2(ca * (r_outer + 2.6_f32), sa * (r_outer + 2.6_f32)),
            ],
            Stroke::new(0.75_f32, outer_arc_col),
        );
        ta += tick_step;
    }
    paint_arc_stroke(
        painter,
        arc_origin,
        r_inner,
        a0,
        a1,
        Stroke::new(
            0.75_f32,
            p.muted.gamma_multiply(if dark { 0.14_f32 } else { 0.17_f32 }),
        ),
    );

    // Tier 3b: 4 corner optical registration fiducials
    let inset = 7.5_f32;
    let fid_arm = 11.0_f32;
    let fid_col = p.muted.gamma_multiply(if dark { 0.34_f32 } else { 0.42_f32 });
    let fid_stroke = Stroke::new(1.0_f32, fid_col);
    let l = rect.left() + inset;
    let r = rect.right() - inset;
    let t = rect.top() + inset;
    let b = rect.bottom() - inset;
    for (cx, cy, dx, dy) in [
        (l, t, 1.0_f32, 1.0_f32),
        (r, t, -1.0_f32, 1.0_f32),
        (l, b, 1.0_f32, -1.0_f32),
        (r, b, -1.0_f32, -1.0_f32),
    ] {
        let corner = pos2(cx, cy);
        painter.line_segment([corner, pos2(cx + dx * fid_arm, cy)], fid_stroke);
        painter.line_segment([corner, pos2(cx, cy + dy * fid_arm)], fid_stroke);
        painter.circle_filled(
            pos2(cx + dx * 3.0_f32, cy + dy * 3.0_f32),
            1.15_f32,
            fid_col,
        );
    }
}

/// Swiss numbered lane plate (`01 PERSONA MINDS`, `02 ACTIVE WORK`, `03 DELIVERIES & OUTPUTS`).
fn paint_lane_plate(
    ui: &Ui,
    painter: &egui::Painter,
    plate_rect: Rect,
    number: &str,
    heading: &str,
    accent: Color32,
    p: theme::Palette,
) {
    let ink = p.ink(accent);
    let num_w = 19.0_f32;
    let num_h = 15.0_f32;
    let num_r = Rect::from_min_size(
        pos2(plate_rect.left(), plate_rect.center().y - num_h * 0.5_f32),
        vec2(num_w, num_h),
    );
    painter.rect_filled(num_r, 3.5_f32, ink.gamma_multiply(0.14_f32));
    painter.rect_stroke(
        num_r,
        3.5_f32,
        Stroke::new(0.8_f32, ink.gamma_multiply(0.38_f32)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        num_r.center(),
        egui::Align2::CENTER_CENTER,
        number,
        FontId::monospace(9.0_f32),
        ink,
    );

    let text_x = num_r.right() + 6.0_f32;
    let max_text_w = (plate_rect.right() - text_x - 4.0_f32).max(24.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(heading)
            .monospace()
            .size(9.5_f32)
            .extra_letter_spacing(0.9_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let text_end = text_x + galley.size().x;
    painter.galley(
        pos2(text_x, plate_rect.center().y - galley.size().y * 0.5_f32),
        galley,
        p.muted.lerp_to_gamma(p.text, 0.24_f32),
    );

    let rule_start = text_end + 8.0_f32;
    if plate_rect.right() - rule_start >= 10.0_f32 {
        let cy = plate_rect.center().y;
        let rule_stroke = Stroke::new(0.8_f32, p.hairline.lerp_to_gamma(ink, 0.22_f32));
        painter.line_segment([pos2(rule_start, cy), pos2(plate_rect.right(), cy)], rule_stroke);
        painter.line_segment(
            [
                pos2(plate_rect.right(), cy - 2.2_f32),
                pos2(plate_rect.right(), cy + 2.2_f32),
            ],
            rule_stroke,
        );
    }
}

fn cubic_bezier_pt(ctrl: [Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0_f32 - t;
    let uu = u * u;
    let tt = t * t;
    pos2(
        uu * u * ctrl[0].x
            + 3.0_f32 * uu * t * ctrl[1].x
            + 3.0_f32 * u * tt * ctrl[2].x
            + tt * t * ctrl[3].x,
        uu * u * ctrl[0].y
            + 3.0_f32 * uu * t * ctrl[1].y
            + 3.0_f32 * u * tt * ctrl[2].y
            + tt * t * ctrl[3].y,
    )
}

#[derive(Clone, Copy)]
struct SynapticStyle {
    src_color: Color32,
    dst_color: Color32,
    width: f32,
    alpha: f32,
    bloom_alpha: f32,
    dashed: bool,
    chevron: bool,
    active_phase: Option<f32>,
    dark: bool,
    port_bg: Color32,
}

/// Luminous 24-step hue-blended cubic Bezier synaptic thread with under-bloom,
/// calligraphic directional chevron, edge port sockets, and active-only energy beads.
fn paint_synaptic_curve(painter: &egui::Painter, ctrl: [Pos2; 4], style: SynapticStyle) {
    const STEPS: usize = 24;
    let pts: [Pos2; STEPS + 1] =
        std::array::from_fn(|i| cubic_bezier_pt(ctrl, i as f32 / STEPS as f32));

    // 1. Under-bloom atmospheric halo
    if style.bloom_alpha > 0.005_f32 {
        let bloom_w = (style.width * 2.8_f32).clamp(4.2_f32, 8.2_f32);
        let theme_scale = if style.dark { 1.0_f32 } else { 0.65_f32 };
        for i in 0..STEPS {
            let t = (i as f32 + 0.5_f32) / STEPS as f32;
            let col = style
                .src_color
                .lerp_to_gamma(style.dst_color, t)
                .gamma_multiply(style.bloom_alpha * theme_scale);
            painter.line_segment([pts[i], pts[i + 1]], Stroke::new(bloom_w, col));
        }
    }

    // 2. 24-step hue-blended core thread (solid or crisp gradient dash)
    for i in 0..STEPS {
        let t = (i as f32 + 0.5_f32) / STEPS as f32;
        let col = style
            .src_color
            .lerp_to_gamma(style.dst_color, t)
            .gamma_multiply(style.alpha);
        if style.dashed {
            let seg_end = pts[i] + (pts[i + 1] - pts[i]) * 0.62_f32;
            painter.line_segment([pts[i], seg_end], Stroke::new(style.width, col));
        } else {
            painter.line_segment([pts[i], pts[i + 1]], Stroke::new(style.width, col));
        }
    }

    // 3. Calligraphic directional chevron nib
    if style.chevron && style.alpha >= 0.16_f32 {
        let idx = 18;
        let delta = pts[idx + 1] - pts[idx - 1];
        let len = delta.length();
        if len > 0.01_f32 {
            let dir = delta / len;
            let perp = vec2(-dir.y, dir.x);
            let pt = pts[idx];
            let chev_len = (4.2_f32 + style.width * 0.75_f32).clamp(4.8_f32, 7.6_f32);
            let wing = (2.8_f32 + style.width * 0.55_f32).clamp(3.2_f32, 5.4_f32);
            let tip = pt + dir * (chev_len * 0.55_f32);
            let notch = pt - dir * (chev_len * 0.18_f32);
            let wl = pt - dir * (chev_len * 0.45_f32) + perp * wing;
            let wr = pt - dir * (chev_len * 0.45_f32) - perp * wing;
            let chev_col = style
                .src_color
                .lerp_to_gamma(style.dst_color, 0.75_f32)
                .gamma_multiply((style.alpha * 1.08_f32).min(1.0_f32));
            let mut nib = egui::Mesh::default();
            nib.colored_vertex(tip, chev_col);
            nib.colored_vertex(wl, chev_col);
            nib.colored_vertex(notch, chev_col);
            nib.colored_vertex(wr, chev_col);
            nib.add_triangle(0, 1, 2);
            nib.add_triangle(0, 2, 3);
            painter.add(nib);
        }
    }

    // 4. Edge port sockets on source & destination edges
    let port_alpha = (style.alpha * 1.05_f32).min(1.0_f32);
    let src_r = (style.width * 0.90_f32 + 1.3_f32).clamp(2.2_f32, 3.6_f32);
    let dst_r = (style.width * 1.00_f32 + 1.5_f32).clamp(2.4_f32, 4.0_f32);
    painter.circle_filled(ctrl[0], src_r + 1.0_f32, style.port_bg);
    painter.circle_stroke(
        ctrl[0],
        src_r,
        Stroke::new(1.0_f32, style.src_color.gamma_multiply(port_alpha)),
    );
    painter.circle_filled(
        ctrl[0],
        src_r * 0.48_f32,
        style.src_color.gamma_multiply(port_alpha),
    );
    painter.circle_filled(ctrl[3], dst_r + 1.0_f32, style.port_bg);
    painter.circle_stroke(
        ctrl[3],
        dst_r,
        Stroke::new(1.15_f32, style.dst_color.gamma_multiply(port_alpha)),
    );
    if !style.dashed {
        painter.circle_filled(
            ctrl[3],
            dst_r * 0.52_f32,
            style.dst_color.gamma_multiply(port_alpha),
        );
    }

    // 5. Active-only luminous energy beads (None = 0Hz idle)
    if let Some(phase) = style.active_phase {
        let glint_col = if style.dark {
            Color32::from_rgb(255, 252, 244)
        } else {
            Color32::WHITE
        };
        for offset in [0.0_f32, 0.5_f32] {
            let t = (phase + offset).rem_euclid(1.0_f32);
            let edge_fade = (t / 0.08_f32)
                .min((1.0_f32 - t) / 0.08_f32)
                .clamp(0.0_f32, 1.0_f32);
            let bp = cubic_bezier_pt(ctrl, t);
            let bc = style.src_color.lerp_to_gamma(style.dst_color, t);
            painter.circle_filled(bp, 5.2_f32, bc.gamma_multiply(0.24_f32 * edge_fade));
            painter.circle_filled(bp, 2.4_f32, bc.gamma_multiply(0.95_f32 * edge_fade));
            painter.circle_filled(bp, 1.1_f32, glint_col.gamma_multiply(0.92_f32 * edge_fade));
        }
    }
}

/// Compact `×{count}` micro-pill seated at the apex of a peer collaboration arc.
fn paint_arc_count_pill(
    ui: &Ui,
    painter: &egui::Painter,
    apex: Pos2,
    count: usize,
    tint: Color32,
    alpha: f32,
    p: theme::Palette,
) -> Rect {
    let label = format!("×{count}");
    let galley = egui::WidgetText::from(RichText::new(label).monospace().size(8.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        48.0_f32,
        egui::TextStyle::Small,
    );
    let pill_w = (galley.size().x + 7.0_f32).max(18.0_f32);
    let pill_h = 13.0_f32;
    let min_cx = painter.clip_rect().left() + 4.0_f32 + pill_w * 0.5_f32;
    let cx = apex.x.max(min_cx);
    let pill_rect = Rect::from_center_size(pos2(cx, apex.y), vec2(pill_w, pill_h));
    let bg = p.panel.lerp_to_gamma(tint, 0.14_f32 * alpha.clamp(0.2_f32, 1.0_f32));
    let border_col = tint.gamma_multiply((alpha * 0.80_f32).clamp(0.24_f32, 0.90_f32));
    // Keep count text fully opaque and WCAG-resolved against the actual pill background.
    let text_col = if alpha >= 0.65_f32 {
        p.ink_on(tint, bg)
    } else {
        p.ink_on(p.muted, bg)
    };
    painter.rect_filled(pill_rect, 4.0_f32, bg);
    painter.rect_stroke(
        pill_rect,
        4.0_f32,
        Stroke::new(0.8_f32, border_col),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            pill_rect.center().x - galley.size().x * 0.5_f32,
            pill_rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        text_col,
    );
    pill_rect
}

/// Honest green concentric geometric Verified Seal Medallion (paint STRICTLY ONLY when `all_passed()`).
fn paint_verified_seal_medallion(
    painter: &egui::Painter,
    center: Pos2,
    diameter: f32,
    p: theme::Palette,
    dark: bool,
) {
    let green_ink = p.ink(theme::GREEN);
    let outer_r = diameter * 0.5_f32;
    let inner_r = (outer_r - 2.2_f32).max(2.5_f32);
    let wash = p
        .panel
        .lerp_to_gamma(theme::GREEN, if dark { 0.22_f32 } else { 0.14_f32 });
    painter.circle_filled(center, outer_r, wash);
    painter.circle_stroke(center, outer_r, Stroke::new(1.15_f32, green_ink));
    painter.circle_stroke(
        center,
        inner_r,
        Stroke::new(0.65_f32, green_ink.gamma_multiply(0.60_f32)),
    );
    let s = inner_r * 0.60_f32;
    painter.add(egui::Shape::line(
        vec![
            center + vec2(-s * 0.82_f32, s * 0.06_f32),
            center + vec2(-s * 0.18_f32, s * 0.68_f32),
            center + vec2(s * 0.88_f32, -s * 0.58_f32),
        ],
        Stroke::new(1.45_f32, green_ink),
    ));
}

/// Right-aligned compact format micro-pills on Delivery Folio nodes. Returns leftmost x used.
fn paint_inline_format_tags(
    ui: &Ui,
    painter: &egui::Painter,
    right_x: f32,
    center_y: f32,
    min_x: f32,
    tags: &[(&'static str, Color32)],
    p: theme::Palette,
) -> f32 {
    let mut cursor_x = right_x;
    let pill_h = 13.5_f32;
    let pad_x = 4.0_f32;
    let gap = 3.5_f32;
    for &(tag, col) in tags.iter().take(3).rev() {
        let ink = p.ink(col);
        let galley = egui::WidgetText::from(RichText::new(tag).monospace().size(8.5_f32))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                44.0_f32,
                egui::TextStyle::Small,
            );
        let pill_w = galley.size().x + pad_x * 2.0_f32;
        if cursor_x - pill_w < min_x {
            break;
        }
        let pr = Rect::from_min_size(
            pos2(cursor_x - pill_w, center_y - pill_h * 0.5_f32),
            vec2(pill_w, pill_h),
        );
        painter.rect_filled(pr, 3.5_f32, ink.gamma_multiply(0.13_f32));
        painter.rect_stroke(
            pr,
            3.5_f32,
            Stroke::new(0.7_f32, ink.gamma_multiply(0.35_f32)),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                pr.left() + pad_x,
                pr.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            ink,
        );
        cursor_x = pr.left() - gap;
    }
    cursor_x
}

/// Paint an archival manila/slate folder tab silhouette and return its front body rect.
fn paint_archival_folder(
    painter: &egui::Painter,
    rect: Rect,
    hovered: bool,
    accent: Color32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let ink = p.ink(accent);
    let tab_h = 12.0_f32;
    let tab_w = (rect.width() * 0.40_f32).clamp(58.0_f32, 102.0_f32);
    let slope = 7.0_f32;
    let body_top = rect.top() + tab_h;
    let body_r = Rect::from_min_max(pos2(rect.left(), body_top), rect.max);

    paint_card_shadow(painter, body_r, 7.0_f32, hovered, dark);

    // Back folder pocket + peeking paper leaf
    let back_r = Rect::from_min_max(
        pos2(rect.left() + tab_w * 0.45_f32, rect.top() + 5.5_f32),
        pos2(rect.right() - 2.0_f32, rect.bottom() - 2.0_f32),
    );
    let back_fill = p
        .field
        .lerp_to_gamma(accent, if dark { 0.09_f32 } else { 0.06_f32 });
    painter.rect_filled(back_r, 6.0_f32, back_fill);
    painter.rect_stroke(
        back_r,
        6.0_f32,
        Stroke::new(0.8_f32, p.border.gamma_multiply(0.85_f32)),
        egui::StrokeKind::Inside,
    );
    let sheet_x0 = rect.left() + tab_w + slope + 6.0_f32;
    let sheet_x1 = rect.right() - 9.0_f32;
    if sheet_x1 > sheet_x0 + 8.0_f32 {
        painter.line_segment(
            [
                pos2(sheet_x0, rect.top() + 8.5_f32),
                pos2(sheet_x1, rect.top() + 8.5_f32),
            ],
            Stroke::new(
                1.5_f32,
                if dark {
                    p.text.gamma_multiply(0.24_f32)
                } else {
                    Color32::from_rgb(255, 254, 250)
                },
            ),
        );
    }

    // Front folder body + convex index tab trapezoid
    let fill = if hovered {
        p.hover
    } else {
        p.panel.lerp_to_gamma(p.field, if dark { 0.14_f32 } else { 0.08_f32 })
    };
    let tab_fill = fill.lerp_to_gamma(accent, if dark { 0.11_f32 } else { 0.08_f32 });
    let border_col = if hovered {
        p.border.lerp_to_gamma(ink, 0.62_f32)
    } else {
        p.border
    };
    painter.rect_filled(
        body_r,
        egui::CornerRadius {
            nw: 0,
            ne: 7,
            sw: 7,
            se: 7,
        },
        fill,
    );
    let tab_poly = vec![
        pos2(rect.left(), body_top + 1.0_f32),
        pos2(rect.left() + 3.0_f32, rect.top()),
        pos2(rect.left() + tab_w, rect.top()),
        pos2(rect.left() + tab_w + slope, body_top + 1.0_f32),
    ];
    painter.add(egui::Shape::convex_polygon(tab_poly, tab_fill, Stroke::NONE));

    // Continuous outer silhouette contour
    let contour = vec![
        pos2(rect.left() + 0.5_f32, rect.bottom() - 6.0_f32),
        pos2(rect.left() + 0.5_f32, rect.top() + 3.0_f32),
        pos2(rect.left() + 3.5_f32, rect.top() + 0.5_f32),
        pos2(rect.left() + tab_w, rect.top() + 0.5_f32),
        pos2(rect.left() + tab_w + slope, body_top + 0.5_f32),
        pos2(rect.right() - 6.0_f32, body_top + 0.5_f32),
        pos2(rect.right() - 0.5_f32, body_top + 5.5_f32),
        pos2(rect.right() - 0.5_f32, rect.bottom() - 6.0_f32),
        pos2(rect.right() - 6.0_f32, rect.bottom() - 0.5_f32),
        pos2(rect.left() + 6.0_f32, rect.bottom() - 0.5_f32),
    ];
    painter.add(egui::Shape::closed_line(
        contour,
        Stroke::new(if hovered { 1.25_f32 } else { 1.0_f32 }, border_col),
    ));
    // Crisp accent crown on the folder tab + specular crease along pocket shoulder
    painter.line_segment(
        [
            pos2(rect.left() + 5.0_f32, rect.top() + 1.4_f32),
            pos2(rect.left() + tab_w - 2.0_f32, rect.top() + 1.4_f32),
        ],
        Stroke::new(1.5_f32, ink.gamma_multiply(if hovered { 0.88_f32 } else { 0.62_f32 })),
    );
    painter.line_segment(
        [
            pos2(rect.left() + tab_w + slope + 2.0_f32, body_top + 1.5_f32),
            pos2(rect.right() - 7.0_f32, body_top + 1.5_f32),
        ],
        Stroke::new(1.0_f32, p.specular),
    );
    body_r
}

/// Neutral `0.0` ring radius fraction matching `point_for(i, 0.0)` = `0.14 + 0.86 * 0.5`.
const RADAR_ZERO_RATIO: f32 = 0.57_f32;

/// Choose a spoke-aligned dash count for the neutral `0.0` ring based on radar size.
fn radar_zero_dashes(radius: f32, spokes: usize) -> usize {
    let raw = if radius < 32.0_f32 {
        spokes
    } else if radius < 68.0_f32 {
        spokes * 2
    } else {
        spokes * 3
    };
    raw.clamp(12, 48)
}

/// Stroke a symmetric dashed reference circle aligned with radial spokes so the
/// neutral `0.0` boundary separates positive (`> 0`) from restrained (`< 0`) poles.
fn paint_dashed_circle(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke: Stroke,
    dashes: usize,
) {
    let dashes = dashes.max(8);
    let step = std::f32::consts::TAU / dashes as f32;
    let dash_span = step * 0.55_f32;
    for i in 0..dashes {
        let mid = std::f32::consts::TAU * i as f32 / dashes as f32 - std::f32::consts::FRAC_PI_2;
        let a0 = mid - dash_span * 0.5_f32;
        let a1 = mid + dash_span * 0.5_f32;
        let p0 = center + vec2(a0.cos() * radius, a0.sin() * radius);
        let pm = center + vec2(mid.cos() * radius, mid.sin() * radius);
        let p1 = center + vec2(a1.cos() * radius, a1.sin() * radius);
        painter.add(egui::Shape::line(vec![p0, pm, p1], stroke));
    }
}

/// Crisp canonical short label for a radar spoke so perimeter text stays compact.
fn radar_axis_label(id: &str) -> &str {
    match id {
        "exploration" => "Expl",
        "initiative" => "Init",
        "persistence" => "Pers",
        "verification" => "Verif",
        "clarification" => "Clar",
        "challenge" => "Chal",
        "collaboration" => "Coll",
        "warmth" => "Warm",
        "assertiveness" => "Asst",
        "detail" => "Det",
        "revision" => "Rev",
        "integration" => "Intg",
        other => other,
    }
}

/// Perimeter text anchor matching a spoke's unit direction `(cos_a, sin_a)` so
/// labels project cleanly outward without clipping against card edges.
fn radar_label_align(cos_a: f32, sin_a: f32) -> egui::Align2 {
    if cos_a.abs() < 0.2_f32 {
        if sin_a < 0.0_f32 {
            egui::Align2::CENTER_BOTTOM
        } else {
            egui::Align2::CENTER_TOP
        }
    } else if cos_a > 0.0_f32 {
        if sin_a < -0.75_f32 {
            egui::Align2::LEFT_BOTTOM
        } else if sin_a > 0.75_f32 {
            egui::Align2::LEFT_TOP
        } else {
            egui::Align2::LEFT_CENTER
        }
    } else if sin_a < -0.75_f32 {
        egui::Align2::RIGHT_BOTTOM
    } else if sin_a > 0.75_f32 {
        egui::Align2::RIGHT_TOP
    } else {
        egui::Align2::RIGHT_CENTER
    }
}

/// Detect Graphite (dark) vs Paper (light) directly from the active theme palette.
fn palette_is_dark(p: theme::Palette) -> bool {
    p.panel.r() < 128
}

/// Paint a crisp 12-axis radial Character Compass / Radar Star.
pub(super) fn paint_radar(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    contract: &FeatureContract,
    live: Option<&Evaluation>,
    baseline: Option<&Evaluation>,
    hue: Color32,
    p: theme::Palette,
    show_labels: bool,
) {
    let dark = palette_is_dark(p);
    let n = contract.outputs.len().max(1);
    let point_for = |i: usize, val: f64| -> Pos2 {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let norm = ((val as f32).clamp(-1.0_f32, 1.0_f32) + 1.0_f32) * 0.5_f32;
        let r = radius * (0.14_f32 + 0.86_f32 * norm);
        center + vec2(angle.cos() * r, angle.sin() * r)
    };
    let label_pad = if radius <= 56.0_f32 { 8.0_f32 } else { 10.0_f32 };
    let label_size = if radius <= 56.0_f32 { 9.0_f32 } else { 9.5_f32 };
    let spoke_stroke = if dark {
        Stroke::new(0.5_f32, p.border.gamma_multiply(0.5_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.28_f32))
    };
    for i in 0..n {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let (cos_a, sin_a) = (angle.cos(), angle.sin());
        let tip = center + vec2(cos_a * radius, sin_a * radius);
        painter.line_segment([center, tip], spoke_stroke);
        if show_labels {
            if let Some(axis) = contract.outputs.get(i) {
                let label_pos = center
                    + vec2(
                        cos_a * (radius + label_pad),
                        sin_a * (radius + label_pad),
                    );
                painter.text(
                    label_pos,
                    radar_label_align(cos_a, sin_a),
                    radar_axis_label(axis.id.as_str()),
                    FontId::monospace(label_size),
                    p.muted,
                );
            }
        }
    }
    // Concentric guide rings (−1 at 0.14r inner floor, 0 at dashed 0.57r neutral ring, +1 at outer rim)
    let rim_stroke = if dark {
        Stroke::new(0.8_f32, p.border)
    } else {
        Stroke::new(0.95_f32, p.border.lerp_to_gamma(p.muted, 0.34_f32))
    };
    painter.circle_stroke(center, radius, rim_stroke);
    let zero_stroke = if dark {
        Stroke::new(
            if show_labels { 0.85_f32 } else { 0.7_f32 },
            p.muted.gamma_multiply(if show_labels { 0.52_f32 } else { 0.44_f32 }),
        )
    } else {
        Stroke::new(
            if show_labels { 0.95_f32 } else { 0.8_f32 },
            p.muted.gamma_multiply(if show_labels { 0.68_f32 } else { 0.60_f32 }),
        )
    };
    paint_dashed_circle(
        painter,
        center,
        radius * RADAR_ZERO_RATIO,
        zero_stroke,
        radar_zero_dashes(radius, n),
    );
    // Baseline reference polygon (subtle)
    if let Some(base) = baseline {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = base.outputs.get(&axis.id).map_or(0.0_f64, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            let base_stroke = if dark {
                Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45_f32))
            } else {
                Stroke::new(1.1_f32, p.muted.gamma_multiply(0.62_f32))
            };
            painter.add(egui::Shape::closed_line(pts, base_stroke));
        }
    }
    // Active live polygon (theme-inked translucent fill + crisp ink stroke)
    if let Some(eval) = live {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = eval.outputs.get(&axis.id).map_or(0.0_f64, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            // Triangle fan from center for clean translucent fill even for concave stars
            let ink = p.ink(hue);
            let fill = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.20_f32 });
            for i in 0..pts.len() {
                let next = (i + 1) % pts.len();
                painter.add(egui::Shape::convex_polygon(
                    vec![center, pts[i], pts[next]],
                    fill,
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(
                pts.clone(),
                Stroke::new(1.6_f32, ink),
            ));
            if show_labels {
                for pt in &pts {
                    painter.circle_filled(*pt, 2.2_f32, ink);
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum PersonaLiveness {
    Thinking,
    RunningTool,
    Paused { scope: String, reason: String },
    Waiting(String),
    Ready,
    Stopped,
    Idle,
}

fn focal_tab_chip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    tint: Color32,
    p: theme::Palette,
) -> bool {
    let ink = p.ink(tint);
    let galley = egui::WidgetText::from(if selected {
        RichText::new(label).size(11.5_f32).strong()
    } else {
        RichText::new(label).size(11.5_f32)
    })
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = vec2(8.0_f32, 3.5_f32);
    let (r, resp) = ui.allocate_exact_size(
        vec2(galley.size().x + pad.x * 2.0_f32, galley.size().y + pad.y * 2.0_f32),
        Sense::click(),
    );
    let hovered = resp.hovered() || resp.has_focus();
    let (bg, border, text_col) = if selected {
        let sel_bg = p.field.lerp_to_gamma(ink, 0.16_f32);
        (
            sel_bg,
            if resp.has_focus() {
                p.ink_on(tint, sel_bg)
            } else {
                ink.gamma_multiply(0.55_f32)
            },
            p.ink_on(tint, sel_bg),
        )
    } else if hovered {
        (
            p.hover,
            if resp.has_focus() {
                p.accent
            } else {
                p.border.lerp_to_gamma(p.muted, 0.45_f32)
            },
            p.text,
        )
    } else {
        (p.field, p.border, p.muted)
    };
    ui.painter().rect(
        r,
        5,
        bg,
        Stroke::new(if resp.has_focus() { 1.4_f32 } else { 0.9_f32 }, border),
        egui::StrokeKind::Inside,
    );
    if selected {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(r.left() + 6.0_f32, r.bottom() - 2.0_f32),
                pos2(r.right() - 6.0_f32, r.bottom() - 0.5_f32),
            ),
            1,
            ink,
        );
    }
    ui.painter().galley(
        pos2(r.left() + pad.x, r.center().y - galley.size().y * 0.5_f32),
        galley,
        text_col,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn telemetry_sep(ui: &mut Ui, p: theme::Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(5.0_f32, 16.0_f32), Sense::hover());
    ui.painter().vline(
        r.center().x,
        r.top() + 2.0_f32..=r.bottom() - 2.0_f32,
        Stroke::new(1.0_f32, p.border),
    );
}

fn telemetry_chip(
    ui: &mut Ui,
    label: &str,
    tint: Color32,
    tip: &str,
    target: Option<EcoAction>,
    p: theme::Palette,
    action: &mut Option<EcoAction>,
) {
    let ink = p.ink(tint);
    let galley = egui::WidgetText::from(
        RichText::new(label).monospace().size(11.0_f32).strong(),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = vec2(7.0_f32, 2.5_f32);
    let size = vec2(galley.size().x + pad.x * 2.0_f32, galley.size().y + pad.y * 2.0_f32);
    let sense = if target.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, resp) = ui.allocate_exact_size(size, sense);
    let hovered = target.is_some() && (resp.hovered() || resp.has_focus());
    let bg = p.panel.lerp_to_gamma(
        ink,
        if hovered { 0.18_f32 } else { 0.08_f32 },
    );
    let text_col = p.ink_on(tint, bg);
    let border = if resp.has_focus() {
        text_col
    } else if hovered {
        ink.gamma_multiply(0.55_f32)
    } else {
        ink.gamma_multiply(0.26_f32)
    };
    ui.painter().rect(
        r,
        5,
        bg,
        Stroke::new(if resp.has_focus() { 1.4_f32 } else { 0.8_f32 }, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(r.left() + pad.x, r.center().y - galley.size().y * 0.5_f32),
        galley,
        text_col,
    );
    let resp = if target.is_some() {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
    } else {
        resp.on_hover_text(tip)
    };
    if resp.clicked() {
        if let Some(t) = target {
            *action = Some(t);
        }
    }
}

#[derive(Clone)]
enum EcoAction {
    OpenDeliveries,
    OpenDelivery(String, String),
    OpenActivity(String),
    OpenEvent(String, i64),
    OpenCharacter(String),
    OpenProfile(String),
    OpenArtifacts,
    OpenAtlas,
    OpenInbox,
    OpenRequest(String),
    MessagePerson(String),
    EnableControl(String),
    WakePersona(String, String),
}

impl App {
    pub(super) fn ecosystem_scope_picker(&mut self, ui: &mut Ui) {
        let selected_label = self
            .home
            .ecosystem
            .activity_filter
            .as_deref()
            .and_then(|aid| self.home_index.activity(aid))
            .map(|a| home::short_text(&a.title, 26))
            .unwrap_or_else(|| "Whole ecosystem".to_owned());
        let selected_full = self
            .home
            .ecosystem
            .activity_filter
            .as_deref()
            .and_then(|aid| self.home_index.activity(aid))
            .map(|a| a.title.clone())
            .unwrap_or_else(|| "Whole ecosystem (all activities)".to_owned());
        let width = if self.home.ecosystem.activity_filter.is_some() {
            175.0_f32
        } else {
            142.0_f32
        };
        let mut next_filter = self.home.ecosystem.activity_filter.clone();
        egui::ComboBox::from_id_salt("eco-scope-picker")
            .width(width)
            .truncate()
            .height(320.0_f32)
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                ui.set_min_width(220.0_f32);
                if ui
                    .selectable_label(next_filter.is_none(), "Whole ecosystem")
                    .clicked()
                {
                    next_filter = None;
                }
                for act in &self.home_index.activities {
                    let active = next_filter.as_deref() == Some(&act.id);
                    if ui
                        .selectable_label(active, home::short_text(&act.title, 48))
                        .on_hover_text(&act.title)
                        .clicked()
                    {
                        next_filter = Some(act.id.clone());
                    }
                }
            })
            .response
            .on_hover_text(selected_full);
        if next_filter != self.home.ecosystem.activity_filter {
            self.home.ecosystem.activity_filter = next_filter.clone();
            if self.home.ecosystem.selected_activity != next_filter {
                self.home.ecosystem.selected_activity = None;
            }
        }
    }

    pub(super) fn ecosystem_view(&mut self, ui: &mut Ui) {
        let mut action: Option<EcoAction> = None;
        let contract = FeatureContract::standard();

        let personas: Vec<Value> = self.records("personas").to_vec();
        if self.home.ecosystem.selected_person.is_empty()
            || !personas
                .iter()
                .any(|pr| s(&pr["body"], "id") == self.home.ecosystem.selected_person)
        {
            if let Some(first) = personas.first() {
                self.home.ecosystem.selected_person = s(&first["body"], "id").to_owned();
            }
        }

        // Refresh cached v1.0 character_stance + character_state projections off the UI thread.
        let latest_decision = self
            .character_decisions
            .last()
            .map(|d| s(d, "invocation").to_owned())
            .unwrap_or_default();
        let latest_accepted = self
            .character_decisions
            .last()
            .and_then(|d| d["accepted"].as_i64())
            .unwrap_or(0);
        let stance_key = StanceCacheKey {
            root: self.root.clone(),
            decision_count: self.character_decisions.len(),
            latest_decision,
            latest_accepted,
            persona_count: personas.len(),
        };
        self.home
            .ecosystem
            .refresh_stances(ui.ctx(), &self.root, stance_key);
        self.home
            .ecosystem
            .refresh_pulse_workspace_meta(ui.ctx(), &self.root, &self.events);

        // 1. Blender-Crisp Inline Telemetry Strip (replaces the 6-box SaaS KPI wall)
        self.ecosystem_telemetry_strip(ui, &personas, &mut action);
        ui.add_space(6.0_f32);

        // 2. Full-Stage Two-Column Living Ecosystem Observatory
        let avail_w = (ui.available_width() - 2.0_f32).max(260.0_f32);
        let avail_h = ui.available_height().max(480.0_f32);
        let has_toolchain = !self.toolchain.is_empty();
        let toolchain_reserve = if has_toolchain { 50.0_f32 } else { 0.0_f32 };

        if avail_w >= 960.0_f32 {
            let gap = 10.0_f32;
            let right_w = (avail_w * 0.345_f32).clamp(355.0_f32, 424.0_f32).floor();
            let left_w = (avail_w - right_w - gap).max(520.0_f32).floor();
            let left_canvas_budget = (avail_h - toolchain_reserve).max(430.0_f32);

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    self.ecosystem_canvas(ui, &personas, Some(left_canvas_budget), &mut action);
                    if has_toolchain {
                        ui.add_space(6.0_f32);
                        toolchain_strip(ui, &self.toolchain, "eco", 12, true);
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    let col_top = ui.cursor().top();
                    self.ecosystem_mind_lens(ui, &contract, &mut action);
                    ui.add_space(8.0_f32);
                    let used = (ui.cursor().top() - col_top).max(0.0_f32);
                    let remaining_h = (avail_h - used).max(185.0_f32);
                    self.ecosystem_focal_stack(ui, remaining_h, &mut action);
                });
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("ecosystem-narrow-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.ecosystem_canvas(ui, &personas, None, &mut action);
                    if has_toolchain {
                        ui.add_space(6.0_f32);
                        toolchain_strip(ui, &self.toolchain, "eco", 10, true);
                    }
                    ui.add_space(10.0_f32);
                    self.ecosystem_mind_lens(ui, &contract, &mut action);
                    ui.add_space(10.0_f32);
                    self.ecosystem_focal_stack(ui, 320.0_f32, &mut action);
                    ui.add_space(12.0_f32);
                });
        }

        match action {
            Some(EcoAction::OpenDeliveries) => self.layout.editor = Editor::Deliveries,
            Some(EcoAction::OpenDelivery(reference, work)) => {
                self.open_home_delivery(&reference, &work);
            }
            Some(EcoAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(EcoAction::OpenEvent(work, seq)) => self.open_home_event(&work, seq),
            Some(EcoAction::OpenCharacter(id)) => {
                self.persona = id;
                self.layout.editor = Editor::Character;
            }
            Some(EcoAction::OpenProfile(id)) => self.open_roster_profile(&id),
            Some(EcoAction::OpenArtifacts) => {
                self.artifact_mode = ArtifactView::Retained;
                self.layout.editor = Editor::Artifacts;
            }
            Some(EcoAction::OpenAtlas) => self.layout.editor = Editor::Atlas,
            Some(EcoAction::OpenInbox) => {
                self.inbox.active_list();
                self.layout.editor = Editor::Inbox;
            }
            Some(EcoAction::OpenRequest(id)) => self.show_human_request(&id),
            Some(EcoAction::MessagePerson(id)) => {
                if let Some(target_work) = self.ecosystem_message_target_work().map(str::to_owned) {
                    self.open_home_activity(&target_work);
                    self.address_in_live(&id);
                }
            }
            Some(EcoAction::EnableControl(scope)) => {
                self.command(
                    ui.ctx(),
                    Command::Control {
                        reason: format!("Operator enabled scheduling for {scope} in Studio"),
                        scope,
                        state: "running".into(),
                    },
                );
            }
            Some(EcoAction::WakePersona(work, pid)) => {
                self.select_activity(&work);
                self.persona = pid;
                if self.dialog.is_none() && !self.busy {
                    self.dialog = Some(self.resume_dialog());
                }
            }
            None => {}
        }
    }

    fn ecosystem_message_target_work(&self) -> Option<&str> {
        self.home
            .ecosystem
            .activity_filter
            .as_deref()
            .filter(|w| !w.is_empty())
            .or_else(|| {
                self.home
                    .ecosystem
                    .selected_activity
                    .as_deref()
                    .filter(|w| !w.is_empty())
            })
            .or_else(|| {
                self.home_index
                    .activities
                    .first()
                    .map(|a| a.id.as_str())
                    .filter(|w| !w.is_empty())
            })
            .or_else(|| (!self.work.is_empty()).then_some(self.work.as_str()))
    }

    fn ecosystem_delivery_unreviewed(&self, href: &str) -> bool {
        let review = &self.snapshot.status["delivery_reviews"][href];
        review["decision_count"].as_u64().unwrap_or(0) == 0 && review["accepted"].as_bool().is_none()
    }

    fn ecosystem_delivery_checks(&self, href: &str) -> Option<EcosystemCheckSummary> {
        let seqs = self.home_index.receiving_checks(href);
        if seqs.is_empty() {
            return None;
        }
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut latest_ok: Option<bool> = None;
        let mut latest_status: Option<String> = None;
        let mut latest_detail: Option<String> = None;
        for &seq in seqs {
            let Ok(idx) = self
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            else {
                continue;
            };
            let ev = &self.events[idx];
            let check = &ev["body"];
            let (status_txt, ok) = classify_receiving_check(check);
            if ok {
                passed += 1;
            } else {
                failed += 1;
            }
            let checker = self.label(s(ev, "actor"));
            let program = s(check, "program");
            let mut parts = Vec::new();
            if !checker.is_empty() {
                parts.push(checker.to_owned());
            }
            if !program.is_empty() {
                parts.push(program.to_owned());
            }
            parts.push(status_txt.clone());
            if !ok {
                if let Some(err) = non_empty_str(s(check, "error")) {
                    parts.push(home::short_text(err, 64));
                }
            }
            latest_ok = Some(ok);
            latest_status = Some(status_txt);
            latest_detail = Some(parts.join(" · "));
        }
        Some(EcosystemCheckSummary {
            total: seqs.len(),
            passed,
            failed,
            latest_ok,
            latest_status,
            latest_detail,
        })
    }

    fn ecosystem_persona_liveness(
        &self,
        pid: &str,
        scope: Option<&str>,
    ) -> PersonaLiveness {
        let active_call = self.snapshot.active.iter().any(|c| {
            c["actor"] == pid && scope.is_none_or(|w| c["work"] == w)
        });
        let active_tool = self.snapshot.active_effects.iter().any(|e| {
            e["actor"] == pid
                && e["state"] == "dispatched"
                && scope.is_none_or(|w| e["work"] == w)
        });
        let active_worker = match (&self.runner_observation, scope) {
            (
                ai_personas::neural::live::RunnerObservation::Observed { workers, .. },
                Some(w),
            ) => workers.get(pid).is_some_and(|wk| wk == w),
            (
                ai_personas::neural::live::RunnerObservation::Observed { workers, .. },
                None,
            ) => workers.contains_key(pid),
            _ => false,
        };
        if active_tool {
            return PersonaLiveness::RunningTool;
        }
        if active_call || active_worker {
            return PersonaLiveness::Thinking;
        }
        let paused_scope = format!("persona:{pid}");
        if let Some(ctrl) = self
            .records("controls")
            .iter()
            .find(|c| s(c, "scope") == paused_scope && c["state"] != "running")
        {
            return PersonaLiveness::Paused {
                scope: paused_scope,
                reason: s(ctrl, "reason").to_owned(),
            };
        }
        let parts = self.records("participation");
        let mut waiting_work: Option<String> = None;
        let mut stopped_work: Option<String> = None;
        let mut ready_work: Option<String> = None;
        if let Some(indices) = self.home_index.participations.get(pid) {
            for &idx in indices {
                let Some(record) = parts.get(idx) else {
                    continue;
                };
                let part = &record["body"];
                let work = s(part, "work");
                if scope.is_some_and(|w| w != work) {
                    continue;
                }
                if !self
                    .home_index
                    .activity(work)
                    .is_some_and(|a| a.phase == "open")
                {
                    continue;
                }
                if part["declined"] == true
                    || !part["departure"].is_null()
                    || !part["closed_by_activity"].is_null()
                {
                    continue;
                }
                match s(&part["continuation"], "kind") {
                    "wait" | "waiting" => {
                        if part["pending_resume"].is_null() {
                            waiting_work.get_or_insert_with(|| work.to_owned());
                        } else {
                            ready_work.get_or_insert_with(|| work.to_owned());
                        }
                    }
                    "ready" => {
                        ready_work.get_or_insert_with(|| work.to_owned());
                    }
                    "stop" | "stopped" => {
                        stopped_work.get_or_insert_with(|| work.to_owned());
                    }
                    _ => {}
                }
            }
        }
        if let Some(work) = waiting_work {
            return PersonaLiveness::Waiting(work);
        }
        if ready_work.is_some() {
            return PersonaLiveness::Ready;
        }
        if stopped_work.is_some() {
            return PersonaLiveness::Stopped;
        }
        PersonaLiveness::Idle
    }

    fn ecosystem_telemetry_strip(
        &self,
        ui: &mut Ui,
        personas: &[Value],
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let live_workers = match &self.runner_observation {
            ai_personas::neural::live::RunnerObservation::Observed { workers, .. } => workers.len(),
            _ => 0,
        };
        let active_calls = self.snapshot.active.len();
        let active_tools = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["state"] == "dispatched")
            .count();
        let live_busy = live_workers > 0 || active_calls > 0 || active_tools > 0;
        let live_count = live_workers.max(active_calls).max(active_tools);

        let paused_controls = self
            .records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
            .count();

        let waiting_personas = personas
            .iter()
            .filter(|pr| {
                matches!(
                    self.ecosystem_persona_liveness(s(&pr["body"], "id"), None),
                    PersonaLiveness::Waiting(_)
                )
            })
            .count();

        let max_epoch = personas
            .iter()
            .filter_map(|pr| pr["body"]["epoch"].as_u64())
            .max()
            .unwrap_or(0);
        let trials = self
            .character_decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "trial")
            .count();
        let assessments = self.snapshot.assessments.len();

        let mut ctx_total = 0usize;
        let mut ctx_hits = 0usize;
        for d in &self.character_decisions {
            if let Some(basis) = d["basis"].as_str() {
                ctx_total += 1;
                if basis == "contextual" {
                    ctx_hits += 1;
                }
            }
        }
        let ctx_chip = if ctx_total > 0 {
            format!("{:.0}% Ctx", 100.0_f64 * ctx_hits as f64 / ctx_total as f64)
        } else {
            "Ctx —".to_owned()
        };
        let ctx_tip = if ctx_total > 0 {
            format!(
                "{ctx_hits}/{ctx_total} active decisions used contextual appraisal · Open Character Atlas"
            )
        } else {
            "No active choices recorded yet · Open Character Atlas".to_owned()
        };

        let active_assets = self
            .snapshot
            .assets
            .iter()
            .filter(|a| a["current"] != false && a["body"]["retired"] != true)
            .count();

        let all_deliveries = self.records("deliveries");
        let deliveries_count = self.home_index.deliveries.len();
        let mut verified_deliveries = 0usize;
        let mut verified_reviewed = 0usize;
        let mut verified_unreviewed = 0usize;
        let mut check_issue_deliveries = 0usize;
        let mut unreviewed_deliveries = 0usize;
        let mut claimed_complete_deliveries = 0usize;
        for d in all_deliveries {
            let href = inbox::handle(d);
            let is_unreviewed = self.ecosystem_delivery_unreviewed(&href);
            if is_unreviewed {
                unreviewed_deliveries += 1;
            }
            if s(&d["body"], "scope") == "claimed_complete" {
                claimed_complete_deliveries += 1;
            }
            if let Some(cs) = self.ecosystem_delivery_checks(&href) {
                if cs.all_passed() {
                    verified_deliveries += 1;
                    if is_unreviewed {
                        verified_unreviewed += 1;
                    } else {
                        verified_reviewed += 1;
                    }
                } else if cs.failed > 0 {
                    check_issue_deliveries += 1;
                }
            }
        }
        let pending_check_deliveries = deliveries_count
            .saturating_sub(verified_deliveries + check_issue_deliveries);
        let readiness = ReadinessSpineCounts {
            total: deliveries_count,
            verified_reviewed,
            verified_unreviewed,
            pending_check: pending_check_deliveries,
            check_issues: check_issue_deliveries,
            claimed_complete: claimed_complete_deliveries,
            open_requests: self.home_index.requests.len(),
        };

        let open_requests = self.home_index.requests.len();
        let urgent_count = paused_controls + open_requests;

        let (pulse_label, pulse_tint, pulse_tip) = if live_busy {
            (
                format!("● {live_count} Active"),
                TEAL,
                format!(
                    "{} · {} · Click to open latest activity",
                    counted(active_calls as u64, "model call", "model calls"),
                    counted(active_tools as u64, "tool", "tools"),
                ),
            )
        } else if paused_controls > 0 {
            (
                format!("▪ {paused_controls} Paused"),
                PULSE_CORAL,
                format!(
                    "{} paused · {} accepted decisions",
                    counted(paused_controls as u64, "control", "controls"),
                    self.character_decisions.len(),
                ),
            )
        } else if waiting_personas > 0 {
            (
                format!("○ {waiting_personas} Waiting"),
                p.amber,
                format!(
                    "{} chose to wait on open work · {} accepted decisions",
                    counted(waiting_personas as u64, "persona", "personas"),
                    self.character_decisions.len(),
                ),
            )
        } else {
            (
                format!("● {} dec", self.character_decisions.len()),
                p.muted,
                format!(
                    "Ready · {} accepted decisions",
                    self.character_decisions.len()
                ),
            )
        };

        let minds_label = if max_epoch > 0 {
            format!(
                "{} · E{max_epoch}",
                counted(personas.len() as u64, "Mind", "Minds")
            )
        } else {
            counted(personas.len() as u64, "Mind", "Minds")
        };
        let minds_tip = {
            let mut parts = Vec::new();
            if max_epoch > 1 {
                parts.push(format!("Evolved to Epoch {max_epoch}"));
            } else if max_epoch == 1 {
                parts.push("Epoch 1".to_owned());
            }
            if trials > 0 {
                parts.push(counted(trials as u64, "trial", "trials"));
            }
            if assessments > 0 {
                parts.push(counted(assessments as u64, "comparison", "comparisons"));
            }
            if parts.is_empty() {
                "Open Character Atlas".to_owned()
            } else {
                format!("{} · Open Character Atlas", parts.join(" · "))
            }
        };

        let folios_base = counted(deliveries_count as u64, "Folio", "Folios");
        let folios_label = if verified_deliveries > 0 && check_issue_deliveries > 0 {
            format!("{folios_base} · ✓{verified_deliveries} · !{check_issue_deliveries}")
        } else if verified_deliveries > 0 {
            format!("{folios_base} · ✓{verified_deliveries}")
        } else if check_issue_deliveries > 0 {
            format!("{folios_base} · !{check_issue_deliveries}")
        } else {
            folios_base
        };
        let folios_tip = format!(
            "{} · {} verified · {} with check issues · Open Deliveries",
            counted(deliveries_count as u64, "delivery", "deliveries"),
            verified_deliveries,
            check_issue_deliveries,
        );

        let (needs_label, needs_tint, needs_tip) = if urgent_count > 0 {
            let mut parts = Vec::new();
            if paused_controls > 0 {
                parts.push(format!("{paused_controls} paused"));
            }
            if open_requests > 0 {
                parts.push(counted(open_requests as u64, "request", "requests"));
            }
            if unreviewed_deliveries > 0 {
                parts.push(format!("{unreviewed_deliveries} to review"));
            }
            (
                format!("● {urgent_count} Needs human"),
                theme::ACCENT,
                format!("{} · Open Needs you", parts.join(" · ")),
            )
        } else if unreviewed_deliveries > 0 {
            (
                format!("{unreviewed_deliveries} To review"),
                p.amber,
                format!(
                    "{} awaiting review · Open Needs you",
                    counted(unreviewed_deliveries as u64, "delivery", "deliveries")
                ),
            )
        } else {
            (
                "✓ All clear".to_owned(),
                theme::GREEN,
                "No paused controls, open requests, or unreviewed deliveries".to_owned(),
            )
        };

        let strip_bg = if dark { p.plinth } else { p.field };
        let resp = egui::Frame::new()
            .fill(strip_bg)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let wide = ui.available_width() >= 900.0_f32;
                let pulse_target = self
                    .home_index
                    .activities
                    .first()
                    .map(|a| EcoAction::OpenActivity(a.id.clone()));
                let artifacts_label = counted(active_assets as u64, "Artifact", "Artifacts");
                let folios_tint = if check_issue_deliveries > 0 {
                    theme::ACCENT
                } else if verified_deliveries > 0 {
                    theme::GREEN
                } else {
                    p.muted
                };
                let minds_tint = if max_epoch > 1 { p.amber } else { PURPLE };
                let paint_chips = |ui: &mut Ui, action: &mut Option<EcoAction>| {
                    ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                    telemetry_chip(
                        ui,
                        &pulse_label,
                        pulse_tint,
                        &pulse_tip,
                        pulse_target.clone(),
                        p,
                        action,
                    );
                    telemetry_sep(ui, p);
                    telemetry_chip(
                        ui,
                        &minds_label,
                        minds_tint,
                        &minds_tip,
                        Some(EcoAction::OpenAtlas),
                        p,
                        action,
                    );
                    telemetry_sep(ui, p);
                    telemetry_chip(
                        ui,
                        &ctx_chip,
                        TEAL,
                        &ctx_tip,
                        Some(EcoAction::OpenAtlas),
                        p,
                        action,
                    );
                    telemetry_sep(ui, p);
                    telemetry_chip(
                        ui,
                        &artifacts_label,
                        theme::BLUE,
                        "Active library files · Click to open Retained Artifacts",
                        Some(EcoAction::OpenArtifacts),
                        p,
                        action,
                    );
                    telemetry_sep(ui, p);
                    telemetry_chip(
                        ui,
                        &folios_label,
                        folios_tint,
                        &folios_tip,
                        Some(EcoAction::OpenDeliveries),
                        p,
                        action,
                    );
                    telemetry_sep(ui, p);
                    telemetry_chip(
                        ui,
                        &needs_label,
                        needs_tint,
                        &needs_tip,
                        Some(EcoAction::OpenInbox),
                        p,
                        action,
                    );
                };
                if wide {
                    let show_readiness = ui.available_width() >= 1040.0_f32;
                    ui.horizontal(|ui| {
                        paint_chips(ui, action);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Character Atlas →")
                                            .size(11.0_f32)
                                            .color(p.ink(PURPLE)),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(
                                    "Compare all persona models side-by-side in Character Atlas",
                                )
                                .clicked()
                            {
                                *action = Some(EcoAction::OpenAtlas);
                            }
                            if show_readiness {
                                telemetry_sep(ui, p);
                                if paint_readiness_spine(ui, readiness, p, dark).clicked() {
                                    *action = Some(EcoAction::OpenDeliveries);
                                }
                            }
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| paint_chips(ui, action));
                }
            })
            .response;
        design::specimen_card_chrome(ui.painter(), resp.rect, 7.0_f32, None, p, dark);
    }

    fn ecosystem_canvas(
        &mut self,
        ui: &mut Ui,
        personas: &[Value],
        stage_budget_h: Option<f32>,
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let scope = self.home.ecosystem.activity_filter.clone();

        // Filter activities
        let activities: Vec<_> = self
            .home_index
            .activities
            .iter()
            .filter(|a| scope.as_deref().is_none_or(|w| w == a.id))
            .take(5)
            .collect();

        // Collect deliveries in scope + top folder clusters
        let all_deliveries = self.records("deliveries");
        let scoped_deliveries: Vec<(String, &Value)> = self
            .home_index
            .deliveries
            .iter()
            .filter_map(|&i| all_deliveries.get(i))
            .filter(|d| scope.as_deref().is_none_or(|w| s(&d["body"], "work") == w))
            .map(|d| (inbox::handle(d), d))
            .collect();
        let total_scoped_deliveries = scoped_deliveries.len();
        let deliveries: Vec<(String, &Value)> = scoped_deliveries.into_iter().take(4).collect();
        let overflow_deliveries = total_scoped_deliveries.saturating_sub(deliveries.len());
        let delivery_checks: Vec<Option<EcosystemCheckSummary>> = deliveries
            .iter()
            .map(|(href, _)| self.ecosystem_delivery_checks(href))
            .collect();

        let mut folder_counts: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
        for a in &self.snapshot.assets {
            if a["current"] == false || a["body"]["retired"] == true {
                continue;
            }
            let asset_work = s(&a["body"], "work");
            if scope
                .as_deref()
                .is_some_and(|w| asset_work != w)
            {
                continue;
            }
            let path = s(&a["body"], "path");
            let folder = path
                .split_once('/')
                .map(|(dir, _)| format!("{dir}/"))
                .unwrap_or_else(|| "root/".into());
            let entry = folder_counts.entry(folder).or_default();
            entry.0 += 1;
            if !asset_work.is_empty() {
                *entry.1.entry(asset_work.to_owned()).or_default() += 1;
            }
        }
        let mut folders: Vec<(String, usize, BTreeMap<String, usize>)> = folder_counts
            .into_iter()
            .map(|(dir, (cnt, works))| (dir, cnt, works))
            .collect();
        folders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        folders.truncate(3);

        // Compute peer-to-peer message counts (including room broadcasts where target == "*")
        #[derive(Default)]
        struct PeerLink {
            direct: usize,
            broadcast: usize,
            preview_ev: Option<usize>,
            preview: String,
        }
        impl PeerLink {
            fn total(&self) -> usize {
                self.direct + self.broadcast
            }
            fn is_broadcast_only(&self) -> bool {
                self.direct == 0 && self.broadcast > 0
            }
        }
        let persona_idx_by_id: BTreeMap<&str, usize> = personas
            .iter()
            .enumerate()
            .map(|(idx, pr)| (s(&pr["body"], "id"), idx))
            .collect();
        let mut peer_links: BTreeMap<(usize, usize), PeerLink> = BTreeMap::new();
        for (ev_idx, ev) in self.events.iter().enumerate() {
            let ev_work = s(ev, "work");
            if scope.as_deref().is_some_and(|w| ev_work != w) {
                continue;
            }
            let kind = s(ev, "kind");
            if !matches!(kind, "message" | "invitation" | "package_review") {
                continue;
            }
            let Some(&a) = persona_idx_by_id.get(s(ev, "actor")) else {
                continue;
            };
            let has_text = !live_board::event_text(ev).is_empty();
            if is_room_broadcast_message(ev) {
                let room_members = (!ev_work.is_empty())
                    .then(|| self.home_index.activity(ev_work))
                    .flatten()
                    .map(|act| act.members.as_slice())
                    .filter(|members| !members.is_empty());
                for (b, pr) in personas.iter().enumerate() {
                    if b == a {
                        continue;
                    }
                    let pid_b = s(&pr["body"], "id");
                    if let Some(members) = room_members {
                        if !members.iter().any(|m| m == pid_b) {
                            continue;
                        }
                    }
                    let entry = peer_links.entry((a, b)).or_default();
                    entry.broadcast += 1;
                    if has_text {
                        entry.preview_ev = Some(ev_idx);
                    }
                }
            } else if let Some(&b) = persona_idx_by_id.get(s(ev, "target")) {
                if a != b {
                    let entry = peer_links.entry((a, b)).or_default();
                    entry.direct += 1;
                    if has_text {
                        entry.preview_ev = Some(ev_idx);
                    }
                }
            }
        }
        for link in peer_links.values_mut() {
            if let Some(ev_idx) = link.preview_ev {
                link.preview = home::short_text(live_board::event_text(&self.events[ev_idx]), 90);
            }
        }

        let right_nodes = deliveries.len()
            + if deliveries.len() < 4 {
                folders.len().min(4 - deliveries.len())
            } else {
                0
            };
        let max_rows = personas.len().max(activities.len()).max(right_nodes).max(2);
        // Reserve 48px inside outer panel for frame padding + eyebrow header bar.
        let frame_chrome_h = 48.0_f32;
        let ideal_for_personas = personas.len() as f32 * 102.0_f32 + 52.0_f32;
        let ideal_for_rows = max_rows as f32 * 104.0_f32 + 52.0_f32;
        let (canvas_h, scroll_viewport_h) = if let Some(budget) = stage_budget_h {
            let inner_budget = (budget - frame_chrome_h).max(380.0_f32);
            if personas.len() <= 5 {
                // Guarantee 1..5 personas ALWAYS fit 100% unclipped above the fold!
                (inner_budget, None)
            } else {
                let natural = ideal_for_personas.max(ideal_for_rows).max(inner_budget);
                if natural > inner_budget + 8.0_f32 {
                    (natural, Some(inner_budget))
                } else {
                    (inner_budget, None)
                }
            }
        } else {
            (
                ideal_for_personas
                    .max(ideal_for_rows)
                    .clamp(380.0_f32, 680.0_f32.max(ideal_for_personas)),
                None,
            )
        };
        let active_selected_act_idx: Option<usize> = self
            .home
            .ecosystem
            .selected_activity
            .as_deref()
            .and_then(|aid| activities.iter().position(|a| a.id == aid));
        let mut picked_person: Option<String> = None;
        let mut hovered_person_id: Option<String> = None;
        let mut toggled_activity: Option<Option<String>> = None;
        let mut toggled_resonance: Option<Option<(String, String)>> = None;
        let mut clear_activity_from_bg = false;

        // Compute real pairwise L1 trait resonances from live runtime inclinations (zero fabricated data)
        let eval_scope_global = scope
            .as_deref()
            .or_else(|| active_selected_act_idx.map(|ai| activities[ai].id.as_str()));
        let persona_evals: Vec<Option<&Evaluation>> = personas
            .iter()
            .map(|pr| {
                let pid = s(&pr["body"], "id");
                let res = persona_live_eval(self, pid, eval_scope_global);
                if res.2 == "contextual" || eval_scope_global == scope.as_deref() {
                    res.0
                } else {
                    persona_live_eval(self, pid, scope.as_deref()).0
                }
            })
            .collect();
        let resonances = compute_trait_resonances(&persona_evals);
        let pinned_resonance_idx: Option<usize> = self
            .home
            .ecosystem
            .focused_resonance
            .as_ref()
            .and_then(|(fa, fb)| {
                resonances.iter().position(|rp| {
                    let ida = s(&personas[rp.a]["body"], "id");
                    let idb = s(&personas[rp.b]["body"], "id");
                    (ida == fa && idb == fb) || (ida == fb && idb == fa)
                })
            });
        let selected_person_idx: Option<usize> = personas
            .iter()
            .position(|pr| s(&pr["body"], "id") == self.home.ecosystem.selected_person);
        let header_resonance_idx: Option<usize> = pinned_resonance_idx
            .or_else(|| {
                selected_person_idx.and_then(|sp| {
                    resonances.iter().position(|rp| rp.a == sp || rp.b == sp)
                })
            })
            .or_else(|| (!resonances.is_empty()).then_some(0));
        let mut hovered_resonance_chip = false;

        let outer_shadow = if dark {
            egui::Shadow::NONE
        } else {
            egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(10),
            }
        };
        let outer_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .shadow(outer_shadow)
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(11, 10))
            .show(ui, |ui| {
                let header_w = ui.available_width();
                let has_res_chip = header_resonance_idx.is_some() && header_w >= 620.0_f32;
                let canvas_hint = if has_res_chip {
                    "Hover preview · Click pin · Double-click Mind Lab"
                } else {
                    "Hover persona to preview · Click to pin · Double-click for Mind Lab"
                };
                let single_row_header = header_w >= 660.0_f32;
                if single_row_header {
                    ui.horizontal(|ui| {
                        eyebrow(ui, "LIVING ECOSYSTEM  /  MINDS · WORK · FOLIOS");
                        if has_res_chip {
                            if let Some(ri) = header_resonance_idx {
                                let rp = &resonances[ri];
                                let ida = s(&personas[rp.a]["body"], "id");
                                let idb = s(&personas[rp.b]["body"], "id");
                                let is_pinned = pinned_resonance_idx == Some(ri);
                                let chip_tint = if rp.mean_l1 >= 0.45_f64 {
                                    PURPLE
                                } else {
                                    TEAL
                                };
                                let chip_ink = p.ink(chip_tint);
                                let chip_bg = p.panel.lerp_to_gamma(
                                    chip_ink,
                                    if is_pinned {
                                        if dark { 0.22_f32 } else { 0.16_f32 }
                                    } else if dark {
                                        0.11_f32
                                    } else {
                                        0.08_f32
                                    },
                                );
                                let chip_text = p.ink_on(chip_tint, chip_bg);
                                let chip_lbl = format!(
                                    "◆ Δ{:.2} {} ↔ {}",
                                    rp.mean_l1,
                                    self.label(ida),
                                    self.label(idb),
                                );
                                let btn = egui::Button::new(
                                    RichText::new(chip_lbl)
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(chip_text),
                                )
                                .fill(chip_bg)
                                .stroke(Stroke::new(
                                    if is_pinned { 1.1_f32 } else { 0.8_f32 },
                                    chip_ink.gamma_multiply(if is_pinned {
                                        0.72_f32
                                    } else {
                                        0.34_f32
                                    }),
                                ))
                                .corner_radius(5)
                                .min_size(vec2(0.0_f32, 18.0_f32));
                                let resp = ui
                                    .add(btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_ui(|ui| {
                                        ui.set_max_width(320.0_f32);
                                        ui.strong("Live Trait-Resonance Field (mean L1 / axis)");
                                        for top_r in resonances.iter().take(3) {
                                            let a_id = s(&personas[top_r.a]["body"], "id");
                                            let b_id = s(&personas[top_r.b]["body"], "id");
                                            let mode = if top_r.mean_l1 >= 0.45_f64 {
                                                "strong contrast"
                                            } else if top_r.mean_l1 >= 0.25_f64 {
                                                "complementary"
                                            } else {
                                                "aligned"
                                            };
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} ↔ {} · L1 {:.2} ({mode})",
                                                    self.label(a_id),
                                                    self.label(b_id),
                                                    top_r.mean_l1
                                                ))
                                                .size(11.5_f32)
                                                .strong(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "Peak divergence: {} ({:+.2} vs {:+.2})",
                                                    title(&top_r.peak_diff_axis),
                                                    top_r.peak_a,
                                                    top_r.peak_b
                                                ))
                                                .size(11.0_f32)
                                                .color(p.muted),
                                            );
                                            if let Some((ref sh_ax, va, vb)) = top_r.shared_axis {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Shared pole: {} ({:+.2} & {:+.2})",
                                                        title(sh_ax),
                                                        va,
                                                        vb
                                                    ))
                                                    .size(11.0_f32)
                                                    .color(p.ink(TEAL)),
                                                );
                                            }
                                            ui.add_space(3.0_f32);
                                        }
                                        ui.small(if is_pinned {
                                            "Click to clear Trait-Resonance spotlight"
                                        } else {
                                            "Click to spotlight this pair's Trait-Resonance Field"
                                        });
                                    });
                                if resp.hovered() {
                                    hovered_resonance_chip = true;
                                }
                                if resp.clicked() {
                                    toggled_resonance = Some(if is_pinned {
                                        None
                                    } else {
                                        Some((ida.to_owned(), idb.to_owned()))
                                    });
                                }
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(ai) = active_selected_act_idx {
                                let act = activities[ai];
                                if ui.small_button("Clear").clicked() {
                                    toggled_activity = Some(None);
                                }
                                if ui
                                    .small_button("Open →")
                                    .on_hover_text(&act.title)
                                    .clicked()
                                {
                                    *action = Some(EcoAction::OpenActivity(act.id.clone()));
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "● {} · {}",
                                            home::short_text(&act.title, 24),
                                            counted(
                                                act.members.len() as u64,
                                                "member",
                                                "members"
                                            )
                                        ))
                                        .small()
                                        .color(p.ink(TEAL)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&act.title);
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(canvas_hint).size(11.0_f32).color(p.muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(canvas_hint);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        eyebrow(ui, "LIVING ECOSYSTEM  /  MINDS · WORK · FOLIOS");
                        if let Some(ai) = active_selected_act_idx {
                            let act = activities[ai];
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Clear").clicked() {
                                    toggled_activity = Some(None);
                                }
                                if ui
                                    .small_button("Open →")
                                    .on_hover_text(&act.title)
                                    .clicked()
                                {
                                    *action = Some(EcoAction::OpenActivity(act.id.clone()));
                                }
                            });
                        }
                    });
                }
                ui.add_space(6.0_f32);

                let mut paint_stage = |ui: &mut Ui| {
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(vec2(width, canvas_h), Sense::hover());
                let painter = ui.painter_at(rect);

                // Recessed Dark Basalt / Archival Rag floor
                let stage_floor = if dark {
                    Color32::from_rgb(20, 22, 25)
                } else {
                    Color32::from_rgb(241, 237, 228)
                };
                painter.rect_filled(rect, 9, stage_floor);

                // Three horizontal spatial lanes (with generous left channel for peer harmony arcs)
                let pad_x = 12.0_f32;
                let peer_margin = if peer_links.is_empty() {
                    8.0_f32
                } else if personas.len() > 2 {
                    68.0_f32
                } else {
                    50.0_f32
                };
                let usable_w = (rect.width() - pad_x * 2.0_f32 - peer_margin).max(320.0_f32);
                let col1_x = rect.left() + pad_x + peer_margin;
                let col1_w = (usable_w * 0.37_f32).clamp(192.0_f32, 316.0_f32);
                let col3_w = (usable_w * 0.30_f32).clamp(172.0_f32, 286.0_f32);
                let col3_x = rect.right() - pad_x - col3_w;
                let mid_gap_avail = (col3_x - (col1_x + col1_w) - 24.0_f32).max(115.0_f32);
                let col2_w = (usable_w * 0.24_f32)
                    .clamp(138.0_f32, 240.0_f32)
                    .min(mid_gap_avail);
                let col2_x = ((col1_x + col1_w) + col3_x - col2_w) * 0.5_f32;

                let top_y = rect.top() + 38.0_f32;
                let body_h = (rect.bottom() - top_y - 12.0_f32).max(120.0_f32);
                let slot_y = |idx: usize, count: usize| -> f32 {
                    if count <= 1 {
                        top_y + body_h * 0.5_f32
                    } else {
                        top_y + (idx as f32 + 0.5_f32) * body_h / count as f32
                    }
                };

                // Precompute adaptive node rects so 1..5 personas always fit cleanly without clipping
                let persona_rects: Vec<Rect> = (0..personas.len())
                    .map(|i| {
                        let cy = slot_y(i, personas.len());
                        let gap_y = if personas.len() >= 5 { 7.0_f32 } else { 10.0_f32 };
                        let h = (body_h / personas.len().max(1) as f32 - gap_y)
                            .clamp(78.0_f32, 114.0_f32);
                        Rect::from_center_size(
                            pos2(col1_x + col1_w * 0.5_f32, cy),
                            vec2(col1_w, h),
                        )
                    })
                    .collect();

                let activity_rects: Vec<Rect> = (0..activities.len())
                    .map(|i| {
                        let cy = slot_y(i, activities.len());
                        let h = (body_h / activities.len().max(1) as f32 - 12.0_f32)
                            .clamp(66.0_f32, 92.0_f32);
                        Rect::from_center_size(
                            pos2(col2_x + col2_w * 0.5_f32, cy),
                            vec2(col2_w, h),
                        )
                    })
                    .collect();

                let output_total = deliveries.len()
                    + if deliveries.len() < 4 {
                        folders.len().min(4 - deliveries.len())
                    } else {
                        0
                    };
                let col3_body_h = if overflow_deliveries > 0 {
                    (body_h - 24.0_f32).max(120.0_f32)
                } else {
                    body_h
                };
                let output_rects: Vec<Rect> = (0..output_total)
                    .map(|i| {
                        let cy = if output_total <= 1 {
                            top_y + col3_body_h * 0.5_f32
                        } else {
                            top_y + (i as f32 + 0.5_f32) * col3_body_h / output_total as f32
                        };
                        let h = (col3_body_h / output_total.max(1) as f32 - 10.0_f32)
                            .clamp(68.0_f32, 88.0_f32);
                        Rect::from_center_size(
                            pos2(col3_x + col3_w * 0.5_f32, cy),
                            vec2(col3_w, h),
                        )
                    })
                    .collect();

                // Register node interactions upfront so hover state drives glows & curves with zero lag
                let persona_resps: Vec<egui::Response> = personas
                    .iter()
                    .enumerate()
                    .map(|(i, person)| {
                        let pid = s(&person["body"], "id");
                        ui.interact(
                            persona_rects[i],
                            ui.id().with(("eco-person", pid)),
                            Sense::click(),
                        )
                    })
                    .collect();
                let activity_resps: Vec<egui::Response> = activities
                    .iter()
                    .enumerate()
                    .map(|(i, act)| {
                        ui.interact(
                            activity_rects[i],
                            ui.id().with(("eco-act", &act.id)),
                            Sense::click(),
                        )
                    })
                    .collect();
                let hovered_person_idx: Option<usize> =
                    persona_resps.iter().position(|r| r.hovered());
                if let Some(hp) = hovered_person_idx {
                    hovered_person_id = Some(s(&personas[hp]["body"], "id").to_owned());
                }
                let hovered_activity_idx: Option<usize> =
                    activity_resps.iter().position(|r| r.hovered());

                #[derive(Clone, Copy)]
                enum CanvasFocus {
                    None,
                    HoverPerson(usize),
                    Activity(usize),
                }
                let focus = if let Some(pi) = hovered_person_idx {
                    CanvasFocus::HoverPerson(pi)
                } else if let Some(ai) = active_selected_act_idx {
                    CanvasFocus::Activity(ai)
                } else if let Some(ai) = hovered_activity_idx {
                    CanvasFocus::Activity(ai)
                } else {
                    CanvasFocus::None
                };

                // Zero-banding GPU `egui::Mesh` radial focal glows over stage floor
                let focal_person_idx = hovered_person_idx.or_else(|| {
                    personas
                        .iter()
                        .position(|pr| s(&pr["body"], "id") == self.home.ecosystem.selected_person)
                });
                if let Some(pi) = focal_person_idx {
                    let pid = s(&personas[pi]["body"], "id");
                    let glow_col = persona_color(pid)
                        .gamma_multiply(if dark { 0.14_f32 } else { 0.08_f32 });
                    paint_radial_glow_mesh(&painter, persona_rects[pi].center(), 178.0_f32, glow_col, 32);
                }
                let act_live_flags: Vec<bool> = activities
                    .iter()
                    .map(|act| {
                        self.snapshot.active.iter().any(|c| c["work"] == act.id)
                            || self
                                .snapshot
                                .active_effects
                                .iter()
                                .any(|e| e["work"] == act.id && e["state"] == "dispatched")
                    })
                    .collect();
                let focal_act_idx = hovered_activity_idx
                    .or(active_selected_act_idx)
                    .or_else(|| act_live_flags.iter().position(|&live| live));
                if let Some(ai) = focal_act_idx {
                    let glow_hue = if act_live_flags[ai] {
                        TEAL
                    } else {
                        theme::ACCENT
                    };
                    paint_radial_glow_mesh(
                        &painter,
                        activity_rects[ai].center(),
                        168.0_f32,
                        glow_hue.gamma_multiply(if dark { 0.12_f32 } else { 0.07_f32 }),
                        32,
                    );
                }
                if !deliveries.is_empty() {
                    let any_verified = delivery_checks
                        .iter()
                        .any(|cs| cs.as_ref().is_some_and(EcosystemCheckSummary::all_passed));
                    let deliv_glow = if any_verified { theme::GREEN } else { p.amber };
                    paint_radial_glow_mesh(
                        &painter,
                        output_rects[0].center(),
                        148.0_f32,
                        deliv_glow.gamma_multiply(if dark { 0.065_f32 } else { 0.045_f32 }),
                        28,
                    );
                }

                // 3-tier reticle (`96px` hairlines, `+` crosshairs, 2 astrolabe horizon arcs, 4 corner fiducials)
                paint_observatory_reticle(&painter, rect, p, dark);

                // Recessed inner top lip shadow + stage outer frame stroke
                painter.line_segment(
                    [
                        pos2(rect.left() + 8.0_f32, rect.top() + 1.0_f32),
                        pos2(rect.right() - 8.0_f32, rect.top() + 1.0_f32),
                    ],
                    Stroke::new(
                        1.0_f32,
                        if dark {
                            Color32::from_rgba_unmultiplied(0, 0, 0, 110)
                        } else {
                            Color32::from_rgba_unmultiplied(46, 40, 32, 22)
                        },
                    ),
                );
                painter.rect_stroke(
                    rect,
                    9,
                    Stroke::new(1.0_f32, p.border),
                    egui::StrokeKind::Inside,
                );

                // Numbered architectural lane plates
                let plate_y = rect.top() + 10.0_f32;
                let plate_h = 20.0_f32;
                for (x, w, num, heading, accent) in [
                    (col1_x, col1_w, "01", "PERSONA MINDS", PURPLE),
                    (col2_x, col2_w, "02", "ACTIVE WORK", TEAL),
                    (col3_x, col3_w, "03", "FOLIOS & OUTPUTS", theme::ACCENT),
                ] {
                    paint_lane_plate(
                        ui,
                        &painter,
                        Rect::from_min_size(pos2(x, plate_y), vec2(w, plate_h)),
                        num,
                        heading,
                        accent,
                        p,
                    );
                }

                // Track active flows so idle canvases stay strictly 0Hz (zero `i.time` read when idle)
                let mut has_active_synapse = false;
                let has_any_live_worker = activities.iter().any(|act| {
                    act.members
                        .iter()
                        .any(|pid| self.runner_observation.has_worker(&act.id, pid))
                });
                let bead_phase = has_any_live_worker
                    .then(|| ((ui.input(|i| i.time) * 0.42_f64) % 1.0_f64) as f32);

                // A) Paint Clean, Non-Overlapping Peer-Harmony Arcs (zero 5-persona spaghetti!)
                if personas.len() <= 2 {
                    // For 2-persona ensembles (e.g. Sage <-> Spark), separated forward/return arcs are crisp and clear.
                    for pass_highlighted in [false, true] {
                        for ((a, b), link) in &peer_links {
                            let id_a = s(&personas[*a]["body"], "id");
                            let id_b = s(&personas[*b]["body"], "id");
                            let is_highlighted = match focus {
                                CanvasFocus::HoverPerson(hp) => *a == hp || *b == hp,
                                CanvasFocus::Activity(ai) => {
                                    let members = &activities[ai].members;
                                    members.iter().any(|m| m == id_a)
                                        && members.iter().any(|m| m == id_b)
                                }
                                CanvasFocus::None => {
                                    self.home.ecosystem.selected_person == id_a
                                        || self.home.ecosystem.selected_person == id_b
                                }
                            };
                            if is_highlighted != pass_highlighted {
                                continue;
                            }
                            let ra = persona_rects[*a];
                            let rb = persona_rects[*b];
                            let has_reciprocal = peer_links.contains_key(&(*b, *a));
                            let (p0, p3, bow) = if has_reciprocal {
                                if *a > *b {
                                    (
                                        pos2(ra.left(), ra.center().y + 10.0_f32),
                                        pos2(rb.left(), rb.center().y + 10.0_f32),
                                        34.0_f32,
                                    )
                                } else {
                                    (
                                        pos2(ra.left(), ra.center().y - 10.0_f32),
                                        pos2(rb.left(), rb.center().y - 10.0_f32),
                                        17.0_f32,
                                    )
                                }
                            } else {
                                (
                                    pos2(ra.left(), ra.center().y - 5.0_f32),
                                    pos2(rb.left(), rb.center().y + 5.0_f32),
                                    26.0_f32,
                                )
                            };
                            let cx = (p0.x - bow).max(rect.left() + 8.0_f32);
                            let ctrl = [p0, pos2(cx, p0.y), pos2(cx, p3.y), p3];
                            let src_hue = p.ink(persona_color(id_a));
                            let dst_hue = p.ink(persona_color(id_b));
                            let count = link.total();
                            let broadcast_only = link.is_broadcast_only();
                            let base_w = if broadcast_only {
                                (1.1_f32 + (count as f32).log2() * 0.42_f32).min(2.4_f32)
                            } else {
                                (1.3_f32 + (count as f32).log2() * 0.60_f32).min(3.0_f32)
                            };
                            let (line_w, alpha, bloom_alpha) = if is_highlighted {
                                (
                                    (base_w + 0.4_f32).min(3.3_f32),
                                    if broadcast_only { 0.80_f32 } else { 0.92_f32 },
                                    if broadcast_only { 0.12_f32 } else { 0.16_f32 },
                                )
                            } else {
                                (base_w, 0.48_f32, 0.0_f32)
                            };
                            paint_synaptic_curve(
                                &painter,
                                ctrl,
                                SynapticStyle {
                                    src_color: src_hue,
                                    dst_color: dst_hue,
                                    width: line_w,
                                    alpha,
                                    bloom_alpha,
                                    dashed: broadcast_only,
                                    chevron: true,
                                    active_phase: None,
                                    dark,
                                    port_bg: stage_floor,
                                },
                            );
                            let apex = cubic_bezier_pt(ctrl, 0.5_f32);
                            let hit =
                                paint_arc_count_pill(ui, &painter, apex, count, src_hue, alpha, p)
                                    .expand(3.0_f32);
                            let summary = match (link.direct, link.broadcast) {
                                (0, b_cnt) => {
                                    counted(b_cnt as u64, "room broadcast", "room broadcasts")
                                }
                                (d_cnt, 0) => {
                                    counted(d_cnt as u64, "peer exchange", "peer exchanges")
                                }
                                (d_cnt, b_cnt) => format!(
                                    "{} · {}",
                                    counted(d_cnt as u64, "peer exchange", "peer exchanges"),
                                    counted(b_cnt as u64, "room broadcast", "room broadcasts"),
                                ),
                            };
                            let tip = if link.preview.is_empty() {
                                format!("{} → {} · {summary}", self.label(id_a), self.label(id_b))
                            } else {
                                format!(
                                    "{} → {} · {summary}\n{}",
                                    self.label(id_a),
                                    self.label(id_b),
                                    home::short_text(&link.preview, 110)
                                )
                            };
                            ui.interact(hit, ui.id().with(("eco-arc", *a, *b)), Sense::hover())
                                .on_hover_text(tip);
                        }
                    }
                } else {
                    // For 3+ personas (e.g. 5-persona exodus-copy), aggregate bidirectional pairs into
                    // serene background trellis filaments and spotlight ONLY the focused persona's direct
                    // chords with collision-avoided count pills so arcs NEVER overlap or slice labels!
                    struct PairBundle {
                        ab_total: usize,
                        ba_total: usize,
                        direct_total: usize,
                        broadcast_total: usize,
                        preview: String,
                    }
                    let mut pairs: BTreeMap<(usize, usize), PairBundle> = BTreeMap::new();
                    for (&(a, b), link) in &peer_links {
                        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                        let entry = pairs.entry((lo, hi)).or_insert_with(|| PairBundle {
                            ab_total: 0,
                            ba_total: 0,
                            direct_total: 0,
                            broadcast_total: 0,
                            preview: String::new(),
                        });
                        if a < b {
                            entry.ab_total += link.total();
                        } else {
                            entry.ba_total += link.total();
                        }
                        entry.direct_total += link.direct;
                        entry.broadcast_total += link.broadcast;
                        if !link.preview.is_empty() {
                            entry.preview = link.preview.clone();
                        }
                    }

                    // Pass 1: subtle architectural whisper filaments for non-highlighted pairs
                    for (&(a, b), bundle) in &pairs {
                        let is_highlighted = match focus {
                            CanvasFocus::HoverPerson(hp) => a == hp || b == hp,
                            CanvasFocus::Activity(ai) => {
                                let members = &activities[ai].members;
                                let id_a = s(&personas[a]["body"], "id");
                                let id_b = s(&personas[b]["body"], "id");
                                members.iter().any(|m| m == id_a)
                                    && members.iter().any(|m| m == id_b)
                            }
                            CanvasFocus::None => focal_person_idx.is_some_and(|fp| a == fp || b == fp),
                        };
                        if is_highlighted {
                            continue;
                        }
                        let ra = persona_rects[a];
                        let rb = persona_rects[b];
                        let dist = (b - a) as f32;
                        let bow = 12.0_f32 + (dist * 8.5_f32).min(36.0_f32);
                        let p0 = pos2(ra.left(), ra.center().y);
                        let p3 = pos2(rb.left(), rb.center().y);
                        let cx = (p0.x - bow).max(rect.left() + 8.0_f32);
                        let ctrl = [p0, pos2(cx, p0.y), pos2(cx, p3.y), p3];
                        let id_a = s(&personas[a]["body"], "id");
                        let id_b = s(&personas[b]["body"], "id");
                        paint_synaptic_curve(
                            &painter,
                            ctrl,
                            SynapticStyle {
                                src_color: p.ink(persona_color(id_a)),
                                dst_color: p.ink(persona_color(id_b)),
                                width: 0.9_f32,
                                alpha: if dark { 0.16_f32 } else { 0.14_f32 },
                                bloom_alpha: 0.0_f32,
                                dashed: bundle.direct_total == 0 && bundle.broadcast_total > 0,
                                chevron: false,
                                active_phase: None,
                                dark,
                                port_bg: stage_floor,
                            },
                        );
                    }

                    // Pass 2: spotlight ONLY the focused persona's/activity's peer arcs with staggered non-overlapping pills
                    let mut placed_pills: Vec<Rect> = Vec::new();
                    let mut highlight_rank = 0usize;
                    let mut lit_arcs: Vec<(usize, usize, &PairBundle)> = pairs
                        .iter()
                        .filter(|(&(a, b), _)| match focus {
                            CanvasFocus::HoverPerson(hp) => a == hp || b == hp,
                            CanvasFocus::Activity(ai) => {
                                let members = &activities[ai].members;
                                let id_a = s(&personas[a]["body"], "id");
                                let id_b = s(&personas[b]["body"], "id");
                                members.iter().any(|m| m == id_a)
                                    && members.iter().any(|m| m == id_b)
                            }
                            CanvasFocus::None => focal_person_idx.is_some_and(|fp| a == fp || b == fp),
                        })
                        .map(|(&(a, b), bundle)| (a, b, bundle))
                        .collect();
                    // Sort shortest vertical span inner-most, longest outer-most so arcs fan cleanly like concentric harp strings!
                    lit_arcs.sort_by_key(|(a, b, _)| b.saturating_sub(*a));

                    let show_pills = !matches!(focus, CanvasFocus::Activity(_)) || lit_arcs.len() <= 4;
                    let total_lit = lit_arcs.len().max(1);
                    for (a, b, bundle) in lit_arcs {
                        let id_a = s(&personas[a]["body"], "id");
                        let id_b = s(&personas[b]["body"], "id");
                        let ra = persona_rects[a];
                        let rb = persona_rects[b];
                        let span_frac = if total_lit <= 1 {
                            0.5_f32
                        } else {
                            highlight_rank as f32 / (total_lit - 1) as f32
                        };
                        let bow = 22.0_f32 + span_frac * 36.0_f32;
                        let port_off = (span_frac - 0.5_f32) * 14.0_f32;
                        let p0 = pos2(ra.left(), ra.center().y + port_off);
                        let p3 = pos2(rb.left(), rb.center().y - port_off);
                        let cx = (p0.x - bow).max(rect.left() + 14.0_f32);
                        let ctrl = [p0, pos2(cx, p0.y), pos2(cx, p3.y), p3];
                        let src_hue = p.ink(persona_color(id_a));
                        let dst_hue = p.ink(persona_color(id_b));
                        let total = bundle.ab_total + bundle.ba_total;
                        let broadcast_only =
                            bundle.direct_total == 0 && bundle.broadcast_total > 0;
                        let line_w = (1.5_f32 + (total as f32).log2() * 0.38_f32).min(2.8_f32);
                        let alpha = if broadcast_only { 0.78_f32 } else { 0.90_f32 };
                        paint_synaptic_curve(
                            &painter,
                            ctrl,
                            SynapticStyle {
                                src_color: src_hue,
                                dst_color: dst_hue,
                                width: line_w,
                                alpha,
                                bloom_alpha: 0.14_f32,
                                dashed: broadcast_only,
                                chevron: false,
                                active_phase: None,
                                dark,
                                port_bg: stage_floor,
                            },
                        );

                        // Place pill near the non-focal peer endpoint (so pills naturally spread across each peer row!)
                        let pill_t = if let Some(fp) = focal_person_idx {
                            if fp == a {
                                0.64_f32
                            } else if fp == b {
                                0.36_f32
                            } else {
                                0.5_f32
                            }
                        } else {
                            0.5_f32
                        };
                        let mut anchor = cubic_bezier_pt(ctrl, pill_t);
                        anchor.x = anchor.x.clamp(rect.left() + 24.0_f32, col1_x - 22.0_f32);
                        // Nudge vertically if overlapping an already-placed pill
                        for _ in 0..4 {
                            let test = Rect::from_center_size(anchor, vec2(26.0_f32, 15.0_f32));
                            if let Some(prev) = placed_pills.iter().find(|r| r.intersects(test)) {
                                if anchor.y >= prev.center().y {
                                    anchor.y = prev.bottom() + 9.0_f32;
                                } else {
                                    anchor.y = prev.top() - 9.0_f32;
                                }
                            } else {
                                break;
                            }
                        }
                        anchor.y = anchor.y.clamp(top_y + 10.0_f32, rect.bottom() - 12.0_f32);
                        let pill_tint = if focal_person_idx == Some(a) {
                            dst_hue
                        } else {
                            src_hue
                        };
                        let hit = if show_pills {
                            let pr = paint_arc_count_pill(
                                ui, &painter, anchor, total, pill_tint, alpha, p,
                            );
                            placed_pills.push(pr.expand(1.5_f32));
                            pr.expand(3.0_f32)
                        } else {
                            Rect::from_center_size(anchor, vec2(16.0_f32, 16.0_f32))
                        };
                        let mut tip = format!(
                            "{} ↔ {} · {} total ({} → {}: {} · {} → {}: {})",
                            self.label(id_a),
                            self.label(id_b),
                            total,
                            self.label(id_a),
                            self.label(id_b),
                            bundle.ab_total,
                            self.label(id_b),
                            self.label(id_a),
                            bundle.ba_total,
                        );
                        if !bundle.preview.is_empty() {
                            tip.push_str(&format!("\n{}", home::short_text(&bundle.preview, 110)));
                        }
                        ui.interact(hit, ui.id().with(("eco-pair-arc", a, b)), Sense::hover())
                            .on_hover_text(tip);
                        highlight_rank += 1;
                    }
                }

                // A2) Subtle Painted Trait-Resonance Field (real pairwise L1 complementarity & tension)
                if !resonances.is_empty() && personas.len() >= 2 {
                    let spotlight_res_idx = if hovered_resonance_chip {
                        header_resonance_idx
                    } else if let Some(pi) = pinned_resonance_idx {
                        Some(pi)
                    } else if let Some(hp) = hovered_person_idx {
                        resonances.iter().position(|rp| rp.a == hp || rp.b == hp)
                    } else {
                        header_resonance_idx
                    };
                    let strong_focus = hovered_resonance_chip || pinned_resonance_idx.is_some();
                    let corridor_avail = (col2_x - (col1_x + col1_w)).max(16.0_f32);
                    // Pass 1: subtle ambient harmonic whisper bridges for top divergent/complementary pairs
                    for (ri, rp) in resonances.iter().take(3).enumerate() {
                        if Some(ri) == spotlight_res_idx || rp.mean_l1 < 0.30_f64 {
                            continue;
                        }
                        let ra = persona_rects[rp.a];
                        let rb = persona_rects[rp.b];
                        let ida = s(&personas[rp.a]["body"], "id");
                        let idb = s(&personas[rp.b]["body"], "id");
                        let field_hue = if rp.mean_l1 >= 0.45_f64 {
                            p.ink(PURPLE)
                        } else {
                            p.ink(TEAL)
                        };
                        let bow = (corridor_avail * 0.42_f32).clamp(10.0_f32, 22.0_f32);
                        let ambient_alpha = if strong_focus {
                            if dark { 0.08_f32 } else { 0.06_f32 }
                        } else if dark {
                            0.14_f32
                        } else {
                            0.10_f32
                        };
                        paint_trait_resonance_wave(
                            &painter,
                            pos2(ra.right(), ra.center().y + 14.0_f32),
                            pos2(rb.right(), rb.center().y - 14.0_f32),
                            bow,
                            p.ink(persona_color(ida)),
                            p.ink(persona_color(idb)),
                            field_hue,
                            ambient_alpha,
                            false,
                            dark,
                        );
                    }
                    // Pass 2: primary focal Trait-Resonance Field wave (+ hoverable L1 crest badge when spotlighted)
                    if let Some(ri) = spotlight_res_idx {
                        let rp = &resonances[ri];
                        if rp.mean_l1 >= 0.18_f64 {
                            let ra = persona_rects[rp.a];
                            let rb = persona_rects[rp.b];
                            let ida = s(&personas[rp.a]["body"], "id");
                            let idb = s(&personas[rp.b]["body"], "id");
                            let field_hue = if rp.mean_l1 >= 0.45_f64 {
                                p.ink(PURPLE)
                            } else {
                                p.ink(TEAL)
                            };
                            let bow = (corridor_avail * 0.62_f32).clamp(14.0_f32, 28.0_f32);
                            let p0 = pos2(ra.right(), ra.center().y + 14.0_f32);
                            let p3 = pos2(rb.right(), rb.center().y - 14.0_f32);
                            let focal_alpha = if strong_focus {
                                0.74_f32
                            } else if hovered_person_idx.is_some() {
                                if dark { 0.46_f32 } else { 0.36_f32 }
                            } else if dark {
                                0.14_f32
                            } else {
                                0.10_f32
                            };
                            let crest = paint_trait_resonance_wave(
                                &painter,
                                p0,
                                p3,
                                bow,
                                p.ink(persona_color(ida)),
                                p.ink(persona_color(idb)),
                                field_hue,
                                focal_alpha,
                                strong_focus,
                                dark,
                            );
                            if strong_focus {
                                paint_radial_glow_mesh(
                                    &painter,
                                    ra.center(),
                                    135.0_f32,
                                    field_hue.gamma_multiply(if dark { 0.12_f32 } else { 0.07_f32 }),
                                    24,
                                );
                                paint_radial_glow_mesh(
                                    &painter,
                                    rb.center(),
                                    135.0_f32,
                                    field_hue.gamma_multiply(if dark { 0.12_f32 } else { 0.07_f32 }),
                                    24,
                                );
                                let badge_gal = egui::WidgetText::from(
                                    RichText::new(format!("Δ{:.2}", rp.mean_l1))
                                        .monospace()
                                        .size(8.5_f32)
                                        .strong(),
                                )
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Extend),
                                    48.0_f32,
                                    egui::TextStyle::Small,
                                );
                                let bsz = vec2(badge_gal.size().x + 8.0_f32, 14.0_f32);
                                let bx = crest
                                    .x
                                    .clamp(col1_x + col1_w + bsz.x * 0.5_f32 + 2.0_f32, col2_x - bsz.x * 0.5_f32 - 2.0_f32);
                                let br = Rect::from_center_size(pos2(bx, crest.y), bsz);
                                painter.rect(
                                    br,
                                    4,
                                    p.panel,
                                    Stroke::new(0.95_f32, field_hue),
                                    egui::StrokeKind::Inside,
                                );
                                painter.galley(br.center() - badge_gal.size() * 0.5_f32, badge_gal, field_hue);
                            }
                        }
                    }
                }

                // B) Paint Persona -> Activity Synaptic Threads (24-step hue blend + active-only beads)
                for pass_highlighted in [false, true] {
                    for (pi, person) in personas.iter().enumerate() {
                        let pid = s(&person["body"], "id");
                        let src_hue = p.ink(persona_color(pid));
                        let is_selected = self.home.ecosystem.selected_person == pid;
                        for (ai, act) in activities.iter().enumerate() {
                            if !act.members.iter().any(|m| m == pid) {
                                continue;
                            }
                            let is_highlighted = match focus {
                                CanvasFocus::HoverPerson(hp) => pi == hp,
                                CanvasFocus::Activity(fa) => ai == fa,
                                CanvasFocus::None => is_selected,
                            };
                            if is_highlighted != pass_highlighted {
                                continue;
                            }
                            let active_here = self.runner_observation.has_worker(&act.id, pid);
                            if active_here {
                                has_active_synapse = true;
                            }
                            let dst_hue = if act_live_flags[ai] {
                                p.ink(TEAL)
                            } else if act.phase == "dissolved" {
                                p.muted
                            } else {
                                p.ink(theme::ACCENT)
                            };
                            let p0 = pos2(persona_rects[pi].right(), persona_rects[pi].center().y);
                            let p3 = pos2(activity_rects[ai].left(), activity_rects[ai].center().y);
                            let mid_x = (p0.x + p3.x) * 0.5_f32;
                            let ctrl = [p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3];
                            let (line_w, alpha, bloom_alpha) = match focus {
                                CanvasFocus::HoverPerson(_) | CanvasFocus::Activity(_) => {
                                    if is_highlighted {
                                        (
                                            if active_here { 2.7_f32 } else { 2.2_f32 },
                                            0.96_f32,
                                            if active_here { 0.22_f32 } else { 0.16_f32 },
                                        )
                                    } else {
                                        (1.0_f32, if active_here { 0.24_f32 } else { 0.12_f32 }, 0.0_f32)
                                    }
                                }
                                CanvasFocus::None => {
                                    if active_here {
                                        (2.4_f32, 0.92_f32, 0.18_f32)
                                    } else if is_selected {
                                        (1.9_f32, 0.78_f32, 0.11_f32)
                                    } else {
                                        (1.25_f32, 0.36_f32, 0.0_f32)
                                    }
                                }
                            };
                            paint_synaptic_curve(
                                &painter,
                                ctrl,
                                SynapticStyle {
                                    src_color: src_hue,
                                    dst_color: dst_hue,
                                    width: line_w,
                                    alpha,
                                    bloom_alpha,
                                    dashed: false,
                                    chevron: true,
                                    active_phase: if active_here { bead_phase } else { None },
                                    dark,
                                    port_bg: stage_floor,
                                },
                            );
                        }
                    }
                }

                // C) Paint Activity -> Delivery/Folder Synaptic Threads (faded first, highlighted on top)
                for pass_highlighted in [false, true] {
                    for (di, (_href, deliv)) in deliveries.iter().enumerate() {
                        let work = s(&deliv["body"], "work");
                        let owner = s(&deliv["body"], "owner");
                        let owner_hue = p.ink(persona_color(owner));
                        let Some(ai) = activities.iter().position(|a| a.id == work) else {
                            continue;
                        };
                        let act_hue = if act_live_flags[ai] {
                            p.ink(TEAL)
                        } else if activities[ai].phase == "dissolved" {
                            p.muted
                        } else {
                            p.ink(theme::ACCENT)
                        };
                        let deliv_verified = delivery_checks
                            .get(di)
                            .and_then(|c| c.as_ref())
                            .is_some_and(EcosystemCheckSummary::all_passed);
                        let dst_hue = if deliv_verified {
                            owner_hue.lerp_to_gamma(p.ink(theme::GREEN), 0.45_f32)
                        } else {
                            owner_hue
                        };
                        let (is_highlighted, alpha, line_w, bloom_alpha) = match focus {
                            CanvasFocus::HoverPerson(hp) => {
                                let hpid = s(&personas[hp]["body"], "id");
                                if owner == hpid {
                                    (true, 0.95_f32, 2.3_f32, 0.18_f32)
                                } else if activities[ai].members.iter().any(|m| m == hpid) {
                                    (false, 0.46_f32, 1.45_f32, 0.0_f32)
                                } else {
                                    (false, 0.14_f32, 1.0_f32, 0.0_f32)
                                }
                            }
                            CanvasFocus::Activity(fa) => {
                                if ai == fa {
                                    (true, 0.94_f32, 2.3_f32, 0.18_f32)
                                } else {
                                    (false, 0.14_f32, 1.0_f32, 0.0_f32)
                                }
                            }
                            CanvasFocus::None => (false, 0.68_f32, 1.65_f32, 0.06_f32),
                        };
                        if is_highlighted != pass_highlighted {
                            continue;
                        }
                        let p0 = pos2(activity_rects[ai].right(), activity_rects[ai].center().y);
                        let p3 = pos2(output_rects[di].left(), output_rects[di].center().y);
                        let mid_x = (p0.x + p3.x) * 0.5_f32;
                        let ctrl = [p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3];
                        paint_synaptic_curve(
                            &painter,
                            ctrl,
                            SynapticStyle {
                                src_color: act_hue,
                                dst_color: dst_hue,
                                width: line_w,
                                alpha,
                                bloom_alpha,
                                dashed: false,
                                chevron: true,
                                active_phase: None,
                                dark,
                                port_bg: stage_floor,
                            },
                        );
                    }
                }
                let shown_folders = output_total.saturating_sub(deliveries.len());
                for fi in 0..shown_folders {
                    let oi = deliveries.len() + fi;
                    let work_counts = &folders[fi].2;
                    for (ai, act) in activities.iter().enumerate() {
                        if !work_counts.contains_key(&act.id) {
                            continue;
                        }
                        let (folder_alpha, folder_w) = match focus {
                            CanvasFocus::None => (0.48_f32, 1.15_f32),
                            CanvasFocus::Activity(fa) if fa == ai => (0.72_f32, 1.55_f32),
                            _ => (0.16_f32, 1.0_f32),
                        };
                        let act_hue = if act_live_flags[ai] {
                            p.ink(TEAL)
                        } else {
                            p.muted
                        };
                        let p0 = pos2(activity_rects[ai].right(), activity_rects[ai].center().y);
                        let p3 = pos2(output_rects[oi].left(), output_rects[oi].center().y + 5.0_f32);
                        let mid_x = (p0.x + p3.x) * 0.5_f32;
                        let ctrl = [p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3];
                        paint_synaptic_curve(
                            &painter,
                            ctrl,
                            SynapticStyle {
                                src_color: act_hue,
                                dst_color: p.ink(theme::BLUE),
                                width: folder_w,
                                alpha: folder_alpha,
                                bloom_alpha: 0.0_f32,
                                dashed: true,
                                chevron: false,
                                active_phase: None,
                                dark,
                                port_bg: stage_floor,
                            },
                        );
                    }
                }
                if has_active_synapse {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                }

                // D) Render Living Persona Mind Nodes (Optical Astrolabe + VAD arc + Live Status + Inline Wake/Enable + Discretionary Voice)
                for (i, (person, resp)) in personas
                    .iter()
                    .zip(persona_resps.into_iter())
                    .enumerate()
                {
                    let body = &person["body"];
                    let pid = s(body, "id");
                    let name = body["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(pid);
                    let epoch = body["epoch"].as_u64().unwrap_or(0);
                    let hue = persona_color(pid);
                    let ink = p.ink(hue);
                    let r = persona_rects[i];
                    let selected = self.home.ecosystem.selected_person == pid;
                    let is_member_of_pinned_act = active_selected_act_idx
                        .is_some_and(|ai| activities[ai].members.iter().any(|m| m == pid));
                    let is_member_of_hovered_act = hovered_activity_idx
                        .is_some_and(|ai| activities[ai].members.iter().any(|m| m == pid));
                    let is_peer_of_hovered = hovered_person_idx.is_some_and(|hp| {
                        hp != i
                            && (peer_links.contains_key(&(hp, i))
                                || peer_links.contains_key(&(i, hp)))
                    });
                    let dimmed_by_activity = active_selected_act_idx.is_some()
                        && !is_member_of_pinned_act
                        && hovered_person_idx != Some(i);

                    let eval_scope = scope.as_deref().or_else(|| {
                        active_selected_act_idx
                            .filter(|&ai| activities[ai].members.iter().any(|m| m == pid))
                            .map(|ai| activities[ai].id.as_str())
                    });
                    let liveness = self.ecosystem_persona_liveness(pid, eval_scope);
                    let working = matches!(
                        liveness,
                        PersonaLiveness::Thinking | PersonaLiveness::RunningTool
                    );
                    let is_paused = matches!(liveness, PersonaLiveness::Paused { .. });

                    let (live_eval, _base_eval, basis_code, basis_label) = {
                        let res = persona_live_eval(self, pid, eval_scope);
                        if res.2 == "contextual" || eval_scope == scope.as_deref() {
                            res
                        } else {
                            persona_live_eval(self, pid, scope.as_deref())
                        }
                    };
                    let vad = ContextualVad::from_eval(live_eval, basis_code);
                    let live_stance = eval_scope
                        .and_then(|w| self.home.ecosystem.stance_data.for_scope(pid, Some(w)))
                        .or_else(|| {
                            self.home
                                .ecosystem
                                .stance_data
                                .for_scope(pid, scope.as_deref())
                        });
                    let (card_dom, card_rest) = resolve_pole_chips(live_stance, live_eval, 2, 2);
                    let stance_effect = live_stance
                        .and_then(|ls| ls.stance.as_ref())
                        .map(|st| st.discretionary_effect.as_str())
                        .filter(|t| !t.is_empty());

                    let bg = if selected {
                        p.panel.lerp_to_gamma(p.selection, 0.72_f32)
                    } else if resp.hovered() {
                        p.hover
                    } else if dimmed_by_activity {
                        p.field.lerp_to_gamma(p.panel, 0.45_f32)
                    } else {
                        p.panel
                    };
                    paint_card_shadow(&painter, r, 9.0_f32, selected || resp.hovered(), dark);
                    if working {
                        painter.rect_stroke(
                            r.expand(2.5_f32),
                            11,
                            Stroke::new(1.5_f32, p.ink(TEAL).gamma_multiply(0.55_f32)),
                            egui::StrokeKind::Outside,
                        );
                    } else if is_paused {
                        painter.rect_stroke(
                            r.expand(2.0_f32),
                            11,
                            Stroke::new(1.4_f32, p.ink(PULSE_CORAL).gamma_multiply(0.50_f32)),
                            egui::StrokeKind::Outside,
                        );
                    } else if is_member_of_pinned_act {
                        painter.rect_stroke(
                            r.expand(2.0_f32),
                            11,
                            Stroke::new(1.6_f32, ink.gamma_multiply(0.40_f32)),
                            egui::StrokeKind::Outside,
                        );
                    }
                    painter.rect_filled(r, 9, bg);
                    design::specimen_card_chrome(
                        &painter,
                        r,
                        9.0_f32,
                        if selected || is_member_of_pinned_act {
                            Some(hue)
                        } else if is_paused {
                            Some(PULSE_CORAL)
                        } else {
                            None
                        },
                        p,
                        dark,
                    );
                    let border_stroke = if selected || is_member_of_pinned_act {
                        Stroke::new(1.7_f32, ink)
                    } else if is_paused {
                        Stroke::new(1.4_f32, p.ink(PULSE_CORAL))
                    } else if resp.hovered() || is_member_of_hovered_act || is_peer_of_hovered {
                        Stroke::new(1.4_f32, p.border.lerp_to_gamma(ink, 0.65_f32))
                    } else if dimmed_by_activity {
                        Stroke::new(1.0_f32, p.border.gamma_multiply(0.55_f32))
                    } else {
                        Stroke::new(1.0_f32, p.border)
                    };
                    painter.rect_stroke(r, 9, border_stroke, egui::StrokeKind::Inside);
                    // Left persona color spine
                    painter.rect_filled(
                        Rect::from_min_max(
                            pos2(r.left() + 1.0_f32, r.top() + 8.0_f32),
                            pos2(r.left() + 4.5_f32, r.bottom() - 8.0_f32),
                        ),
                        2,
                        if dimmed_by_activity {
                            ink.gamma_multiply(0.28_f32)
                        } else {
                            ink
                        },
                    );

                    // Upper content zone leaves full card width at bottom for Inner Stance pull-quote
                    let has_quote = stance_effect.is_some() && r.height() >= 86.0_f32;
                    let quote_h = 20.0_f32;
                    let top_zone_h = if has_quote {
                        (r.height() - quote_h - 5.0_f32).max(52.0_f32)
                    } else {
                        r.height()
                    };

                    // Optical Astrolabe Persona Sigil + real-data-only VAD Emotional Weather bezel
                    let sigil_size = (top_zone_h * 0.72_f32).clamp(38.0_f32, 50.0_f32);
                    let sigil_center = pos2(
                        r.left() + 13.0_f32 + sigil_size * 0.5_f32,
                        r.top() + top_zone_h * 0.5_f32,
                    );
                    let sigil_rect =
                        Rect::from_center_size(sigil_center, vec2(sigil_size, sigil_size));
                    self.paint_persona_sigil(ui, sigil_rect, pid, eval_scope);
                    if dimmed_by_activity {
                        let scrim_r = (sigil_size * 0.22_f32).round().clamp(3.0_f32, 16.0_f32);
                        painter.rect_filled(sigil_rect, scrim_r, bg.gamma_multiply(0.36_f32));
                    }
                    if let Some(vad_data) = vad {
                        paint_vad_weather_arc(
                            &painter,
                            sigil_center,
                            sigil_size * 0.5_f32 + 2.6_f32,
                            vad_data,
                            dimmed_by_activity,
                            p,
                        );
                    }

                    // Identity, Epoch Capsule (`epoch > 0`), Liveness + Inline Action & Poles
                    let tx = sigil_rect.right() + 10.0_f32;
                    let max_x = r.right() - 8.0_f32;
                    let tw = (max_x - tx).max(40.0_f32);
                    let block_top = r.top() + ((top_zone_h - 48.0_f32) * 0.5_f32).max(4.0_f32);
                    let name_y = block_top;
                    let status_y = name_y + 16.5_f32;
                    let pills_y = status_y + 14.5_f32;

                    // Optional inline 1-click Enable / Wake micro-button on Paused or Waiting cards
                    let mut inline_action_clicked = false;
                    let inline_btn_spec: Option<(&str, Color32, EcoAction, String)> = match &liveness
                    {
                        PersonaLiveness::Paused { scope: ctrl_scope, reason } => Some((
                            "Enable",
                            PULSE_CORAL,
                            EcoAction::EnableControl(ctrl_scope.clone()),
                            if reason.is_empty() {
                                format!("Re-enable paused scheduling for {name}")
                            } else {
                                format!("Paused: {reason}\nClick to re-enable scheduling")
                            },
                        )),
                        PersonaLiveness::Waiting(work_id) if !self.busy && self.dialog.is_none() => {
                            Some((
                                "Wake",
                                p.amber,
                                EcoAction::WakePersona(work_id.clone(), pid.to_owned()),
                                format!("Review {name}'s wait and request another decision"),
                            ))
                        }
                        _ => None,
                    };

                    let mut right_reserve = 0.0_f32;
                    if let Some((btn_label, btn_tint, btn_act, btn_tip)) = inline_btn_spec {
                        let btn_ink = p.ink(btn_tint);
                        let bgal = egui::WidgetText::from(
                            RichText::new(btn_label).monospace().size(9.5_f32).strong(),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            60.0_f32,
                            egui::TextStyle::Small,
                        );
                        let bw = bgal.size().x + 10.0_f32;
                        let bh = 15.5_f32;
                        let brect = Rect::from_min_size(
                            pos2(max_x - bw, name_y),
                            vec2(bw, bh),
                        );
                        let bresp = ui
                            .interact(brect, ui.id().with(("eco-inline-act", pid)), Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(btn_tip);
                        let bfill = bg.lerp_to_gamma(
                            btn_ink,
                            if bresp.hovered() || bresp.has_focus() {
                                0.24_f32
                            } else {
                                0.13_f32
                            },
                        );
                        let btext = p.ink_on(btn_tint, bfill);
                        painter.rect_filled(brect, 4.0_f32, bfill);
                        painter.rect_stroke(
                            brect,
                            4.0_f32,
                            Stroke::new(
                                if bresp.has_focus() { 1.3_f32 } else { 0.85_f32 },
                                if bresp.has_focus() {
                                    btext
                                } else {
                                    btn_ink.gamma_multiply(if bresp.hovered() {
                                        0.80_f32
                                    } else {
                                        0.46_f32
                                    })
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(
                                brect.center().x - bgal.size().x * 0.5_f32,
                                brect.center().y - bgal.size().y * 0.5_f32,
                            ),
                            bgal,
                            btext,
                        );
                        if bresp.clicked() {
                            inline_action_clicked = true;
                            *action = Some(btn_act);
                        }
                        right_reserve = bw + 6.0_f32;
                    } else if is_member_of_pinned_act && tw >= 112.0_f32 {
                        painter.text(
                            pos2(max_x, name_y + 2.0_f32),
                            egui::Align2::RIGHT_TOP,
                            "MEMBER",
                            FontId::monospace(9.0_f32),
                            p.ink_on(hue, bg),
                        );
                        right_reserve = 48.0_f32;
                    }

                    let epoch_galley = (epoch > 0).then(|| {
                        egui::WidgetText::from(
                            RichText::new(format!("E{epoch}")).monospace().size(9.0_f32),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            44.0_f32,
                            egui::TextStyle::Small,
                        )
                    });
                    let epoch_pill_w = epoch_galley
                        .as_ref()
                        .map_or(0.0_f32, |g| g.size().x + 8.0_f32);
                    let total_reserve = right_reserve
                        + if epoch > 0 {
                            epoch_pill_w + 5.0_f32
                        } else {
                            0.0_f32
                        };
                    let name_w = (tw - total_reserve).max(34.0_f32);
                    let name_galley = egui::WidgetText::from(
                        RichText::new(name).size(13.5_f32).strong(),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        name_w,
                        egui::TextStyle::Body,
                    );
                    let name_rendered_w = name_galley.size().x;
                    painter.galley(
                        pos2(tx, name_y),
                        name_galley,
                        if dimmed_by_activity { p.muted } else { p.text },
                    );
                    if let Some(eg) = epoch_galley {
                        let ep_tint = if epoch > 1 { p.amber } else { hue };
                        let ep_ink = p.ink(ep_tint);
                        let ep_bg = bg.lerp_to_gamma(
                            ep_ink,
                            if dimmed_by_activity { 0.06_f32 } else { 0.13_f32 },
                        );
                        let ep_fg = if dimmed_by_activity {
                            p.ink_on(p.muted, ep_bg)
                        } else {
                            p.ink_on(ep_tint, ep_bg)
                        };
                        let ep_rect = Rect::from_min_size(
                            pos2(tx + name_rendered_w + 5.0_f32, name_y + 1.5_f32),
                            vec2(epoch_pill_w, 13.5_f32),
                        );
                        painter.rect_filled(ep_rect, 4.0_f32, ep_bg);
                        painter.rect_stroke(
                            ep_rect,
                            4.0_f32,
                            Stroke::new(
                                0.75_f32,
                                ep_ink.gamma_multiply(if dimmed_by_activity { 0.22_f32 } else { 0.36_f32 }),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(
                                ep_rect.center().x - eg.size().x * 0.5_f32,
                                ep_rect.center().y - eg.size().y * 0.5_f32,
                            ),
                            eg,
                            ep_fg,
                        );
                    }

                    // Truthful liveness + basis line
                    let node_basis_txt = if basis_code == "contextual" {
                        if basis_label == "Pre-decision appraisal" {
                            "Contextual"
                        } else {
                            basis_label
                        }
                    } else {
                        basis_label
                    };
                    let (status_txt, status_col) = match &liveness {
                        PersonaLiveness::RunningTool => (
                            format!("● Running tool · {node_basis_txt}"),
                            p.ink(TEAL),
                        ),
                        PersonaLiveness::Thinking => (
                            format!("● Active · {node_basis_txt}"),
                            p.ink(TEAL),
                        ),
                        PersonaLiveness::Paused { .. } => (
                            format!("▪ Paused · {node_basis_txt}"),
                            p.ink(PULSE_CORAL),
                        ),
                        PersonaLiveness::Waiting(_) => (
                            format!("○ Waiting · {node_basis_txt}"),
                            p.ink(p.amber),
                        ),
                        PersonaLiveness::Ready => (
                            format!("● Ready · {node_basis_txt}"),
                            p.ink(TEAL),
                        ),
                        PersonaLiveness::Stopped => (
                            if basis_code == "contextual" {
                                format!("◆ {node_basis_txt} · Stopped")
                            } else {
                                format!("Stopped · {node_basis_txt}")
                            },
                            if basis_code == "contextual" {
                                ink
                            } else {
                                p.muted
                            },
                        ),
                        PersonaLiveness::Idle => (
                            if basis_code == "contextual" {
                                format!("◆ {node_basis_txt}")
                            } else {
                                node_basis_txt.to_owned()
                            },
                            if basis_code == "contextual" {
                                ink
                            } else {
                                p.muted
                            },
                        ),
                    };
                    let status_col = if dimmed_by_activity {
                        p.ink_on(p.muted, bg)
                    } else {
                        p.ink_on(status_col, bg)
                    };
                    let status_galley =
                        egui::WidgetText::from(RichText::new(&status_txt).size(10.5_f32))
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                tw,
                                egui::TextStyle::Small,
                            );
                    painter.galley(pos2(tx, status_y), status_galley, status_col);

                    // Crisp ↑ dominant & ↓ restrained micro-pills (or graceful fallback to top drives)
                    if !card_dom.is_empty() || !card_rest.is_empty() {
                        paint_card_pole_pills(
                            ui,
                            &painter,
                            tx,
                            pills_y,
                            max_x,
                            &card_dom,
                            &card_rest,
                            dimmed_by_activity,
                            p,
                        );
                    } else if let Some(ev) = live_eval {
                        let drives = top_drives(ev, 2)
                            .into_iter()
                            .map(|(k, v)| format!("{k} {:+.2}", v))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let dg =
                            egui::WidgetText::from(RichText::new(drives).monospace().size(10.5_f32))
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Truncate),
                                    tw,
                                    egui::TextStyle::Small,
                                );
                        painter.galley(
                            pos2(tx, pills_y + 1.0_f32),
                            dg,
                            p.ink_on(p.muted, bg),
                        );
                    }

                    // Always-visible italic `Inter` Inner Stance pull-quote (`discretionary_effect`, full Unicode coverage)
                    if has_quote {
                        if let Some(effect) = stance_effect {
                            let emphasized = selected || resp.hovered();
                            let strip_bg = bg.lerp_to_gamma(
                                ink,
                                if dimmed_by_activity {
                                    0.04_f32
                                } else if emphasized {
                                    if dark { 0.13_f32 } else { 0.10_f32 }
                                } else if dark {
                                    0.08_f32
                                } else {
                                    0.06_f32
                                },
                            );
                            let bar_col = if dimmed_by_activity {
                                ink.gamma_multiply(0.32_f32)
                            } else if emphasized {
                                ink.gamma_multiply(0.92_f32)
                            } else {
                                ink.gamma_multiply(0.68_f32)
                            };
                            let quote_col = if dimmed_by_activity {
                                p.ink_on(p.muted, strip_bg)
                            } else if emphasized {
                                p.ink_on(p.text.lerp_to_gamma(ink, 0.14_f32), strip_bg)
                            } else {
                                p.ink_on(p.text.lerp_to_gamma(p.muted, 0.16_f32), strip_bg)
                            };
                            let strip = Rect::from_min_max(
                                pos2(r.left() + 9.0_f32, r.bottom() - quote_h - 4.0_f32),
                                pos2(r.right() - 8.0_f32, r.bottom() - 4.0_f32),
                            );
                            painter.rect_filled(strip, 4.0_f32, strip_bg);
                            painter.rect_filled(
                                Rect::from_min_max(
                                    pos2(strip.left() + 1.5_f32, strip.top() + 3.0_f32),
                                    pos2(strip.left() + 3.5_f32, strip.bottom() - 3.0_f32),
                                ),
                                1,
                                bar_col,
                            );
                            let quote = format!("“{effect}”");
                            let qg = egui::WidgetText::from(
                                RichText::new(quote).size(11.5_f32).italics(),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                (strip.width() - 12.0_f32).max(24.0_f32),
                                egui::TextStyle::Body,
                            );
                            painter.galley(
                                pos2(
                                    strip.left() + 7.5_f32,
                                    strip.center().y - qg.size().y * 0.5_f32,
                                ),
                                qg,
                                quote_col,
                            );
                        }
                    }

                    if !inline_action_clicked {
                        if resp.double_clicked() {
                            *action = Some(EcoAction::OpenCharacter(pid.to_owned()));
                        } else if resp.clicked() {
                            picked_person = Some(pid.to_owned());
                        }
                    }
                    // Compact 2-line hover cue (full mind inspection lives cleanly in the Docked Right Lens!)
                    let ep_txt = if epoch > 0 {
                        format!("Epoch {epoch}")
                    } else {
                        "Pending".to_owned()
                    };
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{name} ({pid}) · {ep_txt} · {status_txt}\nClick to pin in Mind Lens · Double-click for Character Lab"
                        ));
                }

                // E) Render Interactive Activity Hub Nodes
                for (i, (act, resp)) in activities
                    .iter()
                    .zip(activity_resps.into_iter())
                    .enumerate()
                {
                    let r = activity_rects[i];
                    let active_run = act_live_flags[i];
                    let is_pinned = active_selected_act_idx == Some(i);
                    let hovered_person_ink = hovered_person_idx.and_then(|hp| {
                        let hpid = s(&personas[hp]["body"], "id");
                        act.members
                            .iter()
                            .any(|m| m == hpid)
                            .then(|| p.ink(persona_color(hpid)))
                    });
                    let dot_col = if active_run {
                        p.ink(TEAL)
                    } else if act.phase == "dissolved" {
                        p.muted
                    } else {
                        p.ink(theme::ACCENT)
                    };
                    let act_accent = if active_run {
                        p.ink(TEAL)
                    } else {
                        p.ink(theme::ACCENT)
                    };
                    let bg = if is_pinned {
                        p.panel.lerp_to_gamma(p.selection, 0.72_f32)
                    } else if resp.hovered() {
                        p.hover
                    } else if active_selected_act_idx.is_some()
                        && hovered_person_ink.is_none()
                    {
                        p.field.lerp_to_gamma(p.panel, 0.55_f32)
                    } else {
                        p.panel
                    };
                    paint_card_shadow(&painter, r, 9.0_f32, is_pinned || resp.hovered(), dark);
                    if is_pinned {
                        painter.rect_stroke(
                            r.expand(2.0_f32),
                            11,
                            Stroke::new(1.5_f32, act_accent.gamma_multiply(0.42_f32)),
                            egui::StrokeKind::Outside,
                        );
                    }
                    painter.rect_filled(r, 9, bg);
                    design::specimen_card_chrome(
                        &painter,
                        r,
                        9.0_f32,
                        if is_pinned || active_run {
                            Some(act_accent)
                        } else {
                            None
                        },
                        p,
                        dark,
                    );
                    let border_stroke = if is_pinned {
                        Stroke::new(1.9_f32, act_accent)
                    } else if let Some(hp_ink) = hovered_person_ink {
                        Stroke::new(1.5_f32, p.border.lerp_to_gamma(hp_ink, 0.72_f32))
                    } else if resp.hovered() {
                        Stroke::new(1.3_f32, p.border.lerp_to_gamma(act_accent, 0.60_f32))
                    } else if active_run {
                        Stroke::new(1.5_f32, p.ink(TEAL))
                    } else {
                        Stroke::new(1.0_f32, p.border)
                    };
                    painter.rect_stroke(r, 9, border_stroke, egui::StrokeKind::Inside);
                    if is_pinned {
                        painter.rect_filled(
                            Rect::from_min_max(
                                pos2(r.left() + 1.0_f32, r.top() + 8.0_f32),
                                pos2(r.left() + 4.5_f32, r.bottom() - 8.0_f32),
                            ),
                            2,
                            act_accent,
                        );
                    }

                    let dot_c = pos2(r.left() + 14.0_f32, r.top() + 16.0_f32);
                    if active_run {
                        painter.circle_filled(dot_c, 6.8_f32, dot_col.gamma_multiply(0.20_f32));
                    }
                    painter.circle_filled(dot_c, 3.8_f32, dot_col);
                    let phase_txt = if active_run {
                        "LIVE"
                    } else if act.phase == "dissolved" {
                        "ENDED"
                    } else {
                        "OPEN"
                    };
                    painter.text(
                        pos2(r.left() + 24.0_f32, r.top() + 10.0_f32),
                        egui::Align2::LEFT_TOP,
                        phase_txt,
                        FontId::monospace(10.0_f32),
                        dot_col,
                    );
                    if is_pinned && r.width() >= 145.0_f32 {
                        painter.text(
                            pos2(r.right() - 9.0_f32, r.top() + 10.5_f32),
                            egui::Align2::RIGHT_TOP,
                            "MEMBERS",
                            FontId::monospace(9.0_f32),
                            act_accent,
                        );
                    }

                    let tg = egui::WidgetText::from(
                        RichText::new(home::short_text(&act.title, 44))
                            .size(12.5_f32)
                            .strong(),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (r.width() - 20.0_f32).max(40.0_f32),
                        egui::TextStyle::Body,
                    );
                    painter.galley(pos2(r.left() + 10.0_f32, r.top() + 27.0_f32), tg, p.text);

                    let sub = format!(
                        "{} · {}",
                        counted(act.members.len() as u64, "persona", "personas"),
                        counted(act.deliveries.len() as u64, "delivery", "deliveries"),
                    );
                    paint_truncated_text(
                        ui,
                        &painter,
                        pos2(r.left() + 10.0_f32, r.bottom() - 19.0_f32),
                        RichText::new(sub).size(11.0_f32),
                        (r.width() - 20.0_f32).max(40.0_f32),
                        egui::TextStyle::Small,
                        p.muted,
                    );
                    if resp.double_clicked() {
                        *action = Some(EcoAction::OpenActivity(act.id.clone()));
                    } else if resp.clicked() {
                        if self.home.ecosystem.selected_activity.as_deref()
                            == Some(act.id.as_str())
                        {
                            toggled_activity = Some(None);
                        } else {
                            toggled_activity = Some(Some(act.id.clone()));
                        }
                    }
                    let member_chips: Vec<(String, Color32)> = act
                        .members
                        .iter()
                        .take(6)
                        .map(|m| (self.label(m).to_owned(), p.ink(persona_color(m))))
                        .collect();
                    let extra_members = act.members.len().saturating_sub(6);
                    let act_title = act.title.clone();
                    let act_kind = if act.kind == "social" {
                        "Conversation"
                    } else {
                        "Task"
                    };
                    let act_deliveries = act.deliveries.len();
                    let act_open_requests = act.open_requests;
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(move |ui| {
                            ui.set_max_width(290.0_f32);
                            ui.label(RichText::new(&act_title).strong().color(p.text));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(phase_txt)
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(dot_col),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "· {act_kind} · {}",
                                        counted(act_deliveries as u64, "delivery", "deliveries")
                                    ))
                                    .small()
                                    .color(p.muted),
                                );
                                if act_open_requests > 0 {
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}",
                                            counted(
                                                act_open_requests as u64,
                                                "human request",
                                                "human requests"
                                            )
                                        ))
                                        .small()
                                        .color(p.ink(theme::ACCENT)),
                                    );
                                }
                            });
                            if !member_chips.is_empty() {
                                ui.add_space(3.0_f32);
                                ui.label(design::caption("Members", p.muted));
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, (m_name, m_col)) in member_chips.iter().enumerate() {
                                        if idx > 0 {
                                            ui.label(RichText::new("·").small().color(p.muted));
                                        }
                                        ui.label(
                                            RichText::new(m_name)
                                                .size(12.0_f32)
                                                .strong()
                                                .color(*m_col),
                                        );
                                    }
                                    if extra_members > 0 {
                                        ui.label(
                                            RichText::new(format!("+{extra_members} more"))
                                                .small()
                                                .color(p.muted),
                                        );
                                    }
                                });
                            }
                            ui.add_space(3.0_f32);
                            ui.label(
                                RichText::new(if is_pinned {
                                    "Click to clear member highlight · Double-click to open Activity"
                                } else {
                                    "Click to highlight members · Double-click to open Activity"
                                })
                                .small()
                                .color(p.muted),
                            );
                        });
                }

                // F) Render Tactile Delivery Folio Nodes & Archival Folder Tab Silhouettes
                let asset_paths: BTreeMap<&str, &str> = self
                    .snapshot
                    .assets
                    .iter()
                    .map(|a| (s(a, "reference"), s(&a["body"], "path")))
                    .collect();

                for (i, (href, deliv)) in deliveries.iter().enumerate() {
                    let r = output_rects[i];
                    let body = &deliv["body"];
                    let owner = s(body, "owner");
                    let work = s(body, "work");
                    let owner_col = persona_color(owner);
                    let hue = p.ink(owner_col);
                    let check_summary = delivery_checks.get(i).and_then(|c| c.as_ref());
                    let artifacts = body["artifacts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    let files = artifacts.len();
                    let verified = check_summary.is_some_and(EcosystemCheckSummary::all_passed);
                    let is_focused_deliv = match focus {
                        CanvasFocus::HoverPerson(hp) => owner == s(&personas[hp]["body"], "id"),
                        CanvasFocus::Activity(fa) => work == activities[fa].id.as_str(),
                        CanvasFocus::None => false,
                    };

                    // Deduplicated inline format tags for the folio footer
                    let mut seen_tags: BTreeSet<&'static str> = BTreeSet::new();
                    let mut fmt_tags: Vec<(&'static str, Color32)> = Vec::new();
                    for f in artifacts.iter().filter_map(Value::as_str) {
                        let path = asset_paths.get(f).copied().unwrap_or(f);
                        let (tag, col) = format_pill(path);
                        if seen_tags.insert(tag) {
                            fmt_tags.push((tag, col));
                            if fmt_tags.len() >= 3 {
                                break;
                            }
                        }
                    }

                    let resp = ui.interact(r, ui.id().with(("eco-deliv", href)), Sense::click());

                    // Offset stacked folio sheet when `files >= 2`
                    let front_r = if files >= 2 {
                        let fr = Rect::from_min_max(r.min, r.max - vec2(3.5_f32, 3.0_f32));
                        let back_r = fr.translate(vec2(3.5_f32, 3.0_f32));
                        paint_card_shadow(&painter, back_r, 8.0_f32, resp.hovered() || is_focused_deliv, dark);
                        painter.rect_filled(
                            back_r,
                            8,
                            p.panel
                                .lerp_to_gamma(p.field, if dark { 0.45_f32 } else { 0.34_f32 }),
                        );
                        painter.rect_stroke(
                            back_r,
                            8,
                            Stroke::new(0.9_f32, p.border.gamma_multiply(0.86_f32)),
                            egui::StrokeKind::Inside,
                        );
                        if files >= 4 {
                            let mid_r = fr.translate(vec2(1.75_f32, 1.5_f32));
                            painter.rect_stroke(
                                mid_r,
                                8,
                                Stroke::new(0.7_f32, p.border.gamma_multiply(0.55_f32)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        fr
                    } else {
                        paint_card_shadow(&painter, r, 8.0_f32, resp.hovered() || is_focused_deliv, dark);
                        r
                    };

                    painter.rect_filled(front_r, 8, if resp.hovered() { p.hover } else { p.panel });
                    design::specimen_card_chrome(
                        &painter,
                        front_r,
                        8.0_f32,
                        if verified {
                            Some(theme::GREEN)
                        } else if resp.hovered() || is_focused_deliv {
                            Some(owner_col)
                        } else {
                            None
                        },
                        p,
                        dark,
                    );
                    painter.rect_stroke(
                        front_r,
                        8,
                        Stroke::new(
                            if resp.hovered() || is_focused_deliv {
                                1.5_f32
                            } else {
                                1.0_f32
                            },
                            if resp.hovered() || is_focused_deliv {
                                hue
                            } else {
                                p.border
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    // Right-edge owner spine
                    painter.rect_filled(
                        Rect::from_min_max(
                            pos2(front_r.right() - 4.5_f32, front_r.top() + 7.0_f32),
                            pos2(front_r.right() - 1.0_f32, front_r.bottom() - 7.0_f32),
                        ),
                        2,
                        hue,
                    );

                    // Honest green geometric Verified Seal Medallion STRICTLY ONLY when `all_passed()`
                    let badge_right_reserve = if verified {
                        let seal_c = pos2(front_r.right() - 15.0_f32, front_r.top() + 13.0_f32);
                        paint_verified_seal_medallion(&painter, seal_c, 14.5_f32, p, dark);
                        26.0_f32
                    } else {
                        10.0_f32
                    };
                    let deliv_text_w = (front_r.width() - 20.0_f32).max(40.0_f32);
                    let badge_text_w = (front_r.width() - 12.0_f32 - badge_right_reserve).max(36.0_f32);
                    let files_tag = counted(files as u64, "FILE", "FILES");
                    let (badge_txt, badge_col) = match check_summary {
                        Some(cs) if cs.all_passed() => (
                            format!("VERIFIED · {files_tag}"),
                            p.ink(theme::GREEN),
                        ),
                        Some(cs) if cs.passed > 0 && cs.failed > 0 => (
                            format!("FOLIO · {files_tag} · ! {}/{} PASSED", cs.passed, cs.total),
                            p.ink(theme::ACCENT),
                        ),
                        Some(cs) if cs.failed > 0 => (
                            format!("FOLIO · {files_tag} · ! CHECK ISSUE"),
                            p.ink(theme::ACCENT),
                        ),
                        Some(cs) => (
                            format!(
                                "FOLIO · {files_tag} · {}",
                                counted(cs.total as u64, "CHECK", "CHECKS")
                            ),
                            p.ink(TEAL),
                        ),
                        None => (format!("FOLIO · {files_tag}"), p.ink(TEAL)),
                    };
                    paint_truncated_text(
                        ui,
                        &painter,
                        pos2(front_r.left() + 10.0_f32, front_r.top() + 7.5_f32),
                        RichText::new(badge_txt).monospace().size(9.0_f32),
                        badge_text_w,
                        egui::TextStyle::Small,
                        badge_col,
                    );
                    let mut title_job = egui::WidgetText::from(
                        RichText::new(home::short_text(s(body, "title"), 104))
                            .size(11.8_f32)
                            .strong()
                            .color(p.text),
                    )
                    .into_layout_job(
                        ui.style(),
                        egui::FontSelection::Default,
                        egui::Align::LEFT,
                    );
                    let title_wrap = &mut std::sync::Arc::make_mut(&mut title_job).wrap;
                    title_wrap.max_width = deliv_text_w;
                    title_wrap.max_rows = if front_r.height() >= 68.0_f32 { 2 } else { 1 };
                    let tg = ui.fonts_mut(|f| f.layout_job((*title_job).clone()));
                    painter.galley(
                        pos2(front_r.left() + 10.0_f32, front_r.top() + 21.5_f32),
                        tg,
                        p.text,
                    );

                    // Bottom row: owner attribution + right-aligned inline format tags
                    let footer_cy = front_r.bottom() - 11.0_f32;
                    let owner_min_w = 54.0_f32;
                    let tags_left = if !fmt_tags.is_empty() {
                        paint_inline_format_tags(
                            ui,
                            &painter,
                            front_r.right() - 9.0_f32,
                            footer_cy,
                            front_r.left() + 10.0_f32 + owner_min_w,
                            &fmt_tags,
                            p,
                        )
                    } else {
                        front_r.right() - 9.0_f32
                    };
                    let owner_w = (tags_left - (front_r.left() + 10.0_f32) - 4.0_f32).max(36.0_f32);
                    paint_truncated_text(
                        ui,
                        &painter,
                        pos2(front_r.left() + 10.0_f32, footer_cy - 6.5_f32),
                        RichText::new(format!("by {}", self.label(owner))).size(10.8_f32),
                        owner_w,
                        egui::TextStyle::Small,
                        p.muted,
                    );
                    if resp.clicked() {
                        *action = Some(EcoAction::OpenDelivery(href.clone(), work.to_owned()));
                    }
                    let mut deliv_hover = format!(
                        "{}\nby {} · Click to inspect in Delivery Desk",
                        s(body, "title"),
                        self.label(owner)
                    );
                    if let Some(cs) = check_summary {
                        deliv_hover.push_str(&format!("\n{}", cs.hover_line()));
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(deliv_hover);
                }

                if overflow_deliveries > 0 {
                    let more_txt = format!("+{overflow_deliveries} more in Deliveries →");
                    let accent = p.ink(theme::ACCENT);
                    let pad_x = 8.0_f32;
                    let pill_h = 18.0_f32;
                    let max_pill_w = col3_w.max(60.0_f32);
                    let galley = egui::WidgetText::from(
                        RichText::new(&more_txt).monospace().size(10.0_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (max_pill_w - pad_x * 2.0_f32).max(24.0_f32),
                        egui::TextStyle::Small,
                    );
                    let pill_w = (galley.size().x + pad_x * 2.0_f32).min(max_pill_w);
                    let pill_rect = Rect::from_min_size(
                        pos2(col3_x + col3_w - pill_w, rect.bottom() - pill_h - 6.0_f32),
                        vec2(pill_w, pill_h),
                    );
                    let more_resp = ui
                        .interact(
                            pill_rect,
                            ui.id().with("eco-more-deliveries"),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let fill = if more_resp.hovered() {
                        accent.gamma_multiply(0.18_f32)
                    } else {
                        accent.gamma_multiply(0.09_f32)
                    };
                    let stroke_col = accent.gamma_multiply(if more_resp.hovered() {
                        0.65_f32
                    } else {
                        0.32_f32
                    });
                    painter.rect_filled(pill_rect, 5.0_f32, fill);
                    painter.rect_stroke(
                        pill_rect,
                        5.0_f32,
                        Stroke::new(0.8_f32, stroke_col),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(
                        pos2(
                            pill_rect.left() + pad_x,
                            pill_rect.center().y - galley.size().y * 0.5_f32,
                        ),
                        galley,
                        accent,
                    );
                    if more_resp.clicked() {
                        *action = Some(EcoAction::OpenDeliveries);
                    }
                    more_resp.on_hover_text(format!(
                        "Showing {} of {} in scope · Click to view all in Deliveries",
                        deliveries.len(),
                        counted(total_scoped_deliveries as u64, "delivery", "deliveries"),
                    ));
                }

                // Archival Folder Tab Silhouettes on Output Folders
                for fi in 0..shown_folders {
                    let (folder, count, _) = &folders[fi];
                    let oi = deliveries.len() + fi;
                    let r = output_rects[oi];
                    let resp = ui.interact(r, ui.id().with(("eco-folder", folder)), Sense::click());
                    let blue_ink = p.ink(theme::BLUE);
                    let body_r = paint_archival_folder(
                        &painter,
                        r,
                        resp.hovered(),
                        theme::BLUE,
                        p,
                        dark,
                    );
                    let tab_label_w = (r.width() * 0.38_f32 - 10.0_f32).max(32.0_f32);
                    paint_truncated_text(
                        ui,
                        &painter,
                        pos2(r.left() + 8.0_f32, r.top() + 2.2_f32),
                        RichText::new("FOLDER").monospace().size(8.0_f32),
                        tab_label_w,
                        egui::TextStyle::Small,
                        blue_ink,
                    );
                    let count_str = counted(*count as u64, "file", "files");
                    let count_galley = egui::WidgetText::from(
                        RichText::new(&count_str).monospace().size(9.5_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        72.0_f32,
                        egui::TextStyle::Small,
                    );
                    let pill_w = count_galley.size().x + 9.0_f32;
                    let pill_h = 15.0_f32;
                    let pill_r = Rect::from_min_size(
                        pos2(
                            body_r.right() - pill_w - 10.0_f32,
                            body_r.center().y - pill_h * 0.5_f32,
                        ),
                        vec2(pill_w, pill_h),
                    );
                    painter.rect_filled(pill_r, 4.0_f32, blue_ink.gamma_multiply(0.12_f32));
                    painter.rect_stroke(
                        pill_r,
                        4.0_f32,
                        Stroke::new(0.75_f32, blue_ink.gamma_multiply(0.32_f32)),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(
                        pos2(
                            pill_r.center().x - count_galley.size().x * 0.5_f32,
                            pill_r.center().y - count_galley.size().y * 0.5_f32,
                        ),
                        count_galley,
                        blue_ink,
                    );

                    let folder_text_w = (pill_r.left() - (body_r.left() + 12.0_f32) - 8.0_f32).max(40.0_f32);
                    let fg = egui::WidgetText::from(
                        RichText::new(folder.as_str()).size(12.5_f32).strong(),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        folder_text_w,
                        egui::TextStyle::Body,
                    );
                    painter.galley(
                        pos2(
                            body_r.left() + 12.0_f32,
                            body_r.center().y - fg.size().y * 0.5_f32,
                        ),
                        fg,
                        p.text,
                    );
                    if resp.clicked() {
                        *action = Some(EcoAction::OpenArtifacts);
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{folder} · {}\nClick to browse Retained Artifacts",
                            counted(*count as u64, "active file", "active files")
                        ));
                }

                if active_selected_act_idx.is_some()
                    && ui.rect_contains_pointer(rect)
                    && ui.input(|i| i.pointer.primary_clicked())
                    && picked_person.is_none()
                    && toggled_activity.is_none()
                    && action.is_none()
                {
                    clear_activity_from_bg = true;
                }

                if personas.is_empty() {
                    let msg_galley = egui::WidgetText::from(
                        RichText::new(
                            "Add personas and create a task to see the live ecosystem.",
                        )
                        .size(14.0_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Wrap),
                        (rect.width() - 48.0_f32).max(120.0_f32),
                        egui::TextStyle::Body,
                    );
                    painter.galley(
                        pos2(
                            rect.center().x - msg_galley.size().x * 0.5_f32,
                            rect.center().y - msg_galley.size().y * 0.5_f32,
                        ),
                        msg_galley,
                        p.muted,
                    );
                } else {
                    let lane_cy = top_y + body_h * 0.5_f32;
                    if activities.is_empty() {
                        paint_empty_lane_card(
                            ui,
                            &painter,
                            pos2(col2_x + col2_w * 0.5_f32, lane_cy),
                            col2_w,
                            body_h,
                            if scope.is_some() {
                                "NO ACTIVITIES IN SCOPE"
                            } else {
                                "NO ACTIVITIES YET"
                            },
                            "Create a task or conversation to connect personas.",
                            p,
                        );
                    }
                    if output_total == 0 {
                        paint_empty_lane_card(
                            ui,
                            &painter,
                            pos2(col3_x + col3_w * 0.5_f32, lane_cy),
                            col3_w,
                            body_h,
                            "NO OUTPUTS YET",
                            "Deliveries and artifact folders appear as work ships.",
                            p,
                        );
                    }
                }
                };
                if let Some(vh) = scroll_viewport_h {
                    egui::ScrollArea::vertical()
                        .id_salt("eco-canvas-scroll")
                        .max_height(vh)
                        .auto_shrink([false, false])
                        .show(ui, |ui| paint_stage(ui));
                } else {
                    paint_stage(ui);
                }
            })
            .response;
        design::specimen_card_chrome(ui.painter(), outer_resp.rect, 10.0_f32, None, p, dark);
        self.home.ecosystem.hovered_person = hovered_person_id;
        if let Some(new_res) = toggled_resonance {
            self.home.ecosystem.focused_resonance = new_res;
        }
        if let Some(new_act) = toggled_activity {
            if let Some(ref aid) = new_act {
                if let Some(act) = self.home_index.activity(aid) {
                    if !act.members.is_empty()
                        && !act
                            .members
                            .iter()
                            .any(|m| m == &self.home.ecosystem.selected_person)
                    {
                        self.home.ecosystem.selected_person = act.members[0].clone();
                    }
                }
            }
            self.home.ecosystem.selected_activity = new_act;
        } else if let Some(pid) = picked_person {
            let outside_pinned = self
                .home
                .ecosystem
                .selected_activity
                .as_deref()
                .and_then(|aid| self.home_index.activity(aid))
                .is_some_and(|a| !a.members.iter().any(|m| m == &pid));
            if outside_pinned {
                self.home.ecosystem.selected_activity = None;
            }
            self.home.ecosystem.selected_person = pid;
        } else if clear_activity_from_bg && action.is_none() {
            self.home.ecosystem.selected_activity = None;
            self.home.ecosystem.focused_resonance = None;
        }
    }

    fn ecosystem_mind_lens(
        &self,
        ui: &mut Ui,
        contract: &FeatureContract,
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let previewing = self
            .home
            .ecosystem
            .hovered_person
            .as_deref()
            .is_some_and(|hp| hp != self.home.ecosystem.selected_person);
        let pid = self
            .home
            .ecosystem
            .hovered_person
            .as_deref()
            .unwrap_or(self.home.ecosystem.selected_person.as_str());
        let person = self
            .records("personas")
            .iter()
            .find(|pr| s(&pr["body"], "id") == pid);
        let Some(person) = person else {
            card(ui).show(ui, |ui| {
                ui.weak("Select a persona on the observatory stage to inspect its live mind.");
            });
            return;
        };
        let body = &person["body"];
        let name = body["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(pid);
        let epoch = body["epoch"].as_u64().unwrap_or(0);
        let hue = persona_color(pid);
        let ink = p.ink(hue);
        let scope = self.home.ecosystem.activity_filter.as_deref();
        let effective_scope = scope.or_else(|| {
            self.home
                .ecosystem
                .selected_activity
                .as_deref()
                .filter(|aid| {
                    self.home_index
                        .activity(aid)
                        .is_some_and(|a| a.members.iter().any(|m| m == pid))
                })
        });
        let (live_eval, base_eval, basis_code, basis_label) = {
            let res = persona_live_eval(self, pid, effective_scope);
            if res.2 == "contextual" || effective_scope == scope {
                res
            } else {
                persona_live_eval(self, pid, scope)
            }
        };
        let intention = effective_scope
            .and_then(|w| persona_latest_intention(self, pid, Some(w)))
            .or_else(|| persona_latest_intention(self, pid, scope));
        let live_stance = effective_scope
            .and_then(|w| self.home.ecosystem.stance_data.for_scope(pid, Some(w)))
            .or_else(|| self.home.ecosystem.stance_data.for_scope(pid, scope));
        let (dom_poles, rest_poles) = resolve_pole_chips(live_stance, live_eval, 2, 2);
        let tensions = resolve_profile_tensions(live_stance, live_eval, 1);
        let stance_summary = live_stance.and_then(|ls| ls.stance.as_ref());
        let basis_short = basis_short_label(basis_code, basis_label);
        let basis_pill = basis_pill_text(basis_code, basis_label);

        let authored_files = self
            .snapshot
            .assets
            .iter()
            .filter(|a| a["current"] != false && a["body"]["retired"] != true && a["body"]["owner"] == pid)
            .count();
        let authored_deliveries = self
            .records("deliveries")
            .iter()
            .filter(|d| s(&d["body"], "owner") == pid)
            .count();
        let trials_count = self
            .character_decisions
            .iter()
            .filter(|d| d["actor"] == pid && d["maintenance"]["kind"] == "trial")
            .count();

        let vad = ContextualVad::from_eval(live_eval, basis_code);
        let deck_shadow = if dark {
            egui::Shadow::NONE
        } else {
            egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(10),
            }
        };
        let inspector_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .shadow(deck_shadow)
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);

                // Header bar: Optical Astrolabe + Name + Epoch + Basis + Preview cue
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 9.0_f32;
                    let (av_r, _) =
                        ui.allocate_exact_size(vec2(42.0_f32, 42.0_f32), Sense::hover());
                    self.paint_persona_sigil(ui, av_r, pid, effective_scope);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.set_max_width((inner_w - 52.0_f32).max(120.0_f32));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                            ui.label(design::display(name, 21.0_f32).color(ink));
                            if epoch > 0 {
                                theme::badge(
                                    ui,
                                    &format!("E{epoch}"),
                                    if epoch > 1 { p.amber } else { ink },
                                );
                            }
                            theme::badge(
                                ui,
                                if basis_code == "contextual" {
                                    "Contextual"
                                } else {
                                    &basis_pill
                                },
                                if basis_code == "contextual" { TEAL } else { p.muted },
                            );
                            if previewing {
                                let preview_bg = p.panel.lerp_to_gamma(p.ink(PURPLE), 0.12_f32);
                                ui_atomic_pill(
                                    ui,
                                    "PREVIEW",
                                    p.ink_on(PURPLE, preview_bg),
                                    preview_bg,
                                    p.ink(PURPLE).gamma_multiply(0.36_f32),
                                    9.0_f32,
                                    Some("Hovering on observatory stage · click to pin"),
                                );
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} · {} · {}",
                                counted(authored_files as u64, "file", "files"),
                                counted(authored_deliveries as u64, "folio", "folios"),
                                counted(trials_count as u64, "trial", "trials"),
                            ))
                            .size(11.0_f32)
                            .color(p.muted),
                        );
                    });
                });
                ui.add_space(6.0_f32);

                // Unclipped 12-axis Mini Compass + Top 5 Contextual/Baseline Drives side-by-side
                let radar_px = 142.0_f32;
                let radar_h = 132.0_f32;
                let radar_radius = 39.0_f32;
                let col_gap = 8.0_f32;
                let side_by_side = inner_w >= radar_px + col_gap + 178.0_f32;
                let draw_radar_widget = |ui: &mut Ui| {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(radar_px, radar_h), Sense::hover());
                    paint_radar(
                        ui.painter(),
                        r.center(),
                        radar_radius,
                        contract,
                        live_eval,
                        base_eval,
                        hue,
                        p,
                        true,
                    );
                };
                let draw_drive_bars = |ui: &mut Ui, col_w: f32| {
                    ui.label(design::caption(
                        if basis_code == "contextual" {
                            "Contextual shifts"
                        } else {
                            "Baseline drives"
                        },
                        p.muted,
                    ));
                    ui.add_space(2.0_f32);
                    if let Some(ev) = live_eval {
                        let shifts = contextual_shifts(ev, base_eval, 5);
                        let any_delta = basis_code == "contextual"
                            && shifts
                                .iter()
                                .any(|(_, _, d)| d.is_some_and(|v| v.abs() >= 0.01_f64));
                        let row_gap = 4.0_f32;
                        let label_w = if col_w >= 195.0_f32 { 82.0_f32 } else { 74.0_f32 };
                        let val_w = if any_delta {
                            78.0_f32.min(
                                (col_w - label_w - row_gap * 2.0_f32 - 22.0_f32).max(38.0_f32),
                            )
                        } else {
                            38.0_f32
                        };
                        let bar_w = (col_w - label_w - val_w - row_gap * 2.0_f32)
                            .clamp(20.0_f32, 92.0_f32);
                        for (axis, val, delta_opt) in shifts {
                            let delta = delta_opt.unwrap_or(0.0_f64);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = row_gap;
                                ui.allocate_ui_with_layout(
                                    vec2(label_w, 15.0_f32),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_max_width(label_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(title(&axis)).size(11.0_f32),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                let (br, _) = ui.allocate_exact_size(
                                    vec2(bar_w, 7.0_f32),
                                    Sense::hover(),
                                );
                                let bp = ui.painter();
                                bp.rect_filled(br, 3.5_f32, p.field);
                                let mid = br.center().x;
                                let frac = (val as f32).clamp(-1.0_f32, 1.0_f32);
                                let fill_r = if frac >= 0.0_f32 {
                                    Rect::from_min_max(
                                        pos2(mid, br.top()),
                                        pos2(mid + frac * bar_w * 0.5_f32, br.bottom()),
                                    )
                                } else {
                                    Rect::from_min_max(
                                        pos2(mid + frac * bar_w * 0.5_f32, br.top()),
                                        pos2(mid, br.bottom()),
                                    )
                                };
                                bp.rect_filled(
                                    fill_r,
                                    3.5_f32,
                                    if frac >= 0.0_f32 { ink } else { p.muted },
                                );
                                bp.vline(mid, br.y_range(), Stroke::new(1.0_f32, p.border));
                                ui.allocate_ui_with_layout(
                                    vec2(val_w, 15.0_f32),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_max_width(val_w);
                                        if basis_code == "contextual" && delta.abs() >= 0.01_f64 {
                                            let d_col = if delta >= 0.0_f64 {
                                                p.ink(TEAL)
                                            } else {
                                                p.ink(theme::ACCENT)
                                            };
                                            let mut job = egui::text::LayoutJob::default();
                                            let mono = FontId::monospace(10.0_f32);
                                            job.append(
                                                &format!("{:+.2}", val),
                                                0.0_f32,
                                                egui::TextFormat::simple(mono.clone(), p.text),
                                            );
                                            job.append(
                                                &format!(" ({:+.2})", delta),
                                                0.0_f32,
                                                egui::TextFormat::simple(mono, d_col),
                                            );
                                            ui.add(egui::Label::new(job).truncate());
                                        } else {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("{:+.2}", val))
                                                        .monospace()
                                                        .size(10.0_f32)
                                                        .color(p.muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    },
                                );
                            });
                        }
                    } else if basis_label == "Initializing" {
                        ui.weak("Initializing character package…");
                    } else {
                        ui.weak("Ready to initialize on first activity.");
                    }
                };

                if side_by_side {
                    let bars_w = (inner_w - radar_px - col_gap).max(160.0_f32);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = col_gap;
                        draw_radar_widget(ui);
                        ui.vertical(|ui| {
                            ui.set_width(bars_w);
                            ui.set_max_width(bars_w);
                            draw_drive_bars(ui, bars_w);
                        });
                    });
                } else {
                    draw_radar_widget(ui);
                    ui.add_space(5.0_f32);
                    draw_drive_bars(ui, inner_w);
                }

                // Real-data-only compact VAD Emotional Weather tri-meter (strictly omitted when unrecorded)
                if let Some(vad_data) = vad {
                    ui.add_space(5.0_f32);
                    ui_mind_vad_strip(ui, vad_data, p, dark);
                }

                // Compact Poles, Tension & Recent Shift row
                let state_summary = live_stance.and_then(|ls| ls.state.as_ref());
                let recent_shifts = state_summary
                    .map(|st| st.recent_shifts.as_slice())
                    .unwrap_or(&[]);
                if !dom_poles.is_empty()
                    || !rest_poles.is_empty()
                    || !tensions.is_empty()
                    || !recent_shifts.is_empty()
                {
                    ui.add_space(5.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
                        for chip in &dom_poles {
                            ui_pole_pill(ui, chip, p);
                        }
                        for chip in &rest_poles {
                            ui_pole_pill(ui, chip, p);
                        }
                        if let Some(t) = tensions.first() {
                            let purple_ink = p.ink(PURPLE);
                            let tip = format!(
                                "{basis_short} profile tension: {} ({:+.2}) vs {} ({:+.2})",
                                title(&t.top_axis),
                                t.top_value,
                                title(&t.bottom_axis),
                                t.bottom_value,
                            );
                            ui_atomic_pill(
                                ui,
                                &format!("Δ{:.2}", t.spread),
                                purple_ink,
                                purple_ink.gamma_multiply(0.10_f32),
                                purple_ink.gamma_multiply(0.30_f32),
                                10.0_f32,
                                Some(&tip),
                            );
                        }
                        if let Some(sh) = recent_shifts.first() {
                            let shift_col = if sh.delta >= 0.0_f64 {
                                p.ink(TEAL)
                            } else {
                                p.ink(theme::ACCENT)
                            };
                            let rev = if sh.reversed_from_previous { " ↔" } else { "" };
                            let basis_note = state_summary
                                .map(|st| st.basis.as_str())
                                .filter(|b| !b.is_empty())
                                .unwrap_or(basis_code);
                            let tip = format!(
                                "Recent shift ({basis_note}) · {}: {:+.2} → {:+.2} ({:+.2}){}",
                                title(&sh.axis),
                                sh.previous,
                                sh.current,
                                sh.delta,
                                if sh.reversed_from_previous {
                                    " · sign reversed"
                                } else {
                                    ""
                                }
                            );
                            ui_atomic_pill(
                                ui,
                                &format!("{} {:+.2}{rev}", short_axis_label(&sh.axis), sh.delta),
                                shift_col,
                                shift_col.gamma_multiply(0.10_f32),
                                shift_col.gamma_multiply(0.30_f32),
                                10.0_f32,
                                Some(&tip),
                            );
                        }
                    });
                }

                // Active Stance Editorial Voice Quote (or recorded intention fallback)
                if let Some(stance) =
                    stance_summary.filter(|st| !st.discretionary_effect.is_empty())
                {
                    ui.add_space(6.0_f32);
                    let quote_txt = home::short_text(&stance.discretionary_effect, 140);
                    let stance_work_tip = live_stance
                        .map(|ls| ls.work.as_str())
                        .filter(|w| !w.is_empty())
                        .and_then(|w| self.home_index.activity(w))
                        .map(|a| format!("{}\n\nActivity: {}", stance.discretionary_effect, a.title))
                        .unwrap_or_else(|| stance.discretionary_effect.clone());
                    let frame_resp = egui::Frame::new()
                        .fill(p.field.lerp_to_gamma(ink, 0.08_f32))
                        .stroke(Stroke::new(0.9_f32, p.border.lerp_to_gamma(ink, 0.38_f32)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin {
                            left: 11,
                            right: 8,
                            top: 6,
                            bottom: 6,
                        })
                        .show(ui, |ui| {
                            let box_w = ui.available_width();
                            ui.set_width(box_w);
                            ui.set_max_width(box_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("“{quote_txt}”"))
                                        .size(12.5_f32)
                                        .italics()
                                        .color(p.text),
                                )
                                .wrap(),
                            )
                            .on_hover_text(stance_work_tip);
                        })
                        .response;
                    let sr = frame_resp.rect;
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            pos2(sr.left() + 3.0_f32, sr.top() + 5.0_f32),
                            pos2(sr.left() + 5.5_f32, sr.bottom() - 5.0_f32),
                        ),
                        2,
                        ink,
                    );
                } else if let Some((state, field_label, note, _work_title)) = intention {
                    ui.add_space(6.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.9_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            let ibox_w = ui.available_width();
                            ui.set_width(ibox_w);
                            ui.set_max_width(ibox_w);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(design::caption(field_label, p.muted));
                                ui.label(
                                    RichText::new(format!("· {state}"))
                                        .size(11.0_f32)
                                        .color(p.ink(TEAL)),
                                );
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(home::short_text(note, 130))
                                        .size(11.5_f32)
                                        .color(p.text),
                                )
                                .wrap(),
                            )
                            .on_hover_text(note);
                        });
                }

                ui.add_space(7.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if ui
                        .add(
                            theme::primary("Mind Lab →").min_size(vec2(0.0_f32, 24.0_f32)),
                        )
                        .clicked()
                    {
                        *action = Some(EcoAction::OpenCharacter(pid.to_owned()));
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Profile").size(12.0_f32))
                                .min_size(vec2(0.0_f32, 24.0_f32)),
                        )
                        .clicked()
                    {
                        *action = Some(EcoAction::OpenProfile(pid.to_owned()));
                    }
                    let can_message = self.ecosystem_message_target_work().is_some();
                    if ui
                        .add_enabled(
                            can_message,
                            egui::Button::new(RichText::new("Message…").size(12.0_f32))
                                .min_size(vec2(0.0_f32, 24.0_f32)),
                        )
                        .on_disabled_hover_text(
                            "Create an activity first to message this persona",
                        )
                        .clicked()
                    {
                        *action = Some(EcoAction::MessagePerson(pid.to_owned()));
                    }
                });
            })
            .response;
        design::specimen_card_chrome(
            ui.painter(),
            inspector_resp.rect,
            10.0_f32,
            Some(hue),
            p,
            dark,
        );
    }

    fn ecosystem_focal_stack(
        &mut self,
        ui: &mut Ui,
        panel_h: f32,
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let deck_shadow = if dark {
            egui::Shadow::NONE
        } else {
            egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(10),
            }
        };
        let scope = self.home.ecosystem.activity_filter.clone();
        let scope_ref = scope.as_deref();

        // Gather real data for all three focal tabs
        let paused_items: Vec<(String, String, String)> = self
            .records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
            .map(|c| {
                let ctrl_scope = s(c, "scope").to_owned();
                let label = ctrl_scope
                    .strip_prefix("persona:")
                    .map(|id| self.label(id).to_owned())
                    .unwrap_or_else(|| ctrl_scope.clone());
                let reason = s(c, "reason").to_owned();
                (ctrl_scope, label, reason)
            })
            .collect();

        let all_requests = self.records("human_requests");
        let open_request_indices: Vec<usize> = self
            .home_index
            .requests
            .iter()
            .copied()
            .filter(|&i| {
                all_requests
                    .get(i)
                    .is_some_and(|r| scope_ref.is_none_or(|w| s(&r["body"], "work") == w))
            })
            .collect();

        let waiting_items: Vec<(String, String, String)> = self
            .records("personas")
            .iter()
            .filter_map(|pr| {
                let pid = s(&pr["body"], "id");
                if let PersonaLiveness::Waiting(work_id) =
                    self.ecosystem_persona_liveness(pid, scope_ref)
                {
                    let wtitle = self
                        .home_index
                        .activity(&work_id)
                        .map(|a| a.title.clone())
                        .unwrap_or_else(|| work_id.clone());
                    Some((work_id, pid.to_owned(), wtitle))
                } else {
                    None
                }
            })
            .collect();

        let all_deliveries = self.records("deliveries");
        let scoped_delivery_indices: Vec<usize> = self
            .home_index
            .deliveries
            .iter()
            .copied()
            .filter(|&i| {
                all_deliveries
                    .get(i)
                    .is_some_and(|d| scope_ref.is_none_or(|w| s(&d["body"], "work") == w))
            })
            .collect();
        let unreviewed_count = scoped_delivery_indices
            .iter()
            .filter(|&&i| {
                all_deliveries
                    .get(i)
                    .is_some_and(|d| self.ecosystem_delivery_unreviewed(&inbox::handle(d)))
            })
            .count();

        // Strictly paused controls + open human requests (excludes ordinary persona waits so counts match W1/W5)
        let urgent_count = paused_items.len() + open_request_indices.len();

        let default_tab = if urgent_count > 0 {
            FocalTab::NeedsHuman
        } else if !scoped_delivery_indices.is_empty() {
            FocalTab::Created
        } else {
            FocalTab::LiveStream
        };
        let active_tab = self.home.ecosystem.focal_tab.unwrap_or(default_tab);
        let mut next_tab = self.home.ecosystem.focal_tab;

        let panel_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .shadow(deck_shadow)
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);

                // Segmented Focal Tabs header
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    let needs_lbl = if urgent_count > 0 {
                        format!("Needs human · {urgent_count}")
                    } else {
                        "Needs human".to_owned()
                    };
                    if focal_tab_chip(
                        ui,
                        &needs_lbl,
                        active_tab == FocalTab::NeedsHuman,
                        if urgent_count > 0 {
                            PULSE_CORAL
                        } else {
                            p.muted
                        },
                        p,
                    ) {
                        next_tab = Some(FocalTab::NeedsHuman);
                    }
                    let created_lbl = format!("Created · {}", scoped_delivery_indices.len());
                    if focal_tab_chip(
                        ui,
                        &created_lbl,
                        active_tab == FocalTab::Created,
                        TEAL,
                        p,
                    ) {
                        next_tab = Some(FocalTab::Created);
                    }
                    if focal_tab_chip(
                        ui,
                        "Live stream",
                        active_tab == FocalTab::LiveStream,
                        PURPLE,
                        p,
                    ) {
                        next_tab = Some(FocalTab::LiveStream);
                    }
                });

                ui.add_space(6.0_f32);
                let scroll_h = (panel_h - 60.0_f32).max(110.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt(("eco-focal-stack", active_tab as u8))
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match active_tab {
                            FocalTab::NeedsHuman => {
                                if paused_items.is_empty()
                                    && open_request_indices.is_empty()
                                    && waiting_items.is_empty()
                                    && unreviewed_count == 0
                                {
                                    ui.add_space(6.0_f32);
                                    ui.label(
                                        RichText::new("✓ All clear — no paused personas, open human requests, or unreviewed deliveries.")
                                            .size(12.0_f32)
                                            .color(p.ink(theme::GREEN)),
                                    );
                                } else {
                                    // 1) Paused controls (highest urgency)
                                    for (ctrl_scope, label, reason) in &paused_items {
                                        let coral = p.ink(PULSE_CORAL);
                                        egui::Frame::new()
                                            .fill(p.field.lerp_to_gamma(coral, 0.08_f32))
                                            .stroke(Stroke::new(0.9_f32, coral.gamma_multiply(0.45_f32)))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    if let Some(pid) = ctrl_scope.strip_prefix("persona:") {
                                                        let (sr, _) = ui.allocate_exact_size(
                                                            vec2(20.0_f32, 20.0_f32),
                                                            Sense::hover(),
                                                        );
                                                        self.paint_persona_sigil(ui, sr, pid, scope_ref);
                                                    }
                                                    ui.label(
                                                        RichText::new(format!("Paused · {label}"))
                                                            .size(12.0_f32)
                                                            .strong()
                                                            .color(coral),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(egui::Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .add_enabled(
                                                                    !self.busy,
                                                                    egui::Button::new(
                                                                        RichText::new("Enable")
                                                                            .size(11.0_f32)
                                                                            .strong(),
                                                                    )
                                                                    .small(),
                                                                )
                                                                .clicked()
                                                            {
                                                                *action = Some(EcoAction::EnableControl(
                                                                    ctrl_scope.clone(),
                                                                ));
                                                            }
                                                        },
                                                    );
                                                });
                                                if !reason.is_empty() {
                                                    ui.label(
                                                        RichText::new(home::short_text(reason, 96))
                                                            .size(11.0_f32)
                                                            .color(p.muted),
                                                    )
                                                    .on_hover_text(reason);
                                                }
                                            });
                                        ui.add_space(5.0_f32);
                                    }

                                    // 2) Open human requests
                                    for &idx in open_request_indices.iter().take(4) {
                                        let Some(req) = all_requests.get(idx) else {
                                            continue;
                                        };
                                        let rb = &req["body"];
                                        let req_id = s(&req["reference"], "id");
                                        let requester = s(rb, "requester");
                                        let rtitle = s(rb, "title");
                                        let state_str = if rb["state"] == "in_progress" {
                                            "In progress"
                                        } else {
                                            "Open request"
                                        };
                                        egui::Frame::new()
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.9_f32, p.border))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    let (sr, _) = ui.allocate_exact_size(
                                                        vec2(20.0_f32, 20.0_f32),
                                                        Sense::hover(),
                                                    );
                                                    self.paint_persona_sigil(ui, sr, requester, scope_ref);
                                                    theme::badge(ui, state_str, theme::ACCENT);
                                                    ui.label(
                                                        RichText::new(self.label(requester))
                                                            .size(11.5_f32)
                                                            .color(p.ink(persona_color(requester))),
                                                    );
                                                });
                                                if ui
                                                    .link(
                                                        RichText::new(home::short_text(rtitle, 64))
                                                            .size(12.0_f32)
                                                            .strong(),
                                                    )
                                                    .on_hover_text(rtitle)
                                                    .clicked()
                                                {
                                                    *action = Some(EcoAction::OpenRequest(req_id.to_owned()));
                                                }
                                            });
                                        ui.add_space(5.0_f32);
                                    }

                                    if urgent_count == 0 {
                                        ui.label(
                                            RichText::new("✓ No paused controls or open human requests.")
                                                .size(11.5_f32)
                                                .color(p.ink(theme::GREEN)),
                                        );
                                        ui.add_space(4.0_f32);
                                    }

                                    // 3) Ordinary waiting personas on open activities (optional wake; not counted as human blockers)
                                    if !waiting_items.is_empty() {
                                        ui.label(
                                            RichText::new("Waiting on open work (optional wake)")
                                                .size(10.5_f32)
                                                .color(p.muted),
                                        );
                                        ui.add_space(3.0_f32);
                                    }
                                    for (work_id, wpid, wtitle) in waiting_items.iter().take(4) {
                                        let amber = p.ink(p.amber);
                                        egui::Frame::new()
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.9_f32, p.border))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    let (sr, _) = ui.allocate_exact_size(
                                                        vec2(20.0_f32, 20.0_f32),
                                                        Sense::hover(),
                                                    );
                                                    self.paint_persona_sigil(ui, sr, wpid, Some(work_id));
                                                    ui.label(
                                                        RichText::new(self.label(wpid))
                                                            .size(12.0_f32)
                                                            .strong()
                                                            .color(p.ink(persona_color(wpid))),
                                                    );
                                                    ui.label(
                                                        RichText::new("○ Chose to wait")
                                                            .size(11.0_f32)
                                                            .color(amber),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(egui::Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .add_enabled(
                                                                    !self.busy && self.dialog.is_none(),
                                                                    egui::Button::new(
                                                                        RichText::new("Wake…").size(11.0_f32),
                                                                    )
                                                                    .small(),
                                                                )
                                                                .clicked()
                                                            {
                                                                *action = Some(EcoAction::WakePersona(
                                                                    work_id.clone(),
                                                                    wpid.clone(),
                                                                ));
                                                            }
                                                        },
                                                    );
                                                });
                                                ui.label(
                                                    RichText::new(home::short_text(wtitle, 54))
                                                        .size(11.0_f32)
                                                        .color(p.muted),
                                                );
                                            });
                                        ui.add_space(5.0_f32);
                                    }

                                    // 4) Unreviewed deliveries summary link
                                    if unreviewed_count > 0 {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .link(
                                                    RichText::new(format!(
                                                        "{} awaiting review → Needs you",
                                                        counted(
                                                            unreviewed_count as u64,
                                                            "delivery",
                                                            "deliveries"
                                                        )
                                                    ))
                                                    .size(11.5_f32)
                                                    .color(p.ink(theme::ACCENT)),
                                                )
                                                .clicked()
                                            {
                                                *action = Some(EcoAction::OpenInbox);
                                            }
                                        });
                                    }
                                }
                            }
                            FocalTab::Created => {
                                if scoped_delivery_indices.is_empty() {
                                    ui.add_space(6.0_f32);
                                    ui.weak("No formal delivery folios issued yet. Verified work will appear here.");
                                } else {
                                    let asset_paths: BTreeMap<&str, &str> = self
                                        .snapshot
                                        .assets
                                        .iter()
                                        .map(|a| (s(a, "reference"), s(&a["body"], "path")))
                                        .collect();
                                    for &idx in scoped_delivery_indices.iter().take(6) {
                                        let Some(deliv) = all_deliveries.get(idx) else {
                                            continue;
                                        };
                                        let b = &deliv["body"];
                                        let href = inbox::handle(deliv);
                                        let owner = s(b, "owner");
                                        let work = s(b, "work");
                                        let owner_ink = p.ink(persona_color(owner));
                                        let check_summary = self.ecosystem_delivery_checks(&href);
                                        let files =
                                            b["artifacts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                                        let mut counts: BTreeMap<&'static str, (usize, Color32)> =
                                            BTreeMap::new();
                                        for f in files.iter().filter_map(Value::as_str) {
                                            let path = asset_paths.get(f).copied().unwrap_or(f);
                                            let (tag, col) = format_pill(path);
                                            counts.entry(tag).or_insert((0, col)).0 += 1;
                                        }
                                        egui::Frame::new()
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.9_f32, p.border))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                let full_title = s(b, "title");
                                                let card_title = home::short_text(full_title, 104);
                                                let title_hover = if card_title != full_title {
                                                    format!("{full_title}\n{href}")
                                                } else {
                                                    href.clone()
                                                };
                                                if ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&card_title)
                                                                .size(12.0_f32)
                                                                .strong()
                                                                .color(p.ink(theme::ACCENT)),
                                                        )
                                                        .wrap()
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(title_hover)
                                                    .clicked()
                                                {
                                                    *action = Some(EcoAction::OpenDelivery(
                                                        href.clone(),
                                                        work.to_owned(),
                                                    ));
                                                }
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        vec2(5.0_f32, 3.0_f32);
                                                    let (sr, _) = ui.allocate_exact_size(
                                                        vec2(18.0_f32, 18.0_f32),
                                                        Sense::hover(),
                                                    );
                                                    self.paint_persona_sigil(ui, sr, owner, Some(work));
                                                    ui.label(
                                                        RichText::new(self.label(owner))
                                                            .size(11.0_f32)
                                                            .color(owner_ink),
                                                    );
                                                    if let Some(cs) = &check_summary {
                                                        let (badge_txt, badge_tint) =
                                                            if cs.all_passed() {
                                                                (
                                                                    if cs.total == 1 {
                                                                        "✓ Verified".to_owned()
                                                                    } else {
                                                                        format!("✓ {} passed", cs.total)
                                                                    },
                                                                    theme::GREEN,
                                                                )
                                                            } else if cs.passed > 0 && cs.failed > 0 {
                                                                (
                                                                    format!(
                                                                        "! {}/{} passed",
                                                                        cs.passed, cs.total
                                                                    ),
                                                                    theme::ACCENT,
                                                                )
                                                            } else if cs.failed > 0 {
                                                                let lbl = if cs.total == 1 {
                                                                    match &cs.latest_status {
                                                                        Some(st) => format!("! {st}"),
                                                                        None => "! Check issue".to_owned(),
                                                                    }
                                                                } else {
                                                                    format!(
                                                                        "! {}",
                                                                        counted(
                                                                            cs.failed as u64,
                                                                            "issue",
                                                                            "issues"
                                                                        )
                                                                    )
                                                                };
                                                                (lbl, theme::ACCENT)
                                                            } else {
                                                                (
                                                                    counted(
                                                                        cs.total as u64,
                                                                        "check",
                                                                        "checks",
                                                                    ),
                                                                    TEAL,
                                                                )
                                                            };
                                                        let bink = p.ink(badge_tint);
                                                        let tip = cs.hover_line();
                                                        ui_atomic_pill(
                                                            ui,
                                                            &badge_txt,
                                                            bink,
                                                            bink.gamma_multiply(0.11_f32),
                                                            bink.gamma_multiply(0.32_f32),
                                                            10.0_f32,
                                                            Some(&tip),
                                                        );
                                                    }
                                                    for (tag, (n, col)) in counts.iter().take(3) {
                                                        theme::badge(ui, &format!("{n} {tag}"), *col);
                                                    }
                                                });
                                            });
                                        ui.add_space(5.0_f32);
                                    }
                                    if scoped_delivery_indices.len() > 6 {
                                        if ui
                                            .link(
                                                RichText::new(format!(
                                                    "+{} more in Deliveries →",
                                                    scoped_delivery_indices.len() - 6
                                                ))
                                                .size(11.5_f32)
                                                .color(p.ink(theme::ACCENT)),
                                            )
                                            .clicked()
                                        {
                                            *action = Some(EcoAction::OpenDeliveries);
                                        }
                                    }
                                }
                            }
                            FocalTab::LiveStream => {
                                let highlights: Vec<&Value> = self
                                    .events
                                    .iter()
                                    .rev()
                                    .filter(|e| scope_ref.is_none_or(|w| s(e, "work") == w))
                                    .filter(|e| is_pulse_highlight(e, scope_ref.is_some()))
                                    .take(12)
                                    .collect();
                                if highlights.is_empty() {
                                    ui.add_space(6.0_f32);
                                    ui.weak("Ecosystem events will stream here as personas collaborate and build.");
                                } else {
                                    for ev in highlights {
                                        let actor = s(ev, "actor");
                                        let work = s(ev, "work");
                                        let seq = ev["event"].as_i64().unwrap_or(0);
                                        let entry = self.classify_pulse_event(ev);
                                        let (actor_label, actor_color) =
                                            self.pulse_actor_display(ev, actor, p);
                                        let short_actor = home::short_text(&actor_label, 14);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                            ui.label(
                                                RichText::new(
                                                    time_label(ev["created"].as_i64().unwrap_or(0))
                                                        .trim_end_matches(" UTC"),
                                                )
                                                .monospace()
                                                .size(10.0_f32)
                                                .color(p.muted),
                                            );
                                            theme::badge(ui, entry.tag, p.ink(entry.tint));
                                            ui.label(
                                                RichText::new(short_actor)
                                                    .size(11.5_f32)
                                                    .strong()
                                                    .color(actor_color),
                                            );
                                            if ui
                                                .add(
                                                    egui::Label::new(
                                                        RichText::new(entry.detail)
                                                            .size(11.5_f32)
                                                            .color(p.muted),
                                                    )
                                                    .truncate()
                                                    .sense(Sense::click()),
                                                )
                                                .on_hover_text(entry.hover)
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                *action =
                                                    Some(EcoAction::OpenEvent(work.to_owned(), seq));
                                            }
                                        });
                                        ui.add_space(2.0_f32);
                                    }
                                }
                            }
                        }
                        ui.add_space(6.0_f32);
                    });
                ui.add_space(4.0_f32);
            })
            .response;
        design::specimen_card_chrome(ui.painter(), panel_resp.rect, 10.0_f32, None, p, dark);
        self.home.ecosystem.focal_tab = next_tab;
    }

    fn pulse_actor_display(
        &self,
        ev: &Value,
        actor: &str,
        p: theme::Palette,
    ) -> (String, Color32) {
        if let Some(name) = operator_desk::author(ev) {
            (format!("Operator {name}"), p.ink(theme::ACCENT))
        } else if actor == "runtime" {
            ("Runtime".to_owned(), p.ink(PULSE_GOLD))
        } else {
            (self.label(actor).to_owned(), p.ink(persona_color(actor)))
        }
    }

    fn classify_pulse_event(&self, ev: &Value) -> PulseEntry {
        let kind = s(ev, "kind");
        let body = &ev["body"];
        match kind {
            "delivery" => {
                let text = non_empty_str(live_board::event_text(ev))
                    .or_else(|| non_empty_str(s(body, "title")))
                    .unwrap_or("Published delivery");
                PulseEntry {
                    tag: "DELIVERY",
                    tint: theme::ACCENT,
                    detail: home::short_text(text, 88),
                    hover: format!("Delivery published\n{text}"),
                }
            }
            "delivery_check" => {
                let (status_txt, ok) = classify_receiving_check(body);
                let text = non_empty_str(live_board::event_text(ev))
                    .or_else(|| non_empty_str(s(body, "purpose")))
                    .unwrap_or("Checked issued package");
                let program = non_empty_str(s(body, "program"));
                let detail_full = if ok {
                    text.to_owned()
                } else {
                    format!("{status_txt} · {text}")
                };
                let mut hover = vec![if ok {
                    format!("Receiving check passed ({status_txt})")
                } else {
                    format!("Receiving check issue ({status_txt})")
                }];
                if let Some(prog) = program {
                    hover.push(format!("Program: {prog}"));
                }
                if !ok {
                    if let Some(err) = non_empty_str(s(body, "error")) {
                        hover.push(format!("Error: {err}"));
                    }
                }
                hover.push(text.to_owned());
                PulseEntry {
                    tag: if ok { "VERIFIED" } else { "CHECK ISSUE" },
                    tint: if ok { theme::GREEN } else { theme::ACCENT },
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "package_review" => {
                let verdict = s(body, "verdict").trim();
                let criterion = s(body, "criterion").trim();
                let (verdict_label, tint) = match verdict {
                    "supported" => ("Supported".to_owned(), theme::GREEN),
                    "concern" => ("Concern".to_owned(), PULSE_CORAL),
                    "inconclusive" => ("Inconclusive".to_owned(), PULSE_GOLD),
                    other if !other.is_empty() => (title(other), theme::BLUE),
                    _ => (String::new(), theme::BLUE),
                };
                let detail_full = match (verdict_label.is_empty(), criterion.is_empty()) {
                    (false, false) => format!("{verdict_label} · {criterion}"),
                    (false, true) => verdict_label.clone(),
                    (true, false) => criterion.to_owned(),
                    (true, true) => "Package review published".to_owned(),
                };
                let mut hover = vec![if ev["target"] != "*" && body["delivery"].is_string() {
                    "Returned package review".to_owned()
                } else {
                    "Package review".to_owned()
                }];
                if !verdict_label.is_empty() {
                    hover.push(format!("Verdict: {verdict_label}"));
                }
                if !criterion.is_empty() {
                    hover.push(format!("Criterion: {criterion}"));
                }
                if let Some(delivery) = non_empty_str(s(body, "delivery")) {
                    hover.push(format!("Delivery: {delivery}"));
                }
                PulseEntry {
                    tag: "REVIEW",
                    tint,
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "agreement_proposed" => {
                let title_txt = s(body, "title").trim();
                let scope_txt = s(body, "scope").trim();
                let detail_full = if !title_txt.is_empty() {
                    format!("Proposed · {title_txt}")
                } else {
                    "Proposed agreement terms".to_owned()
                };
                let mut hover = vec!["Agreement proposed".to_owned()];
                if !title_txt.is_empty() {
                    hover.push(format!("Title: {title_txt}"));
                }
                if !scope_txt.is_empty() {
                    hover.push(format!("Scope: {scope_txt}"));
                }
                PulseEntry {
                    tag: "AGREEMENT",
                    tint: PULSE_GOLD,
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "agreement_response" => {
                let position = s(body, "position").trim();
                let title_txt = s(body, "title").trim();
                let (pos_label, tint) = match position {
                    "endorse" => ("Endorsed".to_owned(), theme::GREEN),
                    "dissent" => ("Dissented".to_owned(), PULSE_CORAL),
                    "withdraw" => ("Withdrew".to_owned(), PULSE_GOLD),
                    other if !other.is_empty() => (title(other), PULSE_GOLD),
                    _ => ("Responded".to_owned(), PULSE_GOLD),
                };
                let detail_full = if !title_txt.is_empty() {
                    format!("{pos_label} · {title_txt}")
                } else {
                    format!("{pos_label} on agreement terms")
                };
                let mut hover = vec![format!("Agreement response · {pos_label}")];
                if !title_txt.is_empty() {
                    hover.push(format!("Agreement: {title_txt}"));
                }
                if let Some(edition) = non_empty_str(s(body, "agreement")) {
                    hover.push(format!("Edition: {edition}"));
                }
                PulseEntry {
                    tag: "AGREEMENT",
                    tint,
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "room_quiescent_wake" => {
                let waiting: Vec<String> = body["waiting_participants"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(|id| self.label(id).to_owned())
                    .collect();
                let unfinished = body["unfinished_outcomes_count"].as_u64().unwrap_or(0);
                let reason = s(body, "reason").trim();
                let detail_full = match (waiting.len(), unfinished) {
                    (n, u) if n > 0 && u > 0 => format!(
                        "Mutual-wait recovery · {} waiting, {} open",
                        counted(n as u64, "peer", "peers"),
                        counted(u, "outcome", "outcomes")
                    ),
                    (n, 0) if n > 0 => format!(
                        "Mutual-wait recovery · woke {}",
                        counted(n as u64, "waiting peer", "waiting peers")
                    ),
                    (0, u) if u > 0 => format!(
                        "Mutual-wait recovery · {} open",
                        counted(u, "outcome", "outcomes")
                    ),
                    _ if !reason.is_empty() => format!("Mutual-wait recovery · {reason}"),
                    _ => "Mutual-wait recovery · woke waiting peers".to_owned(),
                };
                let mut hover = vec!["Room quiescent wake (mutual-wait recovery)".to_owned()];
                if !waiting.is_empty() {
                    hover.push(format!("Waiting peers: {}", waiting.join(", ")));
                }
                if unfinished > 0 {
                    hover.push(format!(
                        "Unfinished outcomes: {}",
                        counted(unfinished, "outcome", "outcomes")
                    ));
                }
                if !reason.is_empty() {
                    hover.push(reason.to_owned());
                }
                PulseEntry {
                    tag: "WAKE",
                    tint: PULSE_GOLD,
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "personal_trial_proposed" | "model_changed" => {
                let text = non_empty_str(live_board::event_text(ev)).unwrap_or(
                    if kind == "personal_trial_proposed" {
                        "Proposed personal character trial"
                    } else {
                        "Activated updated character model"
                    },
                );
                PulseEntry {
                    tag: "EVOLUTION",
                    tint: PURPLE,
                    detail: home::short_text(text, 88),
                    hover: format!("Character evolution\n{text}"),
                }
            }
            "message" if is_room_broadcast_message(ev) => {
                let text = non_empty_str(live_board::event_text(ev)).unwrap_or("Room broadcast");
                PulseEntry {
                    tag: "BROADCAST",
                    tint: PURPLE,
                    detail: home::short_text(text, 88),
                    hover: format!("Room broadcast\n{text}"),
                }
            }
            "message" | "reply" | "user_message" => {
                let text =
                    non_empty_str(live_board::event_text(ev)).unwrap_or("Message exchanged");
                PulseEntry {
                    tag: "EXCHANGE",
                    tint: TEAL,
                    detail: home::short_text(text, 88),
                    hover: format!("Direct exchange\n{text}"),
                }
            }
            "tool_result" => self.classify_pulse_tool_result(ev),
            _ => {
                let text = non_empty_str(live_board::event_text(ev))
                    .or_else(|| non_empty_str(s(body, "title")))
                    .unwrap_or(kind);
                PulseEntry {
                    tag: "BUILD",
                    tint: theme::BLUE,
                    detail: home::short_text(text, 88),
                    hover: text.to_owned(),
                }
            }
        }
    }

    fn classify_pulse_tool_result(&self, ev: &Value) -> PulseEntry {
        let body = &ev["body"];
        let outcome = &ev["tool_outcome"];
        let tool = s(body, "tool");
        let problem = outcome["problem"] == true;
        let err = non_empty_str(s(outcome, "error"));
        let label = non_empty_str(s(outcome, "label"));

        match tool {
            "workspace.write" | "workspace.edit" => {
                let is_edit = tool == "workspace.edit";
                let result_ref = outcome["result"]
                    .as_str()
                    .or_else(|| body["result"].as_str());
                let cached = result_ref
                    .and_then(|r| self.home.ecosystem.pulse_meta.get(r))
                    .and_then(Option::as_ref);
                let path = pulse_inline_workspace_path(ev)
                    .or_else(|| cached.and_then(|m| non_empty_str(&m.path)));
                let effective_err = err.or_else(|| cached.and_then(|m| non_empty_str(&m.error)));
                let has_problem = problem || effective_err.is_some();
                let mode = non_empty_str(s(outcome, "created_or_updated"))
                    .or_else(|| cached.and_then(|m| non_empty_str(&m.created_or_updated)));
                let replacements = outcome["replacements"]
                    .as_u64()
                    .or_else(|| cached.and_then(|m| m.replacements));
                let bytes = outcome["bytes"]
                    .as_u64()
                    .or_else(|| cached.and_then(|m| m.bytes));

                let detail_full = if let Some(e) = effective_err {
                    match path {
                        Some(fp) => format!("{fp} · failed: {e}"),
                        None => format!("Failed · {e}"),
                    }
                } else if label == Some("Superseded before dispatch") {
                    "Superseded before dispatch".to_owned()
                } else if let Some(fp) = path {
                    if is_edit {
                        match replacements {
                            Some(n) if n > 0 => {
                                format!("{fp} · {}", counted(n, "edit", "edits"))
                            }
                            _ => fp.to_owned(),
                        }
                    } else {
                        match mode {
                            Some("created") => format!("{fp} · created"),
                            Some("updated") => format!("{fp} · updated"),
                            _ => fp.to_owned(),
                        }
                    }
                } else if let Some(lbl) = label.filter(|l| *l != "Recorded") {
                    lbl.to_owned()
                } else if is_edit {
                    "Edited workspace file".to_owned()
                } else {
                    "Wrote workspace file".to_owned()
                };

                let mut hover = vec![if is_edit {
                    "Workspace edit (workspace.edit)".to_owned()
                } else {
                    "Workspace write (workspace.write)".to_owned()
                }];
                if let Some(fp) = path {
                    hover.push(format!("Path: {fp}"));
                }
                if !is_edit {
                    if let Some(action) = mode {
                        hover.push(format!("Action: {action}"));
                    }
                } else if let Some(n) = replacements {
                    hover.push(format!("Replacements: {n}"));
                }
                if let Some(b) = bytes {
                    hover.push(format!("Size: {}", size(b)));
                }
                if let Some(e) = effective_err {
                    hover.push(format!("Error: {e}"));
                }

                PulseEntry {
                    tag: if is_edit { "EDIT" } else { "WRITE" },
                    tint: if has_problem {
                        PULSE_CORAL
                    } else if is_edit {
                        PULSE_SKY
                    } else {
                        PULSE_EMERALD
                    },
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "asset.register" | "asset.save" => {
                let file_path = non_empty_str(s(outcome, "file_path"));
                let file_ref = non_empty_str(s(outcome, "file_reference"));
                let verb = if tool == "asset.register" {
                    "Registered"
                } else {
                    "Saved"
                };
                let detail_full = if let Some(e) = err {
                    format!("Failed · {e}")
                } else if let Some(fp) = file_path {
                    fp.to_owned()
                } else if let Some(fr) = file_ref {
                    fr.to_owned()
                } else if let Some(lbl) = label.filter(|l| *l != "Recorded") {
                    lbl.to_owned()
                } else {
                    format!("{verb} library asset")
                };
                let mut hover = vec![format!("{verb} library asset ({tool})")];
                if let Some(fp) = file_path {
                    hover.push(format!("Path: {fp}"));
                }
                if let Some(fr) = file_ref {
                    hover.push(format!("Reference: {fr}"));
                }
                if let Some(e) = err {
                    hover.push(format!("Error: {e}"));
                }
                PulseEntry {
                    tag: "ASSET",
                    tint: if problem || err.is_some() {
                        PULSE_CORAL
                    } else {
                        PULSE_ROSE
                    },
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            "workspace.bundle" => {
                let captured_zip = non_empty_str(s(outcome, "captured_zip"));
                let detail_full = if let Some(e) = err {
                    format!("Failed · {e}")
                } else if let Some(lbl) = label.filter(|l| *l != "Recorded") {
                    lbl.to_owned()
                } else {
                    "Workspace ZIP bundle".to_owned()
                };
                let mut hover = vec!["Workspace bundle (workspace.bundle)".to_owned()];
                if let Some(lbl) = label.filter(|l| *l != "Recorded") {
                    hover.push(lbl.to_owned());
                }
                if let Some(zip) = captured_zip {
                    hover.push(format!("Archive: {zip}"));
                }
                if let Some(e) = err {
                    hover.push(format!("Error: {e}"));
                }
                PulseEntry {
                    tag: "BUNDLE",
                    tint: if problem || err.is_some() {
                        PULSE_CORAL
                    } else {
                        PULSE_GOLD
                    },
                    detail: home::short_text(&detail_full, 88),
                    hover: hover.join("\n"),
                }
            }
            _ => {
                let program = non_empty_str(s(outcome, "program"));
                let detail_full = if let Some(e) = err {
                    format!("Failed · {e}")
                } else if tool == "command.local" {
                    match (program, label.filter(|l| *l != "Recorded")) {
                        (Some(prog), Some(lbl)) => format!("{prog} · {lbl}"),
                        (Some(prog), None) => prog.to_owned(),
                        (None, Some(lbl)) => lbl.to_owned(),
                        (None, None) => "Local command".to_owned(),
                    }
                } else {
                    non_empty_str(s(outcome, "file_path"))
                        .or(label)
                        .unwrap_or(tool)
                        .to_owned()
                };
                PulseEntry {
                    tag: "BUILD",
                    tint: if problem || err.is_some() {
                        PULSE_CORAL
                    } else {
                        theme::BLUE
                    },
                    detail: home::short_text(&detail_full, 88),
                    hover: format!("Tool result ({tool})\n{detail_full}"),
                }
            }
        }
    }
}

const PULSE_EMERALD: Color32 = Color32::from_rgb(82, 206, 152);
const PULSE_SKY: Color32 = Color32::from_rgb(121, 166, 230);
const PULSE_GOLD: Color32 = Color32::from_rgb(238, 178, 88);
const PULSE_CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const PULSE_ROSE: Color32 = Color32::from_rgb(219, 134, 158);

struct PulseEntry {
    tag: &'static str,
    tint: Color32,
    detail: String,
    hover: String,
}

fn non_empty_str(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[derive(Clone, Copy)]
struct ReadinessSpineCounts {
    total: usize,
    verified_reviewed: usize,
    verified_unreviewed: usize,
    pending_check: usize,
    check_issues: usize,
    claimed_complete: usize,
    open_requests: usize,
}

fn paint_readiness_spine(
    ui: &mut Ui,
    counts: ReadinessSpineCounts,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let verified = counts.verified_reviewed + counts.verified_unreviewed;
    let status_txt = if counts.total == 0 {
        "0 folios".to_owned()
    } else if counts.check_issues > 0 {
        format!("{verified}/{} ✓ · !{}", counts.total, counts.check_issues)
    } else if verified == counts.total {
        format!("{verified}/{} ✓", counts.total)
    } else {
        format!("{verified}/{}", counts.total)
    };
    let status_col = if counts.total == 0 {
        p.muted
    } else if counts.check_issues > 0 {
        p.ink(theme::ACCENT)
    } else if counts.verified_reviewed == counts.total {
        p.ink(theme::GREEN)
    } else if verified == counts.total {
        p.ink(TEAL)
    } else {
        p.ink(p.amber)
    };

    let cap_gal = egui::WidgetText::from(
        RichText::new("READINESS").monospace().size(9.0_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        80.0_f32,
        egui::TextStyle::Small,
    );
    let val_gal = egui::WidgetText::from(
        RichText::new(&status_txt).monospace().size(10.0_f32).strong(),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        120.0_f32,
        egui::TextStyle::Small,
    );
    let bar_w = if counts.total > 0 { 68.0_f32 } else { 36.0_f32 };
    let pad_x = 6.0_f32;
    let gap = 6.0_f32;
    let total_w = pad_x * 2.0_f32 + cap_gal.size().x + gap + bar_w + gap + val_gal.size().x;
    let total_h = 20.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::click());
    let painter = ui.painter();

    let bg = if resp.hovered() {
        p.hover
    } else if dark {
        p.field.gamma_multiply(0.85_f32)
    } else {
        p.panel
    };
    painter.rect(
        rect,
        5,
        bg,
        Stroke::new(
            0.85_f32,
            if resp.hovered() {
                status_col.gamma_multiply(0.55_f32)
            } else {
                p.border.gamma_multiply(0.75_f32)
            },
        ),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.left() + pad_x;
    painter.galley(
        pos2(x, rect.center().y - cap_gal.size().y * 0.5_f32),
        cap_gal.clone(),
        p.muted,
    );
    x += cap_gal.size().x + gap;

    let bar_r = Rect::from_min_size(pos2(x, rect.center().y - 3.5_f32), vec2(bar_w, 7.0_f32));
    painter.rect_filled(bar_r, 3.0_f32, p.plinth);
    if counts.total > 0 {
        let total_f = counts.total as f32;
        let inner = bar_r.shrink(1.0_f32);
        let iw = inner.width();
        let buckets = [
            (counts.verified_reviewed, p.ink(theme::GREEN)),
            (counts.verified_unreviewed, p.ink(TEAL)),
            (counts.pending_check, p.ink(p.amber)),
            (counts.check_issues, p.ink(theme::ACCENT)),
        ];
        let mut sx = inner.left();
        for (n, col) in buckets {
            if n == 0 {
                continue;
            }
            let seg_w = (iw * (n as f32 / total_f)).max(3.0_f32).min(inner.right() - sx);
            if seg_w > 0.5_f32 {
                let seg_r = Rect::from_min_max(
                    pos2(sx, inner.top()),
                    pos2((sx + seg_w).min(inner.right()), inner.bottom()),
                );
                painter.rect_filled(seg_r, 2.0_f32, col);
                sx += seg_w + 0.75_f32;
            }
        }
    }
    painter.rect_stroke(
        bar_r,
        3.0_f32,
        Stroke::new(0.7_f32, p.border.gamma_multiply(0.85_f32)),
        egui::StrokeKind::Inside,
    );
    x += bar_w + gap;

    painter.galley(
        pos2(x, rect.center().y - val_gal.size().y * 0.5_f32),
        val_gal,
        status_col,
    );

    let mut tip_lines = vec![format!(
        "Deliverable Readiness Spine · {}",
        counted(counts.total as u64, "folio", "folios")
    )];
    if counts.total > 0 {
        tip_lines.push(format!(
            "Verified & reviewed: {} · Verified awaiting review: {}",
            counts.verified_reviewed, counts.verified_unreviewed
        ));
        tip_lines.push(format!(
            "Awaiting receiving check: {} · Check issues: {}",
            counts.pending_check, counts.check_issues
        ));
        if counts.claimed_complete > 0 {
            tip_lines.push(format!(
                "Author-claimed complete: {}",
                counts.claimed_complete
            ));
        }
    } else {
        tip_lines.push("No deliverables issued yet in this workspace.".to_owned());
    }
    if counts.open_requests > 0 {
        tip_lines.push(format!(
            "Open human requests: {}",
            counts.open_requests
        ));
    }
    tip_lines.push("Click to open Deliveries Hub".to_owned());

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip_lines.join("\n"))
}

struct TraitResonancePair {
    a: usize,
    b: usize,
    mean_l1: f64,
    peak_diff_axis: String,
    peak_a: f64,
    peak_b: f64,
    shared_axis: Option<(String, f64, f64)>,
}

fn compute_trait_resonances(evals: &[Option<&Evaluation>]) -> Vec<TraitResonancePair> {
    let mut pairs = Vec::new();
    for i in 0..evals.len() {
        let Some(ea) = evals[i] else {
            continue;
        };
        for j in (i + 1)..evals.len() {
            let Some(eb) = evals[j] else {
                continue;
            };
            let mut sum_l1 = 0.0_f64;
            let mut n_axes = 0usize;
            let mut peak_diff = -1.0_f64;
            let mut peak_axis = String::new();
            let mut peak_a = 0.0_f64;
            let mut peak_b = 0.0_f64;
            let mut best_shared = 0.24_f64;
            let mut shared_axis: Option<(String, f64, f64)> = None;
            for (k, va) in &ea.outputs {
                let Some(vb) = eb.outputs.get(k) else {
                    continue;
                };
                if !va.value.is_finite() || !vb.value.is_finite() {
                    continue;
                }
                let diff = (va.value - vb.value).abs();
                sum_l1 += diff;
                n_axes += 1;
                if diff > peak_diff {
                    peak_diff = diff;
                    peak_axis = k.clone();
                    peak_a = va.value;
                    peak_b = vb.value;
                }
                if va.value * vb.value > 0.0_f64 {
                    let strength = va.value.abs().min(vb.value.abs());
                    if strength > best_shared {
                        best_shared = strength;
                        shared_axis = Some((k.clone(), va.value, vb.value));
                    }
                }
            }
            if n_axes > 0 {
                pairs.push(TraitResonancePair {
                    a: i,
                    b: j,
                    mean_l1: sum_l1 / n_axes as f64,
                    peak_diff_axis: peak_axis,
                    peak_a,
                    peak_b,
                    shared_axis,
                });
            }
        }
    }
    pairs.sort_by(|x, y| y.mean_l1.total_cmp(&x.mean_l1));
    pairs
}

/// Paint a delicate harmonic standing-wave Trait-Resonance filament linking two persona minds.
#[allow(clippy::too_many_arguments)]
fn paint_trait_resonance_wave(
    painter: &egui::Painter,
    p0: Pos2,
    p3: Pos2,
    bow: f32,
    col_a: Color32,
    col_b: Color32,
    field_col: Color32,
    alpha: f32,
    spotlight: bool,
    dark: bool,
) -> Pos2 {
    let cx = p0.x.max(p3.x) + bow;
    let ctrl = [p0, pos2(cx, p0.y), pos2(cx, p3.y), p3];
    const STEPS: usize = 32;
    let amp = if spotlight { 2.6_f32 } else { 1.6_f32 };
    let mut wave_pos = Vec::with_capacity(STEPS + 1);
    let mut wave_neg = Vec::with_capacity(STEPS + 1);
    let mut center_pts = Vec::with_capacity(STEPS + 1);
    for k in 0..=STEPS {
        let t = k as f32 / STEPS as f32;
        let pt = cubic_bezier_pt(ctrl, t);
        let env = (std::f32::consts::PI * t).sin();
        let mod_x = (std::f32::consts::PI * 3.0_f32 * t).sin() * env * amp;
        center_pts.push(pt);
        wave_pos.push(pos2(pt.x + mod_x, pt.y));
        wave_neg.push(pos2(pt.x - mod_x, pt.y));
    }

    if spotlight {
        for (k, w) in center_pts.windows(2).enumerate() {
            let t = (k as f32 + 0.5_f32) / STEPS as f32;
            let c = col_a
                .lerp_to_gamma(field_col, (t * 2.0_f32).min(1.0_f32))
                .lerp_to_gamma(col_b, ((t - 0.5_f32) * 2.0_f32).clamp(0.0_f32, 1.0_f32));
            painter.line_segment(
                [w[0], w[1]],
                Stroke::new(4.2_f32, c.gamma_multiply(if dark { 0.16_f32 } else { 0.10_f32 })),
            );
        }
    }

    let strand_w = if spotlight { 1.15_f32 } else { 0.85_f32 };
    for (k, (wp, wn)) in wave_pos.windows(2).zip(wave_neg.windows(2)).enumerate() {
        let t = (k as f32 + 0.5_f32) / STEPS as f32;
        let c1 = col_a.lerp_to_gamma(field_col, t).gamma_multiply(alpha);
        let c2 = field_col.lerp_to_gamma(col_b, t).gamma_multiply(alpha * 0.78_f32);
        painter.line_segment([wp[0], wp[1]], Stroke::new(strand_w, c1));
        painter.line_segment([wn[0], wn[1]], Stroke::new(strand_w * 0.85_f32, c2));
    }

    // Precision diamond resonance anchors on both card borders
    let d_r = if spotlight { 3.2_f32 } else { 2.3_f32 };
    for (anchor, col) in [(p0, col_a), (p3, col_b)] {
        let diamond = vec![
            pos2(anchor.x, anchor.y - d_r),
            pos2(anchor.x + d_r, anchor.y),
            pos2(anchor.x, anchor.y + d_r),
            pos2(anchor.x - d_r, anchor.y),
        ];
        painter.add(egui::Shape::convex_polygon(
            diamond,
            col.gamma_multiply((alpha * 1.15_f32).min(0.95_f32)),
            Stroke::NONE,
        ));
    }
    center_pts[STEPS / 2]
}

fn is_pulse_highlight(ev: &Value, scoped: bool) -> bool {
    let k = s(ev, "kind");
    (k == "delivery" && s(ev, "target") == "*")
        || (k == "package_review" && (scoped || s(ev, "target") == "*" || s(ev, "target").is_empty()))
        || matches!(
            k,
            "delivery_check"
                | "agreement_proposed"
                | "agreement_response"
                | "room_quiescent_wake"
                | "personal_trial_proposed"
                | "model_changed"
                | "message"
                | "reply"
                | "user_message"
        )
        || (k == "tool_result"
            && matches!(
                s(&ev["body"], "tool"),
                "workspace.write"
                    | "workspace.edit"
                    | "asset.register"
                    | "workspace.bundle"
                    | "asset.save"
                    | "command.local"
                    | "persona.assess"
            ))
}
