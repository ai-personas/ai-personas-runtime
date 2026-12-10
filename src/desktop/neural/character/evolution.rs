use super::super::*;
use super::{disposition_color, scroll_or_inline};

/// Interactive 4-stage Causal Evolution Arc — the sole crisp selector for Lens 3
/// (`Evolution & Maturation`), displaying active rings + live count badges per stage.
/// Returns an optional sub-tab target (`3`, `4`, `7`, or `10`) when a stage node is clicked.
#[allow(clippy::too_many_arguments)]
fn paint_causal_evolution_arc(
    ui: &mut Ui,
    epoch: u64,
    development_count: usize,
    comparisons: usize,
    revisions: usize,
    active_tab: usize,
    hue: Color32,
    p: theme::Palette,
) -> Option<usize> {
    let dark = p.dark;
    let stages: [(&str, &str, &str, String, Option<usize>, usize, Color32); 4] = [
        (
            "01",
            "Epochs",
            "Epoch Revisions",
            if epoch > 0 {
                format!("E1 → E{epoch} lineage")
            } else {
                "Pending origin".into()
            },
            (revisions > 0).then_some(revisions),
            3,
            p.muted,
        ),
        (
            "02",
            "Development",
            "Development",
            counted(development_count as u64, "choice", "choices"),
            (development_count > 0).then_some(development_count),
            4,
            p.amber,
        ),
        (
            "03",
            "Trials",
            "Matched Trials",
            counted(comparisons as u64, "comparison", "comparisons"),
            (comparisons > 0).then_some(comparisons),
            7,
            PURPLE,
        ),
        (
            "04",
            "Overview",
            "Causal Overview",
            if epoch > 1 {
                format!("Adopted E{epoch} · active")
            } else if epoch == 1 {
                "Epoch 1 active".into()
            } else {
                "Unactivated".into()
            },
            (epoch > 0).then_some(epoch as usize),
            10,
            if epoch > 1 { TEAL } else { hue },
        ),
    ];

    let avail_w = ui.available_width().max(260.0_f32);
    let grid_2x2 = avail_w < 660.0_f32;
    let pad_x = 8.0_f32;
    let pad_y = 7.0_f32;
    let col_gap = if grid_2x2 { 16.0_f32 } else { 18.0_f32 };
    let row_gap = 10.0_f32;
    let node_h = 46.0_f32;
    let height = if grid_2x2 {
        pad_y * 2.0_f32 + node_h * 2.0_f32 + row_gap
    } else {
        pad_y * 2.0_f32 + node_h
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail_w, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        8,
        if dark { p.plinth } else { p.field },
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );

    let node_w = if grid_2x2 {
        ((avail_w - pad_x * 2.0_f32 - col_gap) * 0.5_f32).max(100.0_f32)
    } else {
        ((avail_w - pad_x * 2.0_f32 - col_gap * 3.0_f32) / 4.0_f32).max(60.0_f32)
    };
    let node_rects: [egui::Rect; 4] = std::array::from_fn(|idx| {
        if grid_2x2 {
            let col = idx % 2;
            let row = idx / 2;
            let x0 = rect.left() + pad_x + col as f32 * (node_w + col_gap);
            let y0 = rect.top() + pad_y + row as f32 * (node_h + row_gap);
            egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(node_w, node_h))
        } else {
            let x0 = rect.left() + pad_x + idx as f32 * (node_w + col_gap);
            let y0 = rect.top() + pad_y;
            egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(node_w, node_h))
        }
    });
    let mut clicked_tab = None;
    let wire_col = if epoch > 1 {
        p.ink(TEAL).gamma_multiply(0.55_f32)
    } else {
        p.muted.gamma_multiply(0.55_f32)
    };

    for (idx, (step, title_text, full_title, detail, badge_count, tab_target, accent)) in
        stages.iter().enumerate()
    {
        let node_rect = node_rects[idx];
        let resp = ui
            .interact(
                node_rect,
                ui.id().with(("causal-arc-stage", idx)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{full_title}: {detail}\nClick to view"));
        if resp.clicked() {
            clicked_tab = Some(*tab_target);
        }
        let is_selected = active_tab == *tab_target
            || (*tab_target == 10 && !matches!(active_tab, 3 | 4 | 7));
        let ink = p.ink(*accent);
        let fill = if is_selected {
            p.panel
                .lerp_to_gamma(ink, if dark { 0.16_f32 } else { 0.11_f32 })
        } else if resp.hovered() {
            p.hover
        } else {
            p.panel
        };
        let stroke_col = if is_selected {
            ink
        } else if resp.hovered() {
            ink.gamma_multiply(0.55_f32)
        } else {
            p.border
        };
        if is_selected {
            painter.rect_stroke(
                node_rect.expand(1.5_f32),
                7.5_f32,
                Stroke::new(
                    1.6_f32,
                    ink.gamma_multiply(if dark { 0.34_f32 } else { 0.24_f32 }),
                ),
                egui::StrokeKind::Outside,
            );
        }
        painter.rect(
            node_rect,
            6,
            fill,
            Stroke::new(if is_selected { 1.5_f32 } else { 0.9_f32 }, stroke_col),
            egui::StrokeKind::Inside,
        );
        // Left jewel accent bar
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(node_rect.left() + 1.0_f32, node_rect.top() + 5.0_f32),
                egui::pos2(node_rect.left() + 3.5_f32, node_rect.bottom() - 5.0_f32),
            ),
            2,
            ink,
        );
        let badge_layout = (*badge_count).map(|cnt| {
            let badge_txt = if *tab_target == 10 {
                format!("E{cnt}")
            } else {
                cnt.to_string()
            };
            let bfill = if is_selected {
                p.panel
                    .lerp_to_gamma(ink, if dark { 0.28_f32 } else { 0.18_f32 })
            } else {
                p.field
            };
            let bink = if is_selected {
                p.ink_on(*accent, bfill)
            } else {
                p.muted
            };
            let bg = painter.layout_no_wrap(badge_txt, FontId::monospace(9.5_f32), bink);
            let bw = (bg.size().x + 8.0_f32).max(18.0_f32);
            let bh = (bg.size().y + 3.0_f32).max(14.0_f32);
            (bg, bw, bh, bfill, bink)
        });
        let badge_reserve = badge_layout
            .as_ref()
            .map_or(0.0_f32, |(_, bw, _, _, _)| *bw + 6.0_f32);
        let max_title_w = (node_rect.width() - 14.0_f32 - badge_reserve).max(24.0_f32);
        let max_detail_w = (node_rect.width() - 14.0_f32).max(24.0_f32);
        let title_g = egui::WidgetText::from(design::semibold(
            format!("{step} · {title_text}"),
            11.5_f32,
        ))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_title_w,
            egui::FontSelection::Default,
        );
        let detail_g = egui::WidgetText::from(
            RichText::new(detail.as_str()).monospace().size(10.0_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_detail_w,
            egui::FontSelection::Default,
        );
        let title_col = if is_selected {
            p.ink_on(p.text, fill)
        } else {
            p.ink_on(*accent, fill)
        };
        let detail_col = p.ink_on(p.muted, fill);
        let title_h = title_g.size().y;
        let detail_h = detail_g.size().y;
        painter.galley(
            egui::pos2(
                node_rect.left() + 8.5_f32,
                node_rect.top() + 13.5_f32 - title_h * 0.5_f32,
            ),
            title_g,
            title_col,
        );
        if let Some((bg, bw, bh, bfill, bink)) = badge_layout {
            let brect = egui::Rect::from_center_size(
                egui::pos2(
                    node_rect.right() - 5.5_f32 - bw * 0.5_f32,
                    node_rect.top() + 13.5_f32,
                ),
                egui::vec2(bw, bh),
            );
            painter.rect_filled(brect, 4.0_f32, bfill);
            let bsz = bg.size();
            painter.galley(
                egui::pos2(
                    brect.center().x - bsz.x * 0.5_f32,
                    brect.center().y - bsz.y * 0.5_f32,
                ),
                bg,
                bink,
            );
        }
        painter.galley(
            egui::pos2(
                node_rect.left() + 8.5_f32,
                node_rect.bottom() - 12.5_f32 - detail_h * 0.5_f32,
            ),
            detail_g,
            detail_col,
        );

        // Directional causal connector arrow to next stage in the same row
        let draw_horiz = if grid_2x2 {
            idx == 0 || idx == 2
        } else {
            idx < 3
        };
        if draw_horiz {
            let ax0 = node_rect.right() + 2.5_f32;
            let ax1 = node_rect.right() + col_gap - 3.0_f32;
            let cy = node_rect.center().y;
            painter.line_segment(
                [egui::pos2(ax0, cy), egui::pos2(ax1 - 4.0_f32, cy)],
                Stroke::new(1.3_f32, wire_col),
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(ax1, cy),
                    egui::pos2(ax1 - 5.0_f32, cy - 3.2_f32),
                    egui::pos2(ax1 - 5.0_f32, cy + 3.2_f32),
                ],
                wire_col,
                Stroke::NONE,
            ));
        }
    }
    if grid_2x2 {
        let cx = rect.center().x;
        let y_top = node_rects[0].bottom() + 2.0_f32;
        let y_bot = node_rects[2].top() - 2.0_f32;
        if y_bot > y_top + 2.0_f32 {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx, y_bot),
                    egui::pos2(cx - 4.0_f32, y_top),
                    egui::pos2(cx + 4.0_f32, y_top),
                ],
                wire_col,
                Stroke::NONE,
            ));
        }
    }
    clicked_tab
}

