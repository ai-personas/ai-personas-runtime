use super::*;

impl App {
    /// The digital edition and physical claim have different authors and
    /// lifetimes. Opening or saving the packet does not answer the request.
    pub(super) fn field_packet(&mut self, ui: &mut Ui, record: &Value) {
        let b = &record["body"];
        let packet = &b["field_packet"];
        let Some(delivery) = packet["delivery"].as_str() else {
            return;
        };
        let p = theme::palette(ui);
        let issuer = s(b, "requester");
        let accent_raw = self.color(issuer);
        let accent = p.ink(accent_raw);
        let files = b["artifacts"].as_array().map_or(0, Vec::len);
        let edition = s(packet, "edition");
        let request_title = s(b, "title").trim();
        let package = b["delivery_details"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["reference"] == delivery);
        let frame_resp = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin {
                left: 15,
                right: 12,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                let inner_w = ui.available_width().max(120.0_f32);
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    theme::glyph(ui, Icon::Files, accent);
                    ui.label(design::caption("Field packet", accent));
                    if let Some((_, n)) = edition.rsplit_once('@') {
                        ui.small(RichText::new(format!("Issue {n}")).color(p.muted))
                            .on_hover_text(edition);
                    }
                    if let Some(summary) = package {
                        design::pill_tag(
                            ui,
                            ai_personas::neural::human_requests::declared_scope(s(
                                summary, "scope",
                            )),
                            accent_raw,
                            false,
                            false,
                        );
                    }
                    ui.small(
                        RichText::new(counted(files as u64, "issued file", "issued files"))
                            .color(p.muted),
                    );
                });
                if let Some(summary) = package {
                    let pkg_title = s(summary, "title").trim();
                    if !pkg_title.is_empty() && pkg_title != request_title {
                        ui.add_space(3.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(pkg_title)
                                    .size(15.0_f32)
                                    .strong()
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    }
                    let supported = s(summary, "supported_use").trim();
                    if !supported.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(supported)
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                }
                let instructions = s(packet, "instructions").trim();
                if !instructions.is_empty() {
                    ui.add_space(5.0_f32);
                    ui.label(design::caption("Instructions for this issue", p.muted));
                    ui.add(
                        egui::Label::new(instructions)
                            .wrap()
                            .selectable(true),
                    );
                }
                ui.add_space(6.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
                    if theme::primary_btn(ui, "Save field packet…")
                        .on_hover_text(
                            "Save this request sheet and its exact current files together",
                        )
                        .clicked()
                    {
                        self.save_current_request(record, true);
                    }
                    if ui
                        .link("Inspect delivery →")
                        .on_hover_text(delivery)
                        .clicked()
                    {
                        self.open_issued_package(ui.ctx(), delivery);
                    }
                    if let Some(seq) = self.home_index.request_origin(edition) {
                        if ui
                            .link("What changed?")
                            .on_hover_text(format!("Compare attachments at issue #{seq}"))
                            .clicked()
                        {
                            self.open_packet_changes(ui.ctx(), seq, edition, s(b, "work"));
                        }
                    }
                });
            })
            .response;
        let fr = frame_resp.rect;
        if fr.height() > 14.0_f32 {
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(fr.left() + 2.0_f32, fr.top() + 6.0_f32),
                    egui::pos2(fr.left() + 5.0_f32, fr.bottom() - 6.0_f32),
                ),
                1.5_f32,
                accent,
            );
        }
    }
}
