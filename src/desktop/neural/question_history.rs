use super::*;
mod model;
use std::{
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
};

pub(super) enum Action {
    Record(String),
    Paths { decision: String, owner: String, utc: String },
    Generation { owner: String, decision: String, origin: Return },
}

/// A place to return to, not a cached report. Re-read the question on return.
pub(super) struct Return {
    reference: String,
    title: String,
    filter: Filter,
    page: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Filter {
    #[default]
    All,
    FullQuestion,
    Practice,
    Switch,
}

#[derive(Default)]
pub(super) struct History {
    selection: Option<(String, String)>,
    pending: Option<Receiver<Result<Value, String>>>,
    result: Option<Result<Value, String>>,
    page: usize,
    filter: Filter,
}

impl History {
    pub(super) fn open(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        reference: String,
        title: String,
    ) {
        let (sender, receiver) = mpsc::channel();
        if self.selection.as_ref().is_none_or(|(r, _)| r != &reference) {
            self.filter = Filter::All;
        }
        self.selection = Some((reference.clone(), title));
        self.pending = Some(receiver);
        self.result = None;
        self.page = 0;
        let root = root.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = data::open(&root)
                .and_then(|db| ai_personas::neural::question_history::inspect(&db, &reference));
            let _ = sender.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    pub(super) fn reopen(&mut self, ctx: &egui::Context, root: &Path, origin: Return) {
        self.open(ctx, root, origin.reference, origin.title);
        self.filter = origin.filter;
        self.page = origin.page;
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        status: &Value,
    ) -> Option<Action> {
        let (reference, title) = self.selection.as_ref()?;
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.result = Some(result);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.result = Some(Err("The history reader stopped.".into()));
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut visible = true;
        let mut inspect = None;
        let mut action = None;
        let mut refresh = false;
        let bounds = (ctx.content_rect().size() - egui::vec2(46.0_f32, 92.0_f32))
            .max(egui::vec2(1.0_f32, 1.0_f32));
        // In a short or highly zoomed window the labels and navigation must
        // scroll too. Use a single scroll surface in that layout.
        let compact = bounds.x < 360.0_f32 || bounds.y < 400.0_f32;
        egui::Window::new("Question history")
            .id(egui::Id::new("question-history"))
            .open(&mut visible)
            .min_size(egui::vec2(1.0_f32, 1.0_f32))
            .max_size(bounds)
            .default_size(egui::vec2(680.0_f32, 510.0_f32).min(bounds))
            .vscroll(compact)
            .resizable(true)
            .show(ctx, |ui| {
                ui.add(egui::Label::new(RichText::new(title).strong().size(17.0_f32)).wrap());
                ui.add_space(5.0_f32);
                match &self.result {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Reading accepted decisions…");
                        });
                    }
                    Some(Err(error)) => {
                        ui.colored_label(theme::palette(ui).ink(theme::ACCENT), error);
                        refresh = ui.small_button("Try again").clicked();
                    }
                    Some(Ok(report)) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(persona_label(status, s(report, "owner")));
                            theme::badge(
                                ui,
                                &format!("Record or cue · {}", report["decisions_supplied"]),
                                PURPLE,
                            );
                            theme::badge(
                                ui,
                                &format!("Full question · {}", report["decisions_with_full_question"]),
                                PURPLE,
                            );
                            theme::badge(
                                ui,
                                &format!("Explicit uses · {}", report["decisions_applied"]),
                                TEAL,
                            );
                            refresh = ui.small_button("Refresh").clicked();
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (filter, label) in [(Filter::All, "All decisions"), (Filter::FullQuestion, "Full question inputs"), (Filter::Practice, "Practice trail"), (Filter::Switch, "Switch choices")] {
                                if ui.selectable_value(&mut self.filter, filter, label).changed() { self.page = 0; }
                            }
                        });
                        let rows: Vec<_> = report["decisions"].as_array().into_iter().flatten().filter(|r| match self.filter {
                            Filter::All => true,
                            Filter::FullQuestion => r["full_question_supplied"] == true,
                            Filter::Practice => r["application"].is_string() || ["application_reads", "revisions_written"].iter()
                                .any(|key| r[*key].as_array().is_some_and(|v| !v.is_empty())),
                            Filter::Switch => matches!(r["next_model_choice"].as_str(), Some("activate" | "rollback")),
                        }).collect();
                        match self.filter {
                            Filter::FullQuestion if rows.is_empty() => { ui.label("No accepted input contained the full question record."); }
                            Filter::FullQuestion => { ui.weak("These inputs contained the question itself. Receiving it is not an explicit use."); }
                            Filter::Practice if rows.is_empty() => { ui.label("No practice entry on this timeline."); }
                            Filter::Practice => { ui.weak("Newest first · What was tried, what came back, and what the owner concluded."); }
                            Filter::Switch if rows.is_empty() => { ui.label("No decision on this timeline chose activation or rollback."); }
                            Filter::All if rows.is_empty() => { ui.label("No related accepted decisions found."); }
                            Filter::Switch => { ui.weak("Input shows what the persona received. A verified switch starts a new epoch."); }
                            Filter::All => {}
                        }
                        if rows.is_empty() { return; }
                        const PAGE: usize = 8;
                        self.page = self.page.min((rows.len() - 1) / PAGE);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(self.page > 0, egui::Button::new("← Newer"))
                                .clicked()
                            {
                                self.page -= 1;
                            }
                            let start = self.page * PAGE;
                            ui.small(format!(
                                "{}–{} of {}",
                                number((start + 1) as u64),
                                number((start + PAGE).min(rows.len()) as u64),
                                counted(rows.len() as u64, "decision", "decisions")
                            ));
                            if ui
                                .add_enabled(
                                    start + PAGE < rows.len(),
                                    egui::Button::new("Older →"),
                                )
                                .clicked()
                            {
                                self.page += 1;
                            }
                        });
                        ui.separator();
                        let mut cards = |ui: &mut Ui| {
                                for row in rows.iter().skip(self.page * PAGE).take(PAGE) {
                                    let work = status["work"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .find(|w| w["body"]["id"] == row["work"]);
                                    let activity = work
                                        .map(|w| activity_title(&w["body"]))
                                        .unwrap_or(s(row, "work"));
                                    ui.push_id(s(row, "decision"), |ui| card(ui).show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        if self.filter == Filter::Switch {
                                            model::switch_heading(ui, row);
                                            ui.small(excerpt(activity, 92)).on_hover_text(activity);
                                        } else if self.filter == Filter::Practice {
                                            let phase = if row["findings_recorded"].as_array().is_some_and(|v| !v.is_empty()) { "Judged the outcome" }
                                                else if row["application_detail"]["action"].is_object() { "Tried a practice" }
                                                else if row["application"].is_string() { "Applied the question" }
                                                else if row["application_reads"].as_array().is_some_and(|v| !v.is_empty()) { "Received an earlier application" }
                                                else if row["revisions_written"].as_array().is_some_and(|v| v.iter().any(|r| r.as_str().is_some_and(|s| s.ends_with("@1")))) { "Opened the question" }
                                                else { "Revised the question" };
                                            ui.strong(phase);
                                            ui.small(excerpt(activity, 92)).on_hover_text(activity);
                                        } else {
                                            ui.add(egui::Label::new(RichText::new(excerpt(activity, 92)).strong()).wrap()).on_hover_text(activity);
                                        }
                                        if let Some(utc) = row["accepted_utc"].as_str() { ui.small(utc); }
                                        ui.horizontal_wrapped(|ui| {
                                            for item in
                                                row["supplied"].as_array().into_iter().flatten()
                                            {
                                                let label = match item["source"].as_str() {
                                                    Some("reminder") => "Reminder supplied",
                                                    Some("revisit_cue") => "Revisit cue supplied",
                                                    Some("interpreted_prediction") => "Own prediction supplied",
                                                    Some("search_result") => "Found in search",
                                                    Some("practice_receipt") => "Full practice plan supplied",
                                                    Some("selected_record") => {
                                                        "Selected full record"
                                                    }
                                                    Some("activity_feedback") => {
                                                        "Activity feedback pointer"
                                                    }
                                                    Some("tool_record") => "Question in tool result",
                                                    _ => "Question reference",
                                                };
                                                let reference = s(item, "reference");
                                                let label = reference.rsplit_once('@').map_or_else(|| label.to_owned(),
                                                    |(_, rev)| format!("{label} · rev {rev}"));
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(reference)
                                                    .clicked()
                                                {
                                                    inspect = Some(reference.into());
                                                }
                                            }
                                            for revision in row["revisions_written"]
                                                .as_array()
                                                .into_iter()
                                                .flatten()
                                                .filter_map(Value::as_str)
                                            {
                                                let label = if revision.ends_with("@1") {
                                                    "Opened question"
                                                } else {
                                                    "Revised question"
                                                };
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(revision)
                                                    .clicked()
                                                {
                                                    inspect = Some(revision.into());
                                                }
                                            }
                                            if let Some(application) = row["application"].as_str() {
                                                if ui
                                                    .small_button("Application record ↗")
                                                    .clicked()
                                                {
                                                    inspect = Some(application.into());
                                                }
                                            }
                                        });
                                        let detail = &row["application_detail"];
                                        if let Some(watch) = detail["watch_for"].as_str() {
                                            let tried = &detail["action"];
                                            let role = match tried["kind"].as_str() {
                                                Some("operation") => format!("Named action · {} ({})", s(tried, "tool"), s(tried, "id")),
                                                Some("reply") => "Tried in the reply".into(),
                                                _ => "Examined in this choice".into(),
                                            };
                                            ui.strong(role);
                                            ui.add(egui::Label::new(format!("Watching for · {watch}")).wrap());
                                        }
                                        for read in row["application_reads"].as_array().into_iter().flatten() {
                                            ui.strong("Received an earlier application record");
                                            ui.horizontal_wrapped(|ui| {
                                                if ui.small_button("Open application ↗").clicked() { inspect = Some(s(read, "reference").into()); }
                                                for ret in read["returns_supplied"].as_array().into_iter().flatten() {
                                                    let addr = s(ret, "experience");
                                                    let number = addr.strip_prefix("experience:event-").and_then(|r| r.strip_suffix("@1")).unwrap_or(addr);
                                                    let label = match ret["relation"].as_str() {
                                                        Some("operation_result") => "Operation receipt", Some("direct_reply") => "Reply", _ => "Return",
                                                    };
                                                    if ui.small_button(format!("{label} #{number} also supplied ↗")).clicked() { inspect = Some(addr.into()); }
                                                }
                                            });
                                            if row["findings_recorded"].as_array().is_none_or(Vec::is_empty) {
                                                ui.weak("Receiving the records is not a finding or a character change.");
                                            }
                                        }
                                        for finding in row["findings_recorded"].as_array().into_iter().flatten() {
                                            ui.strong(format!("Finding on this application · {}", s(finding, "finding")));
                                            ui.add(egui::Label::new(s(finding, "interpretation")).wrap());
                                        }
                                        let origin = || Return {
                                            reference: reference.clone(), title: title.clone(), filter: self.filter, page: self.page,
                                        };
                                        model::at_choice(ui, row, s(report, "owner"), origin, &mut action);
                                        let why = if self.filter == Filter::Switch { "next_model_reason" } else { "reason" };
                                        if let Some(reason) = row[why].as_str() {
                                            ui.add(egui::Label::new(reason).wrap());
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.small_button("Supplied input ↗").clicked() {
                                                inspect = Some(s(row, "input").into());
                                            }
                                            if ui.small_button("Accepted decision ↗").clicked() {
                                                inspect = Some(s(row, "decision").into());
                                            }
                                        });
                                    }));
                                    ui.add_space(6.0_f32);
                                }
                        };
                        if compact { cards(ui); } else {
                            egui::ScrollArea::vertical()
                                .id_salt(("question-history-rows", reference, self.filter, self.page))
                                .show(ui, cards);
                        }
                    }
                }
            });
        if refresh {
            self.open(ctx, root, reference.clone(), title.clone());
        }
        if !visible || inspect.is_some() || matches!(action, Some(Action::Generation { .. })) {
            self.selection = None;
            self.pending = None;
            self.result = None;
        }
        action.or_else(|| inspect.map(Action::Record))
    }
}
