//! Character Atlas is a read-only ensemble view. Verification runs off the UI
//! thread and is invalidated by identity changes, not every live stream byte.
use super::*;
use ai_personas::neural::revision_uses::atlas::{self as model, Atlas, Values};
use std::{path::Path, sync::mpsc::TryRecvError};
mod portrait;

#[derive(Clone, PartialEq)]
struct Key {
    identities: Vec<String>,
    inputs: Values,
    decision: Option<String>,
}

#[derive(Default)]
pub(super) struct Panel {
    loaded: Option<Key>,
    result: Option<Result<Atlas, String>>,
    pending: Option<(Key, mpsc::Receiver<Result<Atlas, String>>)>,
    inputs: Values,
    draft: Values,
    decision: Option<String>,
    editing: bool,
    input_axis: usize,
    focus: usize,
    hidden: BTreeSet<String>,
    people_filter: String,
    // Absence follows the active epoch, including after a live switch.
    epochs: BTreeMap<String, u64>,
}

enum Action {
    Lab,
    Profile(String),
    Generation(String, String),
    Inspect(String),
}

impl App {
    pub(super) fn character_atlas(&mut self, ui: &mut Ui) {
        let people = self.snapshot.status["personas"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let action = egui::ScrollArea::vertical()
            .id_salt("character-atlas")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.atlas.show(ui, &self.root, people, &self.home_index)
            })
            .inner;
        match action {
            Some(Action::Lab) => self.layout.editor = Editor::Character,
            Some(Action::Profile(id)) => self.show_person(&id),
            Some(Action::Generation(owner, change)) => {
                self.open_generation(ui.ctx(), owner, change, None)
            }
            Some(Action::Inspect(reference)) => self.open_resource(ui.ctx(), reference),
            None => {}
        }
    }
}

impl Panel {
    pub(super) fn use_decision(&mut self, decision: String, owner: String, epoch: u64) {
        self.hidden.remove(&owner);
        self.epochs.insert(owner, epoch);
        self.decision = Some(decision);
        self.inputs.clear();
        self.draft.clear();
        self.editing = false;
    }

