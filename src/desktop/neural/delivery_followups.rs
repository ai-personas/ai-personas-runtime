//! Human feedback and attributable replies for the selected, immutable edition.
use super::*;
use ai_personas::neural::delivery_feedback;
use std::path::Path;

const PAGE: usize = 4;

fn message_preview(ui: &mut Ui, reference: &str, event: i64, text: &str) {
    let long = text.chars().nth(360).is_some() || text.lines().nth(5).is_some();
    let expand_id = egui::Id::new(("edition-message-expand", reference, event));
    let expanded = !long
        || ui
            .ctx()
            .data(|d| d.get_temp::<bool>(expand_id).unwrap_or(false));
    if expanded {
        ui.add(egui::Label::new(text).wrap().selectable(true));
    } else {
        let key = egui::Id::new(("edition-message-preview", reference, event));
        let preview = ui.ctx().data_mut(|cache| {
            cache
                .get_temp_mut_or_insert_with(key, || document::excerpt(text, 360))
                .clone()
        });
        ui.add(egui::Label::new(preview).wrap().selectable(true));
    }
    if long {
        let toggle = if expanded { "Show less" } else { "Read more" };
        if ui
            .link(RichText::new(toggle).size(theme::SMALL_TEXT))
            .clicked()
        {
            ui.ctx().data_mut(|d| d.insert_temp(expand_id, !expanded));
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    reference: String,
    offset: usize,
    sequence: Option<i64>,
    reader: Option<mpsc::Receiver<Result<Value, String>>>,
    report: Option<Result<Value, String>>,
}

impl Panel {
    fn read(&mut self, ctx: &egui::Context, root: &Path, sequence: Option<i64>) {
        self.sequence = sequence;
        let (tx, rx) = mpsc::channel();
        self.reader = Some(rx);
        let (ctx, root, reference, offset) = (
            ctx.clone(),
            root.to_owned(),
            self.reference.clone(),
            self.offset,
        );
        std::thread::spawn(move || {
            let result = data::open(&root)
                .and_then(|db| delivery_feedback::history(&db, &reference, offset, PAGE));
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn update(&mut self, ctx: &egui::Context, root: &Path, reference: &str, sequence: Option<i64>) {
        if self.reference != reference {
            *self = Self {
                reference: reference.into(),
                ..Self::default()
            };
        }
        if let Some(rx) = &self.reader {
            match rx.try_recv() {
                Ok(page) => {
                    self.report = Some(page);
                    self.reader = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.report = Some(Err("The feedback reader stopped.".into()));
                    self.reader = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.reader.is_none() && (self.report.is_none() || self.sequence != sequence) {
            self.read(ctx, root, sequence);
        }
    }
}

impl App {
    pub(super) fn delivery_followup_summary(&mut self, ui: &mut Ui, reference: &str) {
        let sequence = self.home_index.latest_event(&self.work);
        self.delivery_followups
            .update(ui.ctx(), &self.root, reference, sequence);
        let panel = &self.delivery_followups;
        let Some(result) = &panel.report else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Loading follow-ups…");
            });
            return;
        };
        let report = match result {
            Ok(report) => report,
            Err(problem) => {
                ui.colored_label(ui.visuals().error_fg_color, problem);
                if ui.button("Retry feedback").clicked() {
                    self.delivery_followups.read(ui.ctx(), &self.root, sequence);
                }
                return;
            }
        };
        let total = report["total"].as_u64().unwrap_or(0) as usize;
        if total == 0 {
            ui.weak("No feedback messages to the issuer on this edition.");
            return;
        }
        let mut receipt = None;
        let mut open = None;
        let mut file = None;
        let p = theme::palette(ui);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        for message in report["messages"].as_array().into_iter().flatten() {
            let Some(event) = message["event"].as_i64() else {
                continue;
            };
            ui.push_id(("delivery-feedback", event), |ui| {
                let msg_resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin {
                        left: 13,
                        right: 10,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        let inner_w = ui.available_width().max(120.0_f32);
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                            let (crest, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(20.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .circle_filled(crest.center(), 10.0_f32, p.header);
                            theme::paint_icon(
                                ui.painter(),
                                crest.shrink(4.5_f32),
                                Icon::People,
                                p.ink(theme::ACCENT),
                            );
                            ui.strong(s(message, "sender"));
                            ui.small(RichText::new(s(message, "utc")).color(p.muted));
                        });
                        let text = s(message, "text");
                        if !text.is_empty() {
                            ui.add_space(3.0_f32);
                            message_preview(ui, reference, event, text);
                        }
                        let source = s(message, "experience");
                        if let Some((r, name)) =
                            overview::source_file_links(ui, &message["attachments"], source)
                        {
                            file = Some((r, (source.to_owned(), name)));
                        }
                        ui.add_space(3.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if ui.link("Open message").clicked() {
                                open = Some(event);
                            }
                            if ui.link("Check receipt").clicked() {
                                receipt = Some(event);
                            }
                        });
                        for reply in message["replies"].as_array().into_iter().flatten() {
                            let Some(reply_event) = reply["event"].as_i64() else {
                                continue;
                            };
                            let reply_sender = s(reply, "sender");
                            let reply_hue = persona_color(reply_sender);
                            let reply_ink = p.ink(reply_hue);
                            ui.push_id(("delivery-reply", reply_event), |ui| {
                                ui.add_space(5.0_f32);
                                let reply_resp = egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(0.85_f32, p.border))
                                    .corner_radius(6)
                                    .outer_margin(egui::Margin {
                                        left: 10,
                                        right: 0,
                                        top: 0,
                                        bottom: 0,
                                    })
                                    .inner_margin(egui::Margin {
                                        left: 12,
                                        right: 10,
                                        top: 7,
                                        bottom: 7,
                                    })
                                    .show(ui, |ui| {
                                        let rw = ui.available_width().max(100.0_f32);
                                        ui.set_width(rw);
                                        ui.set_max_width(rw);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing =
                                                egui::vec2(6.0_f32, 3.0_f32);
                                            if !reply_sender.is_empty() {
                                                let (sig_rect, _) = ui.allocate_exact_size(
                                                    egui::Vec2::splat(20.0_f32),
                                                    egui::Sense::hover(),
                                                );
                                                self.paint_persona_sigil(
                                                    ui,
                                                    sig_rect,
                                                    reply_sender,
                                                    work_filter,
                                                );
                                            }
                                            ui.label(
                                                RichText::new(self.label(reply_sender))
                                                    .strong()
                                                    .color(reply_ink),
                                            )
                                            .on_hover_text(reply_sender);
                                            ui.small(
                                                RichText::new(s(reply, "utc")).color(p.muted),
                                            );
                                        });
                                        let rtext = s(reply, "text");
                                        if !rtext.is_empty() {
                                            ui.add_space(3.0_f32);
                                            message_preview(ui, reference, reply_event, rtext);
                                        }
                                        ui.add_space(2.0_f32);
                                        if ui.link("Open reply").clicked() {
                                            open = Some(reply_event);
                                        }
                                    })
                                    .response;
                                let rr = reply_resp.rect;
                                if rr.height() > 12.0_f32 {
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(rr.left() + 1.5_f32, rr.top() + 5.0_f32),
                                            egui::pos2(rr.left() + 4.0_f32, rr.bottom() - 5.0_f32),
                                        ),
                                        1.5_f32,
                                        reply_ink,
                                    );
                                }
                            });
                        }
                    })
                    .response;
                let mr = msg_resp.rect;
                if mr.height() > 14.0_f32 {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(mr.left() + 2.0_f32, mr.top() + 6.0_f32),
                            egui::pos2(mr.left() + 5.0_f32, mr.bottom() - 6.0_f32),
                        ),
                        1.5_f32,
                        p.ink(theme::ACCENT),
                    );
                }
                ui.add_space(6.0_f32);
            });
        }
        let mut offset = panel.offset;
        if total > PAGE {
            let range = format!(
                "{}–{} of {total}",
                panel.offset + 1,
                total.min(panel.offset + PAGE)
            );
            let (prev, next) =
                design::editorial_pager(ui, &range, offset > 0, panel.offset + PAGE < total);
            if prev {
                offset = offset.saturating_sub(PAGE);
            }
            if next {
                offset = panel.offset + PAGE;
            }
        }
        if offset != panel.offset {
            self.delivery_followups.offset = offset;
            self.delivery_followups.report = None;
            self.delivery_followups.read(ui.ctx(), &self.root, sequence);
        }
        if let Some(event) = receipt {
            self.open_message_receipt(ui.ctx(), event);
        }
        if let Some(event) = open {
            self.open_home_event(&self.work.clone(), event);
        }
        if let Some((r, source)) = file {
            self.open_named_resource(ui.ctx(), r, Some(source));
        }
    }
}
