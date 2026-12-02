use super::*;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};

mod feedback;

#[derive(Clone)]
enum Basis {
    Matched(Option<String>),
    Preview { owner: String, work: String, input: String, accepted: String },
}

#[derive(Default)]
pub(super) struct Encounter {
    selection: Option<(String, Basis)>,
    pending: Option<Receiver<Result<Value, String>>>,
    result: Option<Result<Value, String>>,
    tab: usize,
}

impl Encounter {
    pub(super) fn preview(&mut self, ctx: &egui::Context, root: &Path, choice: &Value) {
        self.load(ctx, root, format!("experience:{}@1", s(choice, "invocation")), Basis::Preview {
            owner: s(choice, "actor").to_owned(), work: s(choice, "work").to_owned(), input: s(choice, "request").to_owned(),
            accepted: s(choice, "accepted_utc").to_owned(),
        });
    }

    fn load(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        decision: String,
        basis: Basis,
    ) {
        self.tab = 1;
        self.selection = Some((decision.clone(), basis.clone()));
        self.result = None;
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        let root = root.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match basis {
                Basis::Matched(matched) => data::comparison_encounter(&root, &decision, matched.as_deref()),
                Basis::Preview { owner, work, input, .. } => data::open(&root).and_then(|db| {
                    let preview = ai_personas::neural::replay_input(&db, &owner, ai_personas::neural::tools::ReplayInput {
                        decision, references: Vec::new(), reappraisal: None, own_baseline: false,
                    })?;
                    if preview["origin"]["original_input"] != input || preview["origin"]["work"] != work {
                        return Err(ai_personas::neural::failure("The input differs from the selected journal entry."));
                    }
                    Ok(preview)
                }),
            };
            let _ = sender.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, root: &Path, status: &Value) -> Option<String> {
        let (decision, basis) = self.selection.as_ref()?;
        if let Some(reader) = &self.pending {
            match reader.try_recv() {
                Ok(value) => {
                    self.result = Some(value);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.result = Some(Err("The encounter reader stopped.".into()));
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut open = true;
        let mut inspect = None;
        let mut refresh = false;
        let preview = matches!(basis, Basis::Preview { .. });
        let viewport = ctx.content_rect().shrink(6.);
        let room = (viewport.size() - theme::titled_window_chrome(ctx)).max(egui::vec2(1., 1.));
        egui::Window::new(if preview { "Comparison preview" } else { "Encounter record" }).open(&mut open)
            .default_size(egui::vec2(650., 450.).min(room)).min_size(egui::vec2(160., 64.).min(room))
            .max_size(room).constrain_to(viewport).collapsible(false)
            .show(ctx, |ui| {
                let Some(result) = &self.result else { ui.spinner(); return; };
                let report = match result {
                    Ok(report) => report,
                    Err(error) => { ui.strong("Encounter unavailable"); ui.label(error); refresh = ui.button("Try again").clicked(); return; }
                };
                if let Basis::Preview { owner, accepted, .. } = basis {
                    egui::ScrollArea::vertical().id_salt(("preview", decision)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        eyebrow(ui, "Decision journal  /  Comparison preview");
                        ui.horizontal_wrapped(|ui| {
                            let who = persona_label(status, owner);
                            avatar(ui, who, persona_color(owner), 24.);
                            ui.heading(format!("{who}’s encounter"));
                            ui.small(accepted);
                        });
                        ui.label("Default input for a new comparison of this decision. No model is called and no command is run.");
                        let count = report["available_resources"].as_array().map_or(0, Vec::len);
                        let carried = report["resources"].as_array().map_or(0, Vec::len);
                        ui.weak(format!("Recorded appraisal · {carried} resource views carried from the pause · {count} views in the selection index"));
                        ui.separator();
                        feedback::show(ui, status, &report["situation"]);
                        egui::CollapsingHeader::new("Brief, exchanges and other inputs").id_salt(decision)
                            .default_open(report["situation"].get("edition_feedback").is_none())
                            .show(ui, |ui| before_choice(ui, report, None, &mut inspect));
                        ui.collapsing("Input provenance", |ui| {
                            ui.small(format!("Replay projection {} · {decision}", report["replay_projection"]));
                            if count > 0 { ui.strong("Recorded views available for explicit selection"); }
                            for r in report["available_resources"].as_array().into_iter().flatten() {
                                let range = r.get("range").map(|v| format!(" · bytes {v}")).unwrap_or_default();
                                let origin = if r["via"] == "peer_report_to_user" {
                                    format!("{}’s report to the user", s(r, "from"))
                                } else { s(r, "via").to_owned() };
                                ui.add(egui::Label::new(format!("{origin} · {}{range}", s(r, "reference"))).wrap());
                            }
                            record_link(ui, "Inspect original input outside preview ↗", report["origin"]["original_input"].as_str(), &mut inspect);
                        });
                    });
                    return;
                }
                let Basis::Matched(matched) = basis else { return; };
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, 0, "Before the choice");
                    ui.selectable_value(&mut self.tab, 1, "Actual response");
                    let count = report["feedback"].as_array().map_or(0, Vec::len);
                    ui.selectable_value(&mut self.tab, 2, format!("Linked feedback · {count}"));
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("encounter",decision,self.tab)).show(ui, |ui| {
                    match self.tab {
                        0 if matched.is_some() => {
                            ui.weak("Shared input retained for this sampled comparison, not a new preview.");
                            feedback::show(ui, status, &report["situation"]);
                            before_choice(ui, report, matched.as_deref(), &mut inspect);
                        }
                        0 => { ui.weak("This comparison has no retained shared-input object."); }
                        1 => actual_response(ui, report, decision, &mut inspect),
                        _ => {
                            let responses = report["feedback"].as_array().map(Vec::as_slice).unwrap_or_default();
                            if responses.is_empty() { ui.weak("No direct response or delivery review is linked to this decision."); }
                            for event in responses { exchange(ui, event, &mut inspect); }
                            refresh = ui.small_button("Refresh linked feedback").clicked();
                        }
                    }
                });
            });
        if !open {
            self.selection = None;
            self.pending = None;
            self.result = None;
        } else if refresh {
            let tab = self.tab;
            self.load(ctx, root, decision.clone(), basis.clone());
            self.tab = tab;
        }
        inspect
    }
}

