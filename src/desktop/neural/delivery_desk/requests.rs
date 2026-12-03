use super::*;
use std::cmp::Reverse;

const PER_PAGE: usize = 3;

/// A request can name an entire issued package or pick individual files. Use
/// the original request event and its current record to preserve that distinction.
pub(super) fn using_edition(app: &App, edition: &str) -> Vec<usize> {
    let records = app.records("human_requests");
    let mut matching: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| {
            let body = &record["body"];
            if !strings(&body["deliveries"]).any(|r| r == edition) {
                return None;
            }
            let origin = body["field_packet"]["edition"].as_str().map(str::to_owned)
                .unwrap_or_else(|| format!("human_request:{}@1", s(&record["reference"], "id")));
            let seq = app.home_index.request_origin(&origin)?;
            let pos = app
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
                .ok()?;
            let issue = &app.events[pos];
            let call = issue["invocation"].as_str()?;
            let (kind, decision) = if body["field_packet"].is_object() {
                ("human_request_packet", &body["field_packet"]["decision"])
            } else { ("human_request", &body["decision"]) };
            (issue["kind"] == kind
                && issue["target"] == "user"
                && issue["work"] == body["work"]
                && issue["actor"] == body["requester"]
                && issue["body"]["reference"] == origin
                && issue["body"]["deliveries"] == body["deliveries"]
                && decision == &format!("experience:{call}@1"))
            .then_some(index)
        })
        .collect();
    matching.sort_by_cached_key(|&index| {
        let record = &records[index];
        let body = &record["body"];
        (
            !matches!(s(body, "state"), "open" | "in_progress"),
            Reverse(app.home_index.request_event(&inbox::handle(record))),
            index,
        )
    });
    matching
}

