use super::*;
use ai_personas::persona_model::Evaluation;

mod appraisal;
mod cathedral;
mod compass;
mod data_cache;
mod evolution;
mod follow_ups;
mod stance;
mod vad;
mod what_if;

use appraisal::Basis;
use compass::{paint_hero_compass, resolve_hero_e1_eval};
pub(super) use data_cache::InputView;
pub(super) use super::geom::{
    cubic_bezier_point, paint_arc, paint_bezier_arrowhead, point_to_bezier_dist_sq,
    sample_bezier_into,
};
pub(super) use super::radar::standard_contract as fast_contract;
use stance::{parse_poles, show_poles_strip, LatestStance};
use vad::{estimate_vad_meter_height, show_mind_stage_vad_meter};
use what_if::{resolve_what_if_eval, WhatIfSynthState};

fn scroll_or_inline<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    split: bool,
    max_height: Option<f32>,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    if split {
        let mut area = egui::ScrollArea::vertical().id_salt(id);
        if let Some(h) = max_height {
            area = area.max_height(h);
        }
        area.show(ui, draw).inner
    } else {
        ui.push_id(id, draw).inner
    }
}

const GHOST_BRONZE: Color32 = Color32::from_rgb(196, 152, 108);

fn bezier_bounds(ctrl: [egui::Pos2; 4]) -> [f32; 4] {
    let mut min_x = ctrl[0].x;
    let mut max_x = ctrl[0].x;
    let mut min_y = ctrl[0].y;
    let mut max_y = ctrl[0].y;
    for pt in &ctrl[1..] {
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
        min_y = min_y.min(pt.y);
        max_y = max_y.max(pt.y);
    }
    [min_x, max_x, min_y, max_y]
}

fn tip_badge(ui: &mut Ui, text: &str, color: Color32, tip: Option<&str>) {
    let p = theme::palette(ui);
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.10_f32);
    let ink = p.ink_on(color, fill);
    let rich = RichText::new(text).size(theme::SMALL_TEXT).color(ink);
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.28_f32)))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(6);
    let text_size = egui::WidgetText::from(rich.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size();
    let natural = text_size + frame.total_margin().sum();
    let max_width = ui.available_width().max(40.0_f32);
    let capped = natural.x > max_width;
    let desired = egui::vec2(natural.x.min(max_width), natural.y);
    let inner = ui
        .allocate_ui_with_layout(
            desired,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                frame.show(ui, |ui| {
                    ui.add(
                        egui::Label::new(rich)
                            .wrap_mode(if capped {
                                egui::TextWrapMode::Truncate
                            } else {
                                egui::TextWrapMode::Extend
                            })
                            .selectable(false),
                    )
                })
            },
        )
        .inner;
    if let Some(tip) = tip {
        inner.response.union(inner.inner).on_hover_text(tip);
    } else if capped {
        inner.response.union(inner.inner).on_hover_text(text);
    }
}

fn freshness_pill(ui: &mut Ui, age: u64) {
    if age == 0 {
        tip_badge(
            ui,
            "Fresh appraisal",
            TEAL,
            Some("Recorded with 0 subsequent accepted decisions"),
        );
    } else {
        let turns = if age == 1 {
            "1 turn ago".to_owned()
        } else {
            format!("{age} turns ago")
        };
        let tip = format!(
            "{} accepted since this situational appraisal was recorded",
            counted(age, "decision", "decisions")
        );
        tip_badge(
            ui,
            &format!("Reused · {turns}"),
            theme::palette(ui).amber,
            Some(&tip),
        );
    }
}

fn output_meaning<'a>(contract: &'a FeatureContract, axis: &str) -> Option<&'a str> {
    contract
        .outputs
        .iter()
        .find(|a| a.id == axis)
        .map(|a| a.meaning.as_str())
}