    fn refresh(&mut self, ctx: &egui::Context, root: &Path, key: Key) {
        if let Some((loading, rx)) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => {
                    Err("The character history reader stopped.".into())
                }
                Err(TryRecvError::Empty) => return,
            };
            if *loading == key {
                self.loaded = Some(key.clone());
                self.result = Some(result);
            }
            self.pending = None;
        }
        if self.loaded.as_ref() == Some(&key) {
            return;
        }
        self.result = None;
        self.loaded = None;
        let (tx, rx) = mpsc::channel();
        let (root, ctx, inputs) = (root.to_owned(), ctx.clone(), key.inputs.clone());
        let decision = key.decision.clone();
        self.pending = Some((key, rx));
        std::thread::spawn(move || {
            let result = data::open(&root).and_then(|db| match decision {
                Some(reference) => model::from_decision(&db, &[], &reference),
                None => model::inspect(&db, &[], &inputs),
            });
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        people: &[Value],
        works: &home_index::Index,
    ) -> Option<Action> {
        let mut action = None;
        let contract = FeatureContract::standard();
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("← Character Lab").clicked() {
                action = Some(Action::Lab);
            }
            eyebrow(ui, "Ensemble study");
        });
        ui.add_space(5.);
        ui.label(design::display("Character Atlas", 38.));
        ui.label("Compare each persona with their first model, on the same situation.");
        ui.add_space(12.);
        self.controls(ui, &contract, people);
        let key = Key {
            identities: people
                .iter()
                .map(|p| s(&p["reference"], "digest").to_owned())
                .collect(),
            inputs: self.inputs.clone(),
            decision: self.decision.clone(),
        };
        self.refresh(ui.ctx(), root, key.clone());
        ui.add_space(14.);
        // Never show the old chart under the label of a new situation.
        if self.loaded.as_ref() != Some(&key) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking adopted models…");
            });
            return action;
        }
        let report = match self.result.as_ref()? {
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.button("Retry").clicked() {
                    self.loaded = None;
                }
                return action;
            }
            Ok(data) => data,
        };
        if let Some(source) = &report.source {
            ui.horizontal_wrapped(|ui| {
                eyebrow(ui, "Received input");
                ui.strong(format!(
                    "{} · epoch {} · {}",
                    source.owner,
                    source.epoch,
                    title(&source.basis)
                ));
                if ui
                    .link("Recorded choice")
                    .on_hover_text(&source.decision)
                    .clicked()
                {
                    action = Some(Action::Inspect(source.decision.clone()));
                }
                if ui
                    .link("Provider receipt")
                    .on_hover_text(&source.provider_receipt)
                    .clicked()
                {
                    action = Some(Action::Inspect(source.provider_receipt.clone()));
                }
            });
            if let Some(work) = works.activity(&source.work) {
                ui.small(excerpt(&work.title, 120))
                    .on_hover_text(&work.title);
            }
            let inputs = if report.inputs.is_empty() {
                "All inputs unknown".into()
            } else {
                report
                    .inputs
                    .iter()
                    .map(|(id, v)| format!("{} {v:+}", title(id)))
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            };
            ui.label(inputs);
            ui.small("Only the source persona at the named epoch received this input in that decision. Other portraits are local comparisons.");
            ui.add_space(8.);
        }
        let visible: Vec<_> = report
            .people
            .iter()
            .filter(|e| !self.hidden.contains(&e.owner))
            .collect();
        if visible.is_empty() {
            ui.label(if report.people.is_empty() {
                "No personas yet. Choose + New → Persona to add a starting profile."
            } else {
                "No portraits selected."
            });
            if !report.people.is_empty() && ui.button("Show everyone").clicked() {
                self.hidden.clear();
            }
            return action;
        }
        // Ensemble 12-axis Compass Overlay + Divergence Spread
        let overlay_series: Vec<(&str, Color32, &BTreeMap<String, f64>, u64)> = visible
            .iter()
            .filter_map(|entry| {
                let model::Reading::Available { profile, epochs } = &entry.reading else {
                    return None;
                };
                let chosen = self
                    .epochs
                    .get(&entry.owner)
                    .copied()
                    .and_then(|n| epochs.iter().find(|e| e.epoch == n))
                    .or_else(|| epochs.last())?;
                Some((
                    profile.label.as_str(),
                    persona_color(&entry.owner),
                    &chosen.inclinations,
                    chosen.epoch,
                ))
            })
            .collect();
        if overlay_series.len() >= 2 {
            let p = theme::palette(ui);
            let mut focus = self
                .focus
                .min(contract.outputs.len().saturating_sub(1));
            card(ui).corner_radius(10).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "Ensemble character compass overlay");
                    for &(name, hue, _, ep) in &overlay_series {
                        theme::badge(ui, &format!("{name} · E{ep}"), p.ink(hue));
                    }
                });
                ui.add_space(6.0_f32);
                let radar_series: Vec<(&str, Color32, &BTreeMap<String, f64>)> = overlay_series
                    .iter()
                    .map(|&(name, hue, map, _)| (name, hue, map))
                    .collect();
                let mut spreads: Vec<(
                    usize,
                    &str,
                    &str,
                    f64,
                    &str,
                    Color32,
                    f64,
                    &str,
                    Color32,
                    f64,
                )> = contract
                    .outputs
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, axis)| {
                        let mut hi = ("", p.muted, f64::NEG_INFINITY);
                        let mut lo = ("", p.muted, f64::INFINITY);
                        for &(name, hue, map, _) in &overlay_series {
                            let v = map.get(&axis.id).copied().unwrap_or(0.0);
                            if v > hi.2 {
                                hi = (name, hue, v);
                            }
                            if v < lo.2 {
                                lo = (name, hue, v);
                            }
                        }
                        let spread = hi.2 - lo.2;
                        spread.is_finite().then_some((
                            idx,
                            axis.id.as_str(),
                            axis.meaning.as_str(),
                            spread,
                            hi.0,
                            hi.1,
                            hi.2,
                            lo.0,
                            lo.1,
                            lo.2,
                        ))
                    })
                    .collect();
                spreads.sort_by(|a, b| b.3.total_cmp(&a.3));

                let draw_radar = |ui: &mut Ui, focus: &mut usize| {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width().min(360.0_f32), 218.0_f32),
                        egui::Sense::click(),
                    );
                    let painter = ui.painter_at(rect);
                    let center = rect.center();
                    let radius = 82.0_f32;
                    ecosystem::paint_overlay_radar(
                        &painter,
                        center,
                        radius,
                        &contract,
                        &radar_series,
                        p,
                    );
                    // Spotlight spoke highlight synced with the focused axis
                    let n = contract.outputs.len().max(1);
                    let focus_angle = std::f32::consts::TAU * (*focus as f32) / (n as f32)
                        - std::f32::consts::FRAC_PI_2;
                    let tip = center
                        + egui::vec2(focus_angle.cos() * radius, focus_angle.sin() * radius);
                    let accent_ink = p.ink(theme::ACCENT);
                    painter.line_segment(
                        [center, tip],
                        Stroke::new(1.5_f32, accent_ink.gamma_multiply(0.65)),
                    );
                    painter.circle_stroke(tip, 4.2_f32, Stroke::new(1.4_f32, accent_ink));

                    let axis_at = |pos: egui::Pos2| -> Option<usize> {
                        let delta = pos - center;
                        if delta.length() < 12.0_f32 {
                            return None;
                        }
                        let raw = delta.y.atan2(delta.x) + std::f32::consts::FRAC_PI_2;
                        let norm = raw.rem_euclid(std::f32::consts::TAU);
                        Some(((norm / std::f32::consts::TAU) * n as f32).round() as usize % n)
                    };
                    if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
                        if let Some(idx) = axis_at(pos) {
                            *focus = idx;
                        }
                    }
                    if let Some(pos) = resp.hover_pos() {
                        if let Some(idx) = axis_at(pos) {
                            let ax = &contract.outputs[idx];
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}\n{}\nClick to spotlight across every portrait below",
                                    title(&ax.id),
                                    ax.meaning
                                ));
                        }
                    }
                };
                let draw_spread = |ui: &mut Ui, focus: &mut usize| {
                    section(
                        ui,
                        "Widest trait separation on this situation",
                        "Max − Min · click to spotlight",
                    );
                    let teal_ink = p.ink(TEAL);
                    let dark = ui.visuals().dark_mode;
                    for &(axis_idx, ax, meaning, spread, hi_name, hi_hue, hi_v, lo_name, lo_hue, lo_v) in
                        spreads.iter().take(5)
                    {
                        ui.push_id(axis_idx, |ui| {
                            let selected = *focus == axis_idx;
                            let fill = if selected {
                                p.panel.lerp_to_gamma(
                                    teal_ink,
                                    if dark { 0.16 } else { 0.10 },
                                )
                            } else {
                                p.field
                            };
                            let edge = if selected {
                                teal_ink.gamma_multiply(0.65)
                            } else {
                                p.border.gamma_multiply(0.6)
                            };
                            let row = egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0_f32, edge))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(9, 5))
                                .show(ui, |ui| {
                                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(title(ax))
                                                .strong()
                                                .color(if selected { teal_ink } else { p.text }),
                                        );
                                        theme::badge(ui, &format!("Δ {spread:.2}"), TEAL);
                                        if selected {
                                            theme::badge(ui, "Spotlight", theme::ACCENT);
                                        }
                                        ui.label(
                                            RichText::new(format!("{hi_name} {hi_v:+.2}"))
                                                .small()
                                                .color(p.ink(hi_hue)),
                                        );
                                        ui.label(RichText::new("vs").small().color(p.muted));
                                        ui.label(
                                            RichText::new(format!("{lo_name} {lo_v:+.2}"))
                                                .small()
                                                .color(p.ink(lo_hue)),
                                        );
                                    });
                                })
                                .response;
                            let button = ui
                                .interact(
                                    row.rect,
                                    ui.id().with("spread-axis"),
                                    egui::Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{meaning}\nClick to spotlight {} across every portrait below",
                                    title(ax)
                                ));
                            button.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    selected,
                                    title(ax),
                                )
                            });
                            if button.hovered() || button.has_focus() {
                                ui.painter().rect_stroke(
                                    row.rect,
                                    6.0_f32,
                                    Stroke::new(
                                        1.2_f32,
                                        if selected { teal_ink } else { p.accent },
                                    ),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if selected {
                                let r = row.rect;
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(r.left() + 1.0_f32, r.top() + 4.0_f32),
                                        egui::pos2(r.left() + 3.5_f32, r.bottom() - 4.0_f32),
                                    ),
                                    1.5_f32,
                                    teal_ink,
                                );
                            }
                            if button.clicked() {
                                *focus = axis_idx;
                            }
                        });
                        ui.add_space(3.0_f32);
                    }
                    ui.add_space(4.0_f32);
                    ui.small("Each persona maintains its own distinct numerical network rather than converging to one uniform average.");
                };
                if ui.available_width() >= 700.0_f32 {
                    ui.columns(2, |cols| {
                        draw_radar(&mut cols[0], &mut focus);
                        draw_spread(&mut cols[1], &mut focus);
                    });
                } else {
                    draw_radar(ui, &mut focus);
                    ui.add_space(8.0_f32);
                    draw_spread(ui, &mut focus);
                }
            });
            self.focus = focus;
            ui.add_space(12.0_f32);
        }
        ui.horizontal_wrapped(|ui| {
            eyebrow(ui, "Model signatures");
            ui.small(
                "Hollow marks: first model   ·   Solid line: chosen epoch   ·   Scale: −1 to +1",
            );
        });
        ui.add_space(5.);
        let cols = ((ui.available_width() / 268.).floor() as usize).clamp(1, visible.len());
        for group in visible.chunks(cols) {
            ui.columns(cols, |columns| {
                for (entry, column) in group.iter().zip(columns) {
                    column.push_id(&entry.owner, |ui| {
                        let selected = self.epochs.get(&entry.owner).copied();
                        let (choice, result) = portrait::show(
                            ui,
                            entry,
                            persona_color(&entry.owner),
                            &contract,
                            &mut self.focus,
                            selected,
                            report.source.as_ref(),
                        );
                        if let Some(epoch) = choice {
                            self.epochs.insert(entry.owner.clone(), epoch);
                        } else {
                            self.epochs.remove(&entry.owner);
                        }
                        if result.is_some() {
                            action = result;
                        }
                    });
                }
            });
            ui.add_space(9.);
        }
        ui.small("These are inclinations, not measures of skill or improvement. To compare a situation someone actually encountered, choose Inspect decisions → Use situation in Atlas.");
        action
    }

    fn controls(&mut self, ui: &mut Ui, contract: &FeatureContract, people: &[Value]) {
        card(ui).fill(theme::palette(ui).header).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                eyebrow(ui, "Shared situation");
                if self.decision.is_some() {
                    ui.strong("From a recorded decision");
                    if ui.button("Return to all unknown").clicked() {
                        self.decision = None;
                    }
                    return;
                }
                ui.strong(input_label(&self.inputs));
                if ui
                    .button(if self.editing {
                        "Close editor"
                    } else {
                        "Edit inputs…"
                    })
                    .clicked()
                {
                    self.editing = !self.editing;
                    self.draft = self.inputs.clone();
                }
                if !self.inputs.is_empty() && ui.small_button("All unknown").clicked() {
                    self.inputs.clear();
                    self.draft.clear();
                    self.editing = false;
                }
            });
            if self.editing {
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("input-axis")
                        .selected_text(title(&contract.inputs[self.input_axis].id))
                        .show_ui(ui, |ui| {
                            for (index, axis) in contract.inputs.iter().enumerate() {
                                ui.selectable_value(&mut self.input_axis, index, title(&axis.id))
                                    .on_hover_text(&axis.meaning);
                            }
                        });
                    let id = &contract.inputs[self.input_axis].id;
                    let mut known = self.draft.contains_key(id);
                    if ui.checkbox(&mut known, "Known value").changed() {
                        if known {
                            self.draft.insert(id.clone(), 0.);
                        } else {
                            self.draft.remove(id);
                        }
                    }
                    if let Some(value) = self.draft.get_mut(id) {
                        ui.add(
                            egui::Slider::new(value, -1.0..=1.0)
                                .step_by(0.01)
                                .text("Value"),
                        );
                    }
                });
                ui.small(&contract.inputs[self.input_axis].meaning);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(theme::primary("Apply situation")).clicked() {
                        self.inputs = self.draft.clone();
                        self.editing = false;
                    }
                    ui.small(format!("Preview: {}", input_label(&self.draft)));
                });
            }
            ui.add_space(5.);
            ui.horizontal_wrapped(|ui| {
                ui.label("Spotlight");
                egui::ComboBox::from_id_salt("output-axis")
                    .selected_text(title(&contract.outputs[self.focus].id))
                    .show_ui(ui, |ui| {
                        for (index, axis) in contract.outputs.iter().enumerate() {
                            ui.selectable_value(&mut self.focus, index, title(&axis.id))
                                .on_hover_text(&axis.meaning);
                        }
                    });
                egui::containers::menu::MenuButton::new("Choose people…")
                    .config(
                        egui::containers::menu::MenuConfig::new()
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    )
                    .ui(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.people_filter)
                                .hint_text("Find name or ID")
                                .desired_width(180.),
                        );
                        ui.horizontal(|ui| {
                            if ui.small_button("Show everyone").clicked() {
                                self.hidden.clear();
                            }
                            if ui.small_button("Clear selection").clicked() {
                                self.hidden
                                    .extend(people.iter().map(|p| s(&p["body"], "id").to_owned()));
                            }
                        });
                        let find = self.people_filter.to_lowercase();
                        egui::ScrollArea::vertical()
                            .max_height(240.)
                            .show(ui, |ui| {
                                for person in people {
                                    let b = &person["body"];
                                    let id = s(b, "id");
                                    let name = s(b, "label");
                                    if !find.is_empty()
                                        && !id.to_lowercase().contains(&find)
                                        && !name.to_lowercase().contains(&find)
                                    {
                                        continue;
                                    }
                                    ui.push_id(id, |ui| {
                                        let mut shown = !self.hidden.contains(id);
                                        if ui
                                            .checkbox(&mut shown, s(b, "label"))
                                            .on_hover_text(id)
                                            .changed()
                                        {
                                            if shown {
                                                self.hidden.remove(id);
                                            } else {
                                                self.hidden.insert(id.into());
                                            }
                                        }
                                    });
                                }
                            });
                    });
            });
            ui.small(&contract.outputs[self.focus].meaning);
        });
    }
}

fn input_label(values: &Values) -> String {
    if values.is_empty() {
        return "All inputs unknown".into();
    }
    values
        .iter()
        .map(|(id, value)| format!("{} {value:+.2}", title(id)))
        .collect::<Vec<_>>()
        .join("  ·  ")
}