fn record_link(ui: &mut Ui, label: &str, reference: Option<&str>, inspect: &mut Option<String>) {
    if let Some(reference) = reference {
        if ui.small_button(label).clicked() {
            *inspect = Some(reference.to_owned());
        }
    }
}

fn attributed_text(ui: &mut Ui, heading: String, text: Option<&str>, time: Option<i64>) {
    if let Some(text) = text {
        ui.add_space(5.);
        ui.horizontal_wrapped(|ui| {
            ui.strong(heading);
            if let Some(time) = time {
                ui.weak(time_label(time));
            }
        });
        ui.label(text);
    }
}

fn before_choice(ui: &mut Ui, report: &Value, matched: Option<&str>, inspect: &mut Option<String>) {
    let scenario = &report["situation"];
    let images = report.get("images").or_else(|| report.get("ordered_image_blobs"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for (index, image) in images.iter().enumerate() {
        if let Some(digest) = image[0].as_str() {
            let label = if images.len() == 1 {
                "Open shared image ↗".to_owned()
            } else {
                format!("Open shared image {} ↗", index + 1)
            };
            if ui.button(label).clicked() {
                *inspect = Some(format!("object:{digest}"));
            }
        }
    }
    attributed_text(
        ui,
        "Opening brief".into(),
        scenario["original_need"].as_str(),
        None,
    );
    for amendment in scenario["amendments"].as_array().into_iter().flatten() {
        attributed_text(
            ui,
            format!("Brief amendment · {}", s(amendment, "author")),
            amendment["text"].as_str(),
            amendment["time"].as_i64(),
        );
    }
    let prior = &scenario["prior_continuation"];
    attributed_text(ui, format!("Before this decision · {}", title(s(prior, "kind"))),
        prior["reason"].as_str().or(prior["purpose"].as_str()), None);
    let resume = &scenario["permission_to_decide_again"];
    if let Some(reason) = resume["record"]["reason"].as_str() {
        attributed_text(ui, format!("Permission to decide again · {} → {}", s(resume,"from"), s(resume,"to")),
            Some(reason), resume["time"].as_i64());
        record_link(ui, "Open resume request ↗", resume["experience"].as_str(), inspect);
    }
    let details = |ui: &mut Ui, label: &str, value: &Value| {
        ui.collapsing(label, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("encounter-detail", label))
                .show(ui, |ui| {
                    ui.monospace(serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()));
                });
        });
    };
    for (name, label) in [("participants_at_decision", "Participants and recorded commitments"),
        ("open_human_requests", "Owner’s open outside steps"), ("outside_step_status", "Outside-step register observations"),
        ("followed_peer_choices", "Observed peer choices"), ("previous_comparison", "Earlier comparison as remembered then")] {
        if let Some(value) = scenario.get(name) {
            details(ui, label, value);
        }
    }
    if let Some(view) = scenario.get("personal_questions_then") {
        ui.collapsing("Owner’s questions at this choice", |ui| {
            if let Some(n) = view["open_count"].as_u64() { ui.label(format!("{n} open at the time of the decision")); }
            for cue in view.get("recent_personal_reminder").filter(|v| v.is_object()).into_iter()
                .chain(view["personal_reminders"].as_array().into_iter().flatten())
                .chain(view["revisit_cues"].as_array().into_iter().flatten()) {
                ui.push_id(cue["reference"].as_str(), |ui| {
                    if let Some(text) = cue["question"].as_str() { ui.strong(text); }
                    if let Some(condition) = cue["condition"].as_str().or(cue["revisit"]["condition"].as_str()) { ui.label(condition); }
                    details(ui, "Cue as supplied", cue);
                });
            }
            if view["later_feedback"].as_array().is_some_and(|v| !v.is_empty()) { details(ui, "Feedback addresses shown then", &view["later_feedback"]); }
            ui.weak("A reminder is not a full read, an instruction, or evidence that the person used it.");
        });
    }
    if let Some(pause) = scenario.get("before_action") {
        ui.strong(if pause["alternatives"].as_array().is_some_and(Vec::is_empty) {
            "Appraisal before naming any options"
        } else { "Options the participant had already considered" });
        for (i, option) in pause["alternatives"].as_array().into_iter().flatten().enumerate() {
            if let Some(text) = option.as_str() { ui.label(format!("{}. {text}", i + 1)); }
        }
        ui.weak("Not a ranking or a required choice. Conditional inclinations, if any, are calculated separately for each numerical arm.");
        details(ui, "Appraisals and evidence from the pause", pause);
    }
    if prior["kind"] == "wait" { details(ui, "Recorded wait conditions", prior); }
    let previous = &scenario["previous_message_to_user"];
    attributed_text(
        ui,
        format!("Previously sent to the user · {}", s(previous, "author")),
        previous["record"]["text"].as_str(),
        previous["created"].as_i64(),
    );
    for e in scenario["incoming_exchanges"]
        .as_array()
        .into_iter()
        .flatten()
    {
        ui.push_id(e["experience"].as_str().unwrap_or_default(), |ui| {
            let text = exchange_text(&e["record"]).or(e["text"].as_str());
            let source = match e["via"].as_str() {
                Some("earlier_operator_turn") => "Earlier addressed message".to_owned(),
                Some("supplied_resource") => format!("Previously supplied {}", title(s(e, "kind"))),
                _ => title(s(e, "kind")),
            };
            attributed_text(
                ui,
                format!("{source} · {}", s(e, "from")),
                text,
                e["time"].as_i64(),
            );
            record_link(ui, "Open exchange ↗", e["experience"].as_str(), inspect);
        });
    }
    for result in scenario["local_command_results"].as_array().into_iter().flatten().filter(|r| !r["receiving"].is_object()) {
        ui.push_id(&result["experience"].as_str(), |ui| {
            ui.collapsing(format!("Observed command · {} · exit {}", s(result,"argv0"), result["exit_code"]), |ui| {
                feedback::streams(ui, result);
                record_link(ui, "Original command result ↗", result["experience"].as_str(), inspect);
            });
        });
    }
    let note = &scenario["prior_working_note"];
    attributed_text(
        ui,
        format!("Working note · {}", s(note, "author")),
        note["text"].as_str(),
        note["time"].as_i64(),
    );
    attributed_text(
        ui,
        "Purpose at this decision".into(),
        scenario["purpose_at_decision"].as_str(),
        None,
    );
    record_link(ui, "Full shared input ↗", matched, inspect);
}

