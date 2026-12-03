use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnsembleBeacon {
    Streaming,
    Tool,
    Paused,
    Waiting,
    Ready,
    Stopped,
    Quiet,
}

impl App {
    fn ensemble_persona_beacon(&self, id: &str) -> (EnsembleBeacon, &'static str, Option<String>) {
        if let ai_personas::neural::live::RunnerObservation::Observed { workers, .. } =
            &self.runner_observation
        {
            if let Some(work) = workers.get(id) {
                let running_tool = self
                    .snapshot
                    .active_effects
                    .iter()
                    .any(|e| e["actor"] == id && e["state"] == "dispatched");
                return if running_tool {
                    (EnsembleBeacon::Tool, "Running tool", Some(work.clone()))
                } else {
                    (EnsembleBeacon::Streaming, "Streaming", Some(work.clone()))
                };
            }
        }
        if let Some(call) = self.snapshot.active.iter().find(|c| {
            let work = s(c, "work");
            c["actor"] == id
                && self.runner_observation.has_worker(work, id)
                && matches!(
                    c["state"].as_str(),
                    Some("dispatched" | "probe_dispatched" | "prepared" | "probe_prepared" | "responded")
                )
        }) {
            return (
                EnsembleBeacon::Streaming,
                "Active call",
                Some(s(call, "work").to_owned()),
            );
        }
        if let Some(effect) = self.snapshot.active_effects.iter().find(|e| {
            let work = s(e, "work");
            e["actor"] == id
                && e["state"] == "dispatched"
                && self.runner_observation.has_worker(work, id)
        }) {
            return (
                EnsembleBeacon::Tool,
                "Running tool",
                Some(s(effect, "work").to_owned()),
            );
        }
        let paused = self.records("controls").iter().any(|c| {
            let scope = s(c, "scope");
            c["state"] != "running"
                && (matches!(scope, "global" | "admission")
                    || scope.strip_prefix("persona:") == Some(id))
        });
        if paused {
            return (EnsembleBeacon::Paused, "Paused", None);
        }
        let open_works: BTreeSet<&str> = self
            .records("work")
            .iter()
            .filter(|w| w["body"]["phase"] == "open")
            .map(|w| s(&w["body"], "id"))
            .collect();
        let mut saw_waiting = false;
        let mut saw_ready = false;
        let mut saw_stopped = false;
        for rec in self.records("participation") {
            let b = &rec["body"];
            if b["persona"] != id || !open_works.contains(s(b, "work")) {
                continue;
            }
            if b["declined"] != false
                || !b["departure"].is_null()
                || !b["closed_by_activity"].is_null()
            {
                continue;
            }
            if b["pending_resume"].is_object() {
                saw_ready = true;
                continue;
            }
            if b["accepted"] != true {
                continue;
            }
            match s(&b["continuation"], "kind") {
                "ready" => saw_ready = true,
                "wait" | "waiting" => saw_waiting = true,
                "stop" | "stopped" => saw_stopped = true,
                _ => {}
            }
        }
        if saw_ready {
            (EnsembleBeacon::Ready, "Ready", None)
        } else if saw_waiting {
            (EnsembleBeacon::Waiting, "Waiting", None)
        } else if saw_stopped {
            (EnsembleBeacon::Stopped, "Stopped", None)
        } else {
            (EnsembleBeacon::Quiet, "Quiet", None)
        }
    }

