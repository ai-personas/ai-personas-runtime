use super::*;
use model::{Position, Proposal, Response};

enum Draft {
    Terms(Proposal),
    Position {
        edition: String,
        previous: Option<String>,
        choice: Option<Position>,
        reason: String,
        scope: String,
        terms: String,
        can_withdraw: bool,
        withdrawal_only: bool,
    },
}

pub(in crate::desktop::neural) struct Form {
    work: String,
    operator: String,
    subject: String,
    draft: Draft,
    request: Option<String>,
}

impl Form {
    pub(super) fn proposal(
        work: &str,
        operator: &str,
        report: &Value,
        prior: Option<&Value>,
    ) -> Self {
        let record = prior.unwrap_or(&Value::Null);
        Self {
            work: work.into(),
            operator: operator.into(),
            subject: String::new(),
            request: None,
            draft: Draft::Terms(Proposal {
                brief: s(report, "brief").into(),
                base: prior.map(|_| s(report, "reference").into()),
                title: s(record, "title").into(),
                scope: s(record, "scope").into(),
                terms: s(record, "terms").into(),
            }),
        }
    }
    pub(super) fn response(
        work: &str,
        operator: &str,
        detail: &Value,
        withdrawal_only: bool,
    ) -> Self {
        let prior = &detail["your_position"];
        let standing = prior["body"]["position"]
            .as_str()
            .is_some_and(|s| s != "withdraw");
        Self {
            work: work.into(),
            operator: operator.into(),
            subject: s(&detail["record"], "title").into(),
            request: None,
            draft: Draft::Position {
                edition: s(detail, "reference").into(),
                previous: prior.is_object().then(|| inbox::handle(prior)),
                choice: withdrawal_only.then_some(Position::Withdraw),
                reason: String::new(),
                scope: s(&detail["record"], "scope").into(),
                terms: s(&detail["record"], "terms").into(),
                can_withdraw: standing,
                withdrawal_only,
            },
        }
    }
    pub(in crate::desktop::neural) fn title(&self) -> &'static str {
        match &self.draft {
            Draft::Terms(p) if p.base.is_some() => "Revise agreement",
            Draft::Terms(_) => "Propose terms",
            Draft::Position { .. } => "Record my position",
        }
    }
    pub(in crate::desktop::neural) fn request_id(&mut self) -> ai_personas::neural::Result<String> {
        if let Some(key) = &self.request {
            return Ok(key.clone());
        }
        let key = ai_personas::neural::id("desk-agreement")?;
        self.request = Some(key.clone());
        Ok(key)
    }
    pub(in crate::desktop::neural) fn show(&mut self, ui: &mut Ui, app: &App) -> Option<Command> {
        let activity = app
            .records("work")
            .iter()
            .find(|r| r["reference"]["id"] == self.work)?;
        let current = inbox::handle(activity);
        let open = activity["body"]["phase"] != "dissolved" && self.operator == app.operator.trim();
        let title = activity_title(&activity["body"]);
        let p = theme::palette(ui);
        ui.add(
            egui::Label::new(RichText::new(title).size(12.5_f32).color(p.muted)).truncate(),
        )
        .on_hover_text(title);
        ui.label(
            RichText::new(format!("Recording as {} · Operator", self.operator))
                .size(12.0_f32)
                .color(p.muted),
        );
        if !open {
            ui.add_space(6.0_f32);
            let warn_fill = p.wash(theme::ACCENT);
            let warn_ink = p.ink_on(theme::ACCENT, warn_fill);
            egui::Frame::new()
                .fill(warn_fill)
                .stroke(Stroke::new(0.9_f32, p.border_for(theme::ACCENT)))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        theme::glyph(ui, Icon::Alert, warn_ink);
                        ui.add(
                            egui::Label::new(
                                design::semibold(
                                    "This draft requires its original operator and an open activity.",
                                    12.5_f32,
                                )
                                .color(warn_ink),
                            )
                            .wrap(),
                        );
                    });
                });
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(8.0_f32);
        match &mut self.draft {
            Draft::Terms(proposal) => {
                if let Some(prior) = &proposal.base {
                    design::pill_tag(
                        ui,
                        &format!("Revises edition {}", version(prior)),
                        PURPLE,
                        true,
                        false,
                    );
                    ui.add_space(8.0_f32);
                }
                ui.label(design::caption("Title", p.muted));
                ui.add_space(3.0_f32);
                single(ui, &mut proposal.title, "Short title for this agreement edition…");
                ui.add_space(8.0_f32);
                ui.label(design::caption("Scope", p.muted));
                ui.add_space(3.0_f32);
                multiline(
                    ui,
                    &mut proposal.scope,
                    2,
                    "Which deliverables, decisions, or work streams these terms cover…",
                );
                ui.add_space(8.0_f32);
                ui.label(design::caption("Terms", p.muted));
                ui.add_space(3.0_f32);
                multiline(
                    ui,
                    &mut proposal.terms,
                    4,
                    "Write the exact terms or numbered clauses participants will sign…",
                );
                if proposal.brief != current {
                    ui.add_space(8.0_f32);
                    let warn_fill = p.wash(theme::ACCENT);
                    let warn_ink = p.ink_on(theme::ACCENT, warn_fill);
                    let body_ink = p.ink_on(p.text, warn_fill);
                    egui::Frame::new()
                        .fill(warn_fill)
                        .stroke(Stroke::new(1.0_f32, p.border_for(theme::ACCENT)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(11, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                theme::glyph(ui, Icon::Alert, warn_ink);
                                ui.label(
                                    design::semibold("The activity brief has changed", 13.0_f32)
                                        .color(warn_ink),
                                );
                            });
                            ui.add_space(4.0_f32);
                            let need = s(&activity["body"], "original_need");
                            if !need.trim().is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(need).size(13.0_f32).color(body_ink),
                                    )
                                    .wrap(),
                                );
                            }
                            for amendment in activity["body"]["amendments"]
                                .as_array()
                                .into_iter()
                                .flatten()
                            {
                                let text = s(amendment, "text");
                                if !text.trim().is_empty() {
                                    ui.add_space(2.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(text).size(13.0_f32).color(body_ink),
                                        )
                                        .wrap(),
                                    );
                                }
                            }
                            ui.add_space(6.0_f32);
                            if theme::tinted_btn(ui, "Use this brief for my draft", theme::ACCENT)
                                .clicked()
                            {
                                proposal.brief = current.clone();
                            }
                        });
                }
                let missing_fields = [&proposal.title, &proposal.scope, &proposal.terms]
                    .iter()
                    .any(|field| field.trim().is_empty());
                let ready = open && proposal.brief == current && !missing_fields;
                ui.add_space(10.0_f32);
                let mut command = None;
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0_f32;
                        let submitted = ui
                            .add_enabled_ui(ready, |ui| theme::primary_btn(ui, "Publish terms"))
                            .inner
                            .clicked();
                        if submitted {
                            command = Some(Command::ProposeAgreement {
                                work: self.work.clone(),
                                proposal: proposal.clone(),
                            });
                        }
                        if !ready {
                            let hint = if !open {
                                "Switch to the original operator on an open activity to publish."
                            } else if proposal.brief != current {
                                "Accept the updated brief above before publishing."
                            } else {
                                "Complete Title, Scope, and Terms to publish."
                            };
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(hint).size(12.0_f32).color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        }
                    });
                });
                command
            }
            Draft::Position {
                edition,
                previous,
                choice,
                reason,
                scope,
                terms,
                can_withdraw,
                withdrawal_only,
            } => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                    ui.add(
                        egui::Label::new(design::semibold(&self.subject, 16.0_f32).color(p.text))
                            .wrap(),
                    );
                    design::pill_tag(
                        ui,
                        &format!("Edition {}", version(edition)),
                        theme::ACCENT,
                        true,
                        false,
                    );
                });
                ui.add_space(6.0_f32);
                egui::CollapsingHeader::new(
                    design::semibold("Read the terms", 13.0_f32).color(p.text),
                )
                .default_open(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.85_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(design::caption("Scope", p.muted));
                            ui.add_space(2.0_f32);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(scope.as_str())
                                        .size(13.0_f32)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(6.0_f32);
                            design::divider_h(ui);
                            ui.add_space(6.0_f32);
                            ui.label(design::caption("Terms", p.muted));
                            ui.add_space(2.0_f32);
                            ui.scope(|ui| {
                                ui.style_mut().text_styles.insert(
                                    egui::TextStyle::Body,
                                    egui::FontId::proportional(14.0_f32),
                                );
                                ui.style_mut().text_styles.insert(
                                    egui::TextStyle::Monospace,
                                    egui::FontId::monospace(13.0_f32),
                                );
                                document::message_markdown(ui, terms.as_str());
                            });
                        });
                });
                ui.add_space(8.0_f32);
                ui.label(design::caption("Position", p.muted));
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 6.0_f32);
                    if !*withdrawal_only {
                        position_card(
                            ui,
                            choice,
                            Position::Endorse,
                            "✓ Endorse",
                            "Agree to these terms",
                            theme::GREEN,
                            open,
                        );
                        position_card(
                            ui,
                            choice,
                            Position::Dissent,
                            "× Dissent",
                            "Record an objection",
                            PURPLE,
                            open,
                        );
                    }
                    if *can_withdraw {
                        position_card(
                            ui,
                            choice,
                            Position::Withdraw,
                            "− Withdraw",
                            "Remove standing position",
                            p.muted,
                            open,
                        );
                    }
                });
                ui.add_space(8.0_f32);
                ui.label(design::caption("Reason", p.muted));
                ui.add_space(3.0_f32);
                multiline(
                    ui,
                    reason,
                    3,
                    "Explain why you are endorsing, dissenting from, or withdrawing from this edition…",
                );
                let ready = open && choice.is_some() && !reason.trim().is_empty();
                ui.add_space(10.0_f32);
                let mut command = None;
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0_f32;
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                theme::primary_btn(ui, "Sign this position")
                            })
                            .inner
                            .clicked()
                        {
                            if let Some(position) = *choice {
                                command = Some(Command::AgreementPosition {
                                    work: self.work.clone(),
                                    response: Response {
                                        agreement: edition.clone(),
                                        previous: previous.clone(),
                                        position,
                                        reason: reason.clone(),
                                    },
                                });
                            }
                        }
                        if !ready {
                            let hint = if !open {
                                "Switch to the original operator on an open activity to sign."
                            } else if choice.is_none() {
                                "Choose a position and enter your reason to sign."
                            } else {
                                "Enter your reason before signing."
                            };
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(hint).size(12.0_f32).color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        }
                    });
                });
                command
            }
        }
    }
}

