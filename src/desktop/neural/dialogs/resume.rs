//! Inspect the chosen wait or stop separately from sending a message, requesting
//! a decision, or starting a listener. A link never falls back to another member.
use super::*;
use ai_personas::neural::live::RunnerObservation;

pub(in crate::desktop::neural) enum RecipientState {
    Review(Choice),
    Note(&'static str),
}

impl RecipientState {
    pub(in crate::desktop::neural) fn read(record: &Value, open: bool) -> Option<Self> {
        let body = &record["body"];
        if body["closed_by_activity"].is_string() {
            Some(Self::Note("Activity ended"))
        } else if body["departure"].is_string() {
            Some(Self::Note("Left this activity"))
        } else if body["declined"] == true {
            Some(Self::Note("Invitation declined"))
        } else if body["pending_resume"].is_object() {
            Some(Self::Note("Resume requested"))
        } else if open {
            Choice::read(record).map(Self::Review)
        } else {
            None
        }
    }

    pub(in crate::desktop::neural) fn show(&self, ui: &mut Ui, available: bool) -> Option<Choice> {
        match self {
            Self::Review(choice) if choice.link(ui, available) => Some(choice.clone()),
            Self::Note(status) => {
                ui.weak(RichText::new(*status).small());
                None
            }
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(in crate::desktop::neural) struct Choice {
    work: String,
    person: String,
    participation: String,
    stop: bool,
}

impl Choice {
    fn read(record: &Value) -> Option<Self> {
        let part = &record["body"];
        if part["declined"] != false
            || !part["departure"].is_null()
            || !part["closed_by_activity"].is_null()
            || !part["pending_resume"].is_null()
        {
            return None;
        }
        let stop = match part["continuation"]["kind"].as_str()? {
            "stop" => true,
            "wait" => false,
            _ => return None,
        };
        let work = part["work"].as_str()?;
        let person = part["persona"].as_str()?;
        let r = &record["reference"];
        if r["kind"] != "participation"
            || r["id"] != format!("{work}/{person}")
            || r["revision"].as_u64()? == 0
        {
            return None;
        }
        Some(Self {
            work: work.into(),
            person: person.into(),
            participation: inbox::handle(record),
            stop,
        })
    }

    fn deciding(&self, app: &App) -> bool {
        app.snapshot
            .active
            .iter()
            .any(|call| call["actor"] == self.person && call["work"] == self.work)
    }

    fn current<'a>(&self, app: &'a App) -> Option<&'a Value> {
        if !app
            .records("work")
            .iter()
            .any(|r| r["body"]["id"] == self.work && r["body"]["phase"] == "open")
        {
            return None;
        }
        app.records("participation").iter().find(|r| {
            r["body"]["work"] == self.work
                && r["body"]["persona"] == self.person
                && Self::read(r).as_ref() == Some(self)
        })
    }

    fn link(&self, ui: &mut Ui, available: bool) -> bool {
        ui.small(if self.stop {
            "Stopped · a message won’t resume work."
        } else {
            "Last choice: wait"
        });
        ui.add_enabled(
            available,
            egui::Button::new(if self.stop {
                "Review stop…"
            } else {
                "Review wait…"
            })
            .small(),
        )
        .on_hover_text("Read this participant’s choice. Nothing is sent or started by opening it.")
        .on_disabled_hover_text("Finish the current action or close its form first.")
        .clicked()
    }
}

pub(super) fn any_available(app: &App) -> bool {
    app.records("participation")
        .iter()
        .filter(|r| r["body"]["work"] == app.work)
        .filter_map(Choice::read)
        .any(|choice| !choice.deciding(app))
}

struct Target {
    choice: Choice,
    label: String,
    reason: String,
    wake: Vec<String>,
    time: Option<i64>,
    draft: String,
}

impl Target {
    fn new(app: &App, record: &Value, choice: Choice) -> Self {
        let continuation = &record["body"]["continuation"];
        Self {
            label: app.label(&choice.person).into(),
            choice,
            reason: s(continuation, "reason").into(),
            wake: live_board::wake_labels(continuation, |id| app.label(id)),
            time: continuation["wake_at_unix"].as_i64(),
            draft: String::new(),
        }
    }
}

pub(in crate::desktop::neural) struct Form {
    title: String,
    targets: Vec<Target>,
    selected: usize,
}

pub(super) struct BodyState {
    pub has_target: bool,
    pub can_submit: bool,
    pub shortcut_submit: bool,
}

impl Form {
    pub(super) fn new(app: &App) -> Self {
        let targets: Vec<_> = app
            .records("participation")
            .iter()
            .filter(|r| r["body"]["work"] == app.work)
            .filter_map(|r| Some(Target::new(app, r, Choice::read(r)?)))
            .collect();
        let selected = targets
            .iter()
            .position(|t| t.choice.person == app.persona)
            .unwrap_or(0);
        Self {
            title: app.task_title().into(),
            targets,
            selected,
        }
    }

