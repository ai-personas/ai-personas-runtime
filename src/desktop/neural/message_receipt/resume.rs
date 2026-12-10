//! A read-only trail from an operator's request to the participant's own choice.
use super::*;

pub(super) enum Follow {
    Journal(String),
    Rejection(i64),
}

pub(super) struct Request {
    work: String,
    recipient: String,
    operator: String,
    source: String,
    event: i64,
    opening: Option<Value>,
    changed: bool,
}

impl Request {
    pub(super) fn at(e: &Value) -> Option<Self> {
        if e["kind"] != "explicit_resume" || !e["invocation"].is_null() {
            return None;
        }
        Some(Self {
            work: e["work"].as_str()?.into(),
            recipient: e["target"].as_str()?.into(),
            operator: e["actor"].as_str()?.into(),
            source: format!("object:{}", e["digest"].as_str()?),
            event: e["event"].as_i64()?,
            opening: None,
            changed: false,
        })
    }

    /// Navigation re-reads both the selected notice and its attempted/adopted
    /// decision. New, unrelated activity need not invalidate the link.
    pub(super) fn checked(&mut self, result: &mut Result<Value, String>) -> Option<Follow> {
        if result.as_ref().is_ok_and(|r| {
            r["kind"] != "decision_request"
                || r["event"] != self.event
                || r["source"] != self.source
                || r["work"] != self.work
                || r["recipient"] != self.recipient
                || r["operator"] != self.operator
        }) {
            *result = Err("The decision request changed. Reopen it from its activity.".into());
        }
        let expected = self.opening.take()?;
        if !result.as_ref().is_ok_and(|r| {
            r["attempts"]
                .as_array()
                .is_some_and(|a| a.contains(&expected))
        }) {
            self.changed = true;
            return None;
        }
        if let Some(d) = expected["decision"].as_str() {
            Some(Follow::Journal(d.into()))
        } else {
            expected["rejection_event"].as_i64().map(Follow::Rejection)
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, r: &Value, name: &str, loading: bool) -> bool {
        let p = theme::palette(ui);
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(design::semibold(format!("Requested from {name}"), 14.5_f32).color(p.text));
            ui.small(format!(
                "{} · {} · Brief {}",
                self.operator,
                time_label(r["created"].as_i64().unwrap_or_default()),
                edition(&r["brief"])
            ));
            let reason = s(r, "reason");
            if !reason.trim().is_empty() {
                ui.add_space(6.0_f32);
                document::message_markdown(ui, reason);
            }
            let previous = &r["preserved"];
            ui.add_space(4.0_f32);
            egui::CollapsingHeader::new(format!(
                "Preserved {} · edition {}",
                s(previous, "kind"),
                edition(&r["previous_participation"])
            ))
            .id_salt((self.event, "preserved-choice"))
            .show(ui, |ui| {
                let prev_reason = s(previous, "reason");
                if !prev_reason.trim().is_empty() {
                    document::message_markdown(ui, prev_reason);
                }
                ui.small(format!(
                    "Participation edition {} registered the request without changing that choice.",
                    edition(&r["registered_participation"])
                ))
                .on_hover_text(s(r, "registered_participation"));
            });
        });
        ui.add_space(8.0_f32);
        let attempts = r["attempts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        design::section_header(
            ui,
            "What followed",
            Some(&counted(attempts.len() as u64, "attempt", "attempts")),
        );
        ui.small("Calls on this request, in order. For later choices, see the decision journal.");
        if r["permission_pending"] == true {
            ui.add_space(4.0_f32);
            theme::badge(ui, "Request pending", PURPLE);
            ui.label("Permission for another decision remains. This does not start a runner or override a hold.");
        }
        if attempts.is_empty() {
            ui.add_space(4.0_f32);
            ui.weak(if r["permission_pending"] == true {
                "No attempt found on this request."
            } else {
                "Request is no longer pending. No decision on it was verified."
            });
        }
        let mut refresh = false;
        for (i, a) in attempts.iter().enumerate() {
            ui.push_id(i, |ui| {
                ui.add_space(6.0_f32);
                let accent = if a["unavailable"].is_string() || s(a, "state") == "rejected" {
                    theme::CORAL
                } else if a["decision"].is_string() {
                    TEAL
                } else if matches!(s(a, "state"), "canceled_response" | "interrupted") {
                    theme::ACCENT
                } else {
                    p.muted
                };
                let frame_resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 11,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if let Some(error) = a["unavailable"].as_str() {
                            ui.label(
                                design::semibold(
                                    format!("{}. Evidence unavailable", i + 1),
                                    14.0_f32,
                                )
                                .color(p.text),
                            );
                            ui.colored_label(ui.visuals().error_fg_color, error);
                            return;
                        }
                        let c = &a["continuation"];
                        let what = match (s(a, "state"), s(c, "kind")) {
                            ("accepted", "ready") => "Chose to continue",
                            ("accepted", "wait") => "Chose to wait",
                            ("accepted", "stop") => "Chose to stop",
                            ("accepted", _) => "Character initialization",
                            ("rejected", _) => "Response rejected",
                            ("responded", _) => "Response awaiting adoption",
                            ("canceled_response", _) => {
                                "Response returned · canceled without adoption"
                            }
                            ("interrupted", _) if a["binding"].is_string() => {
                                "Response returned · interrupted before adoption"
                            }
                            _ => "Attempt recorded",
                        };
                        let color = if a["decision"].is_string() {
                            p.ink(TEAL)
                        } else if s(a, "state") == "rejected" {
                            ui.visuals().error_fg_color
                        } else {
                            p.text
                        };
                        ui.label(
                            design::semibold(format!("{}. {what}", i + 1), 15.5_f32).color(color),
                        )
                        .on_hover_text(s(a, "invocation"));
                        let verified = a["binding"].is_string();
                        let input = &a["input"];
                        let words = match (s(input, "notice"), verified) {
                            ("reason", true) => "Request text supplied in this call",
                            ("metadata", true) => {
                                "Recovery input carried the request address, not its text"
                            }
                            ("withheld_for_initialization", _) => {
                                "Work request withheld during initialization"
                            }
                            ("metadata", false) => "Request address in prepared input",
                            _ => "Request text in prepared input",
                        };
                        ui.small(format!("{words} · Brief {}", edition(&input["brief"])))
                            .on_hover_text(s(a, "snapshot"));
                        if let Some(note) = c["purpose"]
                            .as_str()
                            .or(c["reason"].as_str())
                            .filter(|t| !t.trim().is_empty())
                        {
                            ui.add_space(3.0_f32);
                            document::message_markdown(ui, note);
                        }
                        if let Some(tools) =
                            a["tools_chosen"].as_array().filter(|t| !t.is_empty())
                        {
                            let raw_names: Vec<&str> =
                                tools.iter().filter_map(Value::as_str).collect();
                            if !raw_names.is_empty() {
                                ui.add_space(4.0_f32);
                                let raw_tip = format!(
                                    "Tools in response (not execution receipts):\n{}",
                                    raw_names.join(", ")
                                );
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                                    ui.small(RichText::new("Actions chosen:").color(p.muted))
                                        .on_hover_text(&raw_tip);
                                    for raw in &raw_names {
                                        let friendly = human_tool_name(raw);
                                        design::pill_tag(ui, &friendly, p.muted, false, false)
                                            .on_hover_text(format!(
                                                "{raw}\nChoice in response, not an execution receipt."
                                            ));
                                    }
                                });
                            }
                        }
                        let label = if let Some(n) = a["rejection_event"].as_i64() {
                            ui.add_space(3.0_f32);
                            ui.colored_label(ui.visuals().error_fg_color, s(a, "reason"));
                            Some(format!("Inspect rejection #{n}"))
                        } else if a["decision"].is_string() {
                            Some("Open accepted decision".into())
                        } else {
                            None
                        };
                        if let Some(label) = label {
                            ui.add_space(4.0_f32);
                            if ui
                                .add_enabled(!loading, egui::Button::new(label).small())
                                .clicked()
                            {
                                self.opening = Some(a.clone());
                                self.changed = false;
                                refresh = true;
                            }
                        } else if !verified {
                            ui.add_space(3.0_f32);
                            ui.label(format!(
                                "State: {}. No adopted choice is verified here.",
                                s(a, "state").replace('_', " ")
                            ));
                        }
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
                        p.ink(accent),
                    );
                }
            });
        }
        if let Some(n) = r["unplaced_calls"].as_u64().filter(|n| *n > 0) {
            ui.add_space(4.0_f32);
            ui.weak(format!("Calls with unknown input and completion order in this participation: {n}. They could not be assigned to a request."));
        }
        if self.changed {
            ui.add_space(4.0_f32);
            ui.colored_label(
                ui.visuals().error_fg_color,
                "The decision link could not be verified again. Nothing was opened.",
            );
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.small(format!("Checked through event #{}", r["through"]));
            refresh |= ui
                .add_enabled(!loading, egui::Button::new("Refresh receipt").small())
                .clicked();
            if loading {
                design::inline_calm_spinner(ui, 14.0_f32, theme::palette(ui).accent);
            }
        });
        refresh
    }
}