impl App {
    pub(super) fn package_briefs(&mut self, ui: &mut Ui, package: &Package) {
        let total = package.briefs.len();
        if total == 0 {
            return;
        }
        let mut page = self.delivery_desk.brief_page.min((total - 1) / PER_PAGE);
        let mut open = None;
        let p = theme::palette(ui);
        let work_ctx = s(&package.body, "work");
        ui.add_space(10.0_f32);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::glyph(ui, Icon::Task, p.ink(TEAL));
                heading(ui, "Briefs from this edition");
                status_pill(
                    ui,
                    &counted(total as u64, "brief", "briefs"),
                    TEAL,
                    "Separate activities created using this exact edition as source",
                );
            });
            ui.add_space(5.0_f32);
            for (pos, &index) in package
                .briefs
                .iter()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .enumerate()
            {
                let brief = &self.records("work")[index]["body"];
                let work = s(brief, "id");
                let requester = s(brief, "requester");
                let requester_label = self.label(requester);
                let need = self.work_name(work);
                let stripe_col = if requester.starts_with("operator:") || requester.is_empty() {
                    p.ink(TEAL)
                } else {
                    p.ink(persona_color(requester))
                };
                if pos > 0 {
                    ui.add_space(4.0_f32);
                }
                ui.push_id(("edition-brief-card", work), |ui| {
                    let card_resp = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin {
                            left: 11,
                            right: 8,
                            top: 6,
                            bottom: 6,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                let (av, _) = ui.allocate_exact_size(
                                    egui::vec2(20.0_f32, 20.0_f32),
                                    egui::Sense::hover(),
                                );
                                if requester.starts_with("operator:") || requester.is_empty() {
                                    theme::paint_icon(
                                        ui.painter(),
                                        av.shrink(2.0_f32),
                                        Icon::People,
                                        p.muted,
                                    );
                                } else {
                                    self.paint_persona_sigil(
                                        ui,
                                        av,
                                        requester,
                                        (!work_ctx.is_empty()).then_some(work_ctx),
                                    );
                                }
                                ui.strong(requester_label);
                                ui.weak("asked");
                            });
                            ui.add_space(2.0_f32);
                            let length = (ui.available_width() / 7.5_f32).clamp(30.0_f32, 96.0_f32)
                                as usize;
                            if ui
                                .link(RichText::new(widgets::short_text(&need, length)).strong())
                                .on_hover_text(&need)
                                .clicked()
                            {
                                open = Some(work.to_owned());
                            }
                        })
                        .response;
                    paint_left_stripe(ui, card_resp.rect, 2.5_f32, 3.0_f32, 4.0_f32, stripe_col);
                });
            }
            super::super::widgets::pager(ui, &mut page, total, PER_PAGE, "briefs");
        });
        self.delivery_desk.brief_page = page;
        if let Some(work) = open {
            self.open_home_activity(&work);
        }
    }

    pub(super) fn package_human_requests(&mut self, ui: &mut Ui, package: &Package) {
        let total = package.requests.len();
        if total == 0 {
            return;
        }
        let mut selected = None;
        let mut page = self.delivery_desk.request_page.min((total - 1) / PER_PAGE);
        let p = theme::palette(ui);
        let work_ctx = s(&package.body, "work");
        ui.add_space(10.0_f32);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::glyph(ui, Icon::Questions, p.ink(theme::ACCENT));
                heading(ui, "Human requests using this edition");
                status_pill(
                    ui,
                    &counted(total as u64, "request", "requests"),
                    theme::ACCENT,
                    "Human requests referencing this issued package or its files",
                );
            });
            ui.add_space(5.0_f32);
            let records = self.records("human_requests");
            for (position, &index) in package
                .requests
                .iter()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .enumerate()
            {
                if position > 0 {
                    ui.add_space(5.0_f32);
                }
                let record = &records[index];
                let body = &record["body"];
                let id = s(&record["reference"], "id");
                let requester = s(body, "requester");
                let (state, color) = inbox::phase(s(body, "state"));
                let stripe_col = p.ink(color);
                ui.push_id(("human-request-card", id), |ui| {
                    let card_resp = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.85_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin {
                            left: 11,
                            right: 9,
                            top: 7,
                            bottom: 7,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                status_pill(ui, state, color, "Current request phase");
                                let (av, _) = ui.allocate_exact_size(
                                    egui::vec2(20.0_f32, 20.0_f32),
                                    egui::Sense::hover(),
                                );
                                if requester.starts_with("operator:") || requester.is_empty() {
                                    theme::paint_icon(
                                        ui.painter(),
                                        av.shrink(2.0_f32),
                                        Icon::People,
                                        p.muted,
                                    );
                                } else {
                                    self.paint_persona_sigil(
                                        ui,
                                        av,
                                        requester,
                                        (!work_ctx.is_empty()).then_some(work_ctx),
                                    );
                                }
                                ui.strong(self.label(requester)).on_hover_text(requester);
                                let origin = format!("human_request:{id}@1");
                                if let Some(seq) = self.home_index.request_origin(&origin) {
                                    ui.label(
                                        RichText::new(format!("#{seq}"))
                                            .monospace()
                                            .small()
                                            .color(p.muted),
                                    )
                                    .on_hover_text(origin);
                                }
                                if let Some(operator) = body["claimed_by"].as_str() {
                                    let verb = if body["state"] == "in_progress" {
                                        "Taken by"
                                    } else {
                                        "Reported by"
                                    };
                                    ui.small(format!("· {verb} {operator}"));
                                }
                            });
                            ui.add_space(3.0_f32);
                            if ui
                                .link(RichText::new(s(body, "title")).strong())
                                .on_hover_text(
                                    "Open the requested action, return instructions and conversation",
                                )
                                .clicked()
                            {
                                selected = Some(id.to_owned());
                            }
                            let action = s(body, "action");
                            if !action.is_empty() && action != s(body, "title") {
                                ui.add_space(2.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(action, 155))
                                            .small()
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(action);
                            }
                        })
                        .response;
                    paint_left_stripe(ui, card_resp.rect, 2.5_f32, 3.0_f32, 5.0_f32, stripe_col);
                });
            }
            super::super::widgets::pager(ui, &mut page, total, PER_PAGE, "requests");
        });
        self.delivery_desk.request_page = page;
        if let Some(id) = selected {
            self.show_human_request(&id);
        }
    }
}
