use super::*;
use ai_personas::{
    neural::{controls, membership, store},
    persona_model::{Appraisal, Evaluation, ModelPackage},
};
use std::{
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
};

mod humans;
mod outside;
mod role_draft;
pub(super) use role_draft::Draft as RoleDraft;
mod terms;

const PERSONA_PROFILE_PREFIX: &str = "persona-profile:";

#[derive(Clone, Debug)]
struct LinkedDelivery {
    reference: String,
    title: String,
    scope: String,
    owner: String,
    shared_artifacts: usize,
}

type RefreshPayload = (
    Value,
    BTreeMap<String, design::PersonaSigilSpec>,
    BTreeMap<String, Vec<LinkedDelivery>>,
    usize,
    usize,
    usize,
);

fn eval_axes(eval: &Evaluation) -> Option<[f32; 12]> {
    let mut out = [0.0_f32; 12];
    let mut count = 0_usize;
    for (slot, axis) in out.iter_mut().zip(design::CANONICAL_AXES.iter()) {
        if let Some(val) = eval
            .outputs
            .get(*axis)
            .map(|o| o.value)
            .filter(|v| v.is_finite())
        {
            *slot = (val as f32).clamp(-1.0_f32, 1.0_f32);
            count += 1;
        }
    }
    (count > 0).then_some(out)
}

fn eval_vad(eval: &Evaluation) -> Option<[f32; 3]> {
    let read = |key: &str| {
        eval.appraisal
            .features
            .get(key)
            .and_then(|f| f.value)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-1.0_f32, 1.0_f32))
    };
    Some([read("valence")?, read("arousal")?, read("dominance")?])
}

fn load_persona_sigils(
    db: &rusqlite::Connection,
    work: &str,
) -> BTreeMap<String, design::PersonaSigilSpec> {
    let mut sigils = BTreeMap::new();
    let contract = FeatureContract::standard();
    let parts = store::list(db, "participation").unwrap_or_default();
    let personas = store::list(db, "persona").unwrap_or_default();
    for record in personas {
        let Some(id) = record.body["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut spec = design::PersonaSigilSpec::seeded(id);
        spec.epoch = record.body["epoch"].as_u64().unwrap_or(0);
        if let Some(digest) = record.body["model"].as_str() {
            if let Ok(model) = store::object::<ModelPackage>(db, digest) {
                if let Ok(base_eval) = model.evaluate(&contract, &Appraisal::default()) {
                    spec.baseline = eval_axes(&base_eval);
                    spec.inclinations = spec.baseline;
                }
            }
        }
        if let Some(part) = parts
            .iter()
            .find(|p| p.body["work"] == work && p.body["persona"] == id)
        {
            if let Some(digest) = part.body["last_evaluation"]
                .as_str()
                .and_then(|r| r.strip_prefix("object:"))
            {
                if let Ok(live_eval) = store::object::<Evaluation>(db, digest) {
                    if let Some(axes) = eval_axes(&live_eval) {
                        spec.inclinations = Some(axes);
                        let has_features = live_eval
                            .appraisal
                            .features
                            .values()
                            .any(|f| f.value.is_some());
                        spec.contextual = has_features;
                        if has_features {
                            spec.vad = eval_vad(&live_eval);
                        }
                    }
                }
            }
        }
        sigils.insert(id.to_owned(), spec);
    }
    sigils
}

fn asset_stem(reference: &str) -> &str {
    reference
        .rsplit_once('@')
        .map_or(reference, |(stem, _)| stem)
}

fn build_linked_deliveries(
    report: &Value,
    deliveries: &[store::Record],
) -> BTreeMap<String, Vec<LinkedDelivery>> {
    let mut linked = BTreeMap::new();
    if deliveries.is_empty() {
        return linked;
    }
    for outcome in items(report, "outcomes") {
        let o_ref = handle(outcome);
        let o_stem_prefix = format!("{}@", asset_stem(&o_ref));
        let o_body = &outcome["body"];
        let o_assets: BTreeSet<&str> = items(o_body, "artifacts")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let o_stems: BTreeSet<&str> = o_assets.iter().map(|r| asset_stem(r)).collect();
        let o_evidence: BTreeSet<&str> = items(o_body, "evidence")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let mut hits = Vec::new();
        for delivery in deliveries {
            let d_ref = delivery.reference.handle();
            let d_assets: Vec<&str> = items(&delivery.body, "artifacts")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let exact_shared = d_assets.iter().filter(|a| o_assets.contains(*a)).count();
            let stem_shared = if exact_shared > 0 || o_stems.is_empty() {
                0
            } else {
                d_assets
                    .iter()
                    .filter(|a| o_stems.contains(asset_stem(a)))
                    .count()
            };
            let direct_cite = o_evidence.contains(d_ref.as_str())
                || items(&delivery.body, "evidence")
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|ev| ev == o_ref || ev.starts_with(&o_stem_prefix));
            let shared = if exact_shared > 0 {
                exact_shared
            } else {
                stem_shared
            };
            if shared > 0 || direct_cite {
                hits.push(LinkedDelivery {
                    reference: d_ref,
                    title: s(&delivery.body, "title").to_owned(),
                    scope: s(&delivery.body, "scope").to_owned(),
                    owner: s(&delivery.body, "owner").to_owned(),
                    shared_artifacts: shared,
                });
            }
        }
        if !hits.is_empty() {
            hits.sort_by(|a, b| {
                (b.scope == "claimed_complete")
                    .cmp(&(a.scope == "claimed_complete"))
                    .then_with(|| b.shared_artifacts.cmp(&a.shared_artifacts))
                    .then_with(|| b.reference.cmp(&a.reference))
            });
            linked.insert(o_ref, hits);
        }
    }
    linked
}

pub(super) fn paint_member_sigil(
    ui: &Ui,
    rect: egui::Rect,
    actor: &str,
    label: &str,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) {
    let hue = persona_color(actor);
    if let Some(spec) = sigils.get(actor) {
        design::persona_sigil(ui, rect, label, hue, spec);
    } else {
        let seeded = design::PersonaSigilSpec::seeded(actor);
        design::persona_sigil(ui, rect, label, hue, &seeded);
    }
}