fn actual_response(ui: &mut Ui, report: &Value, decision: &str, inspect: &mut Option<String>) {
    section(ui, "Accepted decision", s(report, "actor"));
    if let Some(reason) = report["work"]["reason"].as_str() {
        ui.label(reason);
    }
    let outgoing = report["outgoing"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if outgoing.is_empty() {
        ui.weak("No outgoing communication or delivery on this decision.");
    }
    for event in outgoing {
        exchange(ui, event, inspect);
    }
    ui.horizontal_wrapped(|ui| {
        record_link(ui, "Full decision ↗", Some(decision), inspect);
        record_link(
            ui,
            "Original provider receipt ↗",
            report["receipt"].as_str(),
            inspect,
        );
    });
}

fn exchange_text(body: &Value) -> Option<&str> {
    [
        "text",
        "contribution",
        "description",
        "commitment",
        "reason",
        "title",
        "need",
    ]
    .into_iter()
    .find_map(|key| body[key].as_str())
    .or(body["decision"]["reason"].as_str())
}

fn choose_case<'a>(ui: &mut Ui, cases: &'a [Value]) -> Option<(usize, &'a Value)> {
    let mut index = 0;
    if cases.len() > 1 {
        let id = ui.make_persistent_id("comparison-case");
        index = ui
            .data(|state| state.get_temp::<usize>(id))
            .unwrap_or(0)
            .min(cases.len() - 1);
        ui.horizontal_wrapped(|ui| {
            for (i, case) in cases.iter().enumerate() {
                let label = match case["image_count"].as_u64().unwrap_or(0) {
                    0 => format!("Case {}", i + 1),
                    1 => format!("Case {} · image", i + 1),
                    n => format!("Case {} · {n} images", i + 1),
                };
                ui.selectable_value(&mut index, i, label);
            }
        });
        ui.data_mut(|state| state.insert_temp(id, index));
    }
    cases.get(index).map(|case| (index, case))
}