fn disposition_color(kind: &str, p: theme::Palette) -> Color32 {
    match kind {
        "supported" | "confirmed" | "adopted" | "change" | "activate" | "consistent" => TEAL,
        "trial" | "observed" | "practice" | "practice_observed" | "assessed" | "next_time"
        | "revisit" => PURPLE,
        "refuted" | "rejected" | "regressed" | "contrary" | "rollback" | "closed" => theme::ACCENT,
        "defer" | "deferred" | "open" | "undecided" | "investigating" | "awaiting_evidence" => {
            theme::BLUE
        }
        "uncertain" | "inconclusive" => p.amber,
        _ => p.muted,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum NetworkNode {
    Input(usize),
    Hidden(usize),
    Output(usize),
}

impl App {
    fn appraisal_origin(&mut self, ui: &mut Ui, compact: bool) {
        let key = (self.work.clone(), self.persona.clone());
        let part = self.participation(&self.persona);
        let provenance = self.snapshot.appraisal_provenance.get(&key);
        let opened = ui
            .push_id(("appraisal-origin", &key), |ui| {
                appraisal::panel(ui, &part, provenance, compact, |id| {
                    self.label(id).to_owned()
                })
            })
            .inner;
        if let Some(reference) = opened {
            self.open_resource(ui.ctx(), reference);
        }
    }

    fn character_view_options(&mut self, ui: &mut Ui) {
        self.sync_character_input(ui);
        let manual_id = egui::Id::new((
            "character-input-manual",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let mut manual_click = false;
        for (view, label, tip) in [
            (
                InputView::Next,
                "Next",
                "Evaluate using the next scheduled decision input for this activity",
            ),
            (
                InputView::Recorded,
                "Recorded",
                "Evaluate using the latest saved contextual appraisal for this activity",
            ),
            (
                InputView::Baseline,
                "Baseline",
                "Evaluate the active model with all appraisal inputs unknown",
            ),
        ] {
            let resp = ui
                .selectable_value(&mut self.character_input, view, label)
                .on_hover_text(tip);
            if resp.clicked() || resp.changed() {
                manual_click = true;
            }
        }
        if manual_click {
            ui.data_mut(|data| data.insert_temp(manual_id, self.character_input));
        }
    }

    pub(super) fn character(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = p.dark;
        let work_filter_owned = (!self.work.is_empty()).then(|| self.work.clone());

        // --- ROW 1: Compact 40px Blender Studio Mind Control Ribbon ---
        let mut toggle_appraisal_drawer = false;
        let appraisal_drawer_id = egui::Id::new((
            "mind-studio-appraisal-drawer",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let drawer_open = ui
            .data(|d| d.get_temp::<bool>(appraisal_drawer_id))
            .unwrap_or(false);

        let key = (self.work.clone(), self.persona.clone());
        let part = self.participation(&self.persona);
        let provenance = self.snapshot.appraisal_provenance.get(&key);
        let observed_basis = Basis::observed(&part, provenance);
        let reconsider_due = provenance.is_some_and(|v| v["reconsideration"]["due"] == true);

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    // Persona switcher: compact popup when > 4 personas, inline pills when <= 4 (zero JSON clones!)
                    let personas = self.records("personas");
                    let mut picked_persona: Option<String> = None;
                    if personas.len() > 4 {
                        let sel_rec = personas.iter().find(|r| s(&r["body"], "id") == self.persona);
                        let sel_label = sel_rec
                            .map(|r| s(&r["body"], "label"))
                            .filter(|l| !l.is_empty())
                            .unwrap_or_else(|| self.label(&self.persona))
                            .to_owned();
                        let sel_ep = sel_rec
                            .and_then(|r| r["body"]["epoch"].as_u64())
                            .unwrap_or(0);
                        let raw_hue = self.color(&self.persona);
                        let btn_fill = p.selection;
                        let btn_stroke = Stroke::new(
                            1.1_f32,
                            p.ink_on(raw_hue, btn_fill).gamma_multiply(0.75_f32),
                        );
                        let btn_resp = egui::Frame::new()
                            .fill(btn_fill)
                            .stroke(btn_stroke)
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(7, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    let (s_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(18.0_f32, 18.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(
                                        ui,
                                        s_rect,
                                        &self.persona,
                                        work_filter_owned.as_deref(),
                                    );
                                    ui.label(
                                        design::semibold(sel_label.as_str(), 12.5_f32)
                                            .color(p.ink_on(p.text, btn_fill)),
                                    );
                                    if sel_ep > 0 {
                                        ui.label(
                                            RichText::new(format!("E{sel_ep}"))
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(if sel_ep > 1 {
                                                    p.ink_on(TEAL, btn_fill)
                                                } else {
                                                    p.ink_on(p.muted, btn_fill)
                                                }),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!("· {} ▾", personas.len()))
                                            .size(11.0_f32)
                                            .color(p.ink_on(p.muted, btn_fill)),
                                    );
                                });
                            })
                            .response;
                        let toggle = ui
                            .interact(
                                btn_resp.rect,
                                ui.id().with("mind-persona-switcher"),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "Switch persona ({} in workspace)",
                                personas.len()
                            ));
                        toggle.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::ComboBox,
                                true,
                                format!("Persona switcher: {sel_label}"),
                            )
                        });
                        egui::Popup::from_toggle_button_response(&toggle)
                            .id(ui.id().with("mind-persona-switcher-popup"))
                            .gap(4.0_f32)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                ui.set_min_width(210.0_f32);
                                egui::ScrollArea::vertical()
                                    .id_salt("mind-persona-switcher-scroll")
                                    .max_height(320.0_f32)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0_f32;
                                        for person_rec in personas {
                                            let b = &person_rec["body"];
                                            let id = s(b, "id");
                                            let ep = b["epoch"].as_u64().unwrap_or(0);
                                            let is_sel = self.persona == id;
                                            let row_hue = self.color(id);
                                            let row_fill = if is_sel {
                                                p.selection
                                            } else {
                                                p.field
                                            };
                                            let row_stroke = if is_sel {
                                                Stroke::new(
                                                    1.0_f32,
                                                    p.ink_on(row_hue, row_fill)
                                                        .gamma_multiply(0.75_f32),
                                                )
                                            } else {
                                                Stroke::new(0.75_f32, p.hairline)
                                            };
                                            let row_resp = egui::Frame::new()
                                                .fill(row_fill)
                                                .stroke(row_stroke)
                                                .corner_radius(5)
                                                .inner_margin(egui::Margin::symmetric(7, 4))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                        let (s_rect, _) = ui.allocate_exact_size(
                                                            egui::vec2(18.0_f32, 18.0_f32),
                                                            egui::Sense::hover(),
                                                        );
                                                        self.paint_persona_sigil(
                                                            ui,
                                                            s_rect,
                                                            id,
                                                            work_filter_owned.as_deref(),
                                                        );
                                                        ui.label(
                                                            design::semibold(s(b, "label"), 12.5_f32)
                                                                .color(if is_sel {
                                                                    p.ink_on(p.text, row_fill)
                                                                } else {
                                                                    p.ink_on(row_hue, row_fill)
                                                                }),
                                                        );
                                                        if ep > 0 {
                                                            ui.with_layout(
                                                                egui::Layout::right_to_left(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.label(
                                                                        RichText::new(format!(
                                                                            "E{ep}"
                                                                        ))
                                                                        .monospace()
                                                                        .size(10.5_f32)
                                                                        .color(if ep > 1 {
                                                                            p.ink_on(TEAL, row_fill)
                                                                        } else {
                                                                            p.ink_on(
                                                                                p.muted,
                                                                                row_fill,
                                                                            )
                                                                        }),
                                                                    );
                                                                },
                                                            );
                                                        }
                                                    });
                                                })
                                                .response;
                                            let click = ui
                                                .interact(
                                                    row_resp.rect,
                                                    ui.id().with(("mind-persona-popup-item", id)),
                                                    egui::Sense::click(),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if click.clicked() {
                                                picked_persona = Some(id.to_owned());
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                    } else {
                        for person_rec in personas {
                            let b = &person_rec["body"];
                            let id = s(b, "id");
                            let ep = b["epoch"].as_u64().unwrap_or(0);
                            let is_sel = self.persona == id;
                            let raw_hue = self.color(id);
                            let chip_fill = if is_sel { p.selection } else { p.field };
                            let chip_hue_ink = p.ink_on(raw_hue, chip_fill);
                            let chip_stroke = if is_sel {
                                Stroke::new(1.1_f32, chip_hue_ink.gamma_multiply(0.75_f32))
                            } else {
                                Stroke::new(0.85_f32, p.border)
                            };
                            let resp = egui::Frame::new()
                                .fill(chip_fill)
                                .stroke(chip_stroke)
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(6, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                                        let (s_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(18.0_f32, 18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            s_rect,
                                            id,
                                            work_filter_owned.as_deref(),
                                        );
                                        ui.label(
                                            design::semibold(s(b, "label"), 12.5_f32).color(
                                                if is_sel {
                                                    p.ink_on(p.text, chip_fill)
                                                } else {
                                                    chip_hue_ink
                                                },
                                            ),
                                        );
                                        if ep > 0 {
                                            ui.label(
                                                RichText::new(format!("E{ep}"))
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(if ep > 1 {
                                                        p.ink_on(TEAL, chip_fill)
                                                    } else {
                                                        p.ink_on(p.muted, chip_fill)
                                                    }),
                                            );
                                        }
                                    });
                                })
                                .response;
                            let click = ui
                                .interact(
                                    resp.rect,
                                    ui.id().with(("mind-persona-pill", id)),
                                    egui::Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if click.clicked() {
                                picked_persona = Some(id.to_owned());
                            }
                        }
                    }
                    if let Some(pid) = picked_persona {
                        self.persona = pid;
                    }

                    if self.home_index.activities.len() > 1 {
                        ui.separator();
                        let cur_title = widgets::short_text(self.task_title(), 32);
                        let mut picked_work = None;
                        egui::ComboBox::from_id_salt("character-lab-activity")
                            .selected_text(cur_title)
                            .width(205.0_f32)
                            .show_ui(ui, |ui| {
                                for act in &self.home_index.activities {
                                    if ui
                                        .selectable_label(
                                            act.id == self.work,
                                            widgets::short_text(&act.title, 48),
                                        )
                                        .on_hover_text(&act.title)
                                        .clicked()
                                    {
                                        picked_work = Some(act.id.clone());
                                    }
                                }
                            });
                        if let Some(work) = picked_work {
                            self.select_activity(&work);
                        }
                    }

                    ui.separator();
                    self.character_view_options(ui);

                    // Collapsible Appraisal Provenance Drawer Chip (replaces the 175px dead wall!)
                    let (basis_tag, basis_col) = match observed_basis {
                        Basis::Contextual => ("Contextual", TEAL),
                        Basis::Baseline => ("Baseline", theme::ACCENT),
                        Basis::Pending => ("Pending", p.muted),
                        Basis::NoParticipation => ("Inactive", p.muted),
                        Basis::Unknown => ("Appraisal", p.muted),
                    };
                    let chevron = if drawer_open { "▴" } else { "▾" };
                    let chip_text = if reconsider_due {
                        format!("● {basis_tag} · Due {chevron}")
                    } else {
                        format!("Appraisal · {basis_tag} {chevron}")
                    };
                    let raw_chip_hue = if reconsider_due {
                        theme::ACCENT
                    } else {
                        basis_col
                    };
                    let chip_tint = p.ink(raw_chip_hue);
                    let chip_fill = if drawer_open {
                        p.selection
                    } else {
                        chip_tint.gamma_multiply(if dark { 0.11_f32 } else { 0.09_f32 })
                    };
                    let chip_text_col = if drawer_open {
                        p.ink_on(p.text, chip_fill)
                    } else {
                        p.ink_on(raw_chip_hue, chip_fill)
                    };
                    let drawer_btn = egui::Button::new(
                        RichText::new(chip_text)
                            .size(11.5_f32)
                            .color(chip_text_col),
                    )
                    .small()
                    .fill(chip_fill)
                    .stroke(Stroke::new(
                        0.85_f32,
                        chip_tint.gamma_multiply(if drawer_open { 0.65_f32 } else { 0.35_f32 }),
                    ));
                    if ui
                        .add(drawer_btn)
                        .on_hover_text("Toggle next decision appraisal inputs, conditions, and provenance history")
                        .clicked()
                    {
                        toggle_appraisal_drawer = true;
                    }
                });
            });

        if toggle_appraisal_drawer {
            ui.data_mut(|d| d.insert_temp(appraisal_drawer_id, !drawer_open));
        }

        let person = self.selected_person();
        let Some(character) = self.snapshot.characters.get(&self.persona).cloned() else {
            ui.add_space(12.0_f32);
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No active character model yet",
                "The selected persona has not activated a numerical character model yet.",
                |_| {},
            );
            return;
        };

        let epoch = person["epoch"].as_u64().unwrap_or(0);
        let counts = self.character_counts(ui, epoch);
        let revision_count = counts.revision_count;
        let dev_questions = counts.dev_questions;

        // Smart default: if evolved persona has 0 switches/proposals on selected task while
        // workspace-wide history has switches/proposals, default Development to Across all tasks.
        self.sync_development_scope(
            ui,
            counts.task_has_evolution,
            counts.any_task_has_evolution,
        );

        let dev_decisions = if self.development_all_work {
            counts.dev_decisions_all
        } else {
            counts.dev_decisions_task
        };
        let development_count = if dev_decisions > 0 {
            dev_decisions
        } else {
            dev_questions
        };
        let comparison_count = counts.comparison_count;

        // Optional expandable Appraisal Provenance Drawer (0px tall when collapsed!)
        if drawer_open {
            ui.add_space(6.0_f32);
            self.appraisal_origin(ui, true);
        }

        ui.add_space(6.0_f32);

        // --- ROW 2: 5 Unified Sculptural Inspection Lenses (Studio segmented_tabs) ---
        let active_lens: usize = match self.character_tab {
            0 => 0,
            1 | 2 | 9 => 1,
            3 | 4 | 7 | 10 => 2,
            5 => 3,
            6 | 8 => 4,
            _ => 0,
        };
        let evolution_badge_count = comparison_count + revision_count;
        let evolution_label = if epoch > 1 {
            format!("Evolution · E1→E{epoch}")
        } else {
            "Evolution & Maturation".to_owned()
        };
        let mut selected_lens = active_lens;
        let lens_items: [(usize, &str, Option<usize>); 5] = [
            (0, "Stance & Voice", None),
            (
                1,
                "Synaptic Cathedral",
                Some(character.model.parameters.len()),
            ),
            (
                2,
                evolution_label.as_str(),
                (evolution_badge_count > 0).then_some(evolution_badge_count),
            ),
            (3, "What-If Synth", None),
            (4, "Life & Bonds", None),
        ];
        if design::segmented_tabs(
            ui,
            ("character-lab-lenses", &self.persona),
            &mut selected_lens,
            &lens_items,
            Some(self.color(&self.persona)),
        ) {
            self.character_tab = match selected_lens {
                0 => 0,
                1 => 1,
                2 => {
                    if comparison_count > 0 || epoch > 1 {
                        10
                    } else {
                        4
                    }
                }
                3 => 5,
                4 => 6,
                _ => 0,
            };
        }
        ui.add_space(4.0_f32);

        // Lens 2 (Synaptic Cathedral) gets 100% full width so all 18 inputs + VAD + H + 12 outputs
        // and the 2-pane Parameter Matrix + Heatmap shine unclipped above the fold!
        if matches!(self.character_tab, 1 | 2 | 9) {
            self.character_cathedral_lens(
                ui,
                &person,
                &character,
                epoch,
                counts.latest_char_use_decision.as_ref(),
            );
            return;
        }

        // Compute canonical evaluation + memoized live What-If override for the Persistent Left Mind Stage
        let contract = fast_contract();
        let synth_id = egui::Id::new(("what-if-synth-state", &self.root, &self.persona));
        let synth_state = ui
            .data(|d| d.get_temp::<WhatIfSynthState>(synth_id))
            .unwrap_or_default();
        let live_what_if = self.character_tab == 5;
        let what_if_cache_id = egui::Id::new(("what-if-eval-cache", &self.root, &self.persona));
        let what_if_eval: Option<(Evaluation, bool)> = if live_what_if {
            let cached = resolve_what_if_eval(
                ui,
                what_if_cache_id,
                &character,
                contract,
                &synth_state.values,
            );
            let is_ctx = !synth_state.values.is_empty();
            cached.current.ok().map(|ev| ((*ev).clone(), is_ctx))
        } else {
            None
        };

        let base_eval_pair = self.evaluation(self.character_input);
        let stage_eval_pair = what_if_eval.as_ref().or(base_eval_pair.as_ref());
        let stage_provenance_age = if !live_what_if
            && stage_eval_pair.is_some_and(|(_, contextual)| *contextual)
        {
            let prov_key = (self.work.clone(), self.persona.clone());
            self.snapshot
                .appraisal_provenance
                .get(&prov_key)
                .and_then(|v| v["accepted_decisions_since"].as_u64())
        } else {
            None
        };
        let history = if live_what_if {
            None
        } else {
            self.character_history_from_refs(ui, &counts.recent_history_refs)
        };
        let stage_character_state = self.cached_character_state(
            ui,
            &character,
            contract,
            stage_eval_pair,
            live_what_if,
            history.as_ref(),
            stage_provenance_age,
        );

        // --- PERSISTENT SPLIT-STAGE LIVING MIND STUDIO ---
        let avail_w = ui.available_width();
        let avail_h = ui.available_height().max(420.0_f32);
        let split = avail_w >= 920.0_f32;

        if split {
            let left_w = (avail_w * 0.30_f32).clamp(300.0_f32, 344.0_f32);
            let right_w = (avail_w - left_w - 26.0_f32).max(360.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0_f32;
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(left_w);
                        egui::ScrollArea::vertical()
                            .id_salt(("mind-stage-left", &self.persona))
                            .max_height(avail_h)
                            .show(ui, |ui| {
                                self.paint_left_mind_stage(
                                    ui,
                                    &person,
                                    &character,
                                    contract,
                                    epoch,
                                    stage_eval_pair,
                                    stage_character_state.as_deref(),
                                    stage_provenance_age,
                                    live_what_if,
                                    synth_state.values.len(),
                                    Some(avail_h),
                                );
                            });
                    },
                );
                ui.separator();
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(right_w);
                        self.character_right_lens(
                            ui,
                            &person,
                            &character,
                            contract,
                            epoch,
                            revision_count,
                            dev_questions,
                            development_count,
                            comparison_count,
                            base_eval_pair.as_ref(),
                            stage_character_state.as_deref(),
                            counts.latest_stance.as_ref(),
                            &counts.recent_activation_indices,
                            synth_id,
                            avail_h,
                            true,
                        );
                    },
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("mind-stage-stacked", &self.persona, self.character_tab))
                .show(ui, |ui| {
                    self.paint_left_mind_stage(
                        ui,
                        &person,
                        &character,
                        contract,
                        epoch,
                        stage_eval_pair,
                        stage_character_state.as_deref(),
                        stage_provenance_age,
                        live_what_if,
                        synth_state.values.len(),
                        None,
                    );
                    ui.add_space(10.0_f32);
                    ui.separator();
                    ui.add_space(6.0_f32);
                    self.character_right_lens(
                        ui,
                        &person,
                        &character,
                        contract,
                        epoch,
                        revision_count,
                        dev_questions,
                        development_count,
                        comparison_count,
                        base_eval_pair.as_ref(),
                        stage_character_state.as_deref(),
                        counts.latest_stance.as_ref(),
                        &counts.recent_activation_indices,
                        synth_id,
                        avail_h,
                        false,
                    );
                });
        }
    }

    fn sync_development_scope(
        &mut self,
        ui: &Ui,
        task_has_evolution: bool,
        any_task_has_evolution: bool,
    ) {
        let manual_id = egui::Id::new((
            "dev-scope-manual",
            &self.root,
            &self.persona,
            &self.work,
        ));
        if ui
            .data(|d| d.get_temp::<bool>(manual_id))
            .unwrap_or(false)
        {
            return;
        }
        if !task_has_evolution && any_task_has_evolution {
            self.development_all_work = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_left_mind_stage(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        contract: &FeatureContract,
        epoch: u64,
        eval_pair: Option<&(Evaluation, bool)>,
        character_state: Option<&Value>,
        provenance_age: Option<u64>,
        is_what_if: bool,
        what_if_known_count: usize,
        rail_h: Option<f32>,
    ) {
        let stage_top_y = ui.cursor().top();
        let p = theme::palette(ui);
        let dark = p.dark;
        let person_label = s(person, "label");
        let display_name = if person_label.is_empty() {
            self.label(&self.persona).to_owned()
        } else {
            person_label.to_owned()
        };
        let hue = self.color(&self.persona);
        let hue_ink = p.ink(hue);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let tight_stage = rail_h.is_some_and(|h| h < 680.0_f32);
        let stage_gap = if tight_stage { 2.0_f32 } else { 6.0_f32 };
        let sigil_sz = if tight_stage { 42.0_f32 } else { 48.0_f32 };
        let name_size = if tight_stage { 20.0_f32 } else { 22.0_f32 };

        // 1. Hero Sculptural Identity Plate
        card(ui)
            .inner_margin(egui::Margin::symmetric(10, if tight_stage { 5 } else { 8 }))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (av_rect, av_resp) = ui.allocate_exact_size(
                        egui::vec2(sigil_sz, sigil_sz),
                        egui::Sense::hover(),
                    );
                    if is_what_if {
                        if let Some((ev, ctx_active)) = eval_pair {
                            let mut spec = design::PersonaSigilSpec::seeded(&self.persona);
                            spec.epoch = epoch;
                            spec.contextual = *ctx_active;
                            let mut inc = [0.0_f32; 12];
                            let mut base = [0.0_f32; 12];
                            for (i, ax) in contract.outputs.iter().take(12).enumerate() {
                                inc[i] = ev
                                    .outputs
                                    .get(&ax.id)
                                    .map(|o| o.value as f32)
                                    .unwrap_or(0.0_f32);
                                base[i] = character
                                    .baseline
                                    .outputs
                                    .get(&ax.id)
                                    .map(|o| o.value as f32)
                                    .unwrap_or(0.0_f32);
                            }
                            spec.inclinations = Some(inc);
                            spec.baseline = Some(base);
                            let read_vad = |k: &str| {
                                ev.appraisal
                                    .features
                                    .get(k)
                                    .and_then(|f| f.value)
                                    .filter(|v| v.is_finite())
                                    .map(|v| (v as f32).clamp(-1.0_f32, 1.0_f32))
                            };
                            let (v_opt, a_opt, d_opt) = (
                                read_vad("valence"),
                                read_vad("arousal"),
                                read_vad("dominance"),
                            );
                            if v_opt.is_some() || a_opt.is_some() || d_opt.is_some() {
                                spec.vad = Some([
                                    v_opt.unwrap_or(0.0_f32),
                                    a_opt.unwrap_or(0.0_f32),
                                    d_opt.unwrap_or(0.0_f32),
                                ]);
                            }
                            design::persona_sigil(ui, av_rect, &display_name, hue, &spec);
                        } else {
                            self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
                        }
                    } else {
                        self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
                    }
                    av_resp.on_hover_text(format!("{display_name} · live Optical Astrolabe sigil"));
                    ui.add_space(6.0_f32);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            // Pure persona name only inside design::display (never arrows!)
                            ui.label(design::display(&display_name, name_size).color(hue_ink));
                            if epoch > 0 {
                                theme::badge(ui, &format!("Epoch {epoch}"), hue);
                            } else {
                                theme::badge(ui, "Unactivated", p.muted);
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} in · {} hid · {} out · {} coeff",
                                contract.inputs.len(),
                                character.model.hidden_units,
                                contract.outputs.len(),
                                character.model.parameters.len(),
                            ))
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                        );
                    });
                });
            });

        ui.add_space(stage_gap);

        let Some((evaluation, contextual)) = eval_pair else {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "Evaluation unavailable",
                "No numerical evaluation is available for the selected basis.",
                |_| {},
            );
            return;
        };

        let view = self.character_input;
        let same_model = evaluation.model == character.baseline.model;

        let e1_available = epoch > 1 && character.epoch1.is_some();
        let ghost_toggle_id = egui::Id::new((
            "hero-compass-e1-ghost",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let e1_cache_id = egui::Id::new((
            "hero-compass-e1-eval",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let state_summary = character_state
            .and_then(|st| st.get("summary"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());

        // 2. Unclipped 12-Axis Character Compass Card
        card(ui)
            .inner_margin(egui::Margin::symmetric(10, if tight_stage { 5 } else { 7 }))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0_f32;
                let mut show_e1_ghost = e1_available
                    && ui.data(|d| {
                        d.get_temp::<bool>(ghost_toggle_id)
                            .unwrap_or(is_what_if && e1_available)
                    });
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 22.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                        eyebrow(ui, "12-axis compass");
                        if is_what_if {
                            theme::badge(
                                ui,
                                &format!("Synth · {what_if_known_count}/18"),
                                PURPLE,
                            );
                        }
                        if e1_available {
                            let ghost_tint = p.ink(GHOST_BRONZE);
                            let chip_fill = if show_e1_ghost {
                                ghost_tint.gamma_multiply(if dark { 0.18_f32 } else { 0.13_f32 })
                            } else {
                                p.field
                            };
                            let chip_text_col = if show_e1_ghost {
                                p.ink_on(GHOST_BRONZE, chip_fill)
                            } else {
                                p.ink_on(p.muted, chip_fill)
                            };
                            let chip = egui::Button::new(
                                design::medium("┄ E1 ghost", 11.0_f32).color(chip_text_col),
                            )
                            .small()
                            .fill(chip_fill)
                            .stroke(Stroke::new(
                                if show_e1_ghost { 1.0_f32 } else { 0.85_f32 },
                                if show_e1_ghost {
                                    ghost_tint.gamma_multiply(0.65_f32)
                                } else {
                                    p.border
                                },
                            ))
                            .wrap_mode(egui::TextWrapMode::Extend);
                            if ui
                                .add(chip)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if show_e1_ghost {
                                    "Hide Epoch 1 genesis dashed overlay and radial drift stems"
                                } else {
                                    "Overlay Epoch 1 genesis dashed silhouette and radial drift stems"
                                })
                                .clicked()
                            {
                                show_e1_ghost = !show_e1_ghost;
                                ui.data_mut(|d| d.insert_temp(ghost_toggle_id, show_e1_ghost));
                            }
                        }
                    });
                });
                let e1_resolved = if show_e1_ghost {
                    resolve_hero_e1_eval(
                        ui,
                        e1_cache_id,
                        character,
                        contract,
                        evaluation,
                        *contextual,
                    )
                } else {
                    None
                };
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 16.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        ui.label(
                            RichText::new(if is_what_if {
                                if *contextual {
                                    "● What-If live"
                                } else {
                                    "● Baseline preview"
                                }
                            } else if *contextual {
                                "● Live contextual"
                            } else {
                                "● Active baseline"
                            })
                            .size(10.5_f32)
                            .color(hue_ink),
                        );
                        if *contextual {
                            ui.label(RichText::new("○ Baseline").size(10.5_f32).color(p.muted));
                        }
                        if let Some((_, same_app)) = &e1_resolved {
                            ui.label(
                                RichText::new(if *same_app { "┄ E1 (same)" } else { "┄ E1 (base)" })
                                    .size(10.5_f32)
                                    .color(p.ink(GHOST_BRONZE)),
                            );
                        }
                    });
                });
                ui.add_space(if tight_stage { 1.0_f32 } else { 3.0_f32 });
                let max_well_h = rail_h.map(|avail_h| {
                    let used_above = (ui.cursor().top() - stage_top_y).max(0.0_f32);
                    let row_w = ui.available_width().max(220.0_f32);
                    let estimate_pole_rows =
                        |label_chars: usize, poles: &[(&str, f64)]| -> usize {
                            if poles.is_empty() {
                                return 0;
                            }
                            let mut rows = 1usize;
                            let mut x = label_chars as f32 * 7.2_f32;
                            for &(axis, _) in poles {
                                let chip_w = (axis.len() + 6) as f32 * 7.2_f32 + 16.0_f32;
                                if x > 0.0_f32 && x + 5.0_f32 + chip_w > row_w {
                                    rows += 1;
                                    x = chip_w;
                                } else {
                                    x += if x > 0.0_f32 { 5.0_f32 + chip_w } else { chip_w };
                                }
                            }
                            rows
                        };
                    let (dom_rows, res_rows) = character_state
                        .map(|st| {
                            let dom = parse_poles(st, "dominant_poles");
                            let res = parse_poles(st, "restrained_poles");
                            (
                                estimate_pole_rows("Dominant".len(), &dom),
                                estimate_pole_rows("Restrained".len(), &res),
                            )
                        })
                        .unwrap_or((0, 0));
                    let rows_h = |r: usize| -> f32 {
                        if r == 0 {
                            0.0_f32
                        } else {
                            r as f32 * 22.0_f32 + (r - 1) as f32 * 3.0_f32
                        }
                    };
                    let poles_h = if dom_rows > 0 || res_rows > 0 {
                        11.0_f32
                            + rows_h(dom_rows)
                            + rows_h(res_rows)
                            + if dom_rows > 0 && res_rows > 0 {
                                4.5_f32
                            } else {
                                0.0_f32
                            }
                    } else {
                        0.0_f32
                    };
                    let vad_h = estimate_vad_meter_height(
                        evaluation,
                        character_state,
                        is_what_if,
                        tight_stage,
                    );
                    let freshness_h = if !is_what_if
                        && (view == InputView::Baseline
                            || view == InputView::Recorded
                            || character_state
                                .and_then(|st| st.get("appraisal_age_decisions"))
                                .and_then(Value::as_u64)
                                .or(provenance_age)
                                .is_some())
                    {
                        if tight_stage { 29.0_f32 } else { 32.0_f32 }
                    } else {
                        0.0_f32
                    };
                    let legend_h = super::radar::estimate_axis_code_legend_height(
                        row_w,
                        contract.outputs.len(),
                        true,
                    ) + 4.0_f32;
                    let card_pad_and_gap = if tight_stage { 10.0_f32 } else { 19.0_f32 };
                    let below_well =
                        legend_h + poles_h + card_pad_and_gap + vad_h + freshness_h + 8.0_f32;
                    let well_floor = if tight_stage { 166.0_f32 } else { 196.0_f32 };
                    (avail_h - used_above - below_well).max(well_floor)
                });
                let focus_id = egui::Id::new((
                    "stance-inline-path-axis",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                let cathedral_pin_id = egui::Id::new((
                    "synaptic-cathedral-pin",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                let cathedral_pinned_axis: Option<String> = ui
                    .data(|d| d.get_temp::<Option<NetworkNode>>(cathedral_pin_id).flatten())
                    .and_then(|node| match node {
                        NetworkNode::Output(idx) => contract.outputs.get(idx).map(|o| o.id.clone()),
                        _ => None,
                    });
                let default_compass_axis: Option<String> = contract
                    .outputs
                    .iter()
                    .filter_map(|ax| {
                        let v = evaluation.outputs.get(&ax.id)?.value;
                        v.is_finite().then_some((ax.id.as_str(), v.abs()))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, _)| id.to_owned());
                let active_focus_axis = ui
                    .data(|d| d.get_temp::<String>(focus_id))
                    .filter(|id| contract.outputs.iter().any(|o| o.id == *id))
                    .or_else(|| cathedral_pinned_axis.clone())
                    .or(default_compass_axis);
                let mut selected_from_compass = paint_hero_compass(
                    ui,
                    contract,
                    evaluation,
                    &character.baseline,
                    *contextual,
                    e1_resolved.as_ref().map(|(ev, same)| (ev, *same)),
                    active_focus_axis.as_deref(),
                    state_summary,
                    max_well_h,
                    tight_stage,
                    hue,
                    p,
                );
                ui.add_space(4.0_f32);
                if let Some(legend_axis) = super::radar::paint_axis_code_legend(
                    ui,
                    ("character-compass-axis-legend", &self.persona),
                    contract,
                    active_focus_axis.as_deref(),
                    true,
                    p,
                ) {
                    selected_from_compass = Some(legend_axis);
                }
                if let Some(clicked_axis) = selected_from_compass {
                    ui.data_mut(|d| {
                        d.insert_temp(focus_id, clicked_axis.clone());
                        if cathedral_pinned_axis.is_some() {
                            if let Some(out_idx) = contract
                                .outputs
                                .iter()
                                .position(|o| o.id == clicked_axis)
                            {
                                d.insert_temp(cathedral_pin_id, Some(NetworkNode::Output(out_idx)));
                            }
                        }
                    });
                    ui.ctx().request_repaint();
                }
                if let Some(state) = character_state {
                    show_poles_strip(ui, state, contract, hue, p);
                }
            });

        ui.add_space(stage_gap);

        // 3. Recorded / Live-What-If VAD 3-Dial Tri-Meter (real finite data ONLY!)
        show_mind_stage_vad_meter(
            ui,
            evaluation,
            character_state,
            contract,
            (&character.model, epoch),
            is_what_if,
            tight_stage,
        );

        // 4. Compact Freshness Footer
        if !is_what_if {
            let freshness_age = if view == InputView::Baseline {
                None
            } else {
                character_state
                    .and_then(|st| st.get("appraisal_age_decisions"))
                    .and_then(Value::as_u64)
                    .or(provenance_age)
            };
            if freshness_age.is_some() || view == InputView::Baseline || view == InputView::Recorded {
                ui.add_space(if tight_stage { 2.0_f32 } else { 5.0_f32 });
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 22.0_f32;
                    ui.horizontal_wrapped(|ui| {
                        if let Some(age) = freshness_age {
                            freshness_pill(ui, age);
                        }
                        let note = if view == InputView::Recorded {
                            if same_model {
                                "Saved numerical evaluation"
                            } else {
                                "Saved evaluation (earlier model)"
                            }
                        } else if view == InputView::Baseline {
                            "All appraisal inputs unknown"
                        } else {
                            "Next decision input"
                        };
                        ui.label(RichText::new(note).size(11.0_f32).color(p.muted));
                    });
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn character_right_lens(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        contract: &FeatureContract,
        epoch: u64,
        revision_count: usize,
        dev_questions: usize,
        development_count: usize,
        comparison_count: usize,
        base_eval_pair: Option<&(Evaluation, bool)>,
        character_state: Option<&Value>,
        latest_stance: Option<&LatestStance>,
        recent_activation_indices: &[usize],
        synth_id: egui::Id,
        avail_h: f32,
        split: bool,
    ) {
        match self.character_tab {
            0 => self.character_stance_lens(
                ui,
                person,
                character,
                contract,
                base_eval_pair,
                character_state,
                latest_stance,
                avail_h,
                split,
            ),
            3 | 4 | 7 | 10 => self.character_evolution_lens(
                ui,
                character,
                epoch,
                revision_count,
                dev_questions,
                development_count,
                comparison_count,
                recent_activation_indices,
                avail_h,
                split,
            ),
            5 => self.character_what_if_lens(
                ui,
                character,
                contract,
                epoch,
                synth_id,
                avail_h,
                split,
            ),
            6 | 8 => self.character_life_bonds_lens(ui, avail_h, split),
            _ => self.character_stance_lens(
                ui,
                person,
                character,
                contract,
                base_eval_pair,
                character_state,
                latest_stance,
                avail_h,
                split,
            ),
        }
    }

    /// Lens 5: `Life & Bonds` — Unified Life Chronicle + Peer Relationships with compact
    /// right-aligned header toggle chips (zero 3rd stacked tab row!).
    fn character_life_bonds_lens(&mut self, ui: &mut Ui, avail_h: f32, split: bool) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);
        let on_bonds = self.character_tab == 8;
        let toggle_chip = |ui: &mut Ui, label: &str, active: bool| -> bool {
            let fill = if active { p.wash(hue) } else { p.field };
            let ink = if active { p.ink_on(hue, fill) } else { p.muted };
            let border = if active { p.border_for(hue) } else { p.hairline };
            let rt = if active {
                design::semibold(label, 11.5_f32).color(ink)
            } else {
                design::medium(label, 11.5_f32).color(ink)
            };
            ui.add(
                egui::Button::new(rt)
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, border))
                    .corner_radius(5)
                    .small(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        };
        ui.horizontal(|ui| {
            eyebrow(
                ui,
                if on_bonds {
                    "Peer Relationships"
                } else {
                    "Life Chronicle"
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                if toggle_chip(ui, "Peer Relationships", on_bonds) {
                    self.character_tab = 8;
                }
                if toggle_chip(ui, "Life Chronicle", !on_bonds) {
                    self.character_tab = 6;
                }
            });
        });
        ui.add_space(4.0_f32);
        design::divider_h(ui);
        ui.add_space(4.0_f32);
        if split {
            match self.character_tab {
                8 => self.show_relationships(ui),
                _ => self.life_history(ui),
            }
        } else {
            let pane_w = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(pane_w, avail_h.max(380.0_f32)),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_width(pane_w);
                    match self.character_tab {
                        8 => self.show_relationships(ui),
                        _ => self.life_history(ui),
                    }
                },
            );
        }
    }
}
