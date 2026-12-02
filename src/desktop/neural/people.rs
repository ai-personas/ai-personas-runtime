use super::*;
mod briefs;
mod files;
mod images;
pub(super) use briefs::ReceivedBriefs;
pub(super) use images::VisualHistory;
mod work;
pub(super) use files::AuthoredFiles;

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(super) enum ProfileView {
    #[default]
    Overview,
    Packages,
    Briefs,
    Images,
    Files,
    Connections,
    Requests,
    Origin,
}

pub(super) fn starting_profile_credit(person: &Value) -> String {
    match s(person, "seed_author").trim() {
        "" => "Starting profile".into(),
        author => format!("Starting profile by {author}"),
    }
}

pub(super) fn starting_description(ui: &mut Ui, person: &Value) {
    let seed = s(person, "seed").trim();
    if !seed.is_empty() {
        let copy = RichText::new(home::short_text(seed, 320)).size(15.0_f32);
        let mut job = egui::WidgetText::from(copy).into_layout_job(
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        Arc::make_mut(&mut job).wrap.max_rows = 2;
        ui.add(egui::Label::new(job).wrap()).on_hover_ui(|ui| {
            ui.label(seed);
        });
    }
}

enum HighlightAction {
    OpenDecision(String),
    OpenEpoch(String),
}

#[derive(Clone, Default)]
struct ActiveStanceData {
    invocation: String,
    work: String,
    accepted_utc: String,
    epoch: Option<u64>,
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

#[derive(Clone)]
struct ProfileTension {
    top_axis: String,
    top_value: f64,
    bottom_axis: String,
    bottom_value: f64,
    spread: f64,
}

#[derive(Clone)]
struct RecentShift {
    axis: String,
    current: f64,
    delta: f64,
    reversed: bool,
}

#[derive(Clone, Default)]
struct CharacterStateData {
    basis: String,
    dominant_poles: Vec<(String, f64)>,
    restrained_poles: Vec<(String, f64)>,
    profile_tensions: Vec<ProfileTension>,
    recent_shifts: Vec<RecentShift>,
    modeled_affect: Vec<(String, f64, bool)>,
}

impl CharacterStateData {
    fn has_poles_or_tensions(&self) -> bool {
        !self.dominant_poles.is_empty()
            || !self.restrained_poles.is_empty()
            || !self.profile_tensions.is_empty()
            || !self.recent_shifts.is_empty()
    }

    fn has_any_signal(&self) -> bool {
        self.has_poles_or_tensions() || !self.modeled_affect.is_empty() || !self.basis.is_empty()
    }
}

#[derive(Clone)]
struct EpochEntry {
    epoch: u64,
    kind: String,
    reason: String,
    event_ref: String,
    created_utc: String,
    hidden_units: Option<usize>,
    param_count: Option<usize>,
}

#[derive(Clone, Default)]
struct PersonaIntel {
    stance: Option<ActiveStanceData>,
    state: Option<CharacterStateData>,
    epochs: Vec<EpochEntry>,
    has_accepted_active_decision: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct IntelKey {
    root: PathBuf,
    persona: String,
    epoch: u64,
    model_digest: String,
    latest_invocation: String,
    decision_count: usize,
    model_changed_count: usize,
}

#[derive(Clone)]
struct IntelCache {
    key: IntelKey,
    pending: Arc<std::sync::OnceLock<Arc<PersonaIntel>>>,
    last: Option<Arc<PersonaIntel>>,
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_poles(value: Option<&Value>) -> Vec<(String, f64)> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let axis = item.get("axis").and_then(Value::as_str)?.trim();
            let val = item.get("value").and_then(Value::as_f64)?;
            (!axis.is_empty() && val.is_finite()).then(|| (axis.to_owned(), val))
        })
        .collect()
}

fn parse_tensions(value: Option<&Value>) -> Vec<ProfileTension> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let top_axis = item.get("top_axis").and_then(Value::as_str)?.trim();
            let top_value = item.get("top_value").and_then(Value::as_f64)?;
            let bottom_axis = item.get("bottom_axis").and_then(Value::as_str)?.trim();
            let bottom_value = item.get("bottom_value").and_then(Value::as_f64)?;
            let spread = item
                .get("spread")
                .and_then(Value::as_f64)
                .unwrap_or(top_value - bottom_value);
            (!top_axis.is_empty()
                && !bottom_axis.is_empty()
                && top_value.is_finite()
                && bottom_value.is_finite()
                && spread.is_finite())
            .then(|| ProfileTension {
                top_axis: top_axis.to_owned(),
                top_value,
                bottom_axis: bottom_axis.to_owned(),
                bottom_value,
                spread,
            })
        })
        .collect()
}

fn parse_recent_shifts(value: Option<&Value>) -> Vec<RecentShift> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let axis = item.get("axis").and_then(Value::as_str)?.trim();
            let current = item.get("current").and_then(Value::as_f64)?;
            let delta = item.get("delta").and_then(Value::as_f64)?;
            let reversed = item
                .get("reversed_from_previous")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (!axis.is_empty() && current.is_finite() && delta.is_finite()).then(|| RecentShift {
                axis: axis.to_owned(),
                current,
                delta,
                reversed,
            })
        })
        .collect()
}

