//! Linked task/persona views built only from retained runtime observations.
use super::*;
use std::collections::BTreeMap;

impl App {
    pub(super) fn overview(&mut self, ui: &mut Ui) {
        let works = models_at(&self.view.inspection, "works").to_vec();
        let people = self.persona_catalog();
        theme::header(
            ui,
            Icon::Workspaces,
            "Workspace overview",
            "TASKS × PERSONAS",
        );
        ui.horizontal_wrapped(|ui| {
            theme::badge(
                ui,
                &counted(works.len() as u64, "task", "tasks"),
                theme::BLUE,
            );
            theme::badge(
                ui,
                &counted(people.len() as u64, "persona", "personas"),
                theme::ACCENT,
            );
            theme::badge(
                ui,
                &format!(
                    "{} open",
                    works.iter().filter(|w| w["phase"] == "open").count()
                ),
                theme::GREEN,
            );
            for (phase, color) in [("paused", theme::ACCENT), ("ended", theme::palette(ui).muted)] {
                let count = works.iter().filter(|work| s(work, "phase") == phase).count();
                if count > 0 {
                    theme::badge(ui, &format!("{count} {phase}"), color);
                }
            }
        });
        ui.add_space(8.0);
        design::search_field(
            ui,
            &mut self.overview_filter,
            "Find a task or persona…",
            "overview-filter",
        );
        ui.weak("Select a task to follow its conversation and outputs. Select a persona to inspect their character.");
        let filter = self.overview_filter.to_lowercase();
        let mut selected = None;
        let mut profile = None;
        let task_width = (ui.available_width() * 0.30).clamp(230.0, 340.0);
        let person_width = ((ui.available_width() - task_width - 12.0 * people.len() as f32)
            / people.len().max(1) as f32)
            .clamp(70.0, 180.0);
        egui::ScrollArea::horizontal()
            .id_salt("society-matrix")
            .show(ui, |ui| {
                egui::Grid::new("society-matrix-grid")
                    .striped(true)
                    .spacing([12.0_f32, 10.0_f32])
                    .show(ui, |ui| {
                        ui.add_sized(
                            [task_width, 28.0_f32],
                            egui::Label::new(
                                design::semibold("Task / current phase", 14.0_f32)
                                    .color(theme::palette(ui).text),
                            ),
                        );
                        for (id, label) in &people {
                            if ui
                                .add_enabled(!self.busy, egui::Button::new(label).min_size(egui::vec2(person_width, 24.0)))
                                .on_hover_text(id)
                                .clicked()
                            {
                                profile = Some(id.clone());
                            }
                        }
                        ui.end_row();
                        for work in &works {
                            let participants = models_at(work, "participants");
                            if !filter.is_empty()
                                && !s(work, "need").to_lowercase().contains(&filter)
                                && !s(work, "id").to_lowercase().contains(&filter)
                                && !participants
                                    .iter()
                                    .any(|p| s(p, "label").to_lowercase().contains(&filter))
                            {
                                continue;
                            }
                            ui.vertical(|ui| {
                                ui.set_width(task_width);
                                if ui
                                    .add_enabled(
                                        !self.busy,
                                        egui::Button::new(document::excerpt(s(work, "need"), 130))
                                            .selected(
                                                self.view.selected.as_deref()
                                                    == Some(s(work, "id")),
                                            )
                                            .min_size(egui::vec2(task_width, 48.0))
                                            .wrap(),
                                    )
                                    .on_hover_text(document::excerpt(s(work, "need"), 240))
                                    .clicked()
                                {
                                    selected = Some(s(work, "id").to_owned());
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {}",
                                        s(work, "id"),
                                        s(work, "phase")
                                    ))
                                    .small()
                                    .weak(),
                                );
                            });
                            for id in people.keys() {
                                if let Some(person) =
                                    participants.iter().find(|p| s(p, "persona") == id)
                                {
                                    let label = participant_status(person);
                                    if ui
                                        .add_enabled(!self.busy, egui::Button::new(label).min_size(egui::vec2(person_width, 26.0)))
                                        .on_hover_text("Open this task and inspect the participant")
                                        .clicked()
                                    {
                                        selected = Some(s(work, "id").to_owned());
                                        self.inspected_persona = Some(id.clone());
                                    }
                                } else {
                                    ui.weak("—");
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(10.0);
        ui.weak("Participation is per task. A persona can finish a contribution here and continue on related work. See the current activity and result records below.");
        ui.add_space(16.0);
        self.overview_detail(ui);
        if let Some(id) = selected {
            self.open_task(id, 0, self.inspected_persona.clone());
        }
        if let Some(id) = profile {
            self.open_profile(id);
        }
    }

    fn overview_detail(&mut self, ui: &mut Ui) {
        let Some(work) = self.selected().cloned() else {
            ui.heading("No tasks yet");
            ui.label("Start a task to see participation, conversations, and produced files here.");
            if ui
                .add_enabled(!self.busy && !self.view.read_only, theme::primary("New task…"))
                .clicked()
            {
                self.text.clear();
                self.dialog = Some(Dialog::Task);
            }
            return;
        };
        theme::header(ui, Icon::Task, "Selected task", s(&work, "id"));
        ui.add_space(5.0);
        document::message_markdown(ui, s(&work, "need"));
        ui.horizontal_wrapped(|ui| {
            theme::badge(ui, &s(&work, "phase").to_uppercase(), theme::BLUE);
            let participants = models_at(&work, "participants");
            let working = participants
                .iter()
                .filter(|p| call_in_progress(p))
                .count();
            ui.weak(format!(
                "{} · {} in progress",
                counted(participants.len() as u64, "participant", "participants"),
                counted(working as u64, "call", "calls")
            ));
        });
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [(0, "Conversation"), (1, "Collaboration")] {
                if ui.button(label).clicked() {
                    self.clear_conversation_filters();
                    self.tab = 0;
                    self.conversation_mode = mode;
                    self.conversation_inputs = false;
                }
            }
            for (tab, label) in [(1, "Files"), (2, "Questions"), (3, "Activity")] {
                if ui.button(label).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(10.0);
        let related: Vec<_> = models_at(&self.view.inspection, "works").iter()
            .filter(|child| child["parent_work"] == work["id"]).cloned().collect();
        if let Some(parent) = work["parent_work"].as_str() {
            if ui.add_enabled(!self.busy, egui::Button::new(format!("Open parent task · {parent}"))).clicked() {
                self.open_task(parent.into(), 5, None);
            }
        }
        if !related.is_empty() {
            theme::header(ui, Icon::Task, "Related work requested by personas", &related.len().to_string());
            for child in related {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !self.busy,
                            egui::Button::new(document::excerpt(s(&child, "need"), 110)).wrap(),
                        )
                        .on_hover_text(document::excerpt(s(&child, "need"), 240))
                        .clicked()
                    {
                        self.open_task(s(&child, "id").into(), 5, None);
                    }
                    ui.weak(s(&child, "phase"));
                    for person in models_at(&child, "participants") {
                        ui.label(format!("{}: {}", s(person, "label"), participant_status(person)));
                    }
                });
            }
            ui.add_space(10.0);
        }
        if self.view.result["work_id"].as_str() != Some(s(&work, "id")) {
            ui.weak("Task details are not available in this inspection.");
            return;
        }
        theme::header(ui, Icon::Files, "Result records", "OBSERVED STATUS");
        ui.horizontal_wrapped(|ui| {
            ui.label(s(&self.view.result, "status").replace('-', " "));
            let deliveries = models_at(&self.view.result, "local_deliveries").len();
            if ui
                .button(format!(
                    "{} · inspect files",
                    counted(
                        deliveries as u64,
                        "recorded delivery",
                        "recorded deliveries"
                    )
                ))
                .clicked()
            {
                self.tab = 1;
            }
            let questions = models_at(&self.view.questions["shared_questions"], "items").len();
            if ui
                .button(counted(
                    questions as u64,
                    "shared question",
                    "shared questions",
                ))
                .clicked()
            {
                self.tab = 2;
            }
        });
        ui.weak("Delivery, recorded completion, and persona judgments retain their separate meanings. Current workspace files do not establish authorship or delivery.");
        ui.add_space(10.0);
        if ui.available_width() >= 850.0 {
            ui.columns(2, |columns| {
                self.overview_reports(&mut columns[0]);
                self.overview_replies(&mut columns[1]);
            });
        } else {
            self.overview_reports(ui);
            ui.add_space(10.0);
            self.overview_replies(ui);
        }
    }

    fn overview_reports(&mut self, ui: &mut Ui) {
        let reports = models_at(&self.view.result, "persona_activity").to_vec();
        theme::header(ui, Icon::People, "Persona reports", "SELF-ASSESSED");
        egui::ScrollArea::vertical()
            .id_salt("overview-reports")
            .max_height(300.0)
            .show(ui, |ui| {
                if reports.is_empty() {
                    ui.weak("No persona reports have been recorded for this task.");
                }
                for report in &reports {
                    card_frame(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(!self.busy, egui::Button::new(s(report, "label")))
                                .clicked()
                            {
                                self.open_profile(s(report, "persona").to_owned());
                            }
                            ui.label(match s(&report["judgment"], "kind") {
                                "ongoing" => "Continuing",
                                "blocked" => "Reports a blocker",
                                "individual_sufficient" => {
                                    "Judges their contribution sufficient"
                                }
                                "shared_sufficient" => "Judges the shared result sufficient",
                                "closed" => "Reports work closed",
                                _ => "Recorded update",
                            });
                        });
                        ui.add(
                            egui::Label::new(document::excerpt(
                                s(&report["judgment"], "reason"),
                                220,
                            ))
                            .wrap(),
                        );
                        if report["origin"]["mandate_revision"]
                            != report["current_mandate_revision"]
                        {
                            ui.weak("Recorded before the current task amendment.");
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if ui.small_button("Read full activity & evidence").clicked() {
            self.tab = 3;
        }
    }

    fn overview_replies(&mut self, ui: &mut Ui) {
        let result = self.view.result.clone();
        let replies = models_at(&result, "messages");
        theme::header(
            ui,
            Icon::Conversation,
            "Replies to you",
            &format!("{} SHOWN", replies.len()),
        );
        egui::ScrollArea::vertical()
            .id_salt("overview-replies")
            .max_height(300.0)
            .show(ui, |ui| {
                if replies.is_empty() {
                    ui.weak("No replies to you are recorded for this task.");
                }
                for reply in replies {
                    card_frame(ui).show(ui, |ui| {
                        let p = theme::palette(ui);
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                design::semibold(self.persona_label(s(reply, "sender")), 14.0_f32)
                                    .color(p.text),
                            );
                            ui.weak(format!("→ {}", self.persona_label(s(reply, "recipient"))));
                            if ui.small_button("Read exchange").clicked() {
                                self.open_exchange(
                                    s(reply, "sender").to_owned(),
                                    s(reply, "recipient").to_owned(),
                                    Some(s(reply, "id").to_owned()),
                                );
                            }
                        });
                        ui.add(
                            egui::Label::new(
                                design::semibold(s(reply, "subject"), 14.5_f32).color(p.text),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(document::excerpt(s(reply, "text"), 150)).wrap(),
                        );
                    });
                    ui.add_space(6.0);
                }
            });
        if self.view.result["truncated"] == true {
            ui.weak("This inspection shows a subset. Open Conversation for the full history.");
        }
    }

    pub(super) fn conversation(&mut self, ui: &mut Ui) {
        let work = self.view.selected.clone().unwrap_or_default();
        if self.view.conversation["work"].as_str() != Some(&work) {
            if !self.busy && !self.view.refreshing && self.error.is_none() {
                self.send(Action::Conversation(work));
            }
            if self.busy || self.view.refreshing {
                ui.weak("Loading conversation…");
            }
            if self.error.is_some() && ui.button("Retry conversation").clicked() {
                self.error = None;
            }
            return;
        }
        let snapshot = self.view.conversation.clone();
        let all = models_at(&snapshot, "messages");
        let people: BTreeMap<_, _> = all.iter()
            .flat_map(|message| [s(message, "sender"), s(message, "recipient")])
            .chain(models_at(&snapshot, "participants").iter().map(|p| s(p, "persona")))
            .filter(|id| !id.is_empty())
            .map(|id| (id.to_owned(), self.persona_label(id)))
            .collect();
        let p = theme::palette(ui);
        if self.conversation_mode == 0 {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                design::segmented_tabs(
                    ui,
                    ("conversation-view-switch", &work),
                    &mut self.conversation_inputs,
                    &[
                        (false, "Messages", Some(all.len())),
                        (true, "Your input records", None),
                    ],
                    None,
                );
                if !self.conversation_inputs {
                    ui.label(
                        RichText::new("Accepted call order · arrows show recipient")
                            .size(11.5_f32)
                            .color(p.muted),
                    )
                    .on_hover_text("Messages from the same call are ordered by record ID.");
                }
            });
            if self.conversation_inputs {
                self.requester_inputs(ui, &snapshot);
                return;
            }
            ui.add_space(4.0_f32);
        }
        let previous_filter = (
            self.conversation_filter.clone(),
            self.conversation_persona.clone(),
            self.conversation_channel,
            self.conversation_route.clone(),
            self.conversation_both_directions,
        );
        let has_filters = !self.conversation_filter.trim().is_empty()
            || self.conversation_persona.is_some()
            || self.conversation_channel != 0
            || self.conversation_route.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
            let search_w = if ui.available_width() >= 620.0_f32 {
                (ui.available_width() - 360.0_f32).clamp(180.0_f32, 340.0_f32)
            } else {
                ui.available_width().clamp(160.0_f32, 320.0_f32)
            };
            ui.allocate_ui_with_layout(
                egui::vec2(search_w, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    design::search_field(
                        ui,
                        &mut self.conversation_filter,
                        "Search messages, subjects, or people…",
                        "conversation-search",
                    );
                },
            );
            egui::ComboBox::from_id_salt("conversation-channel")
                .width(142.0_f32)
                .selected_text(
                    ["All communication", "Between personas", "To you"][self.conversation_channel],
                )
                .show_ui(ui, |ui| {
                    for (n, label) in ["All communication", "Between personas", "To you"]
                        .iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut self.conversation_channel, n, *label);
                    }
                });
            egui::ComboBox::from_id_salt("conversation-person")
                .width(132.0_f32)
                .selected_text(
                    self.conversation_persona
                        .as_deref()
                        .map(|id| self.persona_label(id))
                        .unwrap_or_else(|| "Everyone".into()),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.conversation_persona, None, "Everyone");
                    for (id, label) in &people {
                        ui.selectable_value(
                            &mut self.conversation_persona,
                            Some(id.clone()),
                            label,
                        );
                    }
                });
            if has_filters && theme::ghost_btn(ui, "Clear").clicked() {
                self.clear_conversation_filters();
            }
        });
        let query = self.conversation_filter.to_lowercase();
        if let Some((from, to)) = self.conversation_route.clone() {
            ui.add_space(2.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                design::pill_tag(
                    ui,
                    &format!(
                        "{} {} {}",
                        self.persona_label(&from),
                        if self.conversation_both_directions { "↔" } else { "→" },
                        self.persona_label(&to)
                    ),
                    theme::BLUE,
                    false,
                    false,
                );
                ui.checkbox(
                    &mut self.conversation_both_directions,
                    "Both directions in accepted order",
                );
                if theme::ghost_btn(ui, "Show all paths").clicked() {
                    self.conversation_route = None;
                }
            });
        }
        if previous_filter
            != (
                self.conversation_filter.clone(),
                self.conversation_persona.clone(),
                self.conversation_channel,
                self.conversation_route.clone(),
                self.conversation_both_directions,
            )
        {
            self.conversation_page = 0;
            self.highlight_message = None;
        }
        let operator = self
            .view
            .progress
            .as_ref()
            .and_then(|p| p.operator.as_deref())
            .unwrap_or("");
        let messages: Vec<_> =
            all.iter()
                .filter(|m| {
                    let channel = match self.conversation_channel {
                        1 => snapshot["persona_labels"].get(s(m, "sender")).is_some()
                            && snapshot["persona_labels"].get(s(m, "recipient")).is_some(),
                        2 => s(m, "recipient") == operator,
                        _ => true,
                    };
                    channel
                        && self.conversation_route.as_ref().is_none_or(|(from, to)| {
                            (s(m, "sender") == from && s(m, "recipient") == to)
                                || (self.conversation_both_directions
                                    && s(m, "sender") == to
                                    && s(m, "recipient") == from)
                        })
                        && self
                            .conversation_persona
                            .as_ref()
                            .is_none_or(|id| m["sender"] == *id || m["recipient"] == *id)
                        && (query.is_empty()
                            || ["text", "subject", "sender", "recipient", "id"]
                                .iter()
                                .any(|key| s(m, key).to_lowercase().contains(&query))
                            || self
                                .persona_label(s(m, "sender"))
                                .to_lowercase()
                                .contains(&query)
                            || self
                                .persona_label(s(m, "recipient"))
                                .to_lowercase()
                                .contains(&query))
                })
                .collect();
        ui.add_space(4.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);
        if self.conversation_mode == 0 {
            if messages.len() != all.len() {
                ui.label(
                    RichText::new(format!(
                        "Showing {} of {}",
                        messages.len(),
                        counted(all.len() as u64, "message", "messages")
                    ))
                    .size(12.0_f32)
                    .color(p.muted),
                );
                ui.add_space(4.0_f32);
            }
            if messages.is_empty() {
                ui.label(if all.is_empty() {
                    "No messages have been recorded for this task yet."
                } else {
                    "No messages match these filters."
                });
            }
            const PAGE: usize = 50;
            if let Some(target) = self.conversation_target.take() {
                if let Some(index) = messages.iter().position(|message| s(message, "id") == target) {
                    self.conversation_page = index / PAGE;
                    self.highlight_message = Some(target);
                    self.scroll_to_message = true;
                } else {
                    self.notice = Some(format!("Message {target} is unavailable in this snapshot. No substitute message was selected."));
                }
            }
            let pages = messages.len().div_ceil(PAGE).max(1);
            self.conversation_page = self.conversation_page.min(pages - 1);
            if pages > 1 {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            self.conversation_page > 0,
                            egui::Button::new("Earlier messages"),
                        )
                        .clicked()
                    {
                        self.conversation_page -= 1;
                    }
                    ui.label(format!("Page {} / {pages}", self.conversation_page + 1));
                    if ui
                        .add_enabled(
                            self.conversation_page + 1 < pages,
                            egui::Button::new("Later messages"),
                        )
                        .clicked()
                    {
                        self.conversation_page += 1;
                    }
                });
            }
            let begin = (self.conversation_page * PAGE).min(messages.len());
            let end = (begin + PAGE).min(messages.len());
            self.messages(ui, messages[begin..end].iter().copied());
        } else {
            theme::header(
                ui,
                Icon::People,
                "Communication paths",
                "RECORDED EXCHANGES",
            );
            let mut paths: BTreeMap<(String, String), usize> = BTreeMap::new();
            for m in &messages {
                *paths
                    .entry((s(m, "sender").into(), s(m, "recipient").into()))
                    .or_default() += 1;
            }
            if paths.is_empty() {
                ui.weak("Communication paths appear when messages are recorded.");
            } else {
                egui::CollapsingHeader::new("Connection map")
                    .default_open(true)
                    .show(ui, |ui| self.communication_map(ui, &paths));
            }
            for ((from, to), count) in paths {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(self.persona_label(&from)).clicked() {
                        self.conversation_persona = Some(from.clone());
                        self.conversation_route = None;
                        self.conversation_page = 0;
                    }
                    ui.label("→");
                    if ui.button(self.persona_label(&to)).clicked() {
                        self.conversation_persona = Some(to.clone());
                        self.conversation_route = None;
                        self.conversation_page = 0;
                    }
                    if ui
                        .small_button(format!(
                            "{count} {}",
                            if count == 1 { "message" } else { "messages" }
                        ))
                        .on_hover_text("Open all recorded messages in this direction")
                        .clicked()
                    {
                        self.open_exchange(from.clone(), to.clone(), None);
                    }
                });
            }
            ui.add_space(10.0);
            self.responsibilities(ui, &snapshot);
        }
    }

    fn requester_inputs(&mut self, ui: &mut Ui, snapshot: &Value) {
        if self.view.result["work_id"].as_str() != self.view.selected.as_deref() {
            if self.busy { ui.label("Loading requester records…"); }
            else {
                ui.label("Requester records are unavailable for the selected task.");
                if ui.button("Retry requester records").clicked() { self.send(Action::Refresh); }
            }
            return;
        }
        ui.add_space(8.0);
        ui.weak("Requester inputs retain their receipt records and persona dispositions. Receipt times do not place them between accepted decisions in the message timeline.");
        if let Some(work) = self.selected().cloned() {
            ui.collapsing("Current task brief · origin is not inferred", |ui| {
                theme::message_body(ui, s(&work, "need"));
                if !work["mandate_revision"].is_null() {
                    ui.label(format!("Mandate revision {}", work["mandate_revision"]));
                }
            });
        }
        if ui.button("Questions and your answers").clicked() {
            self.tab = 2;
        }
        let feedback = self.view.result["requester_feedback"].clone();
        let items = models_at(&feedback, "items");
        theme::header(ui, Icon::Conversation, "Your feedback", &items.len().to_string());
        ui.weak("Pending directions appear first, then the latest recorded receipts. A persona's disposition is not verification of compliance.");
        if items.is_empty() {
            ui.label("No requester feedback is available for this task.");
        }
        for item in items {
            ui.push_id(s(item, "observation"), |ui| {
                card_frame(ui).show(ui, |ui| {
                    let p = theme::palette(ui);
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(design::semibold("You", 14.0_f32).color(p.text));
                        ui.weak("→");
                        self.persona_link(ui, s(item, "persona"));
                        let status = match s(item, "status") {
                            "pending" => "Awaiting persona disposition",
                            "handled" => "Handled · persona account",
                            "declined" => "Declined · persona account",
                            "superseded" => "Explicitly replaced",
                            _ => "Disposition unavailable",
                        };
                        ui.label(status);
                    });
                    theme::message_body(ui, s(item, "feedback_text"));
                    let account = &item["account"];
                    if !account.is_null() {
                        ui.separator();
                        ui.label(design::semibold("Persona's account", 14.0_f32).color(p.text));
                        theme::message_body(ui, s(account, "reason"));
                        let operator = self.view.progress.as_ref()
                            .and_then(|p| p.operator.as_deref()).unwrap_or("");
                        let replies: Vec<_> = models_at(snapshot, "messages").iter().filter(|message| {
                            !operator.is_empty() && !s(account, "invocation").is_empty()
                                && message["invocation"] == account["invocation"]
                                && message["sender"] == item["persona"]
                                && s(message, "recipient") == operator
                        }).collect();
                        if replies.is_empty() {
                            ui.weak("No requester reply from this decision is available in the message snapshot.");
                        } else {
                            let wording = if replies.len() == 1 { "requester reply shares" } else { "requester replies share" };
                            ui.weak(format!("{} {wording} this recorded decision. This does not establish a message-level reply-to link.", replies.len()));
                            for message in replies {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Open reply from this decision").on_hover_text(s(message, "id")).clicked() {
                                        self.open_exchange(
                                            s(message, "sender").to_owned(),
                                            s(message, "recipient").to_owned(),
                                            Some(s(message, "id").to_owned()),
                                        );
                                    }
                                    ui.label(s(message, "subject"));
                                    ui.label(RichText::new(s(message, "id")).small().weak());
                                });
                            }
                        }
                    }
                    ui.collapsing("Receipt, replacement & mandate context", |ui| json_view(ui, item));
                });
            });
            ui.add_space(6.0_f32);
        }
    }

    fn communication_map(&mut self, ui: &mut Ui, paths: &BTreeMap<(String, String), usize>) {
        let ids: std::collections::BTreeSet<_> = paths
            .keys()
            .flat_map(|(from, to)| [from.clone(), to.clone()])
            .collect();
        // Dense populations remain inspectable as rows below the map. Selecting
        // a persona focuses the real incident paths, without hiding records.
        if ids.len() > 12 {
            ui.weak("Select a persona below to focus their connections. The complete directed list remains available.");
            return;
        }
        let colors = theme::palette(ui);
        let width = ui.available_width().max(220.0);
        let compact = width < 600.0;
        let node_size = if compact {
            egui::vec2(116.0, 36.0)
        } else {
            egui::vec2(140.0, 40.0)
        };
        let height = if ui.ctx().content_rect().height() < 700.0 {
            220.0
        } else if width > 600.0 {
            320.0
        } else {
            280.0
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 3, colors.field);
        let radius = egui::vec2(
            (width / 2.0 - node_size.x * 0.72).max(35.0),
            height / 2.0 - 40.0,
        );
        let nodes: BTreeMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let angle = std::f32::consts::TAU * i as f32 / ids.len() as f32
                    - std::f32::consts::FRAC_PI_2;
                let center =
                    rect.center() + egui::vec2(angle.cos() * radius.x, angle.sin() * radius.y);
                (id.clone(), egui::Rect::from_center_size(center, node_size))
            })
            .collect();
        let mut route = None;
        for ((from, to), count) in paths {
            let a = nodes[from].center();
            let b = nodes[to].center();
            let direction = (b - a).normalized();
            if from == to {
                continue;
            }
            let normal = egui::vec2(-direction.y, direction.x);
            let control = (a + b.to_vec2()) * 0.5 + normal * 40.0;
            // Meet the actual rectangular node boundary along the curve's
            // tangent so that drawing the node cannot cover the arrowhead.
            let boundary = |node: egui::Rect, toward: egui::Pos2| {
                let delta = toward - node.center();
                let extent = node.expand(7.0).size() * 0.5;
                let distance = (extent.x / delta.x.abs()).min(extent.y / delta.y.abs());
                node.center() + delta * distance
            };
            let start = boundary(nodes[from], control);
            let end = boundary(nodes[to], control);
            let middle = (start + end.to_vec2()) * 0.25 + control.to_vec2() * 0.5;
            let hit = (!compact).then(|| {
                ui.interact(
                    egui::Rect::from_center_size(middle, egui::vec2(32.0, 24.0)),
                    ui.id().with(("connection", from, to)),
                    egui::Sense::click(),
                )
            });
            let hovered = hit.as_ref().is_some_and(|hit| hit.hovered() || hit.has_focus());
            let stroke = egui::Stroke::new(
                if hovered { 2.0_f32 } else { 1.2_f32 },
                if hovered {
                    colors.ink_on(theme::ACCENT, colors.field)
                } else {
                    colors.ink_on(colors.muted, colors.field)
                },
            );
            painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                [start, control, end],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
            let tangent = (end - control).normalized();
            let side = egui::vec2(-tangent.y, tangent.x);
            painter.line_segment([end, end - tangent * 7.0 + side * 3.0], stroke);
            painter.line_segment([end, end - tangent * 7.0 - side * 3.0], stroke);
            if let Some(hit) = hit {
                painter.rect_filled(hit.rect, 3, colors.field);
                painter.text(
                    middle,
                    egui::Align2::CENTER_CENTER,
                    count,
                    egui::FontId::monospace(theme::MONO_TEXT),
                    colors.text,
                );
                if hit.clicked() {
                    route = Some((from.clone(), to.clone()));
                }
                hit.on_hover_text(format!(
                    "{} → {} · {}. Click to read.",
                    self.persona_label(from),
                    self.persona_label(to),
                    counted(*count as u64, "recorded message", "recorded messages")
                ));
            }
        }
        for (id, node) in &nodes {
            let response = ui.interact(
                *node,
                ui.id().with(("connection-persona", id)),
                egui::Sense::click(),
            );
            let selected = self.conversation_persona.as_ref() == Some(id);
            let node_fill = if selected || response.hovered() || response.has_focus() {
                colors.selection
            } else {
                colors.panel
            };
            painter.rect_filled(*node, 4, node_fill);
            painter.rect_stroke(
                *node,
                4,
                egui::Stroke::new(
                    if response.has_focus() { 1.5_f32 } else { 1.0_f32 },
                    colors.ink_on(theme::BLUE, node_fill),
                ),
                egui::StrokeKind::Inside,
            );
            let label = self.persona_label(id);
            painter.text(
                node.center(),
                egui::Align2::CENTER_CENTER,
                short(&label, if compact { 12 } else { 15 }),
                egui::FontId::proportional(theme::BODY_TEXT),
                colors.text,
            );
            if response.clicked() {
                self.conversation_persona = Some(id.clone());
                self.conversation_route = None;
                self.conversation_page = 0;
            }
            response.on_hover_text(format!("{label} · focus communication"));
        }
        if let Some(pair) = route {
            self.open_exchange(pair.0, pair.1, None);
        }
        ui.weak(if compact {
            "Select a person to focus; read message counts in the list below."
        } else {
            "Select a person to focus; select a count to read that directed exchange."
        });
    }
}
