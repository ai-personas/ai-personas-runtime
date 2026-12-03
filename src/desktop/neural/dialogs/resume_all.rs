use super::*;
use ai_personas::neural::{
    live::RunnerObservation, membership::ResumePlan, protocol::Continuation,
};

enum PlanState {
    Loading,
    Loaded(Result<ResumePlan, String>),
}

pub(in crate::desktop::neural) struct Form {
    root: std::path::PathBuf,
    work: String,
    title: String,
    plan: PlanState,
    generation: u64,
    needs_inspect: bool,
    rx: Option<std::sync::mpsc::Receiver<(u64, Result<ResumePlan, String>)>>,
    reason: String,
}

pub(super) struct BodyState {
    pub confirm_label: Option<String>,
    pub can_submit: bool,
    pub shortcut_submit: bool,
}

impl Form {
    pub(super) fn open(app: &App) -> Self {
        Self {
            root: app.root.clone(),
            work: app.work.clone(),
            title: app.work_name(&app.work),
            plan: PlanState::Loading,
            generation: 1,
            needs_inspect: true,
            rx: None,
            reason: "Operator selected Resume all.".into(),
        }
    }

    fn start_inspect(&mut self, ctx: &egui::Context) {
        self.needs_inspect = false;
        let generation = self.generation;
        let root = self.root.clone();
        let work = self.work.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let result = ResumePlan::inspect(&root, &work).map_err(|e| e.to_string());
            let _ = tx.send((generation, result));
            ctx.request_repaint();
        });
    }

    fn poll_plan(&mut self, ctx: &egui::Context) {
        if self.needs_inspect {
            self.start_inspect(ctx);
        }
        let received = self.rx.as_ref().map(|rx| rx.try_recv());
        match received {
            Some(Ok((generation, result))) => {
                if generation == self.generation {
                    self.plan = PlanState::Loaded(result);
                    self.rx = None;
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.plan = PlanState::Loaded(Err(
                    "Participant verification stopped unexpectedly. Use Refresh list to try again."
                        .into(),
                ));
                self.rx = None;
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => {}
        }
    }

    pub(super) fn show_body(&mut self, ui: &mut Ui, app: &mut App) -> BodyState {
        let p = theme::palette(ui);
        if app.work != self.work {
            ui.add(
                egui::Label::new(RichText::new(excerpt(&self.title, 120)).strong()).wrap(),
            )
            .on_hover_text(&self.title);
            ui.add_space(6.0_f32);
            modal_notice(
                ui,
                theme::ACCENT,
                "The selected activity changed. Close this form and review the intended activity.",
            );
            return BodyState {
                confirm_label: None,
                can_submit: false,
                shortcut_submit: false,
            };
        }
        self.poll_plan(ui.ctx());
        let loading = self.rx.is_some();
        let mut refresh_clicked = false;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !loading,
                        egui::Button::new(if loading { "Checking…" } else { "Refresh list" })
                            .small(),
                    )
                    .clicked()
                {
                    refresh_clicked = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(excerpt(&self.title, 120))
                                .strong()
                                .color(p.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.title);
                });
            });
        });
        if refresh_clicked {
            self.generation = self.generation.wrapping_add(1);
            self.plan = PlanState::Loading;
            app.error = None;
            self.start_inspect(ui.ctx());
        }
        let plan = match &self.plan {
            PlanState::Loading => {
                ui.add_space(6.0_f32);
                modal_plate(ui, Some(p.amber), |ui| {
                    let pal = theme::palette(ui);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        ui.spinner();
                        ui.label(
                            RichText::new("Checking waiting and stopped participants…")
                                .size(theme::SMALL_TEXT)
                                .color(pal.muted),
                        );
                    });
                });
                return BodyState {
                    confirm_label: None,
                    can_submit: false,
                    shortcut_submit: false,
                };
            }
            PlanState::Loaded(Ok(plan)) => plan,
            PlanState::Loaded(Err(e)) => {
                ui.add_space(6.0_f32);
                modal_notice(
                    ui,
                    theme::ACCENT,
                    "The participants could not be verified. Nothing was requested.",
                );
                ui.add_space(3.0_f32);
                ui.add(
                    egui::Label::new(RichText::new(e).small().color(p.muted)).wrap(),
                );
                return BodyState {
                    confirm_label: None,
                    can_submit: false,
                    shortcut_submit: false,
                };
            }
        };
        if plan.members.is_empty() {
            ui.add_space(6.0_f32);
            modal_plate(ui, None, |ui| {
                ui.label("No waiting or stopped participants are available to resume.");
            });
            return BodyState {
                confirm_label: None,
                can_submit: false,
                shortcut_submit: false,
            };
        }
        let stopped = plan
            .members
            .iter()
            .filter(|m| matches!(m.continuation, Continuation::Stop { .. }))
            .count();
        let waiting = plan.members.len() - stopped;
        ui.add_space(6.0_f32);
        modal_plate(ui, Some(p.amber), |ui| {
            let pal = theme::palette(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.label(design::caption("Resumable ensemble", pal.muted));
                if waiting > 0 {
                    modal_pill(ui, &format!("{waiting} waiting"), TEAL);
                }
                if stopped > 0 {
                    modal_pill(ui, &format!("{stopped} stopped"), theme::ACCENT);
                }
            });
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new(
                    "Each person listed will be asked for one decision. They can continue, wait or stop again.",
                )
                .size(11.5_f32)
                .color(pal.muted),
            );
            ui.add_space(6.0_f32);
            egui::ScrollArea::vertical()
                .id_salt(("resume-all-members", self.generation))
                .max_height(180.0_f32)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (idx, member) in plan.members.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(4.0_f32);
                        }
                        let (state, tone, reason) = match &member.continuation {
                            Continuation::Wait { reason, .. } => {
                                ("WAITING", TEAL, reason.as_str())
                            }
                            Continuation::Stop { reason } => {
                                ("STOPPED", theme::ACCENT, reason.as_str())
                            }
                            Continuation::Ready { .. } => {
                                unreachable!("ready participants are not resumable")
                            }
                        };
                        let label = app.label(&member.persona);
                        let hue = persona_color(&member.persona);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            let (rect, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(22.0_f32),
                                egui::Sense::hover(),
                            );
                            app.paint_persona_sigil(
                                ui,
                                rect,
                                &member.persona,
                                Some(self.work.as_str()),
                            );
                            ui.label(RichText::new(label).strong().color(pal.ink(hue)))
                                .on_hover_text(member.participation.handle());
                            ui.scope(|ui| {
                                modal_pill(ui, state, tone);
                            })
                            .response
                            .on_hover_text(reason);
                            if !reason.trim().is_empty() {
                                ui.label(
                                    RichText::new(excerpt(reason, 64))
                                        .size(11.5_f32)
                                        .color(pal.muted),
                                )
                                .on_hover_text(reason);
                            }
                        });
                    }
                });
            if plan.other_participants > 0 {
                ui.add_space(5.0_f32);
                ui.label(
                    RichText::new(format!(
                        "Not included: {} in this activity.",
                        counted(
                            plan.other_participants as u64,
                            "other participant",
                            "other participants"
                        )
                    ))
                    .size(11.5_f32)
                    .color(pal.muted),
                );
            }
        });
        let count = plan.members.len();
        let confirm = format!("Resume {}", counted(count as u64, "persona", "personas"));
        ui.add_space(8.0_f32);
        ui.strong("Reason for the requests");
        let can_submit_before = !self.reason.trim().is_empty();
        let shortcut_submit = consume_submit_shortcut(ui, app, can_submit_before);
        ui.add(
            egui::TextEdit::multiline(&mut self.reason)
                .hint_text("Reason for requesting decisions…")
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(3.0_f32);
        ui.label(
            RichText::new(
                "Scheduling holds stay in effect. An active runner can start eligible calls immediately.",
            )
            .size(theme::SMALL_TEXT)
            .color(p.muted),
        );
        if !app.running && matches!(app.runner_observation, RunnerObservation::Unobserved) {
            ui.label(
                RichText::new(
                    "No runner observed. Use Run activity after confirming to process the requests.",
                )
                .size(theme::SMALL_TEXT)
                .color(p.muted),
            );
        }
        let can_submit = !self.reason.trim().is_empty();
        BodyState {
            confirm_label: Some(confirm),
            can_submit,
            shortcut_submit,
        }
    }

    pub(super) fn build_command(&self) -> Option<Command> {
        let PlanState::Loaded(Ok(plan)) = &self.plan else {
            return None;
        };
        if plan.members.is_empty() {
            return None;
        }
        Some(Command::ResumeAll {
            work: self.work.clone(),
            reason: self.reason.clone(),
            expected: plan.fingerprint.clone(),
        })
    }
}