    pub(super) fn ensemble_shortcuts(&mut self, ui: &mut Ui, in_menu: bool) {
        let people = self.records("personas").to_vec();
        if people.is_empty() {
            return;
        }
        // Rail is always Graphite-dark; narrow-menu popup inherits active theme.
        let dark = !in_menu || ui.visuals().dark_mode;
        let palette = theme::Palette::new(dark);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let mut open_profile: Option<String> = None;
        let mut open_mind: Option<String> = None;

        ui.add_space(if in_menu { 4.0_f32 } else { 10.0_f32 });
        ui.horizontal(|ui| {
            if !in_menu {
                ui.add_space(7.0_f32);
            }
            ui.label(design::caption("Ensemble", palette.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !in_menu {
                    ui.add_space(4.0_f32);
                }
                ui.label(
                    RichText::new(people.len().to_string())
                        .monospace()
                        .size(10.5_f32)
                        .color(palette.muted),
                );
            });
        });
        ui.add_space(4.0_f32);

        let draw_row = |ui: &mut Ui,
                        person: &Value,
                        open_profile: &mut Option<String>,
                        open_mind: &mut Option<String>| {
            let body = &person["body"];
            let id = s(body, "id");
            let name = body["label"]
                .as_str()
                .filter(|label| !label.is_empty())
                .unwrap_or(id);
            let epoch = body["epoch"].as_u64().unwrap_or(0);
            let hue = persona_color(id);
            let ink = palette.ink(hue);
            let (beacon, status_short, active_work) = self.ensemble_persona_beacon(id);
            let selected =
                matches!(self.layout.editor, Editor::People | Editor::Character) && self.persona == id;

            let row_h = 42.0_f32;
            let row_w = ui.available_width().max(96.0_f32);
            let (r, button) =
                ui.allocate_exact_size(egui::vec2(row_w, row_h), egui::Sense::click());
            button.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    selected,
                    format!("Open {name}’s profile ({id})"),
                )
            });

            let pod_bg = if selected {
                if dark {
                    Color32::from_rgb(44, 46, 48)
                } else {
                    palette.selection.gamma_multiply(0.75_f32)
                }
            } else if button.hovered() || button.has_focus() {
                if dark {
                    Color32::from_rgb(38, 40, 44)
                } else {
                    palette.hover
                }
            } else if dark {
                Color32::from_rgb(29, 31, 35)
            } else {
                palette.field
            };
            let pod_stroke = if selected || button.has_focus() {
                Stroke::new(1.0_f32, ink.gamma_multiply(0.85_f32))
            } else if button.hovered() {
                Stroke::new(0.85_f32, ink.gamma_multiply(0.45_f32))
            } else {
                Stroke::new(0.75_f32, palette.hairline)
            };
            let painter = ui.painter();
            painter.rect_filled(r, 7, pod_bg);
            painter.rect_stroke(r, 7, pod_stroke, egui::StrokeKind::Inside);
            if selected {
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(r.left() + 1.5_f32, r.center().y),
                        egui::vec2(3.0_f32, 18.0_f32),
                    ),
                    2,
                    ink,
                );
            }

            // 32px Optical Astrolabe sigil on left
            let mark = egui::Rect::from_center_size(
                egui::pos2(r.left() + 21.0_f32, r.center().y),
                egui::Vec2::splat(30.0_f32),
            );
            self.paint_persona_sigil(ui, mark, id, work_filter);

            // Live state beacon dot at bottom-right of sigil housing
            let beacon_pos = mark.right_bottom() + egui::vec2(-2.0_f32, -2.0_f32);
            let (beacon_col, hollow, pulsing) = match beacon {
                EnsembleBeacon::Streaming => (palette.ink(TEAL), false, true),
                EnsembleBeacon::Tool => (palette.ink(theme::ACCENT), false, true),
                EnsembleBeacon::Paused => (
                    palette.ink(Color32::from_rgb(237, 133, 130)),
                    false,
                    false,
                ),
                EnsembleBeacon::Waiting => (palette.ink(palette.amber), true, false),
                EnsembleBeacon::Ready => (palette.ink(TEAL), false, false),
                EnsembleBeacon::Stopped | EnsembleBeacon::Quiet => {
                    (palette.muted.gamma_multiply(0.65_f32), true, false)
                }
            };
            painter.circle_filled(beacon_pos, 4.4_f32, pod_bg);
            if pulsing {
                let phase =
                    ((ui.input(|i| i.time) * 2.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(60));
                painter.circle_filled(
                    beacon_pos,
                    3.2_f32 + 1.4_f32 * phase,
                    beacon_col.gamma_multiply(0.22_f32 + 0.16_f32 * phase),
                );
                painter.circle_filled(beacon_pos, 2.7_f32, beacon_col);
            } else if hollow {
                painter.circle_stroke(beacon_pos, 2.6_f32, Stroke::new(1.25_f32, beacon_col));
            } else {
                painter.circle_filled(beacon_pos, 2.7_f32, beacon_col);
            }

            // Epoch pill (top-right) when activated
            let mut right_edge = r.right() - 7.0_f32;
            if epoch > 0 {
                let ep_text = format!("E{epoch}");
                let ep_col = if epoch > 1 {
                    palette.ink(palette.amber)
                } else {
                    ink
                };
                let ep_galley = painter.layout_no_wrap(
                    ep_text,
                    FontId::monospace(9.5_f32),
                    ep_col,
                );
                let pill_w = ep_galley.size().x + 8.0_f32;
                let pill_h = 15.0_f32;
                let pill_rect = egui::Rect::from_min_size(
                    egui::pos2(right_edge - pill_w, r.top() + 5.5_f32),
                    egui::vec2(pill_w, pill_h),
                );
                painter.rect_filled(
                    pill_rect,
                    4,
                    ep_col.gamma_multiply(if epoch > 1 { 0.15_f32 } else { 0.10_f32 }),
                );
                painter.rect_stroke(
                    pill_rect,
                    4,
                    Stroke::new(0.75_f32, ep_col.gamma_multiply(0.45_f32)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(
                    egui::pos2(
                        pill_rect.center().x - ep_galley.size().x * 0.5_f32,
                        pill_rect.center().y - ep_galley.size().y * 0.5_f32,
                    ),
                    ep_galley,
                    ep_col,
                );
                right_edge = pill_rect.left() - 5.0_f32;
            }

            // Name (top line)
            let text_left = r.left() + 42.0_f32;
            let name_max_w = (right_edge - text_left).max(20.0_f32);
            let mut name_job = egui::text::LayoutJob::simple_singleline(
                name.to_owned(),
                FontId::proportional(13.0_f32),
                palette.text,
            );
            name_job.wrap.max_width = name_max_w;
            name_job.wrap.max_rows = 1;
            let name_galley = painter.layout_job(name_job);
            painter.galley(
                egui::pos2(text_left, r.top() + 5.0_f32),
                name_galley,
                palette.text,
            );

            // Live status micro-line (bottom line)
            let status_color = match beacon {
                EnsembleBeacon::Streaming | EnsembleBeacon::Ready => palette.ink(TEAL),
                EnsembleBeacon::Tool => palette.ink(theme::ACCENT),
                EnsembleBeacon::Paused => palette.ink(Color32::from_rgb(237, 133, 130)),
                EnsembleBeacon::Waiting => palette.ink(palette.amber),
                EnsembleBeacon::Stopped | EnsembleBeacon::Quiet => palette.muted,
            };
            let status_max_w = (r.right() - 7.0_f32 - text_left).max(20.0_f32);
            let mut status_job = egui::text::LayoutJob::simple_singleline(
                status_short.to_owned(),
                FontId::proportional(10.5_f32),
                status_color,
            );
            status_job.wrap.max_width = status_max_w;
            status_job.wrap.max_rows = 1;
            let status_galley = painter.layout_job(status_job);
            painter.galley(
                egui::pos2(text_left, r.bottom() - status_galley.size().y - 5.5_f32),
                status_galley,
                status_color,
            );

            // Rich hover card with real top 3 active trait inclinations & work state
            let response = button
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    let tip_p = theme::palette(ui);
                    let tip_ink = tip_p.ink(hue);
                    let tip_status_color = match beacon {
                        EnsembleBeacon::Streaming | EnsembleBeacon::Ready => tip_p.ink(TEAL),
                        EnsembleBeacon::Tool => tip_p.ink(theme::ACCENT),
                        EnsembleBeacon::Paused => tip_p.ink(Color32::from_rgb(237, 133, 130)),
                        EnsembleBeacon::Waiting => tip_p.ink(tip_p.amber),
                        EnsembleBeacon::Stopped | EnsembleBeacon::Quiet => tip_p.muted,
                    };
                    ui.set_max_width(250.0_f32);
                    ui.horizontal(|ui| {
                        ui.strong(RichText::new(name).color(tip_ink));
                        if epoch > 1 {
                            ui.label(
                                RichText::new(format!("E1 → E{epoch}"))
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(tip_p.ink(tip_p.amber)),
                            );
                        } else if epoch == 1 {
                            ui.label(
                                RichText::new("Epoch 1")
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(tip_p.muted),
                            );
                        }
                    });
                    if let Some(work_id) = &active_work {
                        let work_title = self
                            .home_index
                            .activity(work_id)
                            .map_or(work_id.as_str(), |a| a.title.as_str());
                        ui.label(
                            RichText::new(format!(
                                "{status_short} · {}",
                                home::short_text(work_title, 36)
                            ))
                            .small()
                            .color(tip_status_color),
                        );
                    } else {
                        ui.label(
                            RichText::new(self.persona_state(id))
                                .small()
                                .color(tip_status_color),
                        );
                    }
                    let (live_eval, _, basis_code, _) =
                        ecosystem::persona_live_eval(self, id, work_filter);
                    if let Some(ev) = live_eval {
                        let drives = ecosystem::top_drives(ev, 3);
                        if !drives.is_empty() {
                            ui.add_space(4.0_f32);
                            ui.label(
                                RichText::new(if basis_code == "contextual" {
                                    "TOP LIVE INCLINATIONS"
                                } else {
                                    "TOP BASELINE INCLINATIONS"
                                })
                                .monospace()
                                .size(9.5_f32)
                                .color(tip_p.muted),
                            );
                            for (axis, val) in drives {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(title(&axis)).small());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("{val:+.2}"))
                                                    .monospace()
                                                    .size(11.0_f32)
                                                    .color(if val >= 0.0_f64 {
                                                        tip_p.ink(TEAL)
                                                    } else {
                                                        tip_p.ink(theme::ACCENT)
                                                    }),
                                            );
                                        },
                                    );
                                });
                            }
                        }
                        if basis_code == "contextual" {
                            let read_vad = |key: &str| {
                                ev.appraisal
                                    .features
                                    .get(key)
                                    .and_then(|f| f.value)
                                    .filter(|v| v.is_finite())
                            };
                            if let (Some(val), Some(aro), Some(dom)) = (
                                read_vad("valence"),
                                read_vad("arousal"),
                                read_vad("dominance"),
                            ) {
                                ui.add_space(4.0_f32);
                                let val_col = if val >= 0.08_f64 {
                                    tip_p.ink(tip_p.amber)
                                } else if val <= -0.08_f64 {
                                    tip_p.ink(theme::BLUE)
                                } else {
                                    tip_p.muted
                                };
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("AFFECT VAD")
                                            .monospace()
                                            .size(9.5_f32)
                                            .color(tip_p.muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "V {val:+.2} · A {aro:+.2} · D {dom:+.2}"
                                                ))
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(val_col),
                                            );
                                        },
                                    );
                                });
                            }
                        }
                    }
                    ui.add_space(4.0_f32);
                    ui.weak("Click: Persona Dossier · Double-click: Mind Studio");
                });
            response.context_menu(|ui| {
                if ui.button("Open Persona Dossier").clicked() {
                    *open_profile = Some(id.to_owned());
                    ui.close();
                }
                if ui.button("Open Mind Studio (Character Lab)").clicked() {
                    *open_mind = Some(id.to_owned());
                    ui.close();
                }
            });
            if response.double_clicked() {
                *open_mind = Some(id.to_owned());
            } else if response.clicked() {
                *open_profile = Some(id.to_owned());
            }
        };

        let shown = people.len().min(if in_menu { 4 } else { 6 });
        for person in &people[..shown] {
            draw_row(ui, person, &mut open_profile, &mut open_mind);
            ui.add_space(3.0_f32);
        }
        if shown < people.len() {
            egui::CollapsingHeader::new(
                RichText::new(counted(
                    (people.len() - shown) as u64,
                    "more persona",
                    "more personas",
                ))
                .size(12.0_f32)
                .color(palette.text),
            )
            .id_salt("ensemble-overflow")
            .show(ui, |ui| {
                for person in &people[shown..] {
                    draw_row(ui, person, &mut open_profile, &mut open_mind);
                    ui.add_space(3.0_f32);
                }
            });
        }

        if let Some(id) = open_mind {
            self.persona = id;
            self.character_tab = 0;
            self.layout.editor = Editor::Character;
            if in_menu {
                ui.close();
            }
        } else if let Some(id) = open_profile {
            self.open_roster_profile(&id);
            if in_menu {
                ui.close();
            }
        }
    }
}