fn human_tool_name(raw: &str) -> String {
    match raw {
        "command.local" => "Local command".into(),
        "command.run" => "Portable command".into(),
        "workspace.write" => "Write workspace file".into(),
        "workspace.edit" => "Edit workspace file".into(),
        "workspace.read" => "Read workspace file".into(),
        "workspace.list" => "List workspace files".into(),
        "workspace.bundle" => "Capture workspace files".into(),
        "asset.register" => "Register file".into(),
        "asset.save" => "Save file revision".into(),
        "asset.import" => "Import file".into(),
        "asset.read" => "Read file".into(),
        "asset.organize" => "Organize file".into(),
        "web.fetch" => "Fetch web source".into(),
        "web.search" => "Web search".into(),
        "document.render_pdf" => "Render PDF page".into(),
        "document.print_html" => "Print HTML to PDF".into(),
        "human.request" => "Request outside help".into(),
        "human.requests" => "Check outside steps".into(),
        "persona.read" => "Read persona record".into(),
        "package.review" => "Review package".into(),
        "delivery.issue" => "Issue delivery".into(),
        other => title(&other.replace('.', " · ")),
    }
}

fn edition(v: &Value) -> &str {
    v.as_str()
        .and_then(|s| s.rsplit_once('@'))
        .map(|(_, n)| n)
        .unwrap_or("?")
}
