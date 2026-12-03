//! Show only the views in the shared situation. Opening a fold reads no file.
use super::*;

fn event(reference: &Value) -> String {
    reference
        .as_str()
        .and_then(|r| r.strip_prefix("experience:event-"))
        .and_then(|r| r.strip_suffix("@1"))
        .map_or_else(|| "Observation".into(), |n| format!("#{n}"))
}

pub(super) fn streams(ui: &mut Ui, result: &Value) {
    let p = theme::palette(ui);
    for name in ["stdout", "stderr"] {
        let view = &result[name];
        let bytes = view["bytes"].as_u64();
        let body = view["text"].as_str().or(view["excerpt"].as_str());
        let complete = body.is_some_and(|s| bytes == Some(s.len() as u64))
            && (view["excerpt_complete"] == true
                || (view["text"].is_string()
                    && view["range"][0].as_u64() == Some(0)
                    && view["range"][1].as_u64() == bytes));
        let scope = match (body, bytes) {
            (Some(_), Some(0)) if complete => "empty · 0 bytes".to_owned(),
            (_, Some(n)) if complete => format!("complete · {} bytes", number(n)),
            (Some(s), Some(n)) => format!(
                "excerpt · {} of {} bytes",
                number(s.len() as u64),
                number(n)
            ),
            (Some(_), None) => "included · total size unknown".into(),
            (None, Some(n)) => format!("{} bytes · output omitted", number(n)),
            (None, None) if view["object"].is_string() => "reference only".into(),
            _ => "not recorded".into(),
        };
        let heading = format!("{name} · {scope}");
        if let Some(text) = body.filter(|s| !s.is_empty()) {
            ui.collapsing(heading, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(220.0_f32)
                    .id_salt(("feedback-stream", name, bytes.unwrap_or(0), text.len()))
                    .show(ui, |ui| {
                        design::code_block(ui, Some(name), text, true);
                    });
                if let Some(r) = view["object"].as_str() {
                    ui.add_space(3.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Object · {r}"))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                }
            });
        } else {
            let response = ui.label(
                RichText::new(heading)
                    .monospace()
                    .size(11.5_f32)
                    .color(p.muted),
            );
            if let Some(r) = view["object"].as_str() {
                response.on_hover_text(r);
            }
            if let Some(reason) = view["text_unavailable"].as_str() {
                ui.add(
                    egui::Label::new(RichText::new(reason).size(11.5_f32).color(p.muted)).wrap(),
                );
            }
        }
    }
}

fn run(ui: &mut Ui, subject: &Value, status: &Value, program: &str) {
    let p = theme::palette(ui);
    let scope = match subject.get("dispatch") {
        Some(n) if n.is_number() => format!("Delivery item {n}"),
        _ => "Full edition".to_owned(),
    };
    let mut details = vec![scope];
    if let Some(n) = status["files_staged"].as_u64() {
        details.push(format!("{} staged", counted(n, "file", "files")));
    }
    if !program.is_empty() {
        details.push(program.to_owned());
    }
    if status["process_started"] == false {
        details.push("Did not start".into());
    }
    if let Some(code) = status["exit_code"].as_i64() {
        details.push(format!("Exit {code}"));
    }
    for (field, label) in [("timed_out", "Timed out"), ("cancelled", "Cancelled")] {
        if status[field] == true {
            details.push(label.into());
        }
    }
    if status["success"] == false {
        details.push("Command failed".into());
    }
    ui.label(
        RichText::new(details.join(" · "))
            .monospace()
            .size(11.5_f32)
            .color(p.muted),
    );
    if let Some(error) = status["error"].as_str() {
        ui.add(
            egui::Label::new(RichText::new(error).color(ui.visuals().error_fg_color)).wrap(),
        );
    }
    if let Some(purpose) = subject["purpose"].as_str() {
        ui.add(egui::Label::new(format!("Purpose: {purpose}")).wrap());
    }
    ui.collapsing("Run details", |ui| {
        for (label, value) in [
            ("Edition", &subject["delivery"]),
            ("Activity", &status["checking_work"]),
            ("Environment", &status["receiving_environment"]),
            ("Receipt", &status["receipt"]),
        ] {
            if let Some(text) = value.as_str() {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{label}: {text}"))
                            .monospace()
                            .size(11.5_f32)
                            .color(p.muted),
                    )
                    .wrap()
                    .selectable(true),
                );
            }
        }
    });
}