fn position_card(
    ui: &mut Ui,
    current: &mut Option<Position>,
    value: Position,
    title: &str,
    subtitle: &str,
    tone: Color32,
    enabled: bool,
) {
    let enabled = enabled && ui.is_enabled();
    let p = theme::palette(ui);
    let selected = *current == Some(value);
    let rest_fill = if selected {
        if tone == p.muted {
            p.selection
        } else {
            p.wash(tone)
        }
    } else {
        p.panel
    };
    let title_col = if selected {
        p.ink_on(tone, rest_fill)
    } else {
        p.text
    };
    let sub_col = if selected {
        p.ink_on(p.muted, rest_fill)
    } else {
        p.muted
    };
    ui.push_id(("agreement-pos-card", title), |ui| {
        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let frame = egui::Frame::new()
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(11, 7))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0_f32;
                    ui.add(
                        egui::Label::new(design::semibold(title, 13.0_f32).color(title_col))
                            .selectable(false),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(subtitle).size(11.0_f32).color(sub_col))
                            .selectable(false),
                    );
                });
            });
        let rect = frame.response.rect;
        let id = ui.make_persistent_id(("agreement-pos-hit", title));
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let mut resp = ui.interact(rect, id, sense);
        if enabled {
            resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let hovered = enabled && (resp.hovered() || resp.has_focus());
        let fill = if selected {
            rest_fill
        } else if hovered {
            p.hover
        } else {
            p.panel
        };
        let border = if resp.has_focus() {
            Stroke::new(1.5_f32, p.ink_on(tone, fill))
        } else if selected {
            Stroke::new(
                1.25_f32,
                if tone == p.muted {
                    p.border.lerp_to_gamma(p.text, 0.45_f32)
                } else {
                    p.border_for(tone)
                },
            )
        } else if hovered {
            Stroke::new(1.0_f32, p.border_for(tone))
        } else {
            Stroke::new(0.9_f32, p.border)
        };
        let corner = egui::CornerRadius::same(7);
        ui.painter().set(
            bg_slot,
            egui::Shape::Vec(vec![
                egui::epaint::RectShape::filled(rect, corner, fill).into(),
                egui::epaint::RectShape::stroke(rect, corner, border, egui::StrokeKind::Inside)
                    .into(),
            ]),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, selected, title)
        });
        if enabled && resp.clicked() {
            *current = Some(value);
        }
    });
}

fn single(ui: &mut Ui, text: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
}
fn multiline(ui: &mut Ui, text: &mut String, rows: usize, hint: &str) {
    ui.add(
        egui::TextEdit::multiline(text)
            .hint_text(hint)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
}