fn parse_modeled_affect(value: Option<&Value>) -> Vec<(String, f64, bool)> {
    let Some(obj) = value.and_then(Value::as_object) else {
        return Vec::new();
    };
    ["valence", "arousal", "dominance"]
        .into_iter()
        .filter_map(|axis| {
            let entry = obj.get(axis)?;
            let val = entry.get("value").and_then(Value::as_f64)?;
            let coupled = entry
                .get("network_coupled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            val.is_finite().then(|| (axis.to_owned(), val, coupled))
        })
        .collect()
}

fn parse_character_state(raw: &Value) -> CharacterStateData {
    CharacterStateData {
        basis: raw
            .get("basis")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned(),
        dominant_poles: parse_poles(raw.get("dominant_poles")),
        restrained_poles: parse_poles(raw.get("restrained_poles")),
        profile_tensions: parse_tensions(raw.get("profile_tensions")),
        recent_shifts: parse_recent_shifts(raw.get("recent_shifts")),
        modeled_affect: parse_modeled_affect(raw.get("modeled_affect")),
    }
}

fn load_persona_intel(root: &std::path::Path, persona_id: &str) -> PersonaIntel {
    let mut intel = PersonaIntel::default();
    let Ok(db) = data::open(root) else {
        return intel;
    };

    // 1. Latest accepted decision -> v1.0 character_stance & character_state
    if let Ok(mut stmt) = db.prepare(
        "SELECT id, work, response, snapshot, updated, \
                strftime('%Y-%m-%d %H:%M:%S UTC', updated, 'unixepoch') \
         FROM invocations \
         WHERE actor = ?1 AND state = 'accepted' AND response IS NOT NULL \
         ORDER BY updated DESC, rowid DESC \
         LIMIT 25",
    ) {
        let rows: Vec<(String, String, String, String, i64, Option<String>)> = stmt
            .query_map([persona_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .collect();

        for (invocation, work, response_digest, snapshot_digest, updated, accepted_utc) in rows {
            let Ok(decision) = ai_personas::neural::store::object::<Value>(&db, &response_digest)
            else {
                continue;
            };
            if !decision.is_object() {
                continue;
            }
            let accepted_label = accepted_utc.unwrap_or_else(|| time_label(updated));

            let parsed_stance = decision
                .get("character_stance")
                .and_then(Value::as_object)
                .and_then(|stance_obj| {
                    let leading_drives = string_list(stance_obj.get("leading_drives"));
                    let restrained_axes = string_list(stance_obj.get("restrained_axes"));
                    let discretionary_effect = stance_obj
                        .get("discretionary_effect")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default()
                        .to_owned();
                    if !discretionary_effect.is_empty()
                        || !leading_drives.is_empty()
                        || !restrained_axes.is_empty()
                    {
                        Some((leading_drives, restrained_axes, discretionary_effect))
                    } else {
                        None
                    }
                });

            let usage = ai_personas::neural::store::head(&db, "character_use", &invocation)
                .ok()
                .flatten();
            let mut decision_epoch = usage.as_ref().and_then(|u| u.body["epoch"].as_u64());
            let mut state_value = usage
                .as_ref()
                .and_then(|u| u.body.get("character_state"))
                .filter(|v| v.is_object())
                .cloned();
            let mut is_active_decision = usage.is_some();

            if parsed_stance.is_none() || state_value.is_none() || decision_epoch.is_none() {
                if let Ok(snap) =
                    ai_personas::neural::store::object::<Value>(&db, &snapshot_digest)
                {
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
                    if parsed_stance.is_none() && is_auxiliary_snapshot {
                        continue;
                    }
                    if snap["model"].is_string() {
                        is_active_decision = true;
                    }
                    if decision_epoch.is_none() {
                        decision_epoch = snap["epoch"].as_u64();
                    }
                    if state_value.is_none() {
                        state_value = snap["data"]
                            .get("character_state")
                            .filter(|v| v.is_object())
                            .cloned();
                    }
                }
            }

            if intel.stance.is_none() {
                if let Some((leading_drives, restrained_axes, discretionary_effect)) = parsed_stance {
                    intel.stance = Some(ActiveStanceData {
                        invocation: invocation.clone(),
                        work: work.clone(),
                        accepted_utc: accepted_label,
                        epoch: decision_epoch,
                        leading_drives,
                        restrained_axes,
                        discretionary_effect,
                    });
                }
            }

            if intel.state.is_none() {
                if let Some(raw_state) = state_value.as_ref() {
                    let parsed = parse_character_state(raw_state);
                    if parsed.has_any_signal() {
                        intel.state = Some(parsed);
                    }
                }
            }

            if is_active_decision || intel.stance.is_some() {
                intel.has_accepted_active_decision = is_active_decision;
                break;
            }
        }
    }

    // 2. Epoch history trajectory (E1 -> E2 -> ... -> En) from model_changed events
    if let Ok(mut stmt) = db.prepare(
        "SELECT seq, digest, created, \
                strftime('%Y-%m-%d %H:%M:%S UTC', created, 'unixepoch') \
         FROM events \
         WHERE actor = ?1 AND kind = 'model_changed' \
         ORDER BY seq ASC",
    ) {
        let rows: Vec<(i64, String, i64, Option<String>)> = stmt
            .query_map([persona_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .collect();

        for (idx, (seq, digest, created, created_utc)) in rows.into_iter().enumerate() {
            let Ok(body) = ai_personas::neural::store::object::<Value>(&db, &digest) else {
                continue;
            };
            let epoch = body["epoch"].as_u64().unwrap_or((idx + 1) as u64);
            let choice_kind = body["choice"]["kind"].as_str().unwrap_or("");
            let kind = if choice_kind == "rollback" {
                "rollback".to_owned()
            } else if epoch == 1 {
                "initial_activation".to_owned()
            } else {
                "activation".to_owned()
            };
            let mut reason = body["choice"]["reason"]
                .as_str()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            let mut hidden_units = None;
            let mut param_count = None;
            if let Some(model_digest) = body["model"].as_str() {
                if let Ok(pkg) = ai_personas::neural::store::object::<
                    ai_personas::persona_model::ModelPackage,
                >(&db, model_digest)
                {
                    hidden_units = Some(pkg.hidden_units);
                    param_count = Some(
                        pkg.parameters
                            .iter()
                            .filter(|param| param.value != 0.0_f64)
                            .count(),
                    );
                    if reason.is_empty() {
                        reason = pkg.intent.trim().to_owned();
                    }
                }
            }
            intel.epochs.push(EpochEntry {
                epoch,
                kind,
                reason,
                event_ref: format!("experience:event-{seq}@1"),
                created_utc: created_utc.unwrap_or_else(|| time_label(created)),
                hidden_units,
                param_count,
            });
        }
    }

    intel
}

/// Atomic self-measured pill badge so `horizontal_wrapped` wraps intact pills cleanly.
fn info_badge(ui: &mut Ui, text: &str, color: Color32, mono: bool, hover: Option<&str>) {
    let ink = theme::palette(ui).ink(color);
    let make_rt = || {
        let rt = RichText::new(text).size(12.0_f32).color(ink);
        if mono {
            rt.monospace()
        } else {
            rt
        }
    };
    let pad = egui::vec2(6.0_f32, 2.0_f32);
    let max_pill_w = ui
        .max_rect()
        .width()
        .min(ui.clip_rect().width())
        .clamp(88.0_f32, 340.0_f32);
    let max_text_w = (max_pill_w - pad.x * 2.0_f32).max(64.0_f32);
    let measured = egui::WidgetText::from(make_rt()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let truncated = measured.size().x.ceil() > max_text_w;
    let galley = if truncated {
        egui::WidgetText::from(make_rt()).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_w,
            egui::TextStyle::Small,
        )
    } else {
        measured
    };
    let size = egui::vec2(
        (galley.size().x.ceil() + pad.x * 2.0_f32).min(max_pill_w),
        galley.size().y.ceil() + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        6,
        ink.gamma_multiply(0.10_f32),
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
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
    if let Some(tip) = hover.filter(|t| !t.is_empty()) {
        resp.on_hover_text(tip);
    } else if truncated {
        resp.on_hover_text(text);
    }
}

fn paint_left_accent(ui: &Ui, rect: egui::Rect, color: Color32) {
    if rect.height() > 14.0_f32 {
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 3.0_f32, rect.top() + 7.0_f32),
            egui::pos2(rect.left() + 6.5_f32, rect.bottom() - 7.0_f32),
        );
        ui.painter().rect_filled(bar, 2, color);
    }
}

pub(super) fn scroll_section<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    page_scrolls: bool,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    if page_scrolls {
        ui.push_id(id, draw).inner
    } else {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, draw)
            .inner
    }
}

impl App {
    pub(super) fn show_person(&mut self, id: &str) {
        self.compact_browser = false;
        if self.layout.editor != Editor::People {
            self.profile_view = ProfileView::Overview;
        }
        self.persona = id.into();
        self.layout.editor = Editor::People;
        self.align_profile_activity();
    }

    pub(super) fn align_profile_activity(&mut self) {
        if self
            .home_index
            .activity(&self.work)
            .is_some_and(|a| a.members.contains(&self.persona))
        {
            return;
        }
        let latest = self
            .home_index
            .participations
            .get(&self.persona)
            .and_then(|parts| parts.first())
            .and_then(|index| self.records("participation").get(*index))
            .and_then(|r| r["body"]["work"].as_str())
            .unwrap_or_default();
        if self.work != latest {
            self.work = latest.to_owned();
            self.conversation_page = 0;
        }
    }

    pub(super) fn people(&mut self, ui: &mut Ui) {
        if self.selected_person().is_null() {
            ui.heading("Personas");
            ui.label("Create a persona to see their identity and work here.");
            return;
        }
        self.align_profile_activity();
        let compact = Self::constrained_activity_layout(ui.ctx());
        if compact {
            egui::ScrollArea::vertical()
                .id_salt(("whole-persona-profile", &self.persona, self.profile_view))
                .min_scrolled_height(1.0_f32)
                .show(ui, |ui| self.profile_page(ui, true));
        } else {
            self.profile_page(ui, false);
        }
    }

    fn profile_page(&mut self, ui: &mut Ui, page_scrolls: bool) {
        let showed_full_heading = self.profile_heading(ui);
        let person = self.selected_person();
        let id = s(&person, "id");
        self.profile_files.observe(
            ui.ctx(),
            &self.root,
            id,
            &self.home_index,
            &self.snapshot.assets,
        );
        let packages = self
            .records("deliveries")
            .iter()
            .filter(|r| r["body"]["owner"] == id)
            .count();
        let files_label = self.profile_files.total().map_or_else(
            || "Authored files".to_owned(),
            |total| format!("Authored files  {total}"),
        );
        let own_request = |r: &&Value| r["body"]["requester"] == id;
        let is_open = |r: &Value| matches!(s(&r["body"], "state"), "open" | "in_progress");
        let requests = self.records("human_requests").iter().filter(own_request);
        let open = requests.clone().filter(|r| is_open(r)).count();
        let request_label = if open > 0 {
            format!("Human requests  ·  {open} active")
        } else {
            format!("Human requests  {}", requests.count())
        };
        ui.add_space(8.0_f32);
        let tabs = [
            (ProfileView::Overview, "Overview".to_owned()),
            (ProfileView::Briefs, "Received briefs".to_owned()),
            (ProfileView::Images, "Visual history".to_owned()),
            (
                ProfileView::Packages,
                format!("Delivered packages  {packages}"),
            ),
            (ProfileView::Connections, "Correspondence".to_owned()),
            (ProfileView::Files, files_label),
            (ProfileView::Requests, request_label),
            (ProfileView::Origin, "Origin".to_owned()),
        ];
        let current = tabs
            .iter()
            .find(|(view, _)| *view == self.profile_view)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let mut choose = |ui: &mut Ui| {
            for (view, label) in &tabs {
                ui.selectable_value(&mut self.profile_view, *view, label.as_str());
            }
        };
        if Self::constrained_activity_layout(ui.ctx()) || ui.available_width() < 370.0_f32 {
            egui::ComboBox::from_id_salt("profile-section")
                .selected_text(current)
                .width(ui.available_width().min(230.0_f32))
                .show_ui(ui, &mut choose);
        } else {
            ui.horizontal_wrapped(&mut choose);
        }
        ui.separator();
        let view = self.profile_view;
        let mut contents = |ui: &mut Ui| {
            ui.add_space(6.0_f32);
            match view {
                ProfileView::Overview => {
                    if !showed_full_heading && !s(&person, "seed").trim().is_empty() {
                        if ui
                            .link(RichText::new(starting_profile_credit(&person)).small())
                            .clicked()
                        {
                            self.profile_view = ProfileView::Origin;
                        }
                        starting_description(ui, &person);
                        ui.add_space(8.0_f32);
                    }
                    let pid_owned = id.to_owned();
                    let epoch = person["epoch"].as_u64().unwrap_or(0);
                    let color = self.color(id);
                    let (live_eval, _, basis_code, _) =
                        ecosystem::persona_live_eval(self, id, None);
                    let live_owned = live_eval.cloned();
                    if let Some(act) = self.render_v1_highlights(
                        ui,
                        &person,
                        id,
                        epoch,
                        color,
                        live_owned.as_ref(),
                        basis_code,
                    ) {
                        self.apply_highlight_action(ui.ctx(), &pid_owned, act);
                    }
                    ui.add_space(4.0_f32);
                    self.profile_overview(ui, &person);
                }
                ProfileView::Origin => self.profile_origin(ui, &person),
                ProfileView::Packages => {
                    if packages == 0 {
                        ui.weak("This persona has not issued a package yet.");
                    }
                    for delivery in self.delivered_packages(|body| body["owner"] == id) {
                        self.delivery_card(ui, &delivery);
                        ui.add_space(8.0_f32);
                    }
                }
                ProfileView::Briefs => {
                    let name = self.label(id).to_owned();
                    if let Some(decision) = self.profile_briefs.show(ui, &self.root, id, &name) {
                        self.open_choice_or_record(ui.ctx(), decision);
                    }
                }
                ProfileView::Images => {
                    let name = self.label(id).to_owned();
                    if let Some(reference) =
                        self.profile_images
                            .show(ui, &self.root, id, &name, &self.home_index)
                    {
                        self.open_choice_or_record(ui.ctx(), reference);
                    }
                }
                ProfileView::Connections => self.show_relationships(ui),
                ProfileView::Files => self.profile_authored_files(ui, id, page_scrolls),
                ProfileView::Requests => {
                    let mut sorted_requests: Vec<_> = self
                        .records("human_requests")
                        .iter()
                        .filter(own_request)
                        .cloned()
                        .collect();
                    sorted_requests.sort_by_key(|r| {
                        (
                            !is_open(r),
                            std::cmp::Reverse(r["body"]["updated"].as_i64()),
                        )
                    });
                    if sorted_requests.is_empty() {
                        ui.weak("This persona has not requested human help.");
                    }
                    for request in &sorted_requests {
                        self.request_card(ui, request);
                        ui.add_space(8.0_f32);
                    }
                }
            }
        };
        if matches!(view, ProfileView::Files | ProfileView::Connections) {
            contents(ui);
        } else {
            scroll_section(ui, ("persona-portrait", id, view), page_scrolls, contents);
        }
    }

    fn profile_heading(&mut self, ui: &mut Ui) -> bool {
        let current = self.label(&self.persona);
        let color = self.color(&self.persona);
        let mut selected = None;
        if Self::constrained_activity_layout(ui.ctx()) || ui.available_width() < 370.0_f32 {
            let width = ui.available_width().max(1.0_f32);
            egui::ComboBox::from_id_salt("profile-persona")
                .width(width.min(230.0_f32))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for record in self.records("personas") {
                        let person = &record["body"];
                        let id = s(person, "id");
                        if ui
                            .selectable_label(id == self.persona, s(person, "label"))
                            .on_hover_text(id)
                            .clicked()
                        {
                            selected = Some(id.to_owned());
                        }
                    }
                });
            if let Some(id) = selected {
                self.show_person(&id);
            }
            return false;
        }
        let p = theme::palette(ui);
        let person = self.selected_person();
        let pid = self.persona.clone();
        let epoch = person["epoch"].as_u64().unwrap_or(0);
        let state_text = self.persona_state(&pid);
        let contract = FeatureContract::standard();
        let (live_eval, base_eval, basis_code, basis_label) =
            ecosystem::persona_live_eval(self, &pid, None);
        let live_owned = live_eval.cloned();
        let base_owned = base_eval.cloned();
        let model_intent = self
            .snapshot
            .characters
            .get(&pid)
            .map(|c| c.model.intent.clone())
            .unwrap_or_default();
        let mut show_origin = false;
        let mut open_lab = false;
        let mut open_atlas = false;

        // Horizontal ensemble switcher pills for 1-click browsing
        let all_people: Vec<(String, String, u64)> = self
            .records("personas")
            .iter()
            .map(|r| {
                let b = &r["body"];
                let id = s(b, "id").to_owned();
                let lbl = b["label"].as_str().unwrap_or(&id).to_owned();
                let ep = b["epoch"].as_u64().unwrap_or(0);
                (id, lbl, ep)
            })
            .collect();
        if all_people.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(design::caption("Ensemble", p.muted));
                for (id, name, ep) in &all_people {
                    let hue = p.ink(persona_color(id));
                    let is_cur = *id == self.persona;
                    let text = if *ep > 0 {
                        format!("{name}  E{ep}")
                    } else {
                        name.clone()
                    };
                    let label = if is_cur {
                        RichText::new(text).strong().color(hue)
                    } else {
                        RichText::new(text).color(p.text)
                    };
                    if ui
                        .add(
                            egui::Button::new(label)
                                .selected(is_cur)
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if is_cur { hue } else { p.border },
                                )),
                        )
                        .on_hover_text(id)
                        .clicked()
                    {
                        selected = Some(id.clone());
                    }
                }
            });
            ui.add_space(6.0_f32);
        }

        let dark = ui.visuals().dark_mode;
        let ink = p.ink(color);
        let wide_hero = ui.available_width() >= 760.0_f32 && live_owned.is_some();
        let hero_resp = egui::Frame::new()
            .fill(p.panel.lerp_to_gamma(color, 0.08_f32))
            .stroke(egui::Stroke::new(
                1.0_f32,
                p.border.lerp_to_gamma(color, 0.36_f32),
            ))
            .inner_margin(16)
            .corner_radius(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let left_w = if wide_hero {
                        (ui.available_width() - 285.0_f32).max(260.0_f32)
                    } else {
                        ui.available_width()
                    };
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui.horizontal_top(|ui| {
                            self.persona_avatar(ui, &pid, 68.0_f32);
                            ui.add_space(4.0_f32);
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::Label::new(design::caption(
                                            "Persona profile",
                                            ink,
                                        ))
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    if epoch > 0 {
                                        info_badge(
                                            ui,
                                            &format!("Epoch {epoch}"),
                                            color,
                                            false,
                                            None,
                                        );
                                    }
                                    info_badge(
                                        ui,
                                        basis_label,
                                        if basis_code == "contextual" {
                                            TEAL
                                        } else {
                                            p.muted
                                        },
                                        false,
                                        None,
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(&state_text).small())
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                });
                                ui.add(
                                    egui::Label::new(design::display(current, 44.0_f32)).truncate(),
                                )
                                .on_hover_text(&pid);
                                if !model_intent.trim().is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(home::short_text(&model_intent, 260))
                                                .size(13.5_f32),
                                        )
                                        .wrap(),
                                    )
                                    .on_hover_text(&model_intent);
                                } else if !s(&person, "seed").trim().is_empty() {
                                    starting_description(ui, &person);
                                }
                                ui.add_space(6.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("Character Lab →").clicked() {
                                        open_lab = true;
                                    }
                                    if ui.small_button("Compare in Atlas →").clicked() {
                                        open_atlas = true;
                                    }
                                    if !s(&person, "seed").trim().is_empty()
                                        && ui
                                            .link(
                                                RichText::new(starting_profile_credit(&person))
                                                    .small(),
                                            )
                                            .clicked()
                                    {
                                        show_origin = true;
                                    }
                                });
                            });
                        });
                    });

                    if wide_hero {
                        ui.add_space(10.0_f32);
                        ui.vertical(|ui| {
                            ui.set_width(265.0_f32);
                            ui.set_max_width(265.0_f32);
                            let (radar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(260.0_f32, 138.0_f32),
                                egui::Sense::hover(),
                            );
                            let painter = ui.painter_at(radar_rect);
                            ecosystem::paint_radar(
                                &painter,
                                radar_rect.center(),
                                50.0_f32,
                                &contract,
                                live_owned.as_ref(),
                                base_owned.as_ref(),
                                color,
                                p,
                                true,
                            );
                            if let Some(ev) = &live_owned {
                                let drives = ecosystem::top_drives(ev, 3);
                                ui.add_space(2.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                                    for (ax, val) in drives {
                                        let axis_title = title(&ax);
                                        let label = format!("{axis_title} {val:+.2}");
                                        let tip =
                                            format!("Top inclination: {axis_title} ({val:+.3})");
                                        info_badge(
                                            ui,
                                            &label,
                                            if val >= 0.0_f64 { TEAL } else { theme::ACCENT },
                                            false,
                                            Some(&tip),
                                        );
                                    }
                                });
                            }
                        });
                    }
                });
            });
        design::specimen_card_chrome(
            ui.painter(),
            hero_resp.response.rect,
            10.0_f32,
            Some(ink),
            p,
            dark,
        );

        if show_origin {
            self.profile_view = ProfileView::Origin;
        }
        if open_lab {
            self.layout.editor = Editor::Character;
        }
        if open_atlas {
            self.layout.editor = Editor::Atlas;
        }
        if let Some(id) = selected {
            self.show_person(&id);
        }
        true
    }

    fn apply_highlight_action(&mut self, ctx: &egui::Context, pid: &str, action: HighlightAction) {
        match action {
            HighlightAction::OpenDecision(reference) => {
                self.open_choice_or_record(ctx, reference);
            }
            HighlightAction::OpenEpoch(event_ref) => {
                self.open_generation(ctx, pid.to_owned(), event_ref, None);
            }
        }
    }

    fn persona_intel(
        &self,
        ui: &Ui,
        person: &Value,
        pid: &str,
        epoch: u64,
    ) -> Option<Arc<PersonaIntel>> {
        let decision_count = self
            .character_decisions
            .iter()
            .filter(|d| d["actor"] == pid)
            .count();
        let latest_invocation = self
            .character_decisions
            .iter()
            .rev()
            .find(|d| d["actor"] == pid)
            .and_then(|d| d["invocation"].as_str())
            .unwrap_or_default()
            .to_owned();
        let model_changed_count = self
            .events
            .iter()
            .filter(|e| e["kind"] == "model_changed" && e["actor"] == pid)
            .count();
        let key = IntelKey {
            root: self.root.clone(),
            persona: pid.to_owned(),
            epoch,
            model_digest: s(person, "model").to_owned(),
            latest_invocation,
            decision_count,
            model_changed_count,
        };
        let cache_id = egui::Id::new(("persona-v1-intel", &key.root, &key.persona));
        let existing = ui.data(|d| d.get_temp::<IntelCache>(cache_id));
        if let Some(cache) = existing.as_ref().filter(|c| c.key == key) {
            if let Some(ready) = cache.pending.get() {
                return Some(Arc::clone(ready));
            }
            return cache.last.clone();
        }
        let last = existing.and_then(|c| c.pending.get().cloned().or(c.last));
        let pending = Arc::new(std::sync::OnceLock::new());
        let slot = Arc::clone(&pending);
        let root = self.root.clone();
        let owner = pid.to_owned();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let loaded = Arc::new(load_persona_intel(&root, &owner));
            let _ = slot.set(loaded);
            ctx.request_repaint();
        });
        let new_cache = IntelCache {
            key,
            pending,
            last: last.clone(),
        };
        ui.data_mut(|d| d.insert_temp(cache_id, new_cache));
        last
    }

    fn fallback_epochs(&self, pid: &str) -> Vec<EpochEntry> {
        self.events
            .iter()
            .filter(|e| e["kind"] == "model_changed" && e["actor"] == pid)
            .enumerate()
            .map(|(idx, e)| {
                let body = &e["body"];
                let epoch = body["epoch"].as_u64().unwrap_or((idx + 1) as u64);
                let choice_kind = body["choice"]["kind"].as_str().unwrap_or("");
                let kind = if choice_kind == "rollback" {
                    "rollback".to_owned()
                } else if epoch == 1 {
                    "initial_activation".to_owned()
                } else {
                    "activation".to_owned()
                };
                let reason = body["choice"]["reason"]
                    .as_str()
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_owned();
                let seq = e["event"].as_i64().unwrap_or(0);
                let created_utc = e["created_utc"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| time_label(e["created"].as_i64().unwrap_or(0)));
                EpochEntry {
                    epoch,
                    kind,
                    reason,
                    event_ref: format!("experience:event-{seq}@1"),
                    created_utc,
                    hidden_units: None,
                    param_count: None,
                }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_v1_highlights(
        &self,
        ui: &mut Ui,
        person: &Value,
        pid: &str,
        epoch: u64,
        color: Color32,
        live_eval: Option<&ai_personas::persona_model::Evaluation>,
        basis_code: &str,
    ) -> Option<HighlightAction> {
        let intel = self.persona_intel(ui, person, pid, epoch);
        let character = self.snapshot.characters.get(pid);
        let mut action = None;
        ui.push_id(("v1-highlights", pid), |ui| {
            if let Some(a) = self.render_active_stance_card(
                ui,
                epoch,
                color,
                character.is_some(),
                intel.as_deref(),
            ) {
                action = Some(a);
            }
            if let Some(a) = self.render_architecture_evolution_strip(
                ui,
                pid,
                epoch,
                color,
                character,
                live_eval,
                basis_code,
                intel.as_deref(),
            ) {
                action = Some(a);
            }
        });
        action
    }

    fn render_active_stance_card(
        &self,
        ui: &mut Ui,
        epoch: u64,
        color: Color32,
        has_character: bool,
        intel: Option<&PersonaIntel>,
    ) -> Option<HighlightAction> {
        let stance = intel.and_then(|i| i.stance.as_ref());
        let state = intel.and_then(|i| i.state.as_ref());
        let has_state_poles = state.is_some_and(CharacterStateData::has_poles_or_tensions);

        // Pending personas without an active model or recorded stance stay uncluttered.
        if epoch == 0 && !has_character && stance.is_none() && !has_state_poles {
            return None;
        }

        let p = theme::palette(ui);
        let mut action = None;

        if stance.is_none() && !has_state_poles {
            let note = if intel.is_none() {
                "Loading latest active stance…"
            } else if intel.is_some_and(|i| i.has_accepted_active_decision) {
                "No v1.0 character stance recorded on the latest historical decision."
            } else {
                "Awaiting first active-character decision to record an active stance."
            };
            let resp = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin {
                    left: 16,
                    right: 12,
                    top: 7,
                    bottom: 7,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(design::caption("Latest active stance", p.muted));
                        ui.label(RichText::new(note).small().color(p.muted));
                    });
                })
                .response;
            paint_left_accent(ui, resp.rect, p.border);
            ui.add_space(6.0_f32);
            return None;
        }

        let is_contextual = state.is_some_and(|st| st.basis == "contextual");
        let accent = if is_contextual { TEAL } else { color };
        let accent_ink = p.ink(accent);

        let resp = egui::Frame::new()
            .fill(p.panel.lerp_to_gamma(accent, 0.045_f32))
            .stroke(Stroke::new(
                1.0_f32,
                p.border.lerp_to_gamma(accent, 0.30_f32),
            ))
            .corner_radius(8)
            .inner_margin(egui::Margin {
                left: 16,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                // Header row: eyebrow + epoch + basis + activity/time + Decision link
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::caption("Latest active stance", accent_ink));
                    if let Some(ep) = stance.and_then(|st| st.epoch) {
                        info_badge(ui, &format!("E{ep}"), color, false, None);
                    }
                    if let Some(st) = state.filter(|st| !st.basis.is_empty()) {
                        let (basis_text, basis_col) = if st.basis == "contextual" {
                            ("Contextual", TEAL)
                        } else {
                            ("Baseline", p.muted)
                        };
                        info_badge(ui, basis_text, basis_col, false, None);
                    }
                    if let Some(st) = stance {
                        if !st.work.is_empty() {
                            let work_title = self.work_name(&st.work);
                            if !work_title.is_empty() {
                                ui.label(
                                    RichText::new(home::short_text(&work_title, 34))
                                        .small()
                                        .color(p.muted),
                                )
                                .on_hover_text(&work_title);
                            }
                        }
                        if !st.accepted_utc.is_empty() {
                            ui.label(
                                RichText::new(format!("· {}", st.accepted_utc))
                                    .small()
                                    .color(p.muted),
                            );
                        }
                        let handle = format!("experience:{}@1", st.invocation);
                        if ui
                            .link(RichText::new("Decision ↗").small())
                            .on_hover_text(format!("Inspect decision {handle}"))
                            .clicked()
                        {
                            action = Some(HighlightAction::OpenDecision(handle));
                        }
                    } else {
                        ui.label(
                            RichText::new("No decision stance recorded on latest decision")
                                .small()
                                .color(p.muted),
                        );
                    }
                });

                // Discretionary effect callout quote
                if let Some(st) = stance.filter(|st| !st.discretionary_effect.is_empty()) {
                    ui.add_space(3.0_f32);
                    let mut job = egui::WidgetText::from(
                        RichText::new(&st.discretionary_effect)
                            .size(13.5_f32)
                            .color(p.text),
                    )
                    .into_layout_job(
                        ui.style(),
                        egui::FontSelection::Default,
                        egui::Align::Min,
                    );
                    Arc::make_mut(&mut job).wrap.max_rows = 3;
                    ui.add(egui::Label::new(job).wrap())
                        .on_hover_text(&st.discretionary_effect);
                }

                // Stance leading drives & restrained axes
                if let Some(st) = stance.filter(|st| {
                    !st.leading_drives.is_empty() || !st.restrained_axes.is_empty()
                }) {
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        if !st.leading_drives.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new("Leading").small().color(p.muted))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for drive in st.leading_drives.iter().take(4) {
                                let nice = title(drive);
                                let shown = format!("↑ {}", home::short_text(&nice, 28));
                                info_badge(ui, &shown, TEAL, false, Some(&nice));
                            }
                        }
                        if !st.restrained_axes.is_empty() {
                            if !st.leading_drives.is_empty() {
                                ui.label(RichText::new("·").small().color(p.muted));
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Restrained").small().color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for axis in st.restrained_axes.iter().take(4) {
                                let nice = title(axis);
                                let shown = format!("↓ {}", home::short_text(&nice, 28));
                                info_badge(ui, &shown, theme::ACCENT, false, Some(&nice));
                            }
                        }
                    });
                }

                // Latest character_state dominant poles, restrained poles, profile tensions, shifts
                if let Some(st) = state.filter(|st| st.has_poles_or_tensions()) {
                    ui.add_space(3.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        if !st.dominant_poles.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new("Dominant").small().color(p.muted))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for (ax, val) in st.dominant_poles.iter().take(3) {
                                let tip = format!(
                                    "Dominant pole in latest character_state: {} ({val:+.3})",
                                    title(ax)
                                );
                                info_badge(
                                    ui,
                                    &format!("{} {val:+.2}", title(ax)),
                                    TEAL,
                                    true,
                                    Some(&tip),
                                );
                            }
                        }
                        if !st.restrained_poles.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Restrained poles").small().color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for (ax, val) in st.restrained_poles.iter().take(3) {
                                let tip = format!(
                                    "Restrained pole in latest character_state: {} ({val:+.3})",
                                    title(ax)
                                );
                                info_badge(
                                    ui,
                                    &format!("{} {val:+.2}", title(ax)),
                                    theme::ACCENT,
                                    true,
                                    Some(&tip),
                                );
                            }
                        }
                        if !st.profile_tensions.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new("Tension").small().color(p.muted))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for tension in st.profile_tensions.iter().take(2) {
                                let top = title(&tension.top_axis);
                                let bottom = title(&tension.bottom_axis);
                                let label = format!("{top} vs {bottom} (Δ{:.2})", tension.spread);
                                let tip = format!(
                                    "Profile tension in latest character_state:\n\
                                     {top} {:+.3}  vs  {bottom} {:+.3}\n\
                                     Spread: {:.3}",
                                    tension.top_value, tension.bottom_value, tension.spread
                                );
                                info_badge(ui, &label, PURPLE, false, Some(&tip));
                            }
                        }
                        if !st.recent_shifts.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new("Shift").small().color(p.muted))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            for shift in st.recent_shifts.iter().take(2) {
                                let name = title(&shift.axis);
                                let mark = if shift.reversed { " ↔" } else { "" };
                                let label = format!("{name} {:+.2}{mark}", shift.delta);
                                let tip = format!(
                                    "Recent shift in latest character_state:\n\
                                     {name} now {:+.3} (delta {:+.3}){}",
                                    shift.current,
                                    shift.delta,
                                    if shift.reversed {
                                        "\nSign reversed from previous decision"
                                    } else {
                                        ""
                                    }
                                );
                                let col = if shift.delta >= 0.0_f64 {
                                    theme::BLUE
                                } else {
                                    theme::ACCENT
                                };
                                info_badge(ui, &label, col, true, Some(&tip));
                            }
                        }
                    });
                }
            })
            .response;

        paint_left_accent(ui, resp.rect, accent_ink);
        ui.add_space(6.0_f32);
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn render_architecture_evolution_strip(
        &self,
        ui: &mut Ui,
        pid: &str,
        epoch: u64,
        color: Color32,
        character: Option<&data::Character>,
        live_eval: Option<&ai_personas::persona_model::Evaluation>,
        basis_code: &str,
        intel: Option<&PersonaIntel>,
    ) -> Option<HighlightAction> {
        let p = theme::palette(ui);
        let fallback;
        let epochs: &[EpochEntry] = match intel {
            Some(i) => &i.epochs,
            None => {
                fallback = self.fallback_epochs(pid);
                &fallback
            }
        };

        let mut action = None;
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                // Row 1: Eyebrow + Architecture spec (H{hidden} · {params} params · VAD) + Live VAD + Epoch count
                ui.horizontal_wrapped(|ui| {
                    ui.label(design::caption(
                        "Character architecture & evolution",
                        p.muted,
                    ));

                    if let Some(ch) = character {
                        let contract = FeatureContract::standard();
                        let hidden_units = ch.model.hidden_units;
                        let param_count = ch
                            .model
                            .parameters
                            .iter()
                            .filter(|param| param.value != 0.0_f64)
                            .count();
                        let pos_direct = ch
                            .model
                            .parameters
                            .iter()
                            .filter(|param| {
                                param.tensor == Tensor::Direct && param.value > 0.0_f64
                            })
                            .count();
                        let neg_direct = ch
                            .model
                            .parameters
                            .iter()
                            .filter(|param| {
                                param.tensor == Tensor::Direct && param.value < 0.0_f64
                            })
                            .count();
                        let connections = ch.model.appraisal_connections(&contract).ok();
                        let vad_coupled: Vec<(&str, usize)> = ["valence", "arousal", "dominance"]
                            .into_iter()
                            .filter_map(|axis| {
                                let count = connections
                                    .as_ref()
                                    .and_then(|map| map.get(axis))
                                    .map(BTreeSet::len)
                                    .unwrap_or(0);
                                (count > 0).then_some((axis, count))
                            })
                            .collect();
                        let vad_tag = if vad_coupled.len() == 3 {
                            "VAD".to_owned()
                        } else if !vad_coupled.is_empty() {
                            let letters: String = vad_coupled
                                .iter()
                                .filter_map(|(ax, _)| {
                                    ax.chars().next().map(|c| c.to_ascii_uppercase())
                                })
                                .collect();
                            format!("VAD {letters}")
                        } else {
                            "VAD uncoupled".to_owned()
                        };
                        let spec = format!(
                            "H{hidden_units} · {} · {vad_tag}",
                            counted(param_count as u64, "param", "params")
                        );
                        let vad_detail = if vad_coupled.is_empty() {
                            "None coupled to outputs".to_owned()
                        } else {
                            vad_coupled
                                .iter()
                                .map(|(ax, n)| {
                                    format!(
                                        "{} ({})",
                                        title(ax),
                                        counted(*n as u64, "output", "outputs")
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        let spec_tip = format!(
                            "Active character network\n\
                             Hidden units: {hidden_units} (ReLU)\n\
                             Active parameters: {param_count} ({pos_direct} excitatory / {neg_direct} inhibitory direct)\n\
                             VAD affect coupling: {vad_detail}"
                        );
                        let spec_color = if hidden_units > 0 && !vad_coupled.is_empty() {
                            theme::BLUE
                        } else {
                            p.muted
                        };
                        info_badge(ui, &spec, spec_color, true, Some(&spec_tip));

                        // Optional live modeled VAD affect readout (from live contextual eval or stored state)
                        let live_vad: Vec<(&'static str, f64, bool)> = if basis_code == "contextual"
                        {
                            live_eval
                                .map(|ev| {
                                    [("V", "valence"), ("A", "arousal"), ("D", "dominance")]
                                        .into_iter()
                                        .filter_map(|(short, key)| {
                                            let val = ev
                                                .appraisal
                                                .features
                                                .get(key)
                                                .and_then(|f| f.value)
                                                .filter(|v| v.is_finite())?;
                                            let coupled = connections
                                                .as_ref()
                                                .and_then(|map| map.get(key))
                                                .is_some_and(|set| !set.is_empty());
                                            Some((short, val, coupled))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let vad_values: Vec<(&'static str, f64, bool)> = if !live_vad.is_empty() {
                            live_vad
                        } else {
                            intel
                                .and_then(|i| i.state.as_ref())
                                .map(|st| {
                                    st.modeled_affect
                                        .iter()
                                        .filter_map(|(axis, val, coupled)| {
                                            let short = match axis.as_str() {
                                                "valence" => "V",
                                                "arousal" => "A",
                                                "dominance" => "D",
                                                _ => return None,
                                            };
                                            Some((short, *val, *coupled))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default()
                        };
                        if !vad_values.is_empty() {
                            let readout = vad_values
                                .iter()
                                .map(|(short, v, _)| format!("{short} {v:+.2}"))
                                .collect::<Vec<_>>()
                                .join(" · ");
                            let readout_tip = vad_values
                                .iter()
                                .map(|(short, v, coupled)| {
                                    let full = match *short {
                                        "V" => "Valence",
                                        "A" => "Arousal",
                                        _ => "Dominance",
                                    };
                                    if *coupled {
                                        format!("{full}: {v:+.3} (network-coupled)")
                                    } else {
                                        format!("{full}: {v:+.3}")
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            info_badge(
                                ui,
                                &readout,
                                PURPLE,
                                true,
                                Some(&format!("Modeled affect (VAD)\n{readout_tip}")),
                            );
                        }

                        let epoch_total = epochs.len().max(epoch as usize);
                        if epoch_total > 0 {
                            info_badge(
                                ui,
                                &counted(epoch_total as u64, "epoch", "epochs"),
                                color,
                                false,
                                None,
                            );
                        }
                    } else if epoch > 0 {
                        if let Some(last_ep) = epochs.last() {
                            if let (Some(h), Some(params)) =
                                (last_ep.hidden_units, last_ep.param_count)
                            {
                                info_badge(
                                    ui,
                                    &format!("H{h} · {}", counted(params as u64, "param", "params")),
                                    p.muted,
                                    true,
                                    None,
                                );
                            }
                        }
                        info_badge(
                            ui,
                            &counted(epochs.len().max(epoch as usize) as u64, "epoch", "epochs"),
                            color,
                            false,
                            None,
                        );
                    } else {
                        info_badge(ui, "Pending activation", p.muted, false, None);
                        ui.label(
                            RichText::new("Awaiting initial numerical character package.")
                                .small()
                                .color(p.muted),
                        );
                    }
                });

                // Row 2: Epoch evolution timeline pills (E1 -> E2 -> ... -> En)
                if !epochs.is_empty() {
                    ui.add_space(5.0_f32);
                    let snippet_limit = if epochs.len() <= 2 {
                        44
                    } else if epochs.len() <= 4 {
                        26
                    } else {
                        18
                    };
                    let mut draw_epoch_pill = |ui: &mut Ui, ep: &EpochEntry| {
                        let is_current = ep.epoch == epoch && ep.epoch > 0;
                        let is_rollback = ep.kind == "rollback";
                        let pill_tint = if is_current {
                            color
                        } else if is_rollback {
                            PURPLE
                        } else {
                            TEAL
                        };
                        let pill_ink = p.ink(pill_tint);
                        let tag = if is_rollback {
                            format!("E{} ↺", ep.epoch)
                        } else {
                            format!("E{}", ep.epoch)
                        };
                        let snippet = if !ep.reason.is_empty() {
                            home::short_text(&ep.reason, snippet_limit)
                        } else if is_rollback {
                            "Rollback".to_owned()
                        } else if ep.epoch == 1 {
                            "Initial".to_owned()
                        } else {
                            "Activated".to_owned()
                        };
                        let pill_label = format!("{tag} · {snippet}");
                        let text = if is_current {
                            RichText::new(pill_label)
                                .size(11.5_f32)
                                .strong()
                                .color(pill_ink)
                        } else {
                            RichText::new(pill_label).size(11.5_f32).color(p.text)
                        };
                        let mut tip = format!(
                            "Epoch {} · {}\n{}",
                            ep.epoch,
                            match ep.kind.as_str() {
                                "rollback" => "Rollback",
                                "initial_activation" => "Initial activation",
                                _ => "Activation",
                            },
                            ep.created_utc
                        );
                        if let (Some(h), Some(params)) = (ep.hidden_units, ep.param_count) {
                            tip.push_str(&format!(
                                "\nArchitecture: H{h} · {}",
                                counted(params as u64, "param", "params")
                            ));
                        }
                        if !ep.reason.is_empty() {
                            tip.push_str(&format!("\n\n{}", ep.reason));
                        }
                        tip.push_str("\n\nClick to inspect this generation in Character Lab");

                        let btn = egui::Button::new(text)
                            .selected(is_current)
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .fill(if is_current {
                                pill_tint.gamma_multiply(0.14_f32)
                            } else {
                                p.panel
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if is_current {
                                    pill_ink.gamma_multiply(0.75_f32)
                                } else {
                                    p.border
                                },
                            ));
                        if ui
                            .add(btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tip)
                            .clicked()
                        {
                            action = Some(HighlightAction::OpenEpoch(ep.event_ref.clone()));
                        }
                    };

                    ui.horizontal_wrapped(|ui| {
                        if epochs.len() > 6 {
                            draw_epoch_pill(ui, &epochs[0]);
                            ui.label(RichText::new("→").size(12.0_f32).color(p.muted));
                            let skipped = &epochs[1..epochs.len() - 5];
                            let skipped_tip = skipped
                                .iter()
                                .map(|ep| {
                                    format!(
                                        "E{}: {}",
                                        ep.epoch,
                                        if ep.reason.is_empty() {
                                            ep.kind.as_str()
                                        } else {
                                            ep.reason.as_str()
                                        }
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            info_badge(
                                ui,
                                &format!("… +{} earlier", skipped.len()),
                                p.muted,
                                false,
                                Some(&skipped_tip),
                            );
                            for ep in &epochs[epochs.len() - 5..] {
                                ui.label(RichText::new("→").size(12.0_f32).color(p.muted));
                                draw_epoch_pill(ui, ep);
                            }
                        } else {
                            for (idx, ep) in epochs.iter().enumerate() {
                                if idx > 0 {
                                    ui.label(RichText::new("→").size(12.0_f32).color(p.muted));
                                }
                                draw_epoch_pill(ui, ep);
                            }
                        }
                    });
                } else if epoch > 0 {
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        info_badge(ui, &format!("E{epoch}"), color, false, None);
                        ui.label(
                            RichText::new("Active epoch (no earlier activation events recorded)")
                                .small()
                                .color(p.muted),
                        );
                    });
                }
            });

        ui.add_space(6.0_f32);
        action
    }

    fn profile_origin(&mut self, ui: &mut Ui, person: &Value) {
        let id = s(person, "id");
        let color = self.color(id);
        let model = self
            .snapshot
            .characters
            .get(id)
            .map(|c| c.baseline.inclinations());
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let mut identity = |ui: &mut Ui| {
                ui.strong("Origin");
                ui.small(starting_profile_credit(person));
                ui.label(s(person, "seed"));
                ui.add_space(8.0_f32);
                if ui.button("Open Character Lab →").clicked() {
                    self.layout.editor = Editor::Character;
                }
            };
            if let Some(values) = model.filter(|v| v.len() >= 3) {
                if ui.available_width() > 720.0_f32 {
                    ui.columns(2, |cols| {
                        cols[0]
                            .with_layout(egui::Layout::top_down(egui::Align::Min), &mut identity);
                        signature(&mut cols[1], &values, color);
                    });
                } else {
                    identity(ui);
                    ui.add_space(8.0_f32);
                    signature(ui, &values, color);
                }
            } else {
                identity(ui);
            }
        });
    }
}

fn signature(ui: &mut Ui, values: &BTreeMap<String, f64>, color: Color32) {
    ui.strong("Character at baseline");
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 154.0_f32),
        egui::Sense::hover(),
    );
    let center = rect.center();
    let radius = (rect.width() / 2.0_f32 - 75.0_f32).clamp(22.0_f32, 53.0_f32);
    let p = theme::palette(ui);
    let ink = p.ink(color);
    let painter = ui.painter_at(rect);
    let mut points = Vec::new();
    let mut hovered = None;
    for fraction in [0.5_f32, 1.0_f32] {
        painter.circle_stroke(center, radius * fraction, Stroke::new(1.0_f32, p.border));
    }
    for (i, (name, value)) in values.iter().enumerate() {
        let angle =
            std::f32::consts::TAU * i as f32 / values.len() as f32 - std::f32::consts::FRAC_PI_2;
        let direction = egui::vec2(angle.cos(), angle.sin());
        let edge = center + direction * radius;
        painter.line_segment([center, edge], Stroke::new(1.0_f32, p.hover));
        let endpoint = center
            + direction * (radius * ((*value as f32 + 1.0_f32) * 0.5_f32).clamp(0.0_f32, 1.0_f32));
        points.push(endpoint);
        let align = if direction.x.abs() < 0.2_f32 {
            egui::Align2::CENTER_CENTER
        } else if direction.x < 0.0_f32 {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::LEFT_CENTER
        };
        painter.text(
            center + direction * (radius + 11.0_f32),
            align,
            title(name),
            FontId::proportional(10.5_f32),
            p.text,
        );
        if response
            .hover_pos()
            .is_some_and(|pos| pos.distance(endpoint) < 12.0_f32)
        {
            hovered = Some(format!("{}  {value:+.3}", title(name)));
        }
    }
    for i in 0..points.len() {
        let next = points[(i + 1) % points.len()];
        painter.add(egui::Shape::convex_polygon(
            vec![center, points[i], next],
            color.gamma_multiply(0.18_f32),
            Stroke::NONE,
        ));
        painter.line_segment([points[i], next], Stroke::new(1.8_f32, ink));
        painter.circle_filled(points[i], 2.5_f32, ink);
    }
    if let Some(text) = hovered {
        response.on_hover_text(text);
    }
    ui.small("Each inclination runs from −1 at the centre to +1 at the edge.");
}