fn item_card(ui: &Ui) -> egui::Frame {
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .shadow(p.shadow())
}

fn verdict_tone(verdict: &str, muted: Color32) -> Color32 {
    let lower = verdict.to_ascii_lowercase();
    if lower.contains("pass") || lower.contains("accept") || lower.contains("meet") || lower == "ok"
    {
        theme::GREEN
    } else if lower.contains("fail") || lower.contains("reject") || lower.contains("block") {
        theme::CORAL
    } else if lower.contains("warn") || lower.contains("partial") || lower.contains("revision") {
        theme::ACCENT
    } else {
        muted
    }
}

pub(super) fn show(ui: &mut Ui, status: &Value, situation: &Value) {
    let commands = situation["local_command_results"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let notices = situation["edition_feedback"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if notices.is_empty() && !commands.iter().any(|r| r["receiving"].is_object()) {
        return;
    }
    let p = theme::palette(ui);
    eyebrow(ui, "Checks & review findings");
    ui.add(
        egui::Label::new(
            RichText::new(
                "Command runs record process output; review findings record judgments against stated criteria.",
            )
            .size(theme::SMALL_TEXT)
            .color(p.muted),
        )
        .wrap(),
    );
    ui.add_space(6.0_f32);
    for result in commands.iter().filter(|r| {
        r["receiving"].is_object()
            && !notices
                .iter()
                .any(|n| n["same_run_as"].is_string() && n["same_run_as"] == r["experience"])
    }) {
        ui.push_id(&result["experience"].as_str(), |ui| {
            item_card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.strong(format!(
                    "{} · {}’s command run",
                    event(&result["experience"]),
                    persona_label(status, s(result, "actor"))
                ));
                ui.add_space(2.0_f32);
                run(ui, &result["receiving"], result, s(result, "argv0"));
                ui.add_space(3.0_f32);
                streams(ui, result);
            });
            ui.add_space(6.0_f32);
        });
    }
    for item in notices {
        ui.push_id(&item["experience"].as_str(), |ui| {
            let notice = &item["notice"];
            let author = persona_label(status, s(item, "from"));
            let destination = participant_label(status, s(item, "to"));
            item_card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if item["kind"] == "delivery_check" {
                    ui.strong(format!(
                        "{} · Package check · {author} → {destination}",
                        event(&item["experience"])
                    ));
                    ui.add_space(2.0_f32);
                    run(ui, notice, notice, s(notice, "program"));
                    if let Some(own) = commands.iter().find(|c| {
                        item["same_run_as"].is_string() && c["experience"] == item["same_run_as"]
                    }) {
                        ui.add_space(4.0_f32);
                        ui.label(
                            RichText::new(format!(
                                "Also recorded as command run {}:",
                                event(&own["experience"])
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        );
                        ui.push_id("own", |ui| streams(ui, own));
                    }
                    ui.add_space(4.0_f32);
                    ui.label(
                        RichText::new(format!("Output shared with {destination}"))
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    streams(ui, &item["streams"]);
                } else {
                    let verdict = s(notice, "verdict");
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!(
                            "{} · Review finding · {author} → {destination}",
                            event(&item["experience"])
                        ));
                        if !verdict.is_empty() {
                            design::pill_tag(
                                ui,
                                &title(verdict),
                                verdict_tone(verdict, p.muted),
                                false,
                                true,
                            );
                        }
                    });
                    ui.add_space(3.0_f32);
                    ui.add(egui::Label::new(s(notice, "criterion")).wrap());
                    if let Some(edition) = notice["delivery"].as_str() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Edition: {edition}"))
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                    let subject = &item["reviewed_subject"];
                    if let Some(edition) = subject["delivery"].as_str() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Reviewed edition: {edition}"))
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    } else if subject["kind"] == "proposed_files" {
                        ui.label(
                            RichText::new("Reviewed item: proposed files")
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                    } else if subject["status"] == "unavailable" {
                        ui.label(
                            RichText::new("Reviewed item unavailable in this snapshot.")
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                    } else {
                        ui.label(
                            RichText::new("Reviewed item details not included.")
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                    }
                }
            });
            ui.add_space(6.0_f32);
        });
    }
}