/// Circular brass-bezel Human Operator Crest using `Icon::People`, contrasting
/// unmistakably against the squircle AI Persona Optical Astrolabe crystals.
pub(super) fn paint_human_crest(ui: &Ui, rect: egui::Rect, accent: Color32, active: bool) {
    let size = rect.width().min(rect.height());
    if !(size.is_finite() && size > 1.0_f32) {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(accent);
    let center = rect.center();
    let r = size * 0.5_f32;
    let painter = ui.painter();
    let fill = widgets::dual_wash(p, dark, accent);
    painter.circle_filled(center, r, fill);
    let ring_alpha = if active { 0.72_f32 } else { 0.44_f32 };
    painter.circle_stroke(
        center,
        (r - 0.5_f32).max(1.0_f32),
        Stroke::new(1.05_f32, ink.gamma_multiply(ring_alpha)),
    );
    if size >= 22.0_f32 {
        painter.circle_stroke(
            center,
            (r - 2.3_f32).max(1.0_f32),
            Stroke::new(0.65_f32, p.hairline.gamma_multiply(0.85_f32)),
        );
    }
    theme::paint_icon(painter, rect.shrink(size * 0.23_f32), Icon::People, ink);
}

fn paint_status_spectrum_bar(ui: &mut Ui, segments: &[(usize, Color32, &str)], height: f32) {
    let total: usize = segments.iter().map(|(n, _, _)| *n).sum();
    let width = ui.available_width().max(48.0_f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let painter = ui.painter();
    let rounding = (height * 0.5_f32).round().clamp(2.0_f32, 6.0_f32) as u8;
    painter.rect_filled(rect, rounding, p.plinth);
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(0.75_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(1.0_f32);
    if total > 0 && inner.width() > 2.0_f32 && inner.height() > 1.0_f32 {
        let active_segs: Vec<(usize, Color32, &str)> = segments
            .iter()
            .copied()
            .filter(|(n, _, _)| *n > 0)
            .collect();
        let gap = 1.5_f32;
        let total_gap = gap * (active_segs.len().saturating_sub(1) as f32);
        let usable_w = (inner.width() - total_gap).max(1.0_f32);
        let mut cursor_x = inner.left();
        let inner_r = rounding.saturating_sub(1);
        for (idx, &(count, col, _)) in active_segs.iter().enumerate() {
            let is_first = idx == 0;
            let is_last = idx + 1 == active_segs.len();
            let seg_w = if is_last {
                (inner.right() - cursor_x).max(2.0_f32)
            } else {
                ((count as f32 / total as f32) * usable_w).max(4.0_f32)
            };
            let x1 = (cursor_x + seg_w).min(inner.right());
            let seg_rect = egui::Rect::from_min_max(
                egui::pos2(cursor_x, inner.top()),
                egui::pos2(x1, inner.bottom()),
            );
            let fill = p
                .ink(col)
                .gamma_multiply(if dark { 0.90_f32 } else { 0.86_f32 });
            let corners = egui::CornerRadius {
                nw: if is_first { inner_r } else { 0 },
                sw: if is_first { inner_r } else { 0 },
                ne: if is_last { inner_r } else { 0 },
                se: if is_last { inner_r } else { 0 },
            };
            painter.rect_filled(seg_rect, corners, fill);
            cursor_x = x1 + gap;
        }
        if inner.height() >= 4.0_f32 {
            painter.line_segment(
                [
                    egui::pos2(inner.left() + 2.0_f32, inner.top() + 0.6_f32),
                    egui::pos2(inner.right() - 2.0_f32, inner.top() + 0.6_f32),
                ],
                Stroke::new(0.75_f32, p.specular.gamma_multiply(0.75_f32)),
            );
        }
    }
    let tip = if total == 0 {
        "No outcomes recorded in this activity yet".to_owned()
    } else {
        segments
            .iter()
            .map(|(n, _, label)| {
                let pct = ((*n as f64) * 100.0_f64 / (total as f64)).round() as u64;
                format!("{label}: {n} ({pct}%)")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    resp.on_hover_text(tip);
}

fn outcome_progress_metrics(
    body: &Value,
    ownership: &Value,
    linked_count: usize,
) -> (f32, bool, bool, bool) {
    let own_state = s(ownership, "state");
    let body_state = s(body, "state");
    let complete = own_state == "claimed_complete" || body_state == "claimed_complete";
    let blocked = !complete && body_state == "blocked";
    let gap = !complete && matches!(own_state, "unowned" | "follow_through_gap");
    let artifacts = items(body, "artifacts").len();
    let evidence = items(body, "evidence").len();
    let remaining = items(body, "remaining").len();
    let progress = if complete {
        1.0_f32
    } else {
        let produced = artifacts + evidence + linked_count;
        if produced > 0 && remaining > 0 {
            let raw = (produced as f32) / ((produced + remaining) as f32);
            raw.clamp(0.18_f32, 0.88_f32)
        } else if produced > 0 {
            if blocked {
                0.45_f32
            } else {
                0.78_f32
            }
        } else if body_state == "partial" {
            if blocked {
                0.35_f32
            } else {
                0.50_f32
            }
        } else if gap {
            0.08_f32
        } else if blocked {
            0.22_f32
        } else {
            0.26_f32
        }
    };
    (progress, complete, blocked, gap)
}

fn paint_outcome_arc(
    painter: &egui::Painter,
    rect: egui::Rect,
    progress: f32,
    accent: Color32,
    complete: bool,
    blocked: bool,
    gap: bool,
    p: theme::Palette,
    dark: bool,
) {
    let size = rect.width().min(rect.height());
    if !(size.is_finite() && size > 6.0_f32) {
        return;
    }
    let center = rect.center();
    let radius = size * 0.5_f32;
    let ink = p.ink(accent);

    // Recessed calibrated plinth dial
    painter.circle_filled(center, radius, p.plinth);
    painter.circle_stroke(
        center,
        (radius - 0.4_f32).max(1.0_f32),
        Stroke::new(0.8_f32, p.hairline.lerp_to_gamma(ink, 0.22_f32)),
    );

    // 4 micro cardinal calibration ticks
    let tick_col = p.hairline.lerp_to_gamma(p.muted, 0.35_f32);
    for k in 0..4 {
        let a = (k as f32) * std::f32::consts::FRAC_PI_2;
        let (ca, sa) = (a.cos(), a.sin());
        let p0 = center + egui::vec2(ca * (radius - 2.0_f32), sa * (radius - 2.0_f32));
        let p1 = center + egui::vec2(ca * (radius - 0.6_f32), sa * (radius - 0.6_f32));
        painter.line_segment([p0, p1], Stroke::new(0.75_f32, tick_col));
    }

    // Track ring + swept progress arc
    let ring_r = (radius - 3.6_f32).max(2.0_f32);
    let track_col = if dark {
        p.border.gamma_multiply(0.85_f32)
    } else {
        p.hairline.lerp_to_gamma(p.border, 0.65_f32)
    };
    painter.circle_stroke(center, ring_r, Stroke::new(2.1_f32, track_col));

    let clamped = progress.clamp(0.0_f32, 1.0_f32);
    if clamped >= 0.995_f32 {
        painter.circle_stroke(center, ring_r, Stroke::new(2.3_f32, ink));
    } else if clamped > 0.01_f32 {
        let start = -std::f32::consts::FRAC_PI_2;
        let sweep = std::f32::consts::TAU * clamped;
        let steps = ((clamped * 28.0_f32).ceil() as usize).clamp(4, 28);
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = (i as f32) / (steps as f32);
            let a = start + sweep * t;
            pts.push(center + egui::vec2(a.cos() * ring_r, a.sin() * ring_r));
        }
        let end_pt = pts.last().copied().unwrap_or(center);
        painter.add(egui::Shape::line(pts, Stroke::new(2.3_f32, ink)));
        painter.circle_filled(end_pt, 1.55_f32, ink);
    }

    // Center semantic vector mark (zero unbundled Unicode symbols)
    if complete {
        let check = vec![
            center + egui::vec2(-3.2_f32, 0.2_f32),
            center + egui::vec2(-0.8_f32, 2.7_f32),
            center + egui::vec2(3.6_f32, -2.5_f32),
        ];
        painter.add(egui::Shape::line(check, Stroke::new(1.55_f32, ink)));
    } else if blocked {
        painter.line_segment(
            [
                center + egui::vec2(-3.4_f32, 0.0_f32),
                center + egui::vec2(3.4_f32, 0.0_f32),
            ],
            Stroke::new(1.75_f32, ink),
        );
    } else if gap {
        painter.circle_stroke(center, 2.5_f32, Stroke::new(1.25_f32, ink));
    } else {
        painter.circle_filled(center, 2.1_f32, ink.gamma_multiply(0.88_f32));
    }
}

pub(super) enum Action {
    SetRole(RoleDraft),
    BriefSource(brief_terms::Link),
    Inspect(String),
    OpenRequest(String),
    SaveOutside { reference: String, source: String, title: String },
    RoleReceipts(String),
    Message { person: String, text: String },
    Invite(String),
    ChangeActivity { reopen: bool, brief: String },
}

enum ReturnFrom {
    Edition(String),
    Record(String),
    Request(String),
    Person(String),
}

#[derive(Default)]
pub(super) struct Board {
    work: String,
    cursor: i64,
    role_drafts: BTreeMap<String, RoleDraft>,
    saving_role: Option<(String, RoleDraft)>,
    terms: Option<terms::Panel>,
    return_from: Option<ReturnFrom>,
    pending: Option<Receiver<Result<RefreshPayload, String>>>,
    report: Option<Value>,
    sigils: BTreeMap<String, design::PersonaSigilSpec>,
    linked_deliveries: BTreeMap<String, Vec<LinkedDelivery>>,
    work_deliveries: usize,
    paused_holds: usize,
    unreviewed_deliveries: usize,
    error: Option<String>,
}

impl App {
    pub(super) fn save_role_draft(&mut self, ctx: &egui::Context, draft: RoleDraft) {
        if self.busy
            || self.responsibilities.saving_role.is_some()
            || draft.operator != self.operator.trim()
            || draft.work != self.work
        {
            return;
        }
        match ai_personas::neural::id("human-role") {
            Ok(request) => {
                let command = draft.command();
                self.responsibilities.saving_role = Some((request.clone(), draft));
                self.notice.clear();
                self.command_with_request(ctx, command, Some(request));
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub(super) fn open_board_brief_source(&mut self, ctx: &egui::Context, link: brief_terms::Link) {
        let from = match &link {
            brief_terms::Link::Edition(r) => ReturnFrom::Edition(r.clone()),
            brief_terms::Link::File { reference, .. } => ReturnFrom::Record(reference.clone()),
        };
        link.open(self, ctx);
        self.responsibilities.return_from = Some(from);
    }
    pub(super) fn open_board_source(&mut self, ctx: &egui::Context, reference: String) {
        if let Some(person) = reference.strip_prefix(PERSONA_PROFILE_PREFIX) {
            let person = person.to_owned();
            self.show_person(&person);
            self.responsibilities.return_from = Some(ReturnFrom::Person(person));
            return;
        }
        if reference.starts_with("delivery:") {
            self.open_resource(ctx, reference.clone());
            self.responsibilities.return_from = Some(ReturnFrom::Edition(reference));
            return;
        }
        self.open_resource(ctx, reference.clone());
        self.responsibilities.return_from = Some(ReturnFrom::Record(reference));
    }
    pub(super) fn open_board_request(&mut self, id: String) {
        self.show_human_request(&id);
        self.responsibilities.return_from = Some(ReturnFrom::Request(id));
    }
    pub(super) fn board_return(&mut self, ui: &mut Ui) {
        let board = &mut self.responsibilities;
        let same_page = match &board.return_from {
            Some(ReturnFrom::Edition(r)) => {
                self.tool == Some(Tool::Delivery) && self.layout.delivery == *r
            }
            Some(ReturnFrom::Record(r)) => {
                self.work == board.work
                    && self.tool == Some(Tool::Artifacts)
                    && self.selected_reference == *r
            }
            Some(ReturnFrom::Request(id)) => {
                self.work == board.work
                    && self.tool == Some(Tool::Inbox)
                    && self.inbox.showing(id)
            }
            Some(ReturnFrom::Person(id)) => {
                self.tool == Some(Tool::Profile) && self.persona == *id
            }
            None => return,
        };
        if !same_page {
            board.clear_return();
        } else if ui.link("← Responsibilities").clicked() {
            board.clear_return();
            let work = board.work.clone();
            self.open_task_board(&work);
        }
    }

    pub(super) fn role_returned(&mut self, request: &str, result: Result<Value, String>) {
        let board = &mut self.responsibilities;
        let Some((_, sent)) = board.saving_role.take_if(|(key, _)| key == request) else {
            return;
        };
        let task = if self.work == sent.work {
            String::new()
        } else {
            let title = self
                .home_index
                .activity(&sent.work)
                .map_or(sent.work.as_str(), |a| a.title.as_str());
            format!(" · {}", widgets::short_text(title, 72))
        };
        match result {
            Ok(receipt) => {
                let mut message = if receipt["state"] == "left" {
                    "You left your task role"
                } else {
                    "Your part in the task was saved"
                }
                .to_owned();
                if board.role_drafts.get(&sent.work) == Some(&sent) {
                    board.role_drafts.remove(&sent.work);
                } else if board.role_drafts.contains_key(&sent.work) {
                    message.push_str(". Later edits are still a draft");
                }
                self.notice = format!("{message}{task}");
            }
            Err(e) => self.error = Some(format!("{e}{task} · Draft kept")),
        }
        if board.work == sent.work {
            board.report = None;
            board.pending = None;
            board.cursor = -1;
        }
        self.busy = false;
        self.last_poll = Instant::now() - Duration::from_secs(3);
    }
}

impl Board {
    pub(super) fn clear_return(&mut self) {
        self.return_from = None;
    }
    fn refresh(&mut self, ctx: &egui::Context, root: &Path, work: &str, cursor: i64) {
        if self.work != work {
            self.terms = None;
            self.report = None;
            self.linked_deliveries.clear();
            self.work_deliveries = 0;
            self.paused_holds = 0;
            self.unreviewed_deliveries = 0;
        }
        self.work = work.to_owned();
        self.cursor = cursor;
        self.error = None;
        let work = work.to_owned();
        let root = root.to_owned();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let result = data::open(&root)
                .and_then(|db| {
                    let mut report = membership::responsibilities(&db, &work)?;
                    // Read the terms, linked deliveries, scoped holds and reviews in one board snapshot.
                    report["brief_terms"] =
                        ai_personas::neural::store::required(&db, "work", &work)?.body;
                    let sigils = load_persona_sigils(&db, &work);
                    let deliveries = store::in_work(&db, "delivery", &work).unwrap_or_default();
                    let linked = build_linked_deliveries(&report, &deliveries);
                    let reviews = store::delivery_reviews(&db).unwrap_or_default();
                    let unreviewed = deliveries
                        .iter()
                        .filter(|d| {
                            let href = d.reference.handle();
                            reviews.get(&href).is_none_or(|rev| {
                                rev["decision_count"].as_u64().unwrap_or(0) == 0
                                    && rev["accepted"].as_bool().is_none()
                            })
                        })
                        .count();
                    let mut scopes = vec![
                        "global".to_owned(),
                        "admission".to_owned(),
                        format!("work:{work}"),
                    ];
                    for m in items(&report, "members") {
                        let actor = s(m, "actor");
                        if !actor.is_empty() {
                            scopes.push(format!("persona:{actor}"));
                        }
                    }
                    let paused = scopes
                        .iter()
                        .filter(|scope| {
                            controls::current(&db, scope)
                                .ok()
                                .flatten()
                                .is_some_and(|c| c["state"] != "running")
                        })
                        .count();
                    Ok((report, sigils, linked, deliveries.len(), paused, unreviewed))
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn receive(&mut self) {
        let Some(receiver) = &self.pending else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Responsibility board worker closed".into()),
        };
        self.pending = None;
        match result {
            Ok((report, sigils, linked, total_deliveries, paused_holds, unreviewed_deliveries)) => {
                self.report = Some(report);
                self.sigils = sigils;
                self.linked_deliveries = linked;
                self.work_deliveries = total_deliveries;
                self.paused_holds = paused_holds;
                self.unreviewed_deliveries = unreviewed_deliveries;
            }
            Err(error) => {
                self.report = None;
                self.sigils.clear();
                self.linked_deliveries.clear();
                self.work_deliveries = 0;
                self.paused_holds = 0;
                self.unreviewed_deliveries = 0;
                self.error = Some(error);
            }
        }
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        work: &str,
        cursor: i64,
        operator: &str,
        busy: bool,
    ) -> Option<Action> {
        let compact = App::constrained_sheet_layout(ui);
        if work.is_empty() {
            let p = theme::palette(ui);
            ui.label(design::caption("Activity  /  Responsibility board", p.muted));
            ui.add(
                egui::Label::new(
                    design::display("Responsibility board", if compact { 22.0_f32 } else { 26.0_f32 })
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(10.0_f32);
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No activity focused",
                "Focus a work on the Stage to view responsibilities.",
                |_| {},
            );
            return None;
        }
        self.receive();
        if self.work != work || (self.cursor != cursor && self.pending.is_none()) {
            self.refresh(ui.ctx(), root, work, cursor);
        }
        let loading = self.pending.is_some();
        let Some(report) = self.report.as_ref() else {
            let p = theme::palette(ui);
            let mut do_refresh = false;
            ui.label(design::caption("Activity  /  Responsibility board", p.muted));
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !loading && theme::ghost_btn(ui, "Refresh").clicked() {
                        do_refresh = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                design::display(
                                    "Responsibility board",
                                    if compact { 22.0_f32 } else { 26.0_f32 },
                                )
                                .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                });
            });
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(10.0_f32);
            if let Some(error) = &self.error {
                design::state_card(
                    ui,
                    design::StateKind::Error,
                    "Could not load responsibility board",
                    error.as_str(),
                    |ui| {
                        if !loading && theme::tinted_btn(ui, "Retry", theme::ACCENT).clicked() {
                            do_refresh = true;
                        }
                    },
                );
            } else {
                design::state_card(
                    ui,
                    design::StateKind::Loading,
                    "Loading responsibility board…",
                    "Reading outcomes, persona participation, human roles, and linked deliveries.",
                    |_| {},
                );
            }
            if do_refresh {
                self.refresh(ui.ctx(), root, work, cursor);
            }
            return None;
        };
        if let Some(error) = &self.error {
            design::state_card(
                ui,
                design::StateKind::Error,
                "Responsibility board refresh failed",
                error.as_str(),
                |_| {},
            );
            ui.add_space(8.0_f32);
        }
        let mut action = None;
        let mut refresh = false;
        egui::ScrollArea::vertical()
            .id_salt(("responsibility-board", work))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let members = items(report, "members");
                let ended = report["phase"] == "dissolved";
                let headers = [
                    ("Needs follow-through", theme::ACCENT),
                    ("Active with participant", TEAL),
                    ("Claimed complete", PURPLE),
                ];
                let mut lanes: [Vec<&Value>; 3] = Default::default();
                let mut blocked_count = 0usize;
                for outcome in items(report, "outcomes") {
                    let reference = handle(outcome);
                    let own_state = s(&report["ownership"][&reference], "state");
                    if own_state != "claimed_complete" && outcome["body"]["state"] == "blocked" {
                        blocked_count += 1;
                    }
                    let index = match own_state {
                        "claimed_complete" => 2,
                        "ready_owner" | "waiting_owner" => 1,
                        _ => 0,
                    };
                    lanes[index].push(outcome);
                }
                let total_outcomes = lanes[0].len() + lanes[1].len() + lanes[2].len();
                let outside_steps = items(report, "outside_steps");
                let outside_open = outside_steps
                    .iter()
                    .filter(|st| st["state"] == "open")
                    .count();
                let outside_in_progress = outside_steps
                    .iter()
                    .filter(|st| st["state"] == "in_progress")
                    .count();
                let accepted_personas = members
                    .iter()
                    .filter(|m| m["state"] == "accepted")
                    .count();
                let offers = items(report, "offers");
                let p = theme::palette(ui);
                let dark = ui.visuals().dark_mode;
                let (phase_label, phase_color) = match s(report, "phase") {
                    "dissolved" => ("Activity ended".to_owned(), theme::ACCENT),
                    "open" => ("Open".to_owned(), theme::GREEN),
                    "" => ("Active".to_owned(), TEAL),
                    other => (title(other), p.muted),
                };
                let brief_requester = s(report, "brief_requester");
                let requester_is_persona = members.iter().any(|m| m["actor"] == brief_requester);
                let urgent_human = outside_open + outside_in_progress + self.paused_holds;

                // Calm top editorial header on `p.canvas` (consistent across wide & <700px compact)
                ui.label(design::caption("Activity  /  Responsibility board", p.muted));
                let paint_title_and_phase = |ui: &mut Ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
                        ui.add(
                            egui::Label::new(
                                design::display(
                                    "Responsibility board",
                                    if compact { 22.0_f32 } else { 26.0_f32 },
                                )
                                .color(p.text),
                            )
                            .wrap(),
                        );
                        design::pill_tag(ui, &phase_label, phase_color, false, true);
                        if loading {
                            ui.spinner();
                        }
                    });
                };
                let activity_btn_label = if ended {
                    "Reopen activity…"
                } else {
                    "End activity…"
                };
                let activity_btn_tone = if ended { theme::GREEN } else { theme::ACCENT };
                if ui.available_width() >= 520.0_f32 {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            if theme::tinted_btn(ui, activity_btn_label, activity_btn_tone)
                                .clicked()
                            {
                                action = Some(Action::ChangeActivity {
                                    reopen: ended,
                                    brief: s(report, "brief").into(),
                                });
                            }
                            if theme::ghost_btn(ui, "Refresh").clicked() {
                                refresh = true;
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                paint_title_and_phase,
                            );
                        });
                    });
                } else {
                    paint_title_and_phase(ui);
                    ui.add_space(5.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        if theme::tinted_btn(ui, activity_btn_label, activity_btn_tone).clicked() {
                            action = Some(Action::ChangeActivity {
                                reopen: ended,
                                brief: s(report, "brief").into(),
                            });
                        }
                        if theme::ghost_btn(ui, "Refresh").clicked() {
                            refresh = true;
                        }
                    });
                }

                ui.add_space(5.0_f32);
                paint_status_spectrum_bar(
                    ui,
                    &[
                        (lanes[0].len(), theme::ACCENT, "Needs follow-through"),
                        (lanes[1].len(), TEAL, "Active with participant"),
                        (lanes[2].len(), PURPLE, "Claimed complete"),
                    ],
                    4.5_f32,
                );
                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if !brief_requester.is_empty() {
                        let (req_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(16.0_f32),
                            egui::Sense::hover(),
                        );
                        if requester_is_persona {
                            let req_name = person(members, brief_requester);
                            paint_member_sigil(
                                ui,
                                req_rect,
                                brief_requester,
                                req_name,
                                &self.sigils,
                            );
                        } else {
                            paint_human_crest(ui, req_rect, p.muted, false);
                        }
                        ui.label(
                            RichText::new(format!(
                                "Brief from {}",
                                if requester_is_persona {
                                    person(members, brief_requester)
                                } else {
                                    brief_requester
                                }
                            ))
                            .size(12.0_f32)
                            .color(p.muted),
                        );
                        ui.label(RichText::new("·").size(12.0_f32).color(p.muted));
                    }
                    ui.label(
                        RichText::new(counted(total_outcomes as u64, "outcome", "outcomes"))
                            .size(12.0_f32)
                            .strong()
                            .color(if total_outcomes > 0 { p.text } else { p.muted }),
                    );
                    if total_outcomes > 0 {
                        let mut parts: Vec<(String, Color32)> = Vec::new();
                        if !lanes[0].is_empty() {
                            parts.push((
                                format!("{} follow-through", lanes[0].len()),
                                p.ink(theme::ACCENT),
                            ));
                        }
                        if !lanes[1].is_empty() {
                            parts.push((format!("{} active", lanes[1].len()), p.ink(TEAL)));
                        }
                        if !lanes[2].is_empty() {
                            parts.push((format!("{} complete", lanes[2].len()), p.ink(PURPLE)));
                        }
                        for (txt, col) in parts {
                            ui.label(RichText::new("·").size(12.0_f32).color(p.muted));
                            ui.label(RichText::new(txt).size(12.0_f32).color(col));
                        }
                    }
                    if blocked_count > 0 {
                        design::pill_tag(
                            ui,
                            &format!("{blocked_count} blocked"),
                            theme::ACCENT,
                            false,
                            true,
                        );
                    }
                    if self.work_deliveries > 0 {
                        design::pill_tag(
                            ui,
                            &counted(self.work_deliveries as u64, "delivery", "deliveries"),
                            theme::GREEN,
                            true,
                            false,
                        );
                    }
                    if urgent_human > 0 {
                        let mut detail_parts = Vec::new();
                        if outside_open > 0 {
                            detail_parts.push(counted(
                                outside_open as u64,
                                "open request",
                                "open requests",
                            ));
                        }
                        if outside_in_progress > 0 {
                            detail_parts.push(format!("{outside_in_progress} in progress"));
                        }
                        if self.paused_holds > 0 {
                            detail_parts.push(counted(
                                self.paused_holds as u64,
                                "paused hold",
                                "paused holds",
                            ));
                        }
                        design::pill_tag(
                            ui,
                            &format!("{urgent_human} needs human"),
                            theme::ACCENT,
                            false,
                            true,
                        )
                        .on_hover_text(detail_parts.join(" · "));
                    } else if self.unreviewed_deliveries > 0 {
                        design::pill_tag(
                            ui,
                            &counted(
                                self.unreviewed_deliveries as u64,
                                "delivery to review",
                                "deliveries to review",
                            ),
                            theme::BLUE,
                            false,
                            false,
                        );
                    }
                    if !members.is_empty() {
                        ui.label(RichText::new("·").size(12.0_f32).color(p.muted));
                        ui.label(
                            RichText::new(format!(
                                "{accepted_personas}/{} personas active",
                                members.len()
                            ))
                            .size(12.0_f32)
                            .color(p.muted),
                        );
                    }
                });
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(8.0_f32);

                if let Some(a) =
                    terms::show(ui, root, work, cursor, members, &self.sigils, &mut self.terms)
                {
                    action = Some(a);
                }
                ui.add_space(6.0_f32);
                if report["kind"] != "social" {
                    let saving = self
                        .saving_role
                        .as_ref()
                        .is_some_and(|(_, d)| d.work == work && d.operator == operator);
                    if let Some(chosen) = humans::show(
                        ui,
                        report,
                        operator,
                        busy || self.saving_role.is_some(),
                        saving,
                        &mut self.role_drafts,
                    ) {
                        action = Some(chosen);
                    }
                }
                let sigils = &self.sigils;
                let linked_deliveries = &self.linked_deliveries;
                let mut lane = |ui: &mut Ui, n: usize| {
                    let (label, color) = headers[n];
                    let p = theme::palette(ui);
                    let dark = ui.visuals().dark_mode;
                    let ink = p.ink(color);
                    let frame = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            1.0_f32,
                            p.border.lerp_to_gamma(ink, 0.24_f32),
                        ))
                        .corner_radius(9)
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 10,
                            top: 12,
                            bottom: 10,
                        })
                        .show(ui, |ui| {
                            let inner_w = ui.available_width().max(1.0_f32);
                            ui.set_width(inner_w);
                            ui.set_max_width(inner_w);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.add(
                                    egui::Label::new(RichText::new(label).strong().color(ink))
                                        .wrap(),
                                );
                                design::pill_tag(
                                    ui,
                                    &lanes[n].len().to_string(),
                                    color,
                                    true,
                                    false,
                                );
                            });
                            ui.add_space(7.0_f32);
                            for outcome in &lanes[n] {
                                let o_ref = handle(outcome);
                                let linked = linked_deliveries
                                    .get(&o_ref)
                                    .map(Vec::as_slice)
                                    .unwrap_or(&[]);
                                if let Some(a) = outcome_card(
                                    ui,
                                    outcome,
                                    report,
                                    members,
                                    offers,
                                    linked,
                                    sigils,
                                ) {
                                    action = Some(a);
                                }
                                ui.add_space(6.0_f32);
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        frame.response.rect,
                        9.0_f32,
                        Some(color),
                        p,
                        dark,
                    );
                };
                let non_empty: Vec<usize> = (0..3).filter(|&i| !lanes[i].is_empty()).collect();
                let empty: Vec<usize> = (0..3).filter(|&i| lanes[i].is_empty()).collect();
                let avail_w = ui.available_width();
                if non_empty.is_empty() {
                    design::state_card(
                        ui,
                        design::StateKind::Empty,
                        "No outcomes recorded yet",
                        "Outcomes claimed by participating personas will appear here across follow-through, active, and complete lanes.",
                        |_| {},
                    );
                } else {
                    match non_empty.as_slice() {
                        [only] => {
                            lane(ui, *only);
                        }
                        [first, second] => {
                            if avail_w >= 640.0_f32 {
                                ui.columns(2, |cols| {
                                    lane(&mut cols[0], *first);
                                    lane(&mut cols[1], *second);
                                });
                            } else {
                                lane(ui, *first);
                                ui.add_space(8.0_f32);
                                lane(ui, *second);
                            }
                        }
                        [first, second, third] => {
                            if avail_w >= 960.0_f32 {
                                ui.columns(3, |cols| {
                                    lane(&mut cols[0], *first);
                                    lane(&mut cols[1], *second);
                                    lane(&mut cols[2], *third);
                                });
                            } else if avail_w >= 640.0_f32 {
                                ui.columns(2, |cols| {
                                    lane(&mut cols[0], *first);
                                    lane(&mut cols[1], *second);
                                });
                                ui.add_space(8.0_f32);
                                lane(ui, *third);
                            } else {
                                lane(ui, *first);
                                ui.add_space(8.0_f32);
                                lane(ui, *second);
                                ui.add_space(8.0_f32);
                                lane(ui, *third);
                            }
                        }
                        _ => {}
                    }
                    if !empty.is_empty() {
                        ui.add_space(6.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                            ui.label(design::caption("Empty lanes", p.muted));
                            for &idx in &empty {
                                let (lbl, _) = headers[idx];
                                design::pill_tag(
                                    ui,
                                    &format!("{lbl} · 0"),
                                    p.muted,
                                    false,
                                    false,
                                );
                            }
                        });
                    }
                }
                if let Some(open) =
                    outside::current(ui, members, sigils, items(report, "outside_steps"))
                {
                    action = Some(open);
                }
                ui.add_space(10.0_f32);
                for closure in items(report, "dissolutions").iter().rev() {
                    let body = &closure["body"];
                    let closure_card = card(ui)
                        .shadow(widgets::folio_shadow(dark))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let edition =
                                s(body, "brief").rsplit_once('@').map_or("?", |(_, n)| n);
                            eyebrow(ui, &format!("Activity record  /  Closure at brief {edition}"));
                            ui.horizontal_wrapped(|ui| {
                                let (crest_r, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(20.0_f32),
                                    egui::Sense::hover(),
                                );
                                paint_human_crest(ui, crest_r, theme::ACCENT, true);
                                ui.strong(format!("Activity ended by {}", s(body, "operator")));
                                if ui.small_button("Closure record ↗").clicked() {
                                    action = Some(Action::Inspect(handle(closure)));
                                }
                            });
                            ui.add(egui::Label::new(s(body, "reason")).wrap());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "At closure · Unfinished outcomes {} · Effects observed {} · Open jobs {} · Outstanding calls {}",
                                        items(body, "unfinished_outcomes").len(),
                                        items(body, "effect_observations").len(),
                                        items(body, "open_jobs_observed").len(),
                                        items(body, "inference_observations").len()
                                    ))
                                    .small()
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.push_id(handle(closure), |ui| {
                                if let Some(a) = outside::at_end(
                                    ui,
                                    members,
                                    sigils,
                                    body,
                                    items(report, "outside_steps"),
                                ) {
                                    action = Some(a);
                                }
                                ui.collapsing("Participation at closure", |ui| {
                                    for member in items(body, "members") {
                                        let actor = s(member, "actor");
                                        let name = person(members, actor);
                                        ui.horizontal_wrapped(|ui| {
                                            let (sig_r, _) = ui.allocate_exact_size(
                                                egui::Vec2::splat(16.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            paint_member_sigil(ui, sig_r, actor, name, sigils);
                                            if let Some(commitment) =
                                                member["commitment"]["record"]["commitment"]
                                                    .as_str()
                                            {
                                                ui.add(
                                                    egui::Label::new(format!(
                                                        "{name} · {commitment}"
                                                    ))
                                                    .wrap(),
                                                );
                                            } else {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "{name} · No current commitment"
                                                        ))
                                                        .small()
                                                        .color(p.muted),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        });
                                    }
                                });
                            });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        closure_card.response.rect,
                        6.0_f32,
                        Some(theme::ACCENT),
                        p,
                        dark,
                    );
                }
                for departure in items(report, "departures").iter().rev() {
                    let body = &departure["body"];
                    let who = s(body, "actor");
                    let who_name = person(members, who);
                    let dep_card = card(ui)
                        .shadow(widgets::folio_shadow(dark))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                let (sig_rect, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(20.0_f32),
                                    egui::Sense::hover(),
                                );
                                paint_member_sigil(ui, sig_rect, who, who_name, sigils);
                                ui.strong(format!("{who_name} left the activity"));
                                if ui.small_button("Departure ↗").clicked() {
                                    action = Some(Action::Inspect(handle(departure)));
                                }
                                if !ended
                                    && members.iter().any(|m| {
                                        m["actor"] == who && m["departure"] == handle(departure)
                                    })
                                    && ui.small_button("Invite again…").clicked()
                                {
                                    action = Some(Action::Invite(who.into()));
                                }
                            });
                            ui.add(egui::Label::new(s(body, "reason")).wrap());
                            if let Some(prior) =
                                body["commitment_at_departure"]["record"]["commitment"].as_str()
                            {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("Prior commitment · {prior}"))
                                            .small()
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                            }
                            for row in items(body, "released_outcomes") {
                                let reference = s(row, "outcome");
                                if ui
                                    .small_button("Released version ↗")
                                    .on_hover_text(reference)
                                    .clicked()
                                {
                                    action = Some(Action::Inspect(reference.into()));
                                }
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        dep_card.response.rect,
                        6.0_f32,
                        Some(persona_color(who)),
                        p,
                        dark,
                    );
                }
                if !offers.is_empty() {
                    ui.add_space(8.0_f32);
                    let count_str = offers.len().to_string();
                    let card_resp = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .shadow(p.shadow())
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            design::section_header(ui, "Handoff offers", Some(&count_str));
                            for (idx, offer) in offers.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(4.0_f32);
                                    design::divider_h(ui);
                                    ui.add_space(4.0_f32);
                                }
                                let from = s(offer, "from");
                                let to = s(offer, "to");
                                let from_name = person(members, from);
                                let to_name = person(members, to);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    if !from.is_empty() {
                                        let (sig_r, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        paint_member_sigil(ui, sig_r, from, from_name, sigils);
                                    }
                                    ui.label(
                                        RichText::new(from_name)
                                            .strong()
                                            .color(p.ink_on(persona_color(from), p.panel)),
                                    );
                                    ui.label(RichText::new("→").color(p.muted));
                                    if !to.is_empty() {
                                        let (sig_r, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        paint_member_sigil(ui, sig_r, to, to_name, sigils);
                                    }
                                    ui.label(
                                        RichText::new(to_name)
                                            .strong()
                                            .color(p.ink_on(persona_color(to), p.panel)),
                                    );
                                    design::pill_tag(
                                        ui,
                                        &title(s(offer, "state")),
                                        PURPLE,
                                        false,
                                        true,
                                    );
                                    if offer["basis_current"] == false {
                                        design::pill_tag(
                                            ui,
                                            "Scope changed",
                                            theme::ACCENT,
                                            false,
                                            true,
                                        );
                                    }
                                    if ui
                                        .small_button("Offer ↗")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action = Some(Action::Inspect(s(offer, "reference").into()));
                                    }
                                });
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        card_resp.response.rect,
                        8.0_f32,
                        Some(PURPLE),
                        p,
                        dark,
                    );
                }
                let effects = items(report, "unsettled_effects");
                if !effects.is_empty() {
                    ui.add_space(8.0_f32);
                    let count_str = effects.len().to_string();
                    let card_resp = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .shadow(p.shadow())
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            design::section_header(
                                ui,
                                "Effects awaiting resolution",
                                Some(&count_str),
                            );
                            for (idx, effect) in effects.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(4.0_f32);
                                    design::divider_h(ui);
                                    ui.add_space(4.0_f32);
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    let actor = s(effect, "actor");
                                    let actor_name = person(members, actor);
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(18.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    paint_member_sigil(ui, sig_rect, actor, actor_name, sigils);
                                    ui.label(
                                        RichText::new(actor_name)
                                            .strong()
                                            .color(p.ink_on(persona_color(actor), p.panel)),
                                    )
                                    .on_hover_text(actor);
                                    let tool_name = s(effect, "tool");
                                    if !tool_name.is_empty() {
                                        design::pill_tag(ui, tool_name, theme::BLUE, true, false);
                                    }
                                    let st = s(effect, "state");
                                    if !st.is_empty() {
                                        let st_tone = if st == "dispatched" {
                                            TEAL
                                        } else {
                                            theme::ACCENT
                                        };
                                        design::pill_tag(ui, &title(st), st_tone, false, true);
                                    }
                                    if let Some(reference) = effect["result"]
                                        .as_str()
                                        .or_else(|| effect["request"].as_str())
                                        .or_else(|| effect["reference"].as_str())
                                    {
                                        if ui
                                            .small_button("Record ↗")
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(reference)
                                            .clicked()
                                        {
                                            action = Some(Action::Inspect(reference.into()));
                                        }
                                    } else if !s(effect, "invocation").is_empty() {
                                        ui.label(
                                            RichText::new(s(effect, "invocation"))
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    }
                                });
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        card_resp.response.rect,
                        8.0_f32,
                        Some(theme::ACCENT),
                        p,
                        dark,
                    );
                }
                for (field, heading, tone) in [
                    ("unsettled_inference", "Outstanding provider calls", TEAL),
                    ("open_jobs", "Open jobs", theme::BLUE),
                ] {
                    let rows = items(report, field);
                    if rows.is_empty() {
                        continue;
                    }
                    ui.add_space(8.0_f32);
                    let count_str = rows.len().to_string();
                    let card_resp = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .shadow(p.shadow())
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            design::section_header(ui, heading, Some(&count_str));
                            for (idx, row) in rows.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(4.0_f32);
                                    design::divider_h(ui);
                                    ui.add_space(4.0_f32);
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                    let who = row["actor"]
                                        .as_str()
                                        .or(row["owner"].as_str())
                                        .unwrap_or("");
                                    let who_name = person(members, who);
                                    if !who.is_empty() {
                                        let (sig_r, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        paint_member_sigil(ui, sig_r, who, who_name, sigils);
                                    }
                                    ui.label(
                                        RichText::new(who_name)
                                            .strong()
                                            .color(p.ink_on(persona_color(who), p.panel)),
                                    );
                                    let st = s(row, "state");
                                    if !st.is_empty() {
                                        design::pill_tag(ui, &title(st), tone, false, true);
                                    }
                                    if let Some(reference) =
                                        row["reference"].as_str().or(row["receipt"].as_str())
                                    {
                                        if ui
                                            .small_button("Record ↗")
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            action = Some(Action::Inspect(reference.into()));
                                        }
                                    } else if !s(row, "invocation").is_empty() {
                                        ui.label(
                                            RichText::new(s(row, "invocation"))
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    }
                                });
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        card_resp.response.rect,
                        8.0_f32,
                        Some(tone),
                        p,
                        dark,
                    );
                }
                ui.add_space(20.0_f32);
            });
        if refresh {
            self.refresh(ui.ctx(), root, work, cursor);
        }
        action
    }
}

fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn handle(record: &Value) -> String {
    let r = &record["reference"];
    format!("{}:{}@{}", s(r, "kind"), s(r, "id"), r["revision"])
}
fn person<'a>(members: &'a [Value], actor: &'a str) -> &'a str {
    members
        .iter()
        .find(|m| m["actor"] == actor)
        .and_then(|m| m["label"].as_str())
        .unwrap_or(actor)
}
fn meta_chip(ui: &mut Ui, text: &str, color: Color32, tooltip: Option<&str>) {
    let p = theme::palette(ui);
    let fill = p.wash(color);
    let ink = p.ink_on(color, fill);
    let rich = RichText::new(text).size(11.5_f32).color(ink);
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, p.border_for(color)))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(5);
    let text_size = egui::WidgetText::from(rich.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size();
    let desired = text_size + frame.total_margin().sum();
    let resp = ui
        .allocate_ui_with_layout(
            desired,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                frame
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(rich)
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                        );
                    })
                    .response
            },
        )
        .inner;
    if let Some(tip) = tooltip {
        resp.on_hover_text(tip);
    }
}

fn outcome_card(
    ui: &mut Ui,
    record: &Value,
    report: &Value,
    members: &[Value],
    offers: &[Value],
    linked_deliveries: &[LinkedDelivery],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) -> Option<Action> {
    let reference = handle(record);
    let body = &record["body"];
    let ownership = &report["ownership"][&reference];
    let owner = s(body, "owner");
    let original_author = s(ownership, "original_author");
    let palette = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let body_state = s(body, "state");
    let (status, status_color) = match s(ownership, "state") {
        "unowned" => ("Unowned", theme::ACCENT),
        "follow_through_gap" => ("Owner unavailable", theme::ACCENT),
        "waiting_owner" => ("Waiting", TEAL),
        "ready_owner" => ("Ready", theme::GREEN),
        "claimed_complete" => ("Claimed complete", PURPLE),
        _ => ("Status unavailable", palette.muted),
    };
    let (progress, is_complete, is_blocked, is_gap) =
        outcome_progress_metrics(body, ownership, linked_deliveries.len());
    let arc_color = if is_blocked {
        theme::ACCENT
    } else {
        status_color
    };
    let status_ink = palette.ink(arc_color);
    let artifacts = items(body, "artifacts");
    let evidence = items(body, "evidence");
    let dependencies = items(body, "dependencies");
    let remaining = items(body, "remaining");
    let assumptions = items(body, "assumptions");
    let pending_offers: Vec<&Value> = offers
        .iter()
        .filter(|o| {
            o["outcome"].as_str() == Some(reference.as_str())
                && !matches!(s(o, "state"), "accepted" | "declined" | "withdrawn")
        })
        .collect();
    let volunteers_available = members
        .iter()
        .filter(|m| matches!(s(m, "state"), "accepted" | "invited"))
        .count();

    let mut action = None;
    let rendered = egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(
            1.0_f32,
            palette.border.lerp_to_gamma(status_ink, 0.30_f32),
        ))
        .corner_radius(8)
        .inner_margin(egui::Margin {
            left: 14,
            right: 11,
            top: 10,
            bottom: 10,
        })
        .shadow(widgets::folio_shadow(dark))
        .show(ui, |ui| {
            let card_width = ui.available_width().max(1.0_f32);
            ui.set_width(card_width);
            ui.set_max_width(card_width);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 5.0_f32;
                let description = s(body, "description");
                let headline = description
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");

                // Top row: painted 28px Outcome Progress Arc + wrapped headline
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                    let (arc_rect, arc_resp) = ui.allocate_exact_size(
                        egui::Vec2::splat(28.0_f32),
                        egui::Sense::hover(),
                    );
                    paint_outcome_arc(
                        ui.painter(),
                        arc_rect,
                        progress,
                        arc_color,
                        is_complete,
                        is_blocked,
                        is_gap,
                        palette,
                        dark,
                    );
                    let arc_tip = format!(
                        "{status}{}\n{} · {} · {} · {} left",
                        if !body_state.is_empty() {
                            format!(" · {}", title(body_state))
                        } else {
                            String::new()
                        },
                        counted(artifacts.len() as u64, "artifact", "artifacts"),
                        counted(
                            linked_deliveries.len() as u64,
                            "linked delivery",
                            "linked deliveries",
                        ),
                        counted(dependencies.len() as u64, "dependency", "dependencies"),
                        remaining.len(),
                    );
                    arc_resp.on_hover_text(arc_tip);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.add(
                            egui::Label::new(
                                RichText::new(excerpt(headline, 108))
                                    .size(14.0_f32)
                                    .strong()
                                    .color(palette.text),
                            )
                            .wrap(),
                        );
                    });
                });

                // Active Owner / Volunteer / Handoff status row
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                    theme::badge(ui, status, status_color);
                    if is_blocked {
                        meta_chip(
                            ui,
                            "Blocked",
                            theme::ACCENT,
                            Some("Outcome author marked this outcome blocked"),
                        );
                    } else if !is_complete && body_state == "partial" {
                        meta_chip(
                            ui,
                            "Partial",
                            TEAL,
                            Some("Partial outputs recorded; follow-through continues"),
                        );
                    }
                    if !owner.is_empty() {
                        let name = person(members, owner);
                        let hue = persona_color(owner);
                        let (sig_rect, mark_resp) = ui.allocate_exact_size(
                            egui::Vec2::splat(22.0_f32),
                            egui::Sense::click(),
                        );
                        paint_member_sigil(ui, sig_rect, owner, name, sigils);
                        let mark_resp = mark_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Open persona profile");
                        let name_resp = ui
                            .link(
                                RichText::new(name)
                                    .size(theme::SMALL_TEXT)
                                    .strong()
                                    .color(palette.ink(hue)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Open persona profile");
                        if mark_resp.clicked() || name_resp.clicked() {
                            action = Some(Action::Inspect(format!(
                                "{PERSONA_PROFILE_PREFIX}{owner}"
                            )));
                        }
                        if !original_author.is_empty() && original_author != owner {
                            let orig_name = person(members, original_author);
                            meta_chip(
                                ui,
                                &format!("from {orig_name}"),
                                palette.muted,
                                Some("Originally authored before responsibility handoff"),
                            );
                        }
                    } else if volunteers_available > 0 && report["phase"] != "dissolved" {
                        meta_chip(
                            ui,
                            &counted(
                                volunteers_available as u64,
                                "volunteer available",
                                "volunteers available",
                            ),
                            TEAL,
                            Some("Participating personas who can be asked to take ownership"),
                        );
                    }
                });

                // Pending handoff offers targeting this outcome
                for offer in &pending_offers {
                    let to = s(offer, "to");
                    let to_name = person(members, to);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        meta_chip(
                            ui,
                            &format!("Handoff → {to_name}"),
                            PURPLE,
                            Some("Open handoff offer on this outcome"),
                        );
                        if !to.is_empty() {
                            let (sig_r, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(16.0_f32),
                                egui::Sense::hover(),
                            );
                            paint_member_sigil(ui, sig_r, to, to_name, sigils);
                        }
                    });
                }

                // Telemetry chips (artifacts, blockers/deps, remaining, linked deliveries)
                if !artifacts.is_empty()
                    || !dependencies.is_empty()
                    || !remaining.is_empty()
                    || !linked_deliveries.is_empty()
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                        if !artifacts.is_empty() {
                            let tip = artifacts
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n");
                            meta_chip(
                                ui,
                                &counted(artifacts.len() as u64, "artifact", "artifacts"),
                                theme::BLUE,
                                (!tip.is_empty()).then_some(tip.as_str()),
                            );
                        }
                        if !dependencies.is_empty() {
                            let tip = dependencies
                                .iter()
                                .filter_map(Value::as_str)
                                .map(|d| format!("• {}", excerpt(d, 100)))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let dep_label = if is_blocked {
                                counted(dependencies.len() as u64, "blocker", "blockers")
                            } else {
                                counted(dependencies.len() as u64, "dependency", "dependencies")
                            };
                            meta_chip(
                                ui,
                                &dep_label,
                                if is_blocked {
                                    theme::ACCENT
                                } else {
                                    palette.amber
                                },
                                (!tip.is_empty()).then_some(tip.as_str()),
                            );
                        }
                        if !remaining.is_empty() && !is_complete {
                            let tip = remaining
                                .iter()
                                .filter_map(Value::as_str)
                                .map(|r| format!("• {}", excerpt(r, 100)))
                                .collect::<Vec<_>>()
                                .join("\n");
                            meta_chip(
                                ui,
                                &format!("{} left", remaining.len()),
                                palette.muted,
                                (!tip.is_empty()).then_some(tip.as_str()),
                            );
                        }
                        for deliv in linked_deliveries.iter().take(2) {
                            let deliv_col = if deliv.scope == "claimed_complete" {
                                theme::GREEN
                            } else {
                                TEAL
                            };
                            let btn_fill = palette.wash(deliv_col);
                            let ink = palette.ink_on(deliv_col, btn_fill);
                            let short_title = if deliv.title.is_empty() {
                                "Linked delivery".to_owned()
                            } else {
                                excerpt(&deliv.title, 22)
                            };
                            let scope_text = match deliv.scope.as_str() {
                                "claimed_complete" => "Claimed complete",
                                "partial" => "Partial delivery",
                                other if !other.is_empty() => other,
                                _ => "Delivery",
                            };
                            let owner_name = person(members, &deliv.owner);
                            let tip = format!(
                                "{}\n{} · {} · {}\n{}",
                                deliv.title,
                                scope_text,
                                owner_name,
                                counted(
                                    deliv.shared_artifacts as u64,
                                    "shared artifact",
                                    "shared artifacts",
                                ),
                                deliv.reference,
                            );
                            let btn = egui::Button::new(
                                RichText::new(format!("{short_title} ↗"))
                                    .size(11.5_f32)
                                    .color(ink),
                            )
                            .small()
                            .fill(btn_fill)
                            .stroke(Stroke::new(0.75_f32, palette.border_for(deliv_col)))
                            .corner_radius(5);
                            if ui
                                .add(btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                action = Some(Action::Inspect(deliv.reference.clone()));
                            }
                        }
                        if linked_deliveries.len() > 2 {
                            let extra = linked_deliveries.len() - 2;
                            let tip = linked_deliveries
                                .iter()
                                .map(|d| format!("• {} ({})", d.title, d.reference))
                                .collect::<Vec<_>>()
                                .join("\n");
                            meta_chip(
                                ui,
                                &format!("+{extra} deliveries"),
                                TEAL,
                                Some(tip.as_str()),
                            );
                        }
                    });
                }

                // Actions bar
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Outcome ↗").clicked() {
                        action = Some(Action::Inspect(reference.clone()));
                    }
                    if let Some(proof) = ownership["accepted_responsibility"]
                        .as_str()
                        .or_else(|| ownership["accepted_handoff"].as_str())
                    {
                        if ui.small_button("Acceptance ↗").clicked() {
                            action = Some(Action::Inspect(proof.into()));
                        }
                    }
                    if ownership["state"] == "unowned" && report["phase"] != "dissolved" {
                        let candidates: Vec<&Value> = members
                            .iter()
                            .filter(|m| m["state"] == "accepted")
                            .chain(members.iter().filter(|m| m["state"] == "invited"))
                            .collect();
                        if !candidates.is_empty() {
                            ui.menu_button("Ask a volunteer…", |ui| {
                                ui.set_min_width(210.0_f32);
                                let p = theme::palette(ui);
                                ui.label(design::caption("Choose a participant", p.muted));
                                ui.add_space(3.0_f32);
                                design::divider_h(ui);
                                ui.add_space(3.0_f32);
                                for member in &candidates {
                                    let actor = s(member, "actor");
                                    let name = person(members, actor);
                                    let invited = member["state"] == "invited";
                                    let clicked = ui
                                        .push_id(("volunteer-row", actor), |ui| {
                                            let bg_slot = ui.painter().add(egui::Shape::Noop);
                                            let row = egui::Frame::new()
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(5)
                                                .inner_margin(egui::Margin::symmetric(7, 5))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                                                        let (mark, _) = ui.allocate_exact_size(
                                                            egui::vec2(20.0_f32, 20.0_f32),
                                                            egui::Sense::hover(),
                                                        );
                                                        paint_member_sigil(
                                                            ui, mark, actor, name, sigils,
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(name)
                                                                    .size(13.0_f32)
                                                                    .strong()
                                                                    .color(p.ink_on(
                                                                        persona_color(actor),
                                                                        p.panel,
                                                                    )),
                                                            )
                                                            .selectable(false),
                                                        );
                                                        if invited {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new("invited")
                                                                        .size(11.0_f32)
                                                                        .color(p.muted),
                                                                )
                                                                .selectable(false),
                                                            );
                                                        }
                                                    });
                                                });
                                            let rect = row.response.rect;
                                            let id =
                                                ui.make_persistent_id(("volunteer-hit", actor));
                                            let resp = ui
                                                .interact(rect, id, egui::Sense::click())
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(actor);
                                            if resp.hovered() || resp.has_focus() {
                                                let corner = egui::CornerRadius::same(5);
                                                let stroke = if resp.has_focus() {
                                                    Stroke::new(1.0_f32, p.accent)
                                                } else {
                                                    Stroke::NONE
                                                };
                                                ui.painter().set(
                                                    bg_slot,
                                                    egui::Shape::Vec(vec![
                                                        egui::epaint::RectShape::filled(
                                                            rect, corner, p.hover,
                                                        )
                                                        .into(),
                                                        egui::epaint::RectShape::stroke(
                                                            rect,
                                                            corner,
                                                            stroke,
                                                            egui::StrokeKind::Inside,
                                                        )
                                                        .into(),
                                                    ]),
                                                );
                                            }
                                            resp.clicked()
                                        })
                                        .inner;
                                    if clicked {
                                        action = Some(Action::Message {
                                            person: actor.into(),
                                            text: format!(
                                                "Would you like to take responsibility for the remaining work in {reference}?"
                                            ),
                                        });
                                        ui.close();
                                    }
                                }
                                ui.add_space(3.0_f32);
                                design::divider_h(ui);
                                ui.add_space(3.0_f32);
                                let invite_clicked = {
                                    let bg_slot = ui.painter().add(egui::Shape::Noop);
                                    let row = egui::Frame::new()
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(5)
                                        .inner_margin(egui::Margin::symmetric(7, 5))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0_f32;
                                                theme::glyph(ui, Icon::Plus, p.muted);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new("Invite someone else…")
                                                            .size(13.0_f32)
                                                            .color(p.text),
                                                    )
                                                    .selectable(false),
                                                );
                                            });
                                        });
                                    let rect = row.response.rect;
                                    let id = ui.make_persistent_id("volunteer-invite-other");
                                    let resp = ui
                                        .interact(rect, id, egui::Sense::click())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if resp.hovered() || resp.has_focus() {
                                        ui.painter().set(
                                            bg_slot,
                                            egui::Shape::Rect(egui::epaint::RectShape::filled(
                                                rect,
                                                egui::CornerRadius::same(5),
                                                p.hover,
                                            )),
                                        );
                                    }
                                    resp.clicked()
                                };
                                if invite_clicked {
                                    action = Some(Action::Invite(String::new()));
                                    ui.close();
                                }
                            });
                        } else if ui.small_button("Invite a volunteer…").clicked() {
                            action = Some(Action::Invite(String::new()));
                        }
                    }
                });

                // Scope & details drawer
                let label = match remaining.len() {
                    0 => "Full scope".to_owned(),
                    1 => "Scope · 1 duty left".to_owned(),
                    n => format!("Scope · {n} duties left"),
                };
                ui.push_id(&reference, |ui| {
                    ui.collapsing(label, |ui| {
                        if !description.is_empty() {
                            ui.add(egui::Label::new(description).wrap());
                        }
                        if !remaining.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Remaining duties");
                            for duty in remaining.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("• {duty}")).wrap());
                            }
                        }
                        if !artifacts.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Artifacts");
                            ui.horizontal_wrapped(|ui| {
                                for item in artifacts.iter().filter_map(Value::as_str) {
                                    let short = item.strip_prefix("asset:").unwrap_or(item);
                                    if ui
                                        .small_button(format!("{} ↗", excerpt(short, 24)))
                                        .on_hover_text(item)
                                        .clicked()
                                    {
                                        action = Some(Action::Inspect(item.into()));
                                    }
                                }
                            });
                        }
                        if !linked_deliveries.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Linked deliveries");
                            ui.horizontal_wrapped(|ui| {
                                for deliv in linked_deliveries {
                                    let label = if deliv.title.is_empty() {
                                        deliv.reference.as_str()
                                    } else {
                                        deliv.title.as_str()
                                    };
                                    if ui
                                        .small_button(format!("{} ↗", excerpt(label, 26)))
                                        .on_hover_text(&deliv.reference)
                                        .clicked()
                                    {
                                        action = Some(Action::Inspect(deliv.reference.clone()));
                                    }
                                }
                            });
                        }
                        if !dependencies.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Dependencies");
                            for dep in dependencies.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("• {dep}")).wrap());
                            }
                        }
                        if !assumptions.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Assumptions");
                            for item in assumptions.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("• {item}")).wrap());
                            }
                        }
                        if !evidence.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Evidence");
                            ui.horizontal_wrapped(|ui| {
                                for ev in evidence.iter().filter_map(Value::as_str).take(6) {
                                    if ui
                                        .small_button(format!("{} ↗", excerpt(ev, 24)))
                                        .on_hover_text(ev)
                                        .clicked()
                                    {
                                        action = Some(Action::Inspect(ev.into()));
                                    }
                                }
                            });
                        }
                    });
                });
            });
        });
    design::specimen_card_chrome(
        ui.painter(),
        rendered.response.rect,
        8.0_f32,
        None,
        palette,
        dark,
    );
    let r = rendered.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(r.left() + 1.0_f32, r.top() + 5.0_f32),
            egui::pos2(r.left() + 4.0_f32, r.bottom() - 5.0_f32),
        ),
        1.5_f32,
        status_ink,
    );
    action
}
