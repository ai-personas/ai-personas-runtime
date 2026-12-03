//! Sender, reader and replies are separate links in a peer's exchange.
use super::*;

pub(super) enum Action {
    Inspect(String),
    Follow(i64),
    Refresh,
}

pub(in crate::desktop::neural) fn is_peer_message(e: &Value) -> bool {
    e["kind"] == "message"
        && e["invocation"].is_string()
        && e["actor"] != e["target"]
        && e["target"]
            .as_str()
            .is_some_and(|t| !matches!(t, "user" | "*"))
}

fn person(ui: &mut Ui, app: &App, id: &str, work: Option<&str>) {
    let name = app.label(id);
    let p = theme::palette(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(24.0_f32, 24.0_f32), egui::Sense::hover());
    app.paint_persona_sigil(ui, rect, id, work);
    ui.label(RichText::new(name).strong().color(p.ink(persona_color(id))))
        .on_hover_text(id);
}

fn reference_title(
    app: &App,
    reference: &str,
) -> (String, Option<crate::desktop::renderers::FormatPresentation>) {
    let ver = reference
        .rsplit_once('@')
        .map(|(_, rev)| format!(" · v{rev}"))
        .unwrap_or_default();
    if reference.starts_with("asset:") {
        if let Some(path) = app
            .snapshot
            .assets
            .iter()
            .find(|a| a["reference"] == reference)
            .and_then(|a| a["body"]["path"].as_str())
            .filter(|p| !p.is_empty())
        {
            let pres = crate::desktop::renderers::probe_path(path, None);
            return (format!("{path}{ver}"), Some(pres));
        }
    } else if reference.starts_with("delivery:") {
        if let Some(found) = app
            .records("deliveries")
            .iter()
            .find(|r| crate::desktop::neural::inbox::handle(r) == reference)
            .and_then(|r| r["body"]["title"].as_str())
            .filter(|t| !t.trim().is_empty())
        {
            return (format!("{}{ver}", excerpt(found, 48)), None);
        }
    } else if reference.starts_with("human_request:") {
        if let Some(found) = app
            .records("human_requests")
            .iter()
            .find(|r| crate::desktop::neural::inbox::handle(r) == reference)
            .and_then(|r| r["body"]["title"].as_str())
            .filter(|t| !t.trim().is_empty())
        {
            return (format!("{}{ver}", excerpt(found, 48)), None);
        }
    } else if reference.starts_with("outcome:") {
        if let Some(found) = app
            .records("outcomes")
            .iter()
            .find(|r| crate::desktop::neural::inbox::handle(r) == reference)
            .and_then(|r| r["body"]["title"].as_str())
            .filter(|t| !t.trim().is_empty())
        {
            return (format!("{}{ver}", excerpt(found, 48)), None);
        }
    } else if let Some(num) = reference
        .strip_prefix("experience:event-")
        .and_then(|r| r.strip_suffix("@1"))
    {
        return (format!("Event #{num}"), None);
    }
    if let Some((kind, rest)) = reference.split_once(':') {
        let id = rest.rsplit_once('@').map_or(rest, |(id, _)| id);
        return (format!("{} · {}{ver}", title(kind), excerpt(id, 24)), None);
    }
    (reference.to_owned(), None)
}

fn link(ui: &mut Ui, title: &str, reference: &Value, action: &mut Option<Action>) {
    if let Some(r) = reference.as_str() {
        if ui.link(title).on_hover_text(r).clicked() {
            *action = Some(Action::Inspect(r.into()));
        }
    }
}

fn words(ui: &mut Ui, text: &str, id: &str) {
    let long = text.chars().count() > 320 || text.lines().count() > 4;
    if long {
        ui.label(widgets::short_text(text, 240));
        egui::CollapsingHeader::new("Full message")
            .id_salt(id)
            .show(ui, |ui| {
                ui.add(egui::Label::new(text).wrap().selectable(true));
            });
    } else {
        ui.add(egui::Label::new(text).wrap().selectable(true));
    }
}