fn format_action_summary(action: &Value) -> String {
    match action["kind"].as_str() {
        Some("reply") => "Reply in this decision".to_owned(),
        Some("operation") => {
            let tool = action["tool"].as_str().filter(|s| !s.is_empty());
            let id = action["id"].as_str().filter(|s| !s.is_empty());
            match (tool, id) {
                (Some(t), Some(i)) => format!("Operation · {t} ({i})"),
                (Some(t), None) => format!("Operation · {t}"),
                (None, Some(i)) => format!("Operation ({i})"),
                (None, None) => "Named operation".to_owned(),
            }
        }
        Some(other) => title(other),
        None => {
            if let Some(obj) = action.as_object() {
                let parts: Vec<String> = obj
                    .iter()
                    .take(4)
                    .map(|(k, v)| match v.as_str() {
                        Some(sv) => format!("{}: {}", title(k), excerpt(sv, 48)),
                        None => format!("{}: {v}", title(k)),
                    })
                    .collect();
                if parts.is_empty() {
                    "Recorded action".to_owned()
                } else {
                    parts.join(" · ")
                }
            } else {
                "Recorded action".to_owned()
            }
        }
    }
}

impl App {
    /// Lens 3: `Evolution & Maturation` — Unified causal arc (Origin Seed -> Investigation
    /// Questions -> Matched Behavioral Comparisons -> Adopted Epoch) + Revisions & Development.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn character_evolution_lens(
        &mut self,
        ui: &mut Ui,
        character: &data::Character,
        epoch: u64,
        revision_count: usize,
        dev_questions: usize,
        development_count: usize,
        comparison_count: usize,
        recent_activation_indices: &[usize],
        avail_h: f32,
        split: bool,
    ) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);

        let _ = dev_questions;
        if let Some(target) = paint_causal_evolution_arc(
            ui,
            epoch,
            development_count,
            comparison_count,
            revision_count,
            self.character_tab,
            hue,
            p,
        ) {
            self.character_tab = target;
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);

        match self.character_tab {
            7 => {
                if split {
                    self.comparisons(ui);
                } else {
                    let pane_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(pane_w, avail_h.max(380.0_f32)),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(pane_w);
                            self.comparisons(ui);
                        },
                    );
                }
            }
            3 => {
                if split {
                    self.character_revisions(ui, character);
                } else {
                    let pane_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(pane_w, avail_h.max(380.0_f32)),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(pane_w);
                            self.character_revisions(ui, character);
                        },
                    );
                }
            }
            4 => self.character_development(ui, split),
            _ => {
                // Unified Causal Overview
                let mut open_ref: Option<String> = None;
                let mut jump_tab: Option<usize> = None;
                let mut open_gen_ref: Option<String> = None;
                let scroll_id = egui::Id::new(("mind-evolution-overview", &self.persona));
                scroll_or_inline(
                    ui,
                    scroll_id,
                    split,
                    Some((avail_h - 102.0_f32).max(200.0_f32)),
                    |ui| {
                        // 1. Active Development Question Highlight
                        let questions: Vec<Value> = self
                            .records("development")
                            .iter()
                            .filter(|q| q["body"]["owner"] == self.persona)
                            .cloned()
                            .collect();
                        if let Some(q) = questions.first() {
                            let body = &q["body"];
                            let detail = &body["interpretation"];
                            let q_text = s(detail, "question");
                            let disp = detail["disposition"].as_str().unwrap_or("investigating");
                            let disp_hue = disposition_color(disp, p);
                            let q_id = s(&q["reference"], "id");
                            let q_ref = format!("development:{q_id}@{}", q["reference"]["revision"]);
                            card(ui)
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                        eyebrow(ui, "Active investigation question");
                                        theme::badge(ui, &title(disp), disp_hue);
                                        if questions.len() > 1 {
                                            ui.small(format!("+{} more", questions.len() - 1));
                                        }
                                        if ui.small_button("Question history…").clicked() {
                                            self.question_history.open(
                                                ui.ctx(),
                                                &self.root,
                                                q_ref,
                                                q_text.to_owned(),
                                            );
                                        }
                                        if ui.small_button("All choices →").clicked() {
                                            jump_tab = Some(4);
                                        }
                                    });
                                    ui.add_space(3.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            design::semibold(q_text, 13.0_f32).color(p.text),
                                        )
                                        .wrap(),
                                    );
                                });
                            ui.add_space(6.0_f32);
                        }

                        // 2. Featured Matched Behavioral Comparison (Comparison Compass + Reversal Beams!)
                        ui.horizontal(|ui| {
                            eyebrow(ui, "Latest matched behavioral proof");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if comparison_count > 1
                                        && ui
                                            .link(format!("All {comparison_count} comparisons →"))
                                            .clicked()
                                    {
                                        jump_tab = Some(7);
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0_f32);
                        self.comparisons_featured(ui, 1);
                        ui.add_space(8.0_f32);

                        // 3. Epoch Activation Trail Summary
                        if !recent_activation_indices.is_empty() {
                            ui.horizontal(|ui| {
                                eyebrow(ui, "Epoch activation trail");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.link("Full revision history →").clicked() {
                                            jump_tab = Some(3);
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0_f32);
                            for &ev_idx in recent_activation_indices {
                                let Some(ev) = self.events.get(ev_idx) else {
                                    continue;
                                };
                                let b = &ev["body"];
                                let reference = format!("experience:event-{}@1", ev["event"]);
                                let kind_lbl = if b["choice"]["kind"] == "rollback" {
                                    "Rollback"
                                } else if b["epoch"] == 1 {
                                    "Initial activation"
                                } else {
                                    "Adopted activation"
                                };
                                card(ui)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            theme::badge(
                                                ui,
                                                &format!("Epoch {}", b["epoch"]),
                                                if kind_lbl == "Rollback" { PURPLE } else { TEAL },
                                            );
                                            ui.label(
                                                design::semibold(kind_lbl, 14.0_f32).color(p.text),
                                            );
                                            ui.small(time_label(
                                                ev["created"].as_i64().unwrap_or(0),
                                            ));
                                        });
                                        if let Some(reason) = b["choice"]["reason"].as_str() {
                                            document::message_markdown(ui, reason);
                                        }
                                        ui.add_space(3.0_f32);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.small_button("Inspect later decisions").clicked()
                                            {
                                                open_gen_ref = Some(reference.clone());
                                            }
                                            if ui.small_button("Open event ↗").clicked() {
                                                open_ref = Some(reference);
                                            }
                                        });
                                    });
                                ui.add_space(5.0_f32);
                            }
                        }
                    },
                );
                if let Some(reference) = open_gen_ref {
                    self.open_generation(ui.ctx(), self.persona.clone(), reference, None);
                } else if let Some(reference) = open_ref {
                    self.open_resource(ui.ctx(), reference);
                } else if let Some(tab) = jump_tab {
                    self.character_tab = tab;
                }
            }
        }
    }

    fn character_development(&mut self, ui: &mut Ui, split: bool) {
        let scope = (self.persona.clone(), self.work.clone());
        if self.development_scope != scope {
            self.development_scope = scope;
            self.development_anchor.clear();
        }
        let width = ui.available_width();
        let scroll_id = egui::Id::new((
            "character-development",
            &self.persona,
            &self.work,
            &self.development_anchor,
            self.development_filter,
            self.development_all_work,
        ));
        scroll_or_inline(ui, scroll_id, split, None, |ui| {
            ui.set_max_width(width.min(ui.available_width()));
            self.character_development_contents(ui);
        });
    }

    fn character_development_contents(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let questions: Vec<_> = self
            .records("development")
            .iter()
            .filter(|q| q["body"]["owner"] == self.persona)
            .cloned()
            .collect();
        section(ui, "Development questions", &format!("{}", questions.len()));
        if questions.is_empty() {
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("This persona has not opened a development question.");
            });
        }
        for question in questions {
            let body = &question["body"];
            let detail = &body["interpretation"];
            let id = s(&question["reference"], "id");
            let reference = format!("development:{id}@{}", question["reference"]["revision"]);
            let applications: Vec<_> = self
                .records("question_applications")
                .iter()
                .filter(|r| r["question_id"] == id)
                .cloned()
                .collect();
            let text = s(detail, "question");
            let pending = applications
                .iter()
                .flat_map(|a| a["linked_responses_now"].as_array().into_iter().flatten())
                .filter(|r| r["interpretations"].as_array().is_some_and(Vec::is_empty))
                .count();
            let closed = detail["disposition"] == "closed";
            let follow_ups = body["follow_ups"].as_array().map_or(0, Vec::len);
            let practice = body["disposition_subject"]["kind"] == "practice_application";
            let disp_raw = detail["disposition"].as_str().unwrap_or("");
            let disp_hue = disposition_color(disp_raw, p);
            let disposition = detail["disposition"].as_str().map(|s| match (practice, s) {
                (true, "supported") => "Practice supported".to_owned(),
                (true, _) => "Practice observed".to_owned(),
                _ => title(s),
            });
            ui.push_id(&reference, |ui| {
                let frame = card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        if let Some(status) = &disposition {
                            theme::badge(ui, status, disp_hue);
                        }
                        if closed && disposition.as_deref() != Some("Closed") {
                            theme::badge(ui, "Closed", theme::ACCENT);
                        }
                        if follow_ups > 0 {
                            theme::badge(
                                ui,
                                &counted(follow_ups as u64, "follow-up", "follow-ups"),
                                PURPLE,
                            );
                        }
                        if !applications.is_empty() {
                            theme::badge(
                                ui,
                                &counted(applications.len() as u64, "application", "applications"),
                                p.muted,
                            );
                        }
                        if pending > 0 {
                            theme::badge(
                                ui,
                                &format!(
                                    "{} without finding",
                                    counted(pending as u64, "return", "returns")
                                ),
                                theme::ACCENT,
                            );
                        }
                    });
                    ui.add_space(4.0_f32);
                    let heading = document::excerpt(
                        text,
                        if ui.available_width() < 510.0_f32 { 54 } else { 88 },
                    );
                    // CollapsingHeader's default single-line text otherwise widens the entire scroll area.
                    let wrap = (ui.available_width()
                        - ui.spacing().indent
                        - 2.0_f32 * ui.spacing().button_padding.x)
                        .max(1.0_f32);
                    let heading = egui::WidgetText::from(
                        design::semibold(heading, 14.0_f32).color(p.text),
                    )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Wrap),
                            wrap,
                            egui::TextStyle::Button,
                        );
                    egui::CollapsingHeader::new(heading)
                        .id_salt("question")
                        .show(ui, |ui| {
                            document::message_markdown(ui, text);
                            if let Some(status) = &disposition {
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Recorded disposition");
                                    theme::badge(ui, status, disp_hue);
                                    if let Some(call) = body["origin_decision"].as_str() {
                                        if ui.link("Opening decision").clicked() {
                                            self.open_resource(
                                                ui.ctx(),
                                                format!("experience:{call}@1"),
                                            );
                                        }
                                    }
                                });
                            }
                            if closed {
                                if let Some(reason) = body["closure"]["reason"].as_str() {
                                    ui.label(
                                        design::semibold("Closed", theme::SMALL_TEXT)
                                            .color(p.ink(theme::ACCENT)),
                                    );
                                    document::message_markdown(ui, reason);
                                    if let Some(decision) = body["closure"]["decision"].as_str() {
                                        if ui.small_button("Closure decision ↗").clicked() {
                                            self.open_resource(
                                                ui.ctx(),
                                                format!("experience:{decision}@1"),
                                            );
                                        }
                                    }
                                }
                            }
                            if practice {
                                ui.weak("This verdict is about one use of a practice, not changed weights. Trace the question history to check its evidence.");
                            }
                            self.development_follow_ups(ui, &reference, body);
                            if let Some(text) = detail["interpretation"]
                                .as_str()
                                .filter(|t| !t.trim().is_empty())
                            {
                                document::message_markdown(ui, text);
                            }
                            if let Some(text) = detail["prediction"]
                                .as_str()
                                .filter(|t| !t.trim().is_empty())
                            {
                                ui.label(
                                    design::semibold("Prediction", theme::SMALL_TEXT)
                                        .color(p.muted),
                                );
                                document::message_markdown(ui, text);
                            }
                            if let Some(text) = detail["alternatives"]
                                .as_str()
                                .filter(|t| !t.trim().is_empty())
                            {
                                ui.label(
                                    design::semibold(
                                        "Alternative considered",
                                        theme::SMALL_TEXT,
                                    )
                                    .color(p.muted),
                                );
                                document::message_markdown(ui, text);
                            }
                            if let Some(condition) = detail["revisit"]["condition"]
                                .as_str()
                                .filter(|t| !t.trim().is_empty())
                            {
                                let label = if closed {
                                    "Previous revisit condition"
                                } else {
                                    "Revisit when"
                                };
                                ui.label(
                                    design::semibold(label, theme::SMALL_TEXT).color(p.muted),
                                );
                                document::message_markdown(ui, condition);
                            }
                            for r in detail["evidence"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                            {
                                if ui.small_button(r).clicked() {
                                    self.open_resource(ui.ctx(), r.into());
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("Open full question").clicked() {
                                    self.open_resource(ui.ctx(), reference.clone());
                                }
                                if ui.small_button("Trace question history…").clicked() {
                                    self.question_history.open(
                                        ui.ctx(),
                                        &self.root,
                                        reference.clone(),
                                        text.to_owned(),
                                    );
                                }
                            });
                            for application in &applications {
                                ui.add_space(6.0_f32);
                                egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(6)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        let work = self
                                            .records("work")
                                            .iter()
                                            .find(|w| w["body"]["id"] == application["work"])
                                            .map(|w| activity_title(&w["body"]))
                                            .unwrap_or("Activity");
                                        let role = if application["action"].is_object() {
                                            "Tried an action"
                                        } else {
                                            "Examined this question"
                                        };
                                        ui.horizontal_wrapped(|ui| {
                                            if let Some(ep) = application["epoch"]
                                                .as_u64()
                                                .filter(|&ep| ep > 0)
                                            {
                                                theme::badge(
                                                    ui,
                                                    &format!("Epoch {ep}"),
                                                    TEAL,
                                                );
                                            }
                                            ui.label(
                                                design::semibold(
                                                    format!("{role} in {}", excerpt(work, 88)),
                                                    14.0_f32,
                                                )
                                                .color(p.text),
                                            );
                                        });
                                        let watch = s(application, "watch_for");
                                        if !watch.is_empty() {
                                            document::message_markdown(ui, watch);
                                        }
                                        if ui
                                            .small_button("Application record ↗")
                                            .on_hover_text(s(application, "reference"))
                                            .clicked()
                                        {
                                            self.open_resource(
                                                ui.ctx(),
                                                s(application, "reference").into(),
                                            );
                                        }
                                        for feedback in application["linked_responses_now"]
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                        {
                                            let relation = title(s(feedback, "relation"));
                                            ui.horizontal_wrapped(|ui| {
                                                if ui
                                                    .small_button(format!(
                                                        "{relation} #{} from {} ↗",
                                                        feedback["sequence"],
                                                        self.label(s(feedback, "author"))
                                                    ))
                                                    .on_hover_text(s(feedback, "experience"))
                                                    .clicked()
                                                {
                                                    self.open_resource(
                                                        ui.ctx(),
                                                        s(feedback, "experience").into(),
                                                    );
                                                }
                                                if let Some(interpretations) =
                                                    feedback["interpretations"].as_array()
                                                {
                                                    if interpretations.is_empty() {
                                                        ui.weak("No recorded question finding");
                                                    }
                                                    for decision in interpretations
                                                        .iter()
                                                        .filter_map(Value::as_str)
                                                    {
                                                        if ui
                                                            .small_button("Interpreted ↗")
                                                            .on_hover_text(decision)
                                                            .clicked()
                                                        {
                                                            self.open_resource(
                                                                ui.ctx(),
                                                                decision.into(),
                                                            );
                                                        }
                                                    }
                                                }
                                            });
                                        }
                                        for item in body["question_observations"]
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                            .filter(|o| {
                                                o["observation"]["application"]
                                                    == application["reference"]
                                            })
                                        {
                                            let note = &item["observation"];
                                            let finding = s(note, "finding");
                                            ui.add_space(4.0_f32);
                                            ui.horizontal_wrapped(|ui| {
                                                theme::badge(
                                                    ui,
                                                    &title(finding),
                                                    disposition_color(finding, p),
                                                );
                                                if ui.small_button("Observed outcome ↗").clicked() {
                                                    self.open_resource(
                                                        ui.ctx(),
                                                        s(note, "outcome").into(),
                                                    );
                                                }
                                            });
                                            let interpretation = s(note, "interpretation");
                                            if !interpretation.trim().is_empty() {
                                                document::message_markdown(ui, interpretation);
                                            }
                                        }
                                    });
                            }
                        });
                });
                let r = frame.response.rect.shrink(1.0_f32);
                ui.painter().line_segment(
                    [
                        r.left_top() + egui::vec2(1.0_f32, 7.0_f32),
                        r.left_bottom() + egui::vec2(1.0_f32, -7.0_f32),
                    ],
                    Stroke::new(2.5_f32, p.ink(disp_hue)),
                );
            });
            ui.add_space(8.0_f32);
        }
        ui.add_space(12.0_f32);

        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut self.development_all_work, "Across all tasks")
                .changed()
            {
                let manual_id = egui::Id::new((
                    "dev-scope-manual",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                ui.data_mut(|d| d.insert_temp(manual_id, true));
                self.development_anchor.clear();
            }
            ui.weak(if self.development_all_work {
                "Continuing persona history"
            } else {
                "Selected task only"
            });
        });
        let decisions: Vec<&Value> = self
            .character_decisions
            .iter()
            .rev()
            .filter(|d| {
                d["actor"] == self.persona && (self.development_all_work || d["work"] == self.work)
            })
            .collect();
        if decisions.is_empty() {
            ui.add_space(10.0_f32);
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("No accepted character-maintenance decisions in this scope.");
            });
            return;
        }
        let no_change = decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "no_change")
            .count();
        let trials = decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "trial")
            .count();
        let edits = trials
            + decisions
                .iter()
                .flat_map(|d| d["operations"].as_array().into_iter().flatten())
                .filter(|op| op["tool"] == "persona.patch")
                .count();
        let bindings = decisions
            .iter()
            .filter(|d| matches!(d["next_model"]["kind"].as_str(), Some("activate" | "rollback")))
            .count();
        ui.add_space(10.0_f32);
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let items = [
                (
                    counted(decisions.len() as u64, "accepted decision", "accepted decisions"),
                    self.color(&self.persona),
                ),
                (
                    counted(no_change as u64, "no-change choice", "no-change choices"),
                    p.muted,
                ),
                (
                    format!(
                        "{edits} parameter {}",
                        if edits == 1 { "proposal" } else { "proposals" }
                    ),
                    PURPLE,
                ),
                (
                    format!(
                        "{bindings} model {}",
                        if bindings == 1 { "switch" } else { "switches" }
                    ),
                    TEAL,
                ),
            ];
            let columns = if ui.available_width() >= 820.0_f32 { 4 } else { 2 };
            ui.columns(columns, |columns| {
                let count = columns.len();
                for (index, (label, tint)) in items.iter().enumerate() {
                    theme::badge(&mut columns[index % count], label, *tint);
                    columns[index % count].add_space(6.0_f32);
                }
            });
            ui.add_space(6.0_f32);
            ui.weak("Includes initialization. Model switches are accepted activation or rollback choices. Counts describe decisions, not useful learning; appraisals, parameter proposals and comparisons remain distinct.");
        });
        ui.add_space(12.0_f32);
        ui.horizontal_wrapped(|ui| {
            for (index, label) in [
                "All choices",
                "No change",
                "Declared change",
                "Deferred",
                "Personal trials",
                "Behavior after a result",
                "Before acting",
            ]
            .iter()
            .enumerate()
            {
                if ui
                    .selectable_value(&mut self.development_filter, index, *label)
                    .changed()
                {
                    self.development_anchor.clear();
                }
            }
        });
        let visible: Vec<&Value> = decisions
            .into_iter()
            .filter(|d| match self.development_filter {
                1 => d["maintenance"]["kind"] == "no_change",
                2 => d["maintenance"]["kind"] == "change",
                3 => d["maintenance"]["kind"] == "defer",
                4 => d["maintenance"]["kind"] == "trial",
                5 => d["behavior"].is_object(),
                6 => d["next_appraisal"]["kind"] == "before_action" || d["pre_action"].is_object(),
                _ => true,
            })
            .collect();
        const PAGE: usize = 25;
        let mut start = visible
            .iter()
            .position(|d| d["invocation"] == self.development_anchor)
            .unwrap_or(0);
        let range_text = format!(
            "{}–{} of {}",
            if visible.is_empty() { 0 } else { start + 1 },
            (start + PAGE).min(visible.len()),
            counted(
                visible.len() as u64,
                "matching decision",
                "matching decisions",
            )
        );
        let (prev_clicked, next_clicked) =
            design::editorial_pager(ui, &range_text, start > 0, start + PAGE < visible.len());
        if prev_clicked {
            start = start.saturating_sub(PAGE);
            self.development_anchor = if start == 0 {
                String::new()
            } else {
                s(visible[start], "invocation").into()
            };
        } else if next_clicked {
            start += PAGE;
            self.development_anchor = s(visible[start], "invocation").into();
        }
        // Only the visible page is copied before opening a resource can mutate
        // the editor; retaining history does not require laying it all out.
        let page: Vec<Value> = visible
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|d| (*d).clone())
            .collect();
        ui.add_space(8.0_f32);
        ui.vertical(|ui| {
            if page.is_empty() {
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.weak("No accepted choices match this filter.");
                });
            }
            for decision in &page {
                ui.push_id(s(decision, "invocation"), |ui| {
                    let maintenance = &decision["maintenance"];
                    let kind = s(maintenance, "kind");
                    let next = s(&decision["next_model"], "kind");
                    let disp_hue = disposition_color(kind, p);
                    let card_accent = if next == "activate" {
                        TEAL
                    } else if next == "rollback" {
                        theme::ACCENT
                    } else {
                        disp_hue
                    };
                    let frame = card(ui).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let label = if kind.is_empty() {
                                "Disposition unavailable".into()
                            } else {
                                title(kind)
                            };
                            theme::badge(ui, &label, disp_hue);
                            match next {
                                "activate" => theme::badge(ui, "Model switch · Activate", TEAL),
                                "rollback" => {
                                    theme::badge(ui, "Model switch · Rollback", theme::ACCENT)
                                }
                                "" => {
                                    ui.weak("Next model unavailable");
                                }
                                other => {
                                    ui.weak(format!("Next model: {}", title(other)));
                                }
                            }
                            if let Some(basis) = decision["basis"].as_str() {
                                theme::badge(
                                    ui,
                                    &title(basis),
                                    if basis == "contextual" { TEAL } else { p.muted },
                                );
                            }
                            ui.small(
                                decision["accepted_utc"]
                                    .as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| format!("Unix {}", decision["accepted"])),
                            );
                        });
                        ui.add_space(7.0_f32);
                        let reason = s(maintenance, "reason");
                        if reason.is_empty() {
                            ui.weak(
                                "No reason is present in this retained field; inspect the exact decision.",
                            );
                        } else {
                            document::message_markdown(ui, reason);
                        }
                        let behavior = &decision["behavior"];
                        if let Some(scope) = behavior["kind"].as_str() {
                            ui.add_space(5.0_f32);
                            let scope_label = match scope {
                                "local" => "Kept this result local",
                                "undecided" => "Reserved judgment",
                                "next_time" => "Experiment for a later occasion",
                                "practice" => "Tried an approach in this decision",
                                _ => "Behavioral choice",
                            };
                            theme::badge(ui, scope_label, disposition_color(scope, p));
                            if let Some(reason) = behavior["reason"]
                                .as_str()
                                .filter(|r| !r.trim().is_empty())
                            {
                                document::message_markdown(ui, reason);
                            }
                            let plan = &behavior["plan"];
                            if plan.is_object() {
                                for (label, key) in [
                                    ("When", "when"),
                                    ("Approach", "approach"),
                                    ("Alternative", "alternative"),
                                    ("Prediction", "watch_for"),
                                    ("Worth preserving", "preserve"),
                                ] {
                                    if let Some(text) =
                                        plan[key].as_str().filter(|t| !t.trim().is_empty())
                                    {
                                        ui.label(
                                            design::semibold(label, theme::SMALL_TEXT)
                                                .color(p.muted),
                                        );
                                        document::message_markdown(ui, text);
                                    }
                                }
                                if let Some(r) = plan["outcome"].as_str() {
                                    if ui
                                        .small_button("Observed consequence →")
                                        .on_hover_text(r)
                                        .clicked()
                                    {
                                        self.open_resource(ui.ctx(), r.into());
                                    }
                                }
                                if behavior["action"].is_object() {
                                    let summary = format_action_summary(&behavior["action"]);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Action tried: {summary}"))
                                                .size(13.0_f32)
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    ui.collapsing("Raw action JSON", |ui| {
                                        let pretty = serde_json::to_string_pretty(&behavior["action"])
                                            .unwrap_or_else(|_| behavior["action"].to_string());
                                        design::code_block(ui, Some("Action JSON"), &pretty, true);
                                    });
                                }
                                ui.weak("A forecast, not a finding. Look for a later observation and the author’s interpretation.");
                            }
                        }
                        if maintenance["kind"] == "trial" {
                            ui.add_space(6.0_f32);
                            egui::Frame::new()
                                .fill(p.field)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(6)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let q_text = s(maintenance, "question");
                                    if !q_text.trim().is_empty() {
                                        document::message_markdown(ui, q_text);
                                    }
                                    if maintenance.get("outcome").is_some_and(Value::is_null) {
                                        ui.label("Based on the earlier choice itself; no outcome cited.");
                                    }
                                    for (label, key) in [
                                        ("Prediction", "prediction"),
                                        ("Worth preserving", "preserve"),
                                        ("Other possible cause", "alternative_explanation"),
                                    ] {
                                        let val = s(maintenance, key);
                                        if !val.trim().is_empty() {
                                            ui.label(
                                                design::semibold(label, theme::SMALL_TEXT)
                                                    .color(p.muted),
                                            );
                                            document::message_markdown(ui, val);
                                        }
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, key) in [
                                            ("Earlier choice", "decision"),
                                            ("Observed outcome", "outcome"),
                                        ] {
                                            if let Some(r) = maintenance[key].as_str() {
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(r)
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), r.into());
                                                }
                                            }
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, key) in [
                                            ("Candidate as proposed", "candidate"),
                                            ("Personal question", "development"),
                                            ("Before & after on recorded inputs", "result"),
                                        ] {
                                            if let Some(r) = decision["trial"][key].as_str() {
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(r)
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), r.into());
                                                }
                                            }
                                        }
                                    });
                                    ui.weak("Proposed numerical experiment. Comparison, adoption and benefit are separate observations.");
                                });
                        }
                        for version in decision["deferred_questions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            if let Some(reference) = version["written"].as_str() {
                                if ui
                                    .small_button("Open the question this choice retained →")
                                    .on_hover_text(reference)
                                    .clicked()
                                {
                                    self.open_resource(ui.ctx(), reference.into());
                                }
                            }
                        }
                        if let Some(source) = decision["pre_action"]["source"].as_str() {
                            ui.label(
                                design::semibold("Received the pre-action appraisal", 14.0_f32)
                                    .color(p.text),
                            );
                            let judgment_reason = s(&decision["judgment"], "reason");
                            if !judgment_reason.trim().is_empty() {
                                document::message_markdown(ui, judgment_reason);
                            }
                            if ui
                                .small_button("Open earlier pause →")
                                .on_hover_text(source)
                                .clicked()
                            {
                                self.open_resource(ui.ctx(), source.to_owned());
                            }
                            ui.weak("The numerical result and its grounds reached this choice. That does not show what the person would have chosen without them.");
                        } else if let Some(error) = decision["pre_action"]["error"].as_str() {
                            ui.label(format!("Pre-action link not verified: {error}"));
                        }
                        if decision["next_appraisal"]["kind"] == "before_action" {
                            ui.label(
                                design::semibold("Paused before choosing", 14.0_f32).color(p.text),
                            );
                            for (index, option) in decision["next_appraisal"]["alternatives"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .enumerate()
                            {
                                if let Some(text) =
                                    option.as_str().or(option["action"].as_str())
                                {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        ui.label(
                                            RichText::new(format!("{}.", index + 1))
                                                .color(p.muted),
                                        );
                                        ui.vertical(|ui| {
                                            ui.set_width(ui.available_width().max(1.0_f32));
                                            document::message_markdown(ui, text);
                                        });
                                    });
                                }
                            }
                            if decision["next_appraisal"]["alternatives"]
                                .as_array()
                                .is_none_or(Vec::is_empty)
                            {
                                ui.weak("No options named at the pause.");
                            } else {
                                ui.weak("These are the person's options, not actions performed by the pause.");
                            }
                        }
                        if let Some(choice) = decision["next_appraisal"]["kind"].as_str() {
                            ui.small(format!("Next appraisal · {}", title(choice)));
                            if let Some(reason) = decision["next_appraisal"]["reason"]
                                .as_str()
                                .filter(|r| !r.trim().is_empty())
                            {
                                document::message_markdown(ui, reason);
                            }
                        }
                        for operation in decision["operations"].as_array().into_iter().flatten() {
                            let label = match s(operation, "tool") {
                                "persona.initialize" => "Initial parameters",
                                "persona.evaluate" => "Contextual appraisal",
                                "persona.paths" => "Recorded numerical paths",
                                "persona.replay_input" => "Preview of a prior encounter",
                                "persona.patch" => "Parameter candidate",
                                "persona.assess" => "Character comparison",
                                other => other,
                            };
                            ui.small(format!("Requested: {label}"));
                        }
                        if decision["next_model"]["kind"] != "preserve" {
                            let reason = s(&decision["next_model"], "reason");
                            if !reason.trim().is_empty() {
                                document::message_markdown(ui, reason);
                            }
                            if let Some(candidate) = decision["next_model"]["candidate"].as_str() {
                                if ui.small_button("Inspect chosen candidate →").clicked() {
                                    self.open_resource(ui.ctx(), candidate.into());
                                }
                            }
                        }
                        if self.development_all_work {
                            let work = s(decision, "work");
                            let need = self
                                .records("work")
                                .iter()
                                .find(|w| w["body"]["id"] == work)
                                .map(|w| activity_title(&w["body"]))
                                .unwrap_or(work);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Task: {}", excerpt(need, 100)))
                                        .small()
                                        .weak(),
                                )
                                .wrap(),
                            )
                            .on_hover_text(need);
                        }
                        ui.add_space(8.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(r) = decision["character_use"].as_str() {
                                if ui.small_button("Numerical paths…").clicked() {
                                    self.character_paths.open(ui.ctx(), &self.root, decision);
                                }
                                if ui.small_button("Character supplied →").clicked() {
                                    self.open_resource(ui.ctx(), r.into());
                                }
                            }
                            if ui.small_button("Inspect decision →").clicked() {
                                self.open_resource(ui.ctx(), s(decision, "response").into());
                            }
                            if ui.small_button("Supplied context →").clicked() {
                                self.open_resource(ui.ctx(), s(decision, "request").into());
                            }
                        });
                    });
                    let r = frame.response.rect.shrink(1.0_f32);
                    ui.painter().line_segment(
                        [
                            r.left_top() + egui::vec2(1.0_f32, 7.0_f32),
                            r.left_bottom() + egui::vec2(1.0_f32, -7.0_f32),
                        ],
                        Stroke::new(2.5_f32, p.ink(card_accent)),
                    );
                });
                ui.add_space(9.0_f32);
            }
        });
    }
}