fn exchange(ui: &mut Ui, event: &Value, inspect: &mut Option<String>) {
    ui.add_space(6.);
    ui.strong(format!(
        "{} → {} · {}",
        s(event, "actor"),
        s(event, "target"),
        title(s(event, "kind"))
    ));
    let body = &event["body"];
    if let Some(text) = exchange_text(body) {
        ui.label(text);
    }
    if let Some(reference) = event["reference"].as_str() {
        if ui.small_button("Open record ↗").clicked() {
            *inspect = Some(reference.to_owned());
        }
    }
}

impl App {
    pub(super) fn comparisons(&mut self, ui: &mut Ui) {
        let records: Vec<_> = self
            .snapshot
            .assessments
            .iter()
            .filter(|r| r["owner"] == self.persona)
            .cloned()
            .collect();
        section(
            ui,
            "Behavioral comparisons",
            &format!("{} recorded", records.len()),
        );
        if records.is_empty() {
            ui.weak("This persona has no recorded comparison.");
            return;
        }
        let current = records
            .iter()
            .filter(|r| matches!(r["kind"].as_str(), Some("current_character" | "contextual_response")))
            .count();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.comparison_filter, 0, "All");
            ui.selectable_value(
                &mut self.comparison_filter,
                1,
                format!("Current character · {current}"),
            );
            ui.selectable_value(
                &mut self.comparison_filter,
                2,
                format!("Proposals · {}", records.len() - current),
            );
        });
        let mut index = 0;
        egui::ScrollArea::vertical()
            .id_salt(("comparisons", &self.persona))
            .show(ui, |ui| {
                for record in records {
                    let contextual = record["kind"] == "contextual_response";
                    let current = contextual || record["kind"] == "current_character";
                    if (self.comparison_filter == 1 && !current)
                        || (self.comparison_filter == 2 && current)
                    {
                        continue;
                    }
                    let name = if contextual {
                        "Contextual response and the same character’s baseline"
                    } else if current {
                        "Current character and reasoning without numerical inclinations"
                    } else {
                        self.snapshot
                            .candidates
                            .iter()
                            .find(|c| c["reference"] == record["candidate"])
                            .and_then(|c| c["body"]["intent"].as_str())
                            .unwrap_or("Character proposal")
                    };
                    let heading = excerpt(name, 94);
                    ui.push_id(s(&record, "reference"), |ui| {
                        egui::CollapsingHeader::new(heading)
                            .default_open(index == 0)
                            .show(ui, |ui| {
                                if let Some(reason) = record["interruption"].as_str() {
                                    ui.label(format!("Incomplete comparison · {reason}"));
                                }
                                let cases = record["cases"]
                                    .as_array()
                                    .map(Vec::as_slice)
                                    .unwrap_or_default();
                                if let Some((i, case)) = choose_case(ui, cases) {
                                    ui.push_id(i, |ui| {
                                        ui.add_space(6.);
                                        if let Some(decision) = case["origin"]["decision"].as_str()
                                        {
                                            ui.horizontal_wrapped(|ui| {
                                                let label = if case["origin"]["kind"] == "prior_encounter_reappraised" { "Prior encounter · retrospective appraisal" } else { "Prior encounter" };
                                                theme::badge(ui, label, theme::ACCENT);
                                                if ui
                                                    .small_button("View encounter & feedback")
                                                    .clicked()
                                                {
                                                    self.encounter.load(
                                                        ui.ctx(),
                                                        &self.root,
                                                        decision.to_owned(),
                                                        Basis::Matched(case["matched_input"].as_str().map(str::to_owned)),
                                                    );
                                                }
                                            });
                                        } else {
                                            ui.strong("Hypothetical situation");
                                            if let Some(text) = case["situation"].as_str() {
                                                ui.label(text);
                                            }
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            if let Some(n) =
                                                case["image_count"].as_u64().filter(|n| *n > 0)
                                            {
                                                ui.small(format!("{n} attached image(s) per arm"));
                                            }
                                            if let Some(r) = case["matched_input"].as_str() {
                                                if ui
                                                    .small_button("Inspect shared inputs ↗")
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), r.into());
                                                }
                                            }
                                        });
                                        let arms = case["arms"]
                                            .as_array()
                                            .map(Vec::as_slice)
                                            .unwrap_or(&[]);
                                        if let (Some(left), Some(right)) = (
                                            arms.first().and_then(|a| a["outputs"].as_object()),
                                            arms.get(1).and_then(|a| a["outputs"].as_object()),
                                        ) {
                                            let mut changes: Vec<(&str, f64, f64, f64)> = left
                                                .iter()
                                                .filter_map(|(axis, a)| {
                                                    let a = a.as_f64()?;
                                                    let b = right.get(axis)?.as_f64()?;
                                                    let d = b - a;
                                                    (d.abs() > 1e-9).then_some((axis.as_str(), a, b, d))
                                                })
                                                .collect();
                                            changes.sort_by(|x, y| y.3.abs().total_cmp(&x.3.abs()));
                                            let label = if contextual { "Contextual → own baseline" } else { "Active → candidate shifts" };
                                            if changes.is_empty() {
                                                ui.small(format!("{label} · equal common outputs"));
                                            } else {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.small(label);
                                                    for (axis, a, b, d) in changes.iter().take(6) {
                                                        theme::badge(
                                                            ui,
                                                            &format!("{} {:+.2}→{:+.2} ({:+.2})", title(axis), a, b, d),
                                                            if *d >= 0. { TEAL } else { theme::ACCENT },
                                                        );
                                                    }
                                                });
                                            }
                                            if contextual {
                                                ui.weak("Only the common numerical response is varied. Both see the recorded appraisal and any per-option inclinations.");
                                                let source = &case["origin"]["common_response_control"];
                                                ui.horizontal_wrapped(|ui| {
                                                    for (key, label) in [("contextual", "Original contextual evaluation ↗"), ("own_baseline", "Original baseline evaluation ↗")] {
                                                        if let Some(r) = source[key].as_str() {
                                                            if ui.small_button(label).clicked() { self.open_resource(ui.ctx(), r.into()); }
                                                        }
                                                    }
                                                });
                                            }
                                        }
                                        ui.add_space(5.);
                                        if !arms.is_empty()
                                            && ui.available_width() >= 310. * arms.len() as f32
                                        {
                                            ui.columns(arms.len(), |columns| {
                                                for (column, arm) in columns.iter_mut().zip(arms) {
                                                    column.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                                        self.comparison_arm(ui, arm);
                                                    });
                                                }
                                            });
                                        } else {
                                            for arm in arms {
                                                self.comparison_arm(ui, arm);
                                            }
                                        }
                                    });
                                }
                                if ui.small_button("Open complete assessment ↗").clicked() {
                                    self.open_resource(ui.ctx(), s(&record, "reference").into());
                                }
                            });
                    });
                    ui.separator();
                    index += 1;
                }
                if index == 0 {
                    ui.weak("No comparisons in this view.");
                }
            });
    }

    fn comparison_arm(&mut self, ui: &mut Ui, arm: &Value) {
        let p = theme::palette(ui);
        let (label, color) = match arm["arm"].as_str() {
            Some("active") => ("Active inclinations", theme::ACCENT),
            Some("candidate") => ("Proposed character", PURPLE),
            Some("no_character") => ("Numerical inclinations omitted", p.muted),
            Some("contextual") => ("Recorded contextual response", theme::ACCENT),
            Some("own_baseline") => ("Own baseline response", PURPLE),
            _ => ("Unrecognized condition", p.muted),
        };
        let frame = card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::badge(ui, label, color);
            if let Some(error) = arm["error"].as_str() {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            for (field, label) in [
                ("judgment", "Judgment"),
                ("proposed_action", "Proposed action"),
                ("communication", "Communication"),
                ("remaining_uncertainty", "Remaining uncertainty"),
            ] {
                if let Some(text) = arm["response"][field].as_str() {
                    ui.add_space(6.);
                    eyebrow(ui, label);
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                }
            }
            if let Some(options) = arm["option_inclinations"].as_array() {
                egui::CollapsingHeader::new("Conditional inclinations by option").id_salt(("options", s(arm, "arm"))).show(ui, |ui| {
                    for option in options {
                        ui.strong(format!("Option {}", option["option"]));
                        for (name, value) in option["inclinations"].as_object().into_iter().flatten() {
                            if let Some(n) = value.as_f64() { ui.label(format!("{} {n:+.3}", title(name))); }
                        }
                    }
                });
            }
            if let Some(r) = arm["receipt"].as_str() {
                if ui.small_button("Provider receipt ↗").clicked() {
                    self.open_resource(ui.ctx(), r.into());
                }
            }
        });
        let r = frame.response.rect.shrink(1.);
        ui.painter().line_segment(
            [r.left_top() + egui::vec2(1., 7.), r.left_bottom() + egui::vec2(1., -7.)],
            Stroke::new(2.5_f32, p.ink(color)),
        );
    }
}
