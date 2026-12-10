use super::*;

fn inbox(ui: &mut Ui, summary: &Value) {
    let p = theme::palette(ui);
    ui.label(design::semibold("Inbox entries", 14.0_f32).color(p.text));
    if let Some(gap) = summary["unavailable"].as_str() {
        ui.weak(gap);
        return;
    }
    for (key, label) in [
        ("repeated", "Repeated unchanged"),
        ("only_later", "Only in the later input"),
        ("changed_entry", "Same number, different entry"),
        ("only_first", "Only in the earlier input"),
    ] {
        let Some(events) = summary[key].as_array() else {
            continue;
        };
        if events.is_empty() && matches!(key, "changed_entry" | "only_first") {
            continue;
        }
        let ids: Vec<_> = events
            .iter()
            .filter_map(Value::as_i64)
            .map(|n| format!("#{n}"))
            .collect();
        let list = if ids.is_empty() {
            "None".into()
        } else {
            ids.join(", ")
        };
        ui.label(format!("{label}: {list}"));
    }
    muted_note(
        ui,
        "A repeated entry is not another send or execution. This compares the numbered inbox entries, not all files or images.",
    );
}

fn working_note(ui: &mut Ui, comparison: &Value) {
    let p = theme::palette(ui);
    ui.label(design::semibold("Working note in the later input", 14.0_f32).color(p.text));
    muted_note(
        ui,
        match s(comparison, "working_note_comparison") {
            "same_text" => "Same text as in the earlier input",
            "different_text" => "Different text from the earlier input",
            "neither_has_previous_choice" => "Neither input names a previous work decision",
            "only_later" => "The earlier input had no previous work decision",
            "only_first" => "The later input had no previous work decision",
            _ => "Working-note comparison unavailable",
        },
    );
    if let Some(text) = comparison["later_working_note"].as_str() {
        if text.trim().is_empty() {
            ui.weak("Empty working note");
        } else {
            document::message_markdown(ui, text);
        }
    }
}

pub(super) fn roster(ui: &mut Ui, app: &App, report: &Value) {
    let Some(rows) = report["proposed_roster_selections"].as_array() else { return };
    let p = theme::palette(ui);
    ui.add_space(6.);
    ui.label(design::semibold("Desk updates proposed for the next input", 14.0_f32).color(p.text));
    muted_note(ui, "The response named these updates. Its selections were not adopted.");
    for (i, row) in rows.iter().enumerate() {
        let source = &row["shown_on_work_roster"];
        let Some(event) = source["event"].as_i64() else { ui.weak(s(row, "unavailable")); continue };
        let label = format!("#{event} · {} to the desk", app.label(s(source, "author")));
        egui::CollapsingHeader::new(label).id_salt((s(report,"invocation"),"roster",i)).show(ui, |ui| {
            muted_note(
                ui,
                &format!("Shown on {}’s team roster, not in their inbox.", app.label(s(source, "shown_to"))),
            );
            let text = s(row, "text");
            if !text.trim().is_empty() {
                document::message_markdown(ui, text);
            }
            let selected = &row["selection"];
            if let Some(reference) = selected.as_str().or_else(|| selected["reference"].as_str()) {
                ui.horizontal_wrapped(|ui| {
                    address(ui, reference);
                    if ui.small_button("Copy object address").clicked() { ui.ctx().copy_text(reference.to_owned()); }
                });
            }
            if let (Some(start), Some(end)) = (selected["start"].as_u64(), selected["end"].as_u64()) {
                muted_note(ui, &format!("Proposed bytes {start}–{end} (end exclusive)"));
            } else {
                muted_note(ui, "Proposed the whole update");
            }
        });
    }
}

/// Show the later input's ordered selection, not operations proposed or run.
fn selection(ui: &mut Ui, label: &str, choices: &Value) {
    let Some(items) = choices["later"].as_array() else {
        ui.weak(format!("{label}: later selection unavailable"));
        return;
    };
    let change = match choices["same_as_earlier"].as_bool() {
        Some(true) => "unchanged",
        Some(false) => "different from earlier",
        None => "earlier selection unavailable",
    };
    let heading = format!("{label}: {} · {change}", items.len());
    if items.is_empty() {
        ui.label(heading);
    } else {
        egui::CollapsingHeader::new(heading)
            .id_salt(label)
            .show(ui, |ui| {
                for (idx, item) in items.iter().enumerate() {
                    if let Some(text) = item.as_str() {
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                    } else if let Ok(pretty) = serde_json::to_string_pretty(item) {
                        ui.push_id(idx, |ui| {
                            document::code(ui, &pretty, "json");
                        });
                    } else {
                        ui.add(egui::Label::new(item.to_string()).wrap().selectable(true));
                    }
                }
            });
    }
}

pub(super) fn show(ui: &mut Ui, row: &Value, seq: i64) -> bool {
    let c = &row["compared_inputs"];
    egui::CollapsingHeader::new(format!("Compare inputs across rejection #{seq}"))
        .id_salt(("refusal-inputs", seq, s(row, "invocation")))
        .show(ui, |ui| {
            inbox(ui, &c["inbox"]);
            ui.add_space(5.);
            working_note(ui, c);
            selection(ui, "Selected references", &c["references"]);
            selection(ui, "Selected tools", &c["tools"]);
            ui.link("Open later frozen input ↗")
                .on_hover_text(s(row, "input"))
                .clicked()
        })
        .body_returned
        .unwrap_or(false)
}