    pub(super) fn review(app: &App, choice: Choice) -> Option<Self> {
        let record = choice.current(app)?;
        Some(Self {
            title: app.work_name(&choice.work),
            targets: vec![Target::new(app, record, choice)],
            selected: 0,
        })
    }

    pub(super) fn show_body(&mut self, ui: &mut Ui, app: &App) -> BodyState {
        let p = theme::palette(ui);
        ui.add(
            egui::Label::new(RichText::new(&self.title).small().color(p.muted)).truncate(),
        )
        .on_hover_text(&self.title);
        if self.targets.is_empty() {
            ui.add_space(4.0_f32);
            modal_plate(ui, None, |ui| {
                ui.label("No participant has a wait or stop available to resume.");
            });
            return BodyState {
                has_target: false,
                can_submit: false,
                shortcut_submit: false,
            };
        }
        ui.add_space(4.0_f32);
        if self.targets.len() > 1 {
            let current_person = self.targets[self.selected].choice.person.clone();
            let current_work = self.targets[self.selected].choice.work.clone();
            let current_label = self.targets[self.selected].label.clone();
            let current_stop = self.targets[self.selected].choice.stop;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0_f32;
                let (sig_rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat(24.0_f32),
                    egui::Sense::hover(),
                );
                app.paint_persona_sigil(
                    ui,
                    sig_rect,
                    &current_person,
                    Some(current_work.as_str()),
                );
                let combo_w = (ui.available_width() - 96.0_f32).clamp(140.0_f32, 260.0_f32);
                egui::ComboBox::from_id_salt("resume-target")
                    .width(combo_w)
                    .selected_text(current_label)
                    .show_ui(ui, |ui| {
                        let pal = theme::palette(ui);
                        for (i, target) in self.targets.iter().enumerate() {
                            let selected = self.selected == i;
                            let ink = pal.ink(persona_color(&target.choice.person));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                let (sr, sr_resp) = ui.allocate_exact_size(
                                    egui::Vec2::splat(20.0_f32),
                                    egui::Sense::click(),
                                );
                                app.paint_persona_sigil(
                                    ui,
                                    sr,
                                    &target.choice.person,
                                    Some(target.choice.work.as_str()),
                                );
                                let resp = ui.selectable_label(
                                    selected,
                                    RichText::new(&target.label)
                                        .strong()
                                        .color(if selected { pal.text } else { ink }),
                                );
                                modal_pill(
                                    ui,
                                    if target.choice.stop { "STOP" } else { "WAIT" },
                                    if target.choice.stop {
                                        theme::ACCENT
                                    } else {
                                        pal.amber
                                    },
                                );
                                if sr_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.selected = i;
                                    ui.close();
                                } else if resp.clicked() {
                                    self.selected = i;
                                }
                            });
                        }
                    });
                modal_pill(
                    ui,
                    if current_stop { "STOPPED" } else { "WAITING" },
                    if current_stop { theme::ACCENT } else { p.amber },
                );
            });
        } else {
            let person = &self.targets[0].choice.person;
            let work = &self.targets[0].choice.work;
            let stop = self.targets[0].choice.stop;
            let hue = persona_color(person);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let (sig_rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat(28.0_f32),
                    egui::Sense::hover(),
                );
                app.paint_persona_sigil(ui, sig_rect, person, Some(work.as_str()));
                ui.label(
                    RichText::new(&self.targets[0].label)
                        .strong()
                        .size(17.0_f32)
                        .color(p.ink(hue)),
                );
                modal_pill(
                    ui,
                    if stop { "STOPPED" } else { "WAITING" },
                    if stop { theme::ACCENT } else { p.amber },
                );
            });
        }

        let target = &mut self.targets[self.selected];
        let choice = &target.choice;
        let status_tone = if choice.stop { theme::ACCENT } else { p.amber };
        ui.add_space(6.0_f32);
        modal_plate(ui, Some(status_tone), |ui| {
            let pal = theme::palette(ui);
            ui.label(design::caption(
                if choice.stop {
                    "Last choice · stop"
                } else {
                    "Last choice · wait"
                },
                pal.ink(status_tone),
            ));
            ui.add_space(3.0_f32);
            if !target.reason.trim().is_empty() {
                ui.add(egui::Label::new(RichText::new(&target.reason).color(pal.text)).wrap());
            } else {
                ui.label(
                    RichText::new("No continuation note recorded.")
                        .size(theme::SMALL_TEXT)
                        .color(pal.muted),
                );
            }
            if !choice.stop {
                ui.add_space(4.0_f32);
                let triggers = if target.wake.is_empty() {
                    "any new arrival".into()
                } else {
                    target.wake.join(" or ")
                };
                ui.label(
                    RichText::new(format!("Wake on: {triggers}"))
                        .size(theme::SMALL_TEXT)
                        .color(pal.muted),
                );
                if let Some(at) = target.time {
                    ui.label(
                        RichText::new(format!("Or at: {} (Unix time {at})", time_label(at)))
                            .size(theme::SMALL_TEXT)
                            .color(pal.muted),
                    );
                }
            }
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new(&choice.participation)
                    .monospace()
                    .size(10.5_f32)
                    .color(pal.muted),
            );
        });

        let current = choice.current(app).is_some();
        let deciding = choice.deciding(app);
        if !current {
            ui.add_space(6.0_f32);
            modal_notice(
                ui,
                theme::ACCENT,
                "This choice is no longer current or available. Close and inspect the current participation.",
            );
        } else if deciding {
            ui.add_space(6.0_f32);
            modal_notice(
                ui,
                TEAL,
                "A decision is already in flight. Wait for its result.",
            );
        }

        ui.add_space(8.0_f32);
        ui.strong("Request another decision");
        ui.label(
            RichText::new(
                "The participant chooses what follows. This request does not send a message, change the brief or start a runner.",
            )
            .size(theme::SMALL_TEXT)
            .color(p.muted),
        );
        if !app.running && matches!(app.runner_observation, RunnerObservation::Unobserved) {
            ui.label(
                RichText::new(
                    "No runner observed. Use Run activity separately when you want eligible work to run.",
                )
                .size(theme::SMALL_TEXT)
                .color(p.muted),
            );
        }
        ui.add_space(4.0_f32);
        let can_submit_before = current && !deciding && !target.draft.trim().is_empty();
        let shortcut_submit = consume_submit_shortcut(ui, app, can_submit_before);
        multiline(
            ui,
            &mut target.draft,
            "Your reason for requesting another decision…",
        );
        let can_submit = current && !deciding && !target.draft.trim().is_empty();
        BodyState {
            has_target: true,
            can_submit,
            shortcut_submit,
        }
    }

    pub(super) fn build_command(&self) -> Option<Command> {
        let target = self.targets.get(self.selected)?;
        Some(Command::Resume {
            work: target.choice.work.clone(),
            persona: target.choice.person.clone(),
            reason: target.draft.clone(),
            expected: target.choice.participation.clone(),
        })
    }
}
