//! Readable summaries of the existing accepted responsibility projection.
use super::super::design;
use super::*;
use eframe::egui::Stroke;

fn persona_hue(id: &str) -> Color32 {
    const HUES: [Color32; 6] = [
        theme::TEAL,
        theme::BLUE,
        theme::PURPLE,
        theme::ACCENT,
        theme::GREEN,
        theme::CORAL,
    ];
    let hash = id.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    HUES[(hash as usize) % HUES.len()]
}

fn panel_card(ui: &mut Ui, accent: Option<Color32>, add_contents: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        })
        .response;
    design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, accent, p, p.dark);
}

fn provenance_drawer(ui: &mut Ui, title: &str, value: &Value) {
    let p = theme::palette(ui);
    egui::CollapsingHeader::new(RichText::new(title).size(12.0_f32).color(p.muted))
        .default_open(false)
        .show(ui, |ui| {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.85_f32, p.hairline))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    json_view(ui, value);
                });
        });
}

impl App {
    fn persona_chip(&mut self, ui: &mut Ui, id: &str, size: f32) {
        let label = self.persona_label(id);
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
        design::persona_mark(ui, rect, &label, persona_hue(id));
        self.persona_link(ui, id);
    }

    pub(super) fn responsibilities(&mut self, ui: &mut Ui, snapshot: &Value) {
        let p = theme::palette(ui);
        let participants = models_at(snapshot, "participants");
        let accepted_count = participants
            .iter()
            .filter(|person| person["responsibility_accepted"] == true)
            .count();
        let proposals = snapshot["arrangement_proposals"]
            .as_object()
            .filter(|p| !p.is_empty());
        let proposal_count = proposals.map_or(0, serde_json::Map::len);
        let arrangements = snapshot["arrangements"]
            .as_object()
            .filter(|a| !a.is_empty());
        let arrangement_count = arrangements.map_or(0, serde_json::Map::len);
        let dependencies = models_at(snapshot, "dependencies");
        let gap_count = dependencies
            .iter()
            .filter(|d| d["accountability"]["Gap"].is_string())
            .count();

        ui.label(design::caption("Task projection  /  Current acceptance", p.muted));
        ui.add(
            egui::Label::new(design::display("Responsibilities", 24.0_f32).color(p.text)).wrap(),
        );
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
            design::pill_tag(
                ui,
                &format!("{accepted_count}/{} accepted", participants.len()),
                if accepted_count > 0 {
                    theme::GREEN
                } else {
                    p.muted
                },
                true,
                accepted_count > 0,
            );
            design::pill_tag(
                ui,
                &counted(proposal_count as u64, "proposal", "proposals"),
                if proposal_count > 0 {
                    theme::PURPLE
                } else {
                    p.muted
                },
                true,
                false,
            );
            design::pill_tag(
                ui,
                &counted(arrangement_count as u64, "arrangement", "arrangements"),
                if arrangement_count > 0 {
                    theme::TEAL
                } else {
                    p.muted
                },
                true,
                false,
            );
            design::pill_tag(
                ui,
                &counted(dependencies.len() as u64, "dependency", "dependencies"),
                if gap_count > 0 {
                    theme::ACCENT
                } else if !dependencies.is_empty() {
                    theme::BLUE
                } else {
                    p.muted
                },
                true,
                gap_count > 0,
            );
            if gap_count > 0 {
                design::pill_tag(
                    ui,
                    &counted(gap_count as u64, "accountability gap", "accountability gaps"),
                    theme::ACCENT,
                    false,
                    true,
                );
            }
        });
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(10.0_f32);

        let participant_meta = counted(participants.len() as u64, "participant", "participants");
        design::section_header(ui, "Current acceptance", Some(&participant_meta));
        if participants.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No participants recorded",
                "No participants are recorded in this task snapshot.",
                |_| {},
            );
        }
        for person in participants {
            let persona_id = s(person, "persona");
            let accepted = person["responsibility_accepted"] == true;
            let status_color = if accepted { theme::GREEN } else { p.muted };
            ui.push_id(persona_id, |ui| {
                panel_card(ui, Some(status_color), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                        self.persona_chip(ui, persona_id, 22.0_f32);
                        design::pill_tag(
                            ui,
                            if accepted {
                                "Accepted responsibility"
                            } else {
                                "No current acceptance"
                            },
                            status_color,
                            false,
                            accepted,
                        );
                    });
                    let acceptance = &person["acceptance"];
                    if !acceptance.is_null() {
                        ui.add_space(6.0_f32);
                        let terms = &acceptance["record"]["terms"];
                        theme::message_body(ui, s(terms, "exact_terms"));
                        ui.add_space(4.0_f32);
                        ui.label(
                            RichText::new(format!(
                                "Acceptance {} · mandate revision {}",
                                s(acceptance, "id"),
                                terms["mandate_revision"],
                            ))
                            .monospace()
                            .size(11.5_f32)
                            .color(p.muted),
                        );
                        ui.add_space(4.0_f32);
                        provenance_drawer(
                            ui,
                            "Outcomes, review roles & acceptance provenance",
                            acceptance,
                        );
                    }
                });
            });
            ui.add_space(7.0_f32);
        }

        ui.add_space(8.0_f32);
        design::section_header(ui, "Arrangement proposals", Some("AUTHORSHIP ≠ ADOPTION"));
        if let Some(proposals) = proposals {
            for (id, proposal) in proposals {
                let adopted = !proposal["adopted"].is_null();
                let tone = if adopted { theme::GREEN } else { theme::PURPLE };
                ui.push_id(("proposal", id), |ui| {
                    panel_card(ui, Some(tone), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                            ui.label(
                                RichText::new(id)
                                    .monospace()
                                    .size(12.5_f32)
                                    .strong()
                                    .color(p.text),
                            );
                            design::pill_tag(
                                ui,
                                if adopted {
                                    "Adopted"
                                } else {
                                    "No adoption recorded"
                                },
                                tone,
                                false,
                                !adopted,
                            );
                        });
                        ui.add_space(4.0_f32);
                        egui::CollapsingHeader::new(
                            RichText::new("Proposal details & proposed terms")
                                .size(12.5_f32)
                                .color(p.muted),
                        )
                        .default_open(!adopted)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                ui.label(
                                    RichText::new("Proposed by")
                                        .size(12.5_f32)
                                        .color(p.muted),
                                );
                                self.persona_chip(ui, s(&proposal["by"], "persona"), 20.0_f32);
                            });
                            ui.add_space(4.0_f32);
                            theme::message_body(ui, s(&proposal["terms"], "reason"));
                            if let Some(changes) = proposal["terms"]["changes"].as_object() {
                                for (persona, change) in changes {
                                    ui.add_space(5.0_f32);
                                    ui.push_id(persona, |ui| {
                                        egui::Frame::new()
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.85_f32, p.hairline))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(10, 7))
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        egui::vec2(6.0_f32, 3.0_f32);
                                                    ui.label(
                                                        RichText::new("Proposed terms for")
                                                            .size(12.0_f32)
                                                            .color(p.muted),
                                                    );
                                                    self.persona_chip(ui, persona, 18.0_f32);
                                                });
                                                ui.add_space(3.0_f32);
                                                theme::message_body(
                                                    ui,
                                                    s(&change["terms"], "exact_terms"),
                                                );
                                            });
                                    });
                                }
                            }
                            ui.add_space(5.0_f32);
                            provenance_drawer(
                                ui,
                                "Exact proposal, consent, decline & adoption records",
                                proposal,
                            );
                        });
                    });
                });
                ui.add_space(7.0_f32);
            }
        } else {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No arrangement proposals",
                "No arrangement proposals are recorded for this task.",
                |_| {},
            );
        }

        ui.add_space(10.0_f32);
        design::section_header(ui, "Adopted arrangements", Some("CURRENT & HISTORY"));
        if let Some(arrangements) = arrangements {
            for (id, arrangement) in arrangements {
                let current = snapshot["current_arrangement"].as_str() == Some(id);
                let tone = if current { theme::TEAL } else { p.muted };
                ui.push_id(("arrangement", id), |ui| {
                    panel_card(ui, Some(tone), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                            ui.label(
                                RichText::new(id)
                                    .monospace()
                                    .size(12.5_f32)
                                    .strong()
                                    .color(p.text),
                            );
                            design::pill_tag(
                                ui,
                                if current {
                                    "Current"
                                } else {
                                    "Accepted history"
                                },
                                tone,
                                false,
                                current,
                            );
                            design::pill_tag(
                                ui,
                                &format!("rev {}", arrangement["revision"]),
                                p.muted,
                                true,
                                false,
                            );
                        });
                        ui.add_space(4.0_f32);
                        egui::CollapsingHeader::new(
                            RichText::new("Arrangement summary & decision rule")
                                .size(12.5_f32)
                                .color(p.muted),
                        )
                        .default_open(current)
                        .show(ui, |ui| {
                            self.arrangement_summary(ui, arrangement);
                            ui.add_space(5.0_f32);
                            provenance_drawer(ui, "Exact arrangement & provenance", arrangement);
                        });
                    });
                });
                ui.add_space(7.0_f32);
            }
        } else {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No adopted arrangement",
                "No adopted arrangement is recorded for this task.",
                |_| {},
            );
        }

        ui.add_space(10.0_f32);
        let dep_meta = dependencies.len().to_string();
        design::section_header(ui, "Dependencies", Some(&dep_meta));
        if dependencies.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No task dependencies",
                "No task dependencies are recorded for this task.",
                |_| {},
            );
        }
        for (index, dependency) in dependencies.iter().enumerate() {
            let owner_opt = dependency["accountability"]["Owner"].as_str();
            let gap_opt = dependency["accountability"]["Gap"].as_str();
            let accent = if gap_opt.is_some() {
                Some(theme::ACCENT)
            } else if owner_opt.is_some() {
                Some(theme::GREEN)
            } else {
                None
            };
            ui.push_id(("dependency", index), |ui| {
                panel_card(ui, accent, |ui| {
                    if let Some(owner) = owner_opt {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                            design::pill_tag(ui, "Owned", theme::GREEN, false, true);
                            ui.label(
                                RichText::new("Recorded owner")
                                    .size(12.5_f32)
                                    .color(p.muted),
                            );
                            self.persona_chip(ui, owner, 20.0_f32);
                        });
                    } else if let Some(gap) = gap_opt {
                        let fill = p.wash(theme::ACCENT);
                        let warn_ink = p.ink_on(theme::ACCENT, fill);
                        egui::Frame::new()
                            .fill(fill)
                            .stroke(Stroke::new(0.9_f32, p.border_for(theme::ACCENT)))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    theme::glyph(ui, Icon::Alert, warn_ink);
                                    ui.label(
                                        RichText::new("Accountability gap")
                                            .size(12.5_f32)
                                            .strong()
                                            .color(warn_ink),
                                    );
                                });
                                ui.add_space(2.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(gap)
                                            .size(12.5_f32)
                                            .color(p.ink_on(p.text, fill)),
                                    )
                                    .wrap(),
                                );
                            });
                    } else {
                        ui.label(
                            RichText::new("Accountability is unavailable in this record.")
                                .size(12.5_f32)
                                .color(p.muted),
                        );
                    }
                    ui.add_space(5.0_f32);
                    provenance_drawer(ui, "Dependency reference & evidence", dependency);
                });
            });
            ui.add_space(7.0_f32);
        }

        if let Some(predecessor) = snapshot["predecessor"].as_str() {
            let available = models_at(&self.view.inspection, "works")
                .iter()
                .any(|work| s(work, "id") == predecessor);
            ui.add_space(4.0_f32);
            if ui
                .add_enabled_ui(!self.busy && available, |ui| {
                    theme::tinted_btn(
                        ui,
                        &format!("Predecessor task: {predecessor}"),
                        theme::BLUE,
                    )
                })
                .inner
                .clicked()
            {
                self.open_task(predecessor.to_owned(), 0, None);
            }
        }
        ui.add_space(10.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "A message records communication; acceptance records responsibility. Neither establishes that work is complete.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
    }

    fn arrangement_summary(&mut self, ui: &mut Ui, arrangement: &Value) {
        let p = theme::palette(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
            ui.label(
                RichText::new("Adoption recorded by")
                    .size(12.5_f32)
                    .color(p.muted),
            );
            self.persona_chip(ui, s(&arrangement["by"], "persona"), 20.0_f32);
        });
        if let Some(proposal) = arrangement["proposal"]["id"].as_str() {
            ui.label(
                RichText::new(format!(
                    "Proposal: {proposal} · revision {}",
                    arrangement["proposal"]["revision"]
                ))
                .size(12.5_f32)
                .color(p.text),
            );
        } else {
            ui.weak("Proposal reference unavailable in this record.");
        }

        let rule = &arrangement["decision_rule"];
        if rule.is_null() {
            ui.weak("No result decision rule established in this arrangement.");
        } else if let Some(persona) = rule["Designated"].as_str() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                ui.label(
                    RichText::new("Result decision rule: designated persona")
                        .size(12.5_f32)
                        .color(p.muted),
                );
                self.persona_chip(ui, persona, 20.0_f32);
            });
        } else if let (Some(minimum), Some(eligible)) = (
            rule["Quorum"]["minimum"].as_u64(),
            rule["Quorum"]["eligible"].as_array(),
        ) {
            ui.label(format!(
                "Result decision rule: quorum of {minimum} from {}",
                counted(eligible.len() as u64, "eligible persona", "eligible personas")
            ));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                ui.weak("Eligible:");
                for persona in eligible {
                    if let Some(persona) = persona.as_str() {
                        self.persona_chip(ui, persona, 18.0_f32);
                    } else {
                        ui.weak("Persona identity unavailable");
                    }
                }
            });
        } else {
            ui.weak("Unrecognized result decision rule; see the exact arrangement record.");
        }

        if let Some(acceptances) = arrangement["acceptances"].as_object() {
            if acceptances.is_empty() {
                ui.weak("No acceptance links in this arrangement record.");
            } else {
                ui.collapsing(
                    format!("Acceptance links at adoption ({})", acceptances.len()),
                    |ui| {
                        ui.weak("Includes unchanged contributions. These links retain their adoption-time identities.");
                        for (persona, acceptance) in acceptances {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                self.persona_chip(ui, persona, 18.0_f32);
                                ui.label(
                                    RichText::new(format!(
                                        "Acceptance: {}",
                                        acceptance
                                            .as_str()
                                            .unwrap_or("record identity unavailable")
                                    ))
                                    .size(12.5_f32)
                                    .color(p.muted),
                                );
                            });
                        }
                    },
                );
            }
        } else {
            ui.weak("Acceptance links unavailable in this record.");
        }

        if let Some(consents) = arrangement["consents"].as_object() {
            if consents.is_empty() {
                ui.weak("No consents in this arrangement record.");
            } else {
                ui.collapsing(
                    format!("Consents recorded for adoption ({})", consents.len()),
                    |ui| {
                        ui.weak("Each consent binds the participant's acceptance before this arrangement.");
                        for (persona, consent) in consents {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                self.persona_chip(ui, persona, 18.0_f32);
                                ui.label(
                                    RichText::new(format!(
                                        "Prior acceptance: {}",
                                        consent["acceptance"]
                                            .as_str()
                                            .unwrap_or("record identity unavailable")
                                    ))
                                    .size(12.5_f32)
                                    .color(p.muted),
                                );
                            });
                        }
                    },
                );
            }
        } else {
            ui.weak("Consent records unavailable in this record.");
        }
    }
}
