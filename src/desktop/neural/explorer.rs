//! A local what-if appraisal. Its values belong only to this view.
use super::{data::Character, design, section, theme, title, RichText, Ui, PURPLE, TEAL};
use ai_personas::persona_model::{Appraisal, FeatureContract, FeatureValue};
use eframe::egui;
use std::collections::BTreeMap;

pub(super) struct Explorer {
    owner: String,
    axis: String,
    values: BTreeMap<String, f64>,
}
impl Default for Explorer {
    fn default() -> Self {
        Self {
            owner: String::new(),
            axis: "uncertainty".into(),
            values: BTreeMap::new(),
        }
    }
}
impl Explorer {
    pub(super) fn sync_from(&mut self, owner: &str, values: &BTreeMap<String, f64>) {
        self.owner = owner.to_owned();
        self.values = values.clone();
    }

    pub(super) fn values(&self) -> &BTreeMap<String, f64> {
        &self.values
    }

    pub(super) fn show(&mut self, ui: &mut Ui, character: &Character) {
        if self.owner != character.model.persona {
            self.values.clear();
            self.owner = character.model.persona.clone();
        }
        let contract = FeatureContract::standard();
        let p = theme::palette(ui);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(8.0_f32)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Single-axis appraisal");
                    design::pill_tag(ui, "Local preview · not recorded", PURPLE, false, true);
                });
                ui.add_space(2.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Change a situational input to preview the response locally. Your preview stays out of the persona’s history.",
                        )
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0_f32);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("preview-axis")
                        .selected_text(title(&self.axis))
                        .show_ui(ui, |ui| {
                            for axis in &contract.inputs {
                                ui.selectable_value(
                                    &mut self.axis,
                                    axis.id.clone(),
                                    title(&axis.id),
                                );
                            }
                        });
                    let mut known = self.values.contains_key(&self.axis);
                    if ui.checkbox(&mut known, "Known input").changed() {
                        if known {
                            self.values.insert(self.axis.clone(), 0.0);
                        } else {
                            self.values.remove(&self.axis);
                        }
                    }
                    if ui
                        .add_enabled(!self.values.is_empty(), egui::Button::new("Reset inputs"))
                        .clicked()
                    {
                        self.values.clear();
                    }
                });
                if let Some(axis) = contract.inputs.iter().find(|axis| axis.id == self.axis) {
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&axis.meaning)
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(8.0_f32);
                let mut opt_val = self
                    .values
                    .get(&self.axis)
                    .copied()
                    .filter(|v| v.is_finite())
                    .map(|v| v as f32);
                let fader_tone = match opt_val {
                    Some(v) if v < 0.0_f32 => theme::ACCENT,
                    _ => TEAL,
                };
                if design::bipolar_fader(
                    ui,
                    ("explorer-bipolar-fader", &self.axis),
                    &mut opt_val,
                    &title(&self.axis),
                    fader_tone,
                ) {
                    match opt_val {
                        Some(v) => {
                            self.values.insert(self.axis.clone(), f64::from(v));
                        }
                        None => {
                            self.values.remove(&self.axis);
                        }
                    }
                }
                ui.add_space(6.0_f32);
                let known = self
                    .values
                    .iter()
                    .map(|(k, v)| format!("{} {v:+.2}", title(k)))
                    .collect::<Vec<_>>();
                ui.add(
                    egui::Label::new(
                        RichText::new(if known.is_empty() {
                            "All inputs unknown (baseline)".to_owned()
                        } else {
                            known.join("  ·  ")
                        })
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    )
                    .wrap(),
                );
            });
        ui.add_space(12.0_f32);
        let appraisal = Appraisal {
            features: self
                .values
                .iter()
                .filter(|(_, v)| v.is_finite())
                .map(|(axis, v)| {
                    (
                        axis.clone(),
                        FeatureValue {
                            value: Some(*v),
                            evidence: Vec::new(),
                            interpretation: "Operator what-if preview".into(),
                        },
                    )
                })
                .collect(),
            reconsideration: None,
        };
        let current = match character.model.evaluate(&contract, &appraisal) {
            Ok(v) => v,
            Err(e) => {
                design::state_card(
                    ui,
                    design::StateKind::Error,
                    "Evaluation unavailable",
                    &e,
                    |_| {},
                );
                return;
            }
        };
        let previous = match &character.previous {
            Some(model) => match model.evaluate(&contract, &appraisal) {
                Ok(v) => v,
                Err(e) => {
                    design::state_card(
                        ui,
                        design::StateKind::Error,
                        "Comparison evaluation unavailable",
                        &e,
                        |_| {},
                    );
                    return;
                }
            },
            None => character.baseline.clone(),
        };
        let teal_ink = p.ink(TEAL);
        let purple_ink = p.ink(PURPLE);
        let muted = p.muted;
        egui::Frame::new()
            .fill(p.panel)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(8.0_f32)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                section(ui, "Forward response", "−1 to +1");
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(teal_ink, "● Active model");
                    ui.colored_label(
                        purple_ink,
                        if character.previous.is_some() {
                            "○ Previous model, same inputs"
                        } else {
                            "○ All-unknown baseline"
                        },
                    );
                });
                ui.add_space(8.0_f32);
                for axis in &contract.outputs {
                    let Some(cur_out) = current.outputs.get(&axis.id) else {
                        continue;
                    };
                    if !cur_out.value.is_finite() {
                        continue;
                    }
                    let value = cur_out.value as f32;
                    let old = previous
                        .outputs
                        .get(&axis.id)
                        .map(|o| o.value as f32)
                        .filter(|v| v.is_finite());
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(124.0_f32, 22.0_f32),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(124.0_f32);
                                ui.set_max_width(124.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title(&axis.id)).size(13.5_f32),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&axis.meaning);
                            },
                        );
                        let width = (ui.available_width() - 68.0_f32).clamp(44.0_f32, 540.0_f32);
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, 22.0_f32), egui::Sense::hover());
                        let y = rect.center().y;
                        let x = |v: f32| {
                            egui::lerp(
                                (rect.left() + 4.0_f32)..=(rect.right() - 4.0_f32),
                                0.5_f32 + v.clamp(-1.0_f32, 1.0_f32) * 0.5_f32,
                            )
                        };
                        let painter = ui.painter();
                        painter.line_segment(
                            [egui::pos2(x(-1.0_f32), y), egui::pos2(x(1.0_f32), y)],
                            egui::Stroke::new(1.0_f32, muted.gamma_multiply(0.45_f32)),
                        );
                        painter.line_segment(
                            [
                                egui::pos2(x(0.0_f32), y - 3.0_f32),
                                egui::pos2(x(0.0_f32), y + 3.0_f32),
                            ],
                            egui::Stroke::new(1.0_f32, muted),
                        );
                        if let Some(prev_val) = old {
                            painter.line_segment(
                                [egui::pos2(x(prev_val), y), egui::pos2(x(value), y)],
                                egui::Stroke::new(2.0_f32, teal_ink),
                            );
                            painter.circle_stroke(
                                egui::pos2(x(prev_val), y),
                                5.0_f32,
                                egui::Stroke::new(1.5_f32, purple_ink),
                            );
                        }
                        painter.circle_filled(egui::pos2(x(value), y), 3.0_f32, teal_ink);
                        let tip = match old {
                            Some(prev_val) => {
                                format!("Comparison {prev_val:+.4}    Active {value:+.4}")
                            }
                            None => format!("Active {value:+.4}"),
                        };
                        response.on_hover_text(tip);
                        ui.monospace(format!("{value:+.3}"));
                    });
                }
            });
    }
}