pub(super) fn show(ui: &mut Ui, app: &App, event: i64, report: &Value) -> Option<Action> {
    let from = s(report, "sender");
    let to = s(report, "recipient");
    let work = (!s(report, "work").is_empty()).then(|| s(report, "work"));
    let mut action = None;
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            person(ui, app, from, work);
            ui.weak("→");
            person(ui, app, to, work);
        });
        ui.small(format!(
            "Message #{event}  ·  {}",
            time_label(report["sent_at"].as_i64().unwrap_or_default())
        ));
        ui.add_space(4.0_f32);
        words(ui, s(report, "text"), "original-peer-message");
        ui.add_space(3.0_f32);
        ui.horizontal_wrapped(|ui| {
            link(
                ui,
                "Sending decision",
                &report["sent"]["decision"],
                &mut action,
            );
            link(ui, "Inbox receipt", &report["sent"]["receipt"], &mut action);
        });
        if let Some(refs) = report["references"].as_array().filter(|r| !r.is_empty()) {
            let scope = &report["recipient_experience_scope_now"];
            let recipient = app.label(to);
            let unavailable = scope
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter(|v| v.as_str() == Some("unavailable"))
                .count();
            if unavailable > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Unavailable in {recipient}’s history · {unavailable}"),
                );
            }
            egui::CollapsingHeader::new(format!("Shared references · {}", refs.len())).show(
                ui,
                |ui| {
                    ui.small("These are addresses, not a receipt for reading their contents.");
                    for r in refs {
                        if let Some(name) = r.as_str() {
                            let (readable, pres) = reference_title(app, name);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                if let Some(pres) = pres {
                                    design::pill_tag(ui, pres.tag, pres.color, true, false)
                                        .on_hover_text(format!(
                                            "{} · {}",
                                            pres.display_name, pres.discipline
                                        ));
                                }
                                link(ui, &readable, r, &mut action);
                                match scope[name].as_str() {
                                    Some("in_history") => {
                                        ui.weak(format!("In {recipient}’s history now"));
                                    }
                                    Some("unavailable") => {
                                        ui.weak(format!("Unavailable to {recipient} now"));
                                    }
                                    _ => (),
                                }
                            });
                        }
                    }
                    if scope.is_object() {
                        ui.small("Opening a link inspects the operator’s copy. It does not give the recipient access or change their original input.");
                    }
                },
            );
        } else {
            ui.small("Text only · no shared references");
        }
    });
    if let Some(arrivals) = report["sending_window"]["from_recipient_before_send"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        ui.add_space(8.0_f32);
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.strong("Messages crossed");
            ui.add(
                egui::Label::new(format!(
                    "{} wrote to {} after {}’s input was frozen, but before this message was posted. This send could not be a response to the following:",
                    app.label(to),
                    app.label(from),
                    app.label(from)
                ))
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                for message in arrivals {
                    if let Some(n) = message["event"].as_i64() {
                        if ui
                            .link(format!("{} · #{n}", app.label(to)))
                            .on_hover_text("Open this peer exchange")
                            .clicked()
                        {
                            action = Some(Action::Follow(n));
                        }
                    }
                }
            });
        });
    }
    ui.add_space(8.0_f32);
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.strong(format!("On {}’s desk", app.label(to)));
        let read = &report["received"];
        if read.is_object() {
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, "Message received", TEAL);
                link(ui, "Receiving decision", &read["decision"], &mut action);
            });
            ui.label(match s(read, "via") {
                "incoming_event" => "The full message arrived in this decision’s input.",
                "selection" | "experience_read" => {
                    "The full exchange was supplied as a chosen record."
                }
                _ => "The full exchange returned as an earlier observation.",
            });
            if read["cited_in_work"] == true || read["considered_for_character"] == true {
                let mut reasons = Vec::new();
                if read["cited_in_work"] == true {
                    reasons.push("cited in work evidence");
                }
                if read["considered_for_character"] == true {
                    reasons.push("considered for character maintenance");
                }
                ui.small(format!("In that decision: {}.", reasons.join("; ")));
            }
        } else {
            theme::badge(ui, "In the inbox", theme::palette(ui).muted);
            ui.label("No full message verified in an accepted recipient decision in this activity.");
        }
        if let Some(gaps) = report["unverified_inputs"]
            .as_array()
            .filter(|v| !v.is_empty())
        {
            egui::CollapsingHeader::new(format!("Inputs with incomplete evidence · {}", gaps.len()))
                .show(ui, |ui| {
                    for gap in gaps {
                        link(
                            ui,
                            "Inspect candidate decision",
                            &gap["decision"],
                            &mut action,
                        );
                        ui.small(s(gap, "reason"));
                    }
                });
        }
    });
    ui.add_space(8.0_f32);
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let replies = report["replies"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        ui.strong(format!("Direct replies here · {}", replies.len()));
        if replies.is_empty() {
            ui.weak("No verified peer message explicitly replies to this one.");
        } else {
            ui.small("Only peer messages addressed back to this exact exchange.");
        }
        for reply in replies {
            let Some(n) = reply["event"].as_i64() else {
                continue;
            };
            ui.push_id(n, |ui| {
                ui.add_space(5.0_f32);
                let p = theme::palette(ui);
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.85_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.strong(format!("{} · #{n}", app.label(to)));
                        words(ui, s(reply, "text"), "peer-reply");
                        ui.small(match s(reply, "parent_via") {
                            "incoming_event" => {
                                "The original message arrived with this replying decision."
                            }
                            "selection" | "experience_read" => {
                                "The replying decision received the original exchange as a chosen record."
                            }
                            "reply_address" => {
                                "Linked by reply address; a full read in this replying decision was not verified."
                            }
                            _ => {
                                "The replying decision received the original exchange as an earlier observation."
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            if ui.link("Follow reply →").clicked() {
                                action = Some(Action::Follow(n));
                            }
                            link(
                                ui,
                                "Replying decision",
                                &reply["sent"]["decision"],
                                &mut action,
                            );
                        });
                    });
            });
        }
        for gap in report["unverified_replies"]
            .as_array()
            .into_iter()
            .flatten()
        {
            ui.weak(format!(
                "Unverified reply #{} · {}",
                gap["event"],
                s(gap, "reason")
            ));
        }
    });
    ui.add_space(6.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.small(format!(
            "Checked through event #{}",
            report["through_event"]
        ));
        if theme::ghost_btn(ui, "Refresh").clicked() {
            action = Some(Action::Refresh);
        }
    });
    action
}
