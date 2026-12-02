use super::*;
use ai_personas::{
    neural::{membership, store},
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

type RefreshPayload = (Value, BTreeMap<String, design::PersonaSigilSpec>);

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
    error: Option<String>,
}

impl App {
    pub(super) fn save_role_draft(&mut self, ctx: &egui::Context, draft: RoleDraft) {
        if self.busy || self.responsibilities.saving_role.is_some() || draft.operator != self.operator.trim() || draft.work != self.work { return; }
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
            Some(ReturnFrom::Edition(r)) => self.layout.editor == Editor::Delivery && self.layout.delivery == *r,
            Some(ReturnFrom::Record(r)) => self.work == board.work && self.layout.editor == Editor::Artifacts && self.selected_reference == *r,
            Some(ReturnFrom::Request(id)) => self.work == board.work && self.layout.editor == Editor::Inbox && self.inbox.showing(id),
            Some(ReturnFrom::Person(id)) => self.layout.editor == Editor::People && self.persona == *id,
            None => return,
        };
        if !same_page {
            board.return_from = None;
        } else if ui.link("← Responsibility board").clicked() {
            board.return_from = None;
            let work = board.work.clone();
            self.open_task_board(&work);
        }
    }

    pub(super) fn role_returned(&mut self, request: &str, result: Result<Value, String>) {
        let board = &mut self.responsibilities;
        let Some((_, sent)) = board.saving_role.take_if(|(key, _)| key == request) else { return };
        let task = if self.work == sent.work { String::new() } else {
            let title = self.home_index.activity(&sent.work).map_or(sent.work.as_str(), |a| a.title.as_str());
            format!(" · {}", home::short_text(title, 72))
        };
        match result {
            Ok(receipt) => {
                let mut message = if receipt["state"] == "left" { "You left your task role" } else { "Your part in the task was saved" }.to_owned();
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
    fn refresh(&mut self, ctx: &egui::Context, root: &Path, work: &str, cursor: i64) {
        if self.work != work {
            self.terms = None;
            self.report = None;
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
                    // Read the terms and role editions in one board snapshot.
                    report["brief_terms"] = ai_personas::neural::store::required(&db, "work", &work)?.body;
                    let sigils = load_persona_sigils(&db, &work);
                    Ok((report, sigils))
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
            Ok((report, sigils)) => {
                self.report = Some(report);
                self.sigils = sigils;
            }
            Err(error) => {
                self.report = None;
                self.sigils.clear();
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
        let compact = App::constrained_activity_layout(ui.ctx());
        if work.is_empty() {
            if !compact {
                let p = theme::palette(ui);
                egui::Frame::new()
                    .fill(p.header)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        eyebrow(ui, "ACTIVITY  /  RESPONSIBILITY BOARD");
                        ui.add(
                            egui::Label::new(design::display("Responsibility board", 28.0_f32))
                                .wrap(),
                        );
                        ui.weak("Select an activity in the outliner.");
                    });
            } else {
                ui.weak("Select an activity in the outliner.");
            }
            return None;
        }
        self.receive();
        if self.work != work || (self.cursor != cursor && self.pending.is_none()) {
            self.refresh(ui.ctx(), root, work, cursor);
        }
        let loading = self.pending.is_some();
        let Some(report) = self.report.as_ref() else {
            if !compact {
                let p = theme::palette(ui);
                let mut do_refresh = false;
                egui::Frame::new()
                    .fill(p.header)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        eyebrow(ui, "ACTIVITY  /  RESPONSIBILITY BOARD");
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::Label::new(design::display("Responsibility board", 28.0_f32))
                                    .wrap(),
                            );
                            if loading {
                                ui.spinner();
                            } else if ui.small_button("Refresh").clicked() {
                                do_refresh = true;
                            }
                        });
                        if let Some(error) = &self.error {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(error.as_str())
                                        .color(ui.visuals().error_fg_color),
                                )
                                .wrap(),
                            );
                        }
                    });
                if do_refresh {
                    self.refresh(ui.ctx(), root, work, cursor);
                }
            } else {
                if let Some(error) = &self.error {
                    ui.add(
                        egui::Label::new(
                            RichText::new(error.as_str()).color(ui.visuals().error_fg_color),
                        )
                        .wrap(),
                    );
                }
                if loading {
                    ui.spinner();
                } else if ui.small_button("Refresh").clicked() {
                    self.refresh(ui.ctx(), root, work, cursor);
                }
            }
            return None;
        };
        if let Some(error) = &self.error {
            ui.add(
                egui::Label::new(
                    RichText::new(error.as_str()).color(ui.visuals().error_fg_color),
                )
                .wrap(),
            );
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
                for outcome in items(report, "outcomes") {
                    let reference = handle(outcome);
                    let index = match s(&report["ownership"][&reference], "state") {
                        "claimed_complete" => 2,
                        "ready_owner" | "waiting_owner" => 1,
                        _ => 0,
                    };
                    lanes[index].push(outcome);
                }
                let change_activity = |ui: &mut Ui| {
                    ui.small_button(if ended { "Reopen activity…" } else { "End activity…" })
                        .clicked()
                        .then(|| Action::ChangeActivity { reopen: ended, brief: s(report, "brief").into() })
                };
                let p = theme::palette(ui);
                let (phase_label, phase_color) = match s(report, "phase") {
                    "dissolved" => ("Activity ended".to_owned(), theme::ACCENT),
                    "open" => ("Open".to_owned(), theme::GREEN),
                    "" => ("Active".to_owned(), TEAL),
                    other => (title(other), p.muted),
                };
                if !compact {
                    egui::Frame::new()
                        .fill(p.header)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                                ui.add(
                                    egui::Label::new(design::display(
                                        "Responsibility board",
                                        24.0_f32,
                                    ))
                                    .wrap(),
                                );
                                theme::badge(ui, &phase_label, phase_color);
                                ui.label(
                                    RichText::new(format!(
                                        "Brief from {}",
                                        s(report, "brief_requester")
                                    ))
                                    .small()
                                    .color(p.muted),
                                );
                                if let Some(change) = change_activity(ui) {
                                    action = Some(change);
                                }
                                if ui.small_button("Refresh").clicked() {
                                    refresh = true;
                                }
                                if loading {
                                    ui.spinner();
                                }
                            });
                            ui.add_space(6.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                theme::badge(
                                    ui,
                                    &counted(members.len() as u64, "member", "members"),
                                    theme::BLUE,
                                );
                                theme::badge(
                                    ui,
                                    &counted(
                                        lanes[0].len() as u64,
                                        "needs follow-through",
                                        "need follow-through",
                                    ),
                                    if lanes[0].is_empty() {
                                        p.muted
                                    } else {
                                        theme::ACCENT
                                    },
                                );
                                theme::badge(
                                    ui,
                                    &format!("{} active with participant", lanes[1].len()),
                                    TEAL,
                                );
                                theme::badge(
                                    ui,
                                    &format!("{} claimed complete", lanes[2].len()),
                                    PURPLE,
                                );
                            });
                        });
                    ui.add_space(8.0_f32);
                } else {
                    if ended {
                        theme::badge(ui, &phase_label, phase_color);
                        ui.add_space(3.0_f32);
                    }
                    ui.add(
                        egui::Label::new(format!("Brief from {}", s(report, "brief_requester")))
                            .wrap(),
                    );
                }
                if let Some(a) =
                    terms::show(ui, root, work, cursor, members, &self.sigils, &mut self.terms)
                {
                    action = Some(a);
                }
                ui.add_space(8.0_f32);
                if report["kind"] != "social" {
                    let saving = self.saving_role.as_ref().is_some_and(|(_, d)| d.work == work && d.operator == operator);
                    if let Some(chosen) = humans::show(ui, report, operator, busy || self.saving_role.is_some(), saving, &mut self.role_drafts) {
                        action = Some(chosen);
                    }
                }
                let wide = ui.available_width() >= 690.0_f32;
                let sigils = &self.sigils;
                let mut lane = |ui: &mut Ui, n: usize| {
                    let (label, color) = headers[n];
                    let p = theme::palette(ui);
                    let ink = p.ink(color);
                    let frame = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            1.0_f32,
                            p.border.lerp_to_gamma(ink, 0.22_f32),
                        ))
                        .corner_radius(8)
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
                                theme::badge(ui, &lanes[n].len().to_string(), color);
                            });
                            ui.add_space(7.0_f32);
                            if lanes[n].is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("No outcomes").small().color(p.muted),
                                    )
                                    .wrap(),
                                );
                            }
                            for outcome in &lanes[n] {
                                if let Some(a) = outcome_card(ui, outcome, report, members, sigils)
                                {
                                    action = Some(a);
                                }
                                ui.add_space(6.0_f32);
                            }
                        });
                    let r = frame.response.rect;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(r.left() + 7.0_f32, r.top() + 1.0_f32),
                            egui::pos2(r.right() - 7.0_f32, r.top() + 3.5_f32),
                        ),
                        1.5_f32,
                        ink,
                    );
                };
                if wide {
                    ui.columns(3, |cols| {
                        for (i, column) in cols.iter_mut().enumerate() {
                            lane(column, i);
                        }
                    });
                } else {
                    for i in 0..3 {
                        lane(ui, i);
                        ui.add_space(8.0_f32);
                    }
                }
                if let Some(open) =
                    outside::current(ui, members, sigils, items(report, "outside_steps"))
                {
                    action = Some(open);
                }
                ui.add_space(10.0_f32);
                for closure in items(report,"dissolutions").iter().rev() {
                    let body=&closure["body"];
                    card(ui).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let edition = s(body,"brief").rsplit_once('@').map_or("?", |(_, n)| n);
                        eyebrow(ui, &format!("Activity record  /  Closure at brief {edition}"));
                        ui.horizontal_wrapped(|ui|{
                            ui.strong(format!("Activity ended by {}",s(body,"operator")));
                            if ui.small_button("Closure record ↗").clicked() { action=Some(Action::Inspect(handle(closure))); }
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
                                .small(),
                            )
                            .wrap(),
                        );
                        ui.push_id(handle(closure), |ui| {
                            if let Some(a) = outside::at_end(ui, members, sigils, body, items(report, "outside_steps")) {
                                action = Some(a);
                            }
                            ui.collapsing("Participation at closure", |ui| {
                                for member in items(body,"members") {
                                    let name=person(members,s(member,"actor"));
                                    if let Some(commitment)=member["commitment"]["record"]["commitment"].as_str() {
                                        ui.add(egui::Label::new(format!("{name} · {commitment}")).wrap());
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{name} · No current commitment"
                                                ))
                                                .small(),
                                            )
                                            .wrap(),
                                        );
                                    }
                                }
                            });
                        });
                    });
                }
                for departure in items(report, "departures").iter().rev() {
                    let body = &departure["body"];
                    let who = s(body, "actor");
                    let who_name = person(members, who);
                    card(ui).show(ui, |ui| {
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
                            if !ended && members
                                .iter()
                                .any(|m| m["actor"] == who && m["departure"] == handle(departure))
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
                                    RichText::new(format!("Prior commitment · {prior}")).small(),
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
                }
                if !items(report, "offers").is_empty() {
                    ui.add_space(8.0_f32);
                    section(ui, "Handoff offers", "");
                    for offer in items(report, "offers") {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "{} → {}",
                                person(members, s(offer, "from")),
                                person(members, s(offer, "to"))
                            ));
                            theme::badge(ui, &title(s(offer, "state")), PURPLE);
                            if offer["basis_current"] == false {
                                ui.weak("Scope changed");
                            }
                            if ui.small_button("Offer ↗").clicked() {
                                action = Some(Action::Inspect(s(offer, "reference").into()));
                            }
                        });
                    }
                }
                let effects = items(report, "unsettled_effects");
                if !effects.is_empty() {
                    ui.add_space(8.0_f32);
                    section(
                        ui,
                        "Effects awaiting resolution",
                        &effects.len().to_string(),
                    );
                    for effect in effects {
                        ui.horizontal_wrapped(|ui| {
                            let actor = s(effect, "actor");
                            let actor_name = person(members, actor);
                            let p = theme::palette(ui);
                            let (sig_rect, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(18.0_f32),
                                egui::Sense::hover(),
                            );
                            paint_member_sigil(ui, sig_rect, actor, actor_name, sigils);
                            ui.label(
                                RichText::new(actor_name)
                                    .strong()
                                    .color(p.ink(persona_color(actor))),
                            )
                            .on_hover_text(actor);
                            ui.label(s(effect, "tool"));
                            ui.small(s(effect, "state"));
                            if let Some(reference) = effect["result"]
                                .as_str()
                                .or_else(|| effect["request"].as_str())
                                .or_else(|| effect["reference"].as_str())
                            {
                                if ui
                                    .small_button("Record ↗")
                                    .on_hover_text(reference)
                                    .clicked()
                                {
                                    action = Some(Action::Inspect(reference.into()));
                                }
                            } else if !s(effect, "invocation").is_empty() {
                                ui.small(s(effect, "invocation"));
                            }
                        });
                    }
                }
                for (field, heading) in [("unsettled_inference","Outstanding provider calls"),("open_jobs","Open jobs")] {
                    let rows=items(report,field);
                    if rows.is_empty() {continue;}
                    section(ui,heading,&rows.len().to_string());
                    for row in rows {
                        ui.horizontal_wrapped(|ui|{
                            let who=row["actor"].as_str().or(row["owner"].as_str()).unwrap_or("");
                            ui.label(person(members,who));
                            ui.small(s(row,"state"));
                            if let Some(reference)=row["reference"].as_str().or(row["receipt"].as_str()) {
                                if ui.small_button("Record ↗").clicked() {action=Some(Action::Inspect(reference.into()));}
                            } else { ui.small(s(row,"invocation")); }
                        });
                    }
                }
                if compact {
                    ui.horizontal_wrapped(|ui| {
                        if let Some(change) = change_activity(ui) { action = Some(change); }
                        refresh = ui.small_button("Refresh").clicked();
                    });
                }
                ui.add_space(14.0_f32);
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
    let ink = theme::palette(ui).ink(color);
    let rich = RichText::new(text).size(12.0_f32).color(ink);
    let frame = egui::Frame::new()
        .fill(ink.gamma_multiply(0.10_f32))
        .stroke(Stroke::new(0.75_f32, ink.gamma_multiply(0.28_f32)))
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
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) -> Option<Action> {
    let reference = handle(record);
    let body = &record["body"];
    let ownership = &report["ownership"][&reference];
    let owner = s(body, "owner");
    let palette = theme::palette(ui);
    let (status, status_color) = match s(ownership, "state") {
        "unowned" => ("Unowned", theme::ACCENT),
        "follow_through_gap" => ("Owner unavailable", theme::ACCENT),
        "waiting_owner" => ("Waiting", TEAL),
        "ready_owner" => ("Ready", theme::GREEN),
        "claimed_complete" => ("Claimed complete", PURPLE),
        _ => ("Status unavailable", palette.muted),
    };
    let status_ink = palette.ink(status_color);
    let artifacts = items(body, "artifacts");
    let dependencies = items(body, "dependencies");
    let remaining = items(body, "remaining");
    let mut action = None;
    let rendered = egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(
            1.0_f32,
            palette.border.lerp_to_gamma(status_ink, 0.32_f32),
        ))
        .corner_radius(7)
        .inner_margin(egui::Margin {
            left: 14,
            right: 11,
            top: 10,
            bottom: 10,
        })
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
                ui.add(
                    egui::Label::new(
                        RichText::new(excerpt(headline, 110))
                            .size(14.5_f32)
                            .strong()
                            .color(palette.text),
                    )
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    theme::badge(ui, status, status_color);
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
                    }
                });
                if !artifacts.is_empty() || !dependencies.is_empty() {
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
                            meta_chip(
                                ui,
                                &counted(
                                    dependencies.len() as u64,
                                    "dependency",
                                    "dependencies",
                                ),
                                Color32::from_rgb(208, 166, 98),
                                (!tip.is_empty()).then_some(tip.as_str()),
                            );
                        }
                    });
                }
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
                                ui.set_min_width(180.0_f32);
                                let p = theme::palette(ui);
                                ui.small("Choose a participant:");
                                ui.separator();
                                for member in &candidates {
                                    let actor = s(member, "actor");
                                    let name = person(members, actor);
                                    let suffix = if member["state"] == "invited" {
                                        " · invited"
                                    } else {
                                        ""
                                    };
                                    let clicked = ui
                                        .horizontal(|ui| {
                                            let (mark, _) = ui.allocate_exact_size(
                                                egui::vec2(20.0_f32, 20.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            paint_member_sigil(ui, mark, actor, name, sigils);
                                            ui.button(
                                                RichText::new(format!("{name}{suffix}"))
                                                    .color(p.ink(persona_color(actor))),
                                            )
                                            .on_hover_text(actor)
                                            .clicked()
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
                                ui.separator();
                                if ui.button("Invite someone else…").clicked() {
                                    action = Some(Action::Invite(String::new()));
                                    ui.close();
                                }
                            });
                        } else if ui.small_button("Invite a volunteer…").clicked() {
                            action = Some(Action::Invite(String::new()));
                        }
                    }
                });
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
                        if !dependencies.is_empty() {
                            ui.add_space(4.0_f32);
                            eyebrow(ui, "Dependencies");
                            for dep in dependencies.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("• {dep}")).wrap());
                            }
                        }
                    });
                });
            });
        });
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
