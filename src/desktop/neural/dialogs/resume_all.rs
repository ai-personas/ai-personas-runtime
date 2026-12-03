use super::*;
use ai_personas::neural::{
    live::RunnerObservation, membership::ResumePlan, protocol::Continuation,
};

pub(in crate::desktop::neural) struct Form {
    work: String,
    title: String,
    plan: Result<ResumePlan, String>,
    reason: String,
}

impl Form {
    pub(super) fn open(app: &App) -> Self {
        Self {
            work: app.work.clone(),
            title: app.work_name(&app.work),
            plan: ResumePlan::inspect(&app.root, &app.work).map_err(|e| e.to_string()),
            reason: "Operator selected Resume all.".into(),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, app: &mut App) -> Option<Command> {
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
            return None;
        }
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Refresh list").clicked() {
                    self.plan = ResumePlan::inspect(&app.root, &self.work).map_err(|e| e.to_string());
                    app.error = None;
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
        let plan = match &self.plan {
            Ok(plan) => plan,
            Err(e) => {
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
                return None;
            }
        };
        if plan.members.is_empty() {
            ui.add_space(6.0_f32);
            modal_plate(ui, None, |ui| {
                ui.label("No waiting or stopped participants are available to resume.");
            });
            return None;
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
            for (idx, member) in plan.members.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(4.0_f32);
                }
                let (state, tone, reason) = match &member.continuation {
                    Continuation::Wait { reason, .. } => ("WAITING", TEAL, reason.as_str()),
                    Continuation::Stop { reason } => ("STOPPED", theme::ACCENT, reason.as_str()),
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
                    app.paint_persona_sigil(ui, rect, &member.persona, Some(self.work.as_str()));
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
        ui.add_space(8.0_f32);
        ui.strong("Reason for the requests");
        ui.add(egui::TextEdit::singleline(&mut self.reason).desired_width(f32::INFINITY));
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
        ui.add_space(6.0_f32);
        let count = plan.members.len();
        let confirm = format!("Resume {}", counted(count as u64, "persona", "personas"));
        ui.add_enabled(!self.reason.trim().is_empty(), theme::primary(&confirm))
            .clicked()
            .then(|| Command::ResumeAll {
                work: self.work.clone(),
                reason: self.reason.clone(),
                expected: plan.fingerprint.clone(),
            })
    }
}
