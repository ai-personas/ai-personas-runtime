use super::*;
use std::collections::BTreeMap;

impl App {
    pub(super) fn life_history(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let activities: BTreeMap<_, _> = self
            .records("work")
            .iter()
            .map(|r| {
                (
                    s(&r["body"], "id").to_owned(),
                    (
                        activity_title(&r["body"]).to_owned(),
                        r["body"]["kind"] == "social",
                    ),
                )
            })
            .collect();
        let mut invitations: BTreeMap<&str, i64> = BTreeMap::new();
        for e in &self.events {
            if e["kind"] == "invitation" && e["target"] == self.persona {
                if let Some(seq) = e["event"].as_i64() {
                    invitations
                        .entry(s(e, "work"))
                        .and_modify(|first| *first = (*first).min(seq))
                        .or_insert(seq);
                }
            }
        }
        let stances: BTreeMap<(&str, &str), &str> = self
            .character_decisions
            .iter()
            .filter_map(|d| {
                let inv = d["invocation"].as_str().filter(|v| !v.is_empty())?;
                let actor = d["actor"].as_str().filter(|v| !v.is_empty())?;
                let effect = d
                    .get("character_stance")
                    .and_then(|st| st.get("discretionary_effect"))
                    .and_then(Value::as_str)
                    .map(|raw| {
                        raw.trim()
                            .trim_matches(|c| matches!(c, '"' | '“' | '”'))
                            .trim()
                    })
                    .filter(|v| !v.is_empty())?;
                Some(((inv, actor), effect))
            })
            .collect();
        let events: Vec<_> = self
            .events
            .iter()
            .rev()
            .filter(|e| {
                let kind = s(e, "kind");
                let work = s(e, "work");
                let visible = e["actor"] == self.persona
                    || e["target"] == self.persona
                    || (e["target"] == "*"
                        && invitations.get(work).is_some_and(|joined| {
                            e["event"].as_i64().is_some_and(|seq| seq >= *joined)
                        }));
                let social = activities.get(work).is_some_and(|(_, social)| *social);
                let membership = matches!(
                    kind,
                    "invitation"
                        | "invitation_response"
                        | "commitment_changed"
                        | "contribution_proposal"
                        | "agreement_proposed"
                        | "agreement_response"
                        | "participation_left"
                        | "handoff_offered"
                        | "handoff_resolved"
                        | "responsibility_accepted"
                        | "activity_dissolved"
                        | "activity_reopened"
                        | "explicit_resume"
                );
                visible
                    && (membership
                        || matches!(
                            kind,
                            "message"
                                | "reply"
                                | "user_message"
                                | "user_acceptance"
                                | "requirements_amended"
                                | "delivery"
                                | "package_review"
                                | "asset_feedback"
                                | "model_changed"
                                | "personal_trial_proposed"
                        ))
                    && !(kind == "delivery" && e["target"] == "user")
                    && match self.life_filter {
                        1 => !social,
                        2 => social,
                        3 => matches!(kind, "model_changed" | "personal_trial_proposed"),
                        4 => matches!(
                            kind,
                            "user_message"
                                | "user_acceptance"
                                | "requirements_amended"
                                | "package_review"
                                | "asset_feedback"
                        ),
                        5 => membership,
                        _ => true,
                    }
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [
                "All",
                "Tasks",
                "Social",
                "Character",
                "Feedback",
                "Participation",
            ]
            .into_iter()
            .enumerate()
            {
                ui.selectable_value(&mut self.life_filter, i, label);
            }
            ui.add_space(6.0_f32);
            ui.label(
                RichText::new(counted(events.len() as u64, "event", "events"))
                    .monospace()
                    .size(11.5_f32)
                    .color(p.muted),
            );
        });
        ui.add_space(6.0_f32);
        if events.is_empty() {
            ui.weak("No recorded experiences in this view.");
            return;
        }
        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt(("persona-life", &self.persona, self.life_filter))
            .show_rows(ui, 96.0_f32, events.len(), |ui, visible| {
                for index in visible {
                    let e = events[index];
                    let b = &e["body"];
                    let work = s(e, "work");
                    let kind = s(e, "kind");
                    let (activity, social) = activities
                        .get(work)
                        .map(|(label, s)| (label.as_str(), *s))
                        .unwrap_or((work, false));
                    let color = match kind {
                        "model_changed" | "personal_trial_proposed" => TEAL,
                        "package_review" => match s(b, "verdict") {
                            "concern" => theme::ACCENT,
                            "supported" => TEAL,
                            _ => PURPLE,
                        },
                        "agreement_proposed" => theme::BLUE,
                        "agreement_response" => match s(b, "position") {
                            "endorse" => theme::GREEN,
                            "dissent" => PURPLE,
                            _ => theme::BLUE,
                        },
                        "asset_feedback" => PURPLE,
                        _ if social => PURPLE,
                        _ => theme::ACCENT,
                    };
                    let heading = match kind {
                        "personal_trial_proposed" => "Personal trial proposed".to_owned(),
                        "package_review" => "Package review".to_owned(),
                        "asset_feedback" => "File feedback".to_owned(),
                        "agreement_proposed" => "Agreement proposed".to_owned(),
                        "agreement_response" => match s(b, "position") {
                            "endorse" => "Agreement endorsed",
                            "dissent" => "Agreement dissented",
                            "withdraw" => "Agreement position withdrawn",
                            _ => "Agreement response",
                        }
                        .to_owned(),
                        _ => title(kind),
                    };
                    let stance_quote = e["invocation"]
                        .as_str()
                        .and_then(|inv| stances.get(&(inv, s(e, "actor"))).copied());
                    let sequence = e["event"].as_i64().unwrap_or_default();
                    ui.push_id(sequence, |ui| {
                        ui.horizontal(|ui| {
                            let (rail, _) = ui.allocate_exact_size(
                                egui::vec2(15.0_f32, 84.0_f32),
                                egui::Sense::hover(),
                            );
                            let x = rail.center().x;
                            ui.painter().line_segment(
                                [egui::pos2(x, rail.top()), egui::pos2(x, rail.bottom())],
                                Stroke::new(1.0_f32, color.gamma_multiply(0.45)),
                            );
                            ui.painter().circle_filled(
                                egui::pos2(x, rail.top() + 11.0_f32),
                                4.0_f32,
                                color,
                            );
                            ui.vertical(|ui| {
                                ui.set_max_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.strong(&heading);
                                    ui.small(s(e, "created_utc"));
                                    if ui.small_button("Inspect").clicked() {
                                        selected = Some(format!("experience:event-{sequence}@1"));
                                    }
                                });
                                let text: String = match kind {
                                    "invitation" | "contribution_proposal" => {
                                        s(b, "contribution").into()
                                    }
                                    "invitation_response" => {
                                        if b["accept"] == true {
                                            format!("Accepted · {}", s(b, "commitment"))
                                        } else {
                                            format!("Declined · {}", s(b, "reason"))
                                        }
                                    }
                                    "model_changed" => format!(
                                        "Epoch {} · {}",
                                        b["epoch"],
                                        s(&b["choice"], "reason")
                                    ),
                                    "personal_trial_proposed" => {
                                        let cand_ref = s(b, "candidate");
                                        let intent = self
                                            .snapshot
                                            .candidates
                                            .iter()
                                            .find(|c| c["reference"] == cand_ref)
                                            .map(|c| s(&c["body"], "intent"))
                                            .filter(|v| !v.trim().is_empty());
                                        let assess = if b["auto_assess"] == true {
                                            " · auto-assessed"
                                        } else {
                                            ""
                                        };
                                        match intent {
                                            Some(intent) => format!("{intent}{assess}"),
                                            None if !cand_ref.is_empty() => {
                                                format!("Proposed character trial ({cand_ref}){assess}")
                                            }
                                            None => format!("Proposed character trial{assess}"),
                                        }
                                    }
                                    "package_review" => {
                                        let verdict = s(b, "verdict");
                                        let criterion = s(b, "criterion");
                                        match (verdict.is_empty(), criterion.is_empty()) {
                                            (false, false) => {
                                                format!("{} · {criterion}", title(verdict))
                                            }
                                            (false, true) => title(verdict),
                                            (true, false) => criterion.into(),
                                            (true, true) => "Published a package finding".into(),
                                        }
                                    }
                                    "asset_feedback" => {
                                        let path = s(b, "path");
                                        let note = s(b, "text").trim();
                                        match (path.is_empty(), note.is_empty()) {
                                            (false, false) => format!("{path} · {note}"),
                                            (false, true) => format!("Feedback on {path}"),
                                            (true, false) => note.into(),
                                            (true, true) => "Shared feedback on a file".into(),
                                        }
                                    }
                                    "agreement_proposed" => {
                                        let terms_title = s(b, "title");
                                        let scope = s(b, "scope");
                                        match (terms_title.is_empty(), scope.is_empty()) {
                                            (false, false) => format!("{terms_title} · {scope}"),
                                            (false, true) => terms_title.into(),
                                            (true, false) => scope.into(),
                                            (true, true) => "Proposed agreement terms".into(),
                                        }
                                    }
                                    "agreement_response" => {
                                        let verb = match s(b, "position") {
                                            "endorse" => "Endorsed",
                                            "dissent" => "Dissented from",
                                            "withdraw" => "Withdrew position on",
                                            _ => "Responded to",
                                        };
                                        let terms_title = s(b, "title");
                                        if terms_title.is_empty() {
                                            format!("{verb} agreement terms")
                                        } else {
                                            format!("{verb} “{terms_title}”")
                                        }
                                    }
                                    "user_acceptance" => format!(
                                        "{} · {}",
                                        if b["decision"]["accepted"] == true {
                                            "Accepted"
                                        } else {
                                            "Changes requested"
                                        },
                                        s(&b["decision"], "reason")
                                    ),
                                    _ => b["text"]
                                        .as_str()
                                        .or(b["reason"].as_str())
                                        .or(b["title"].as_str())
                                        .unwrap_or("")
                                        .into(),
                                };
                                ui.add(egui::Label::new(text).truncate());
                                if let Some(effect) = stance_quote {
                                    let p = theme::palette(ui);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("↳ “{effect}”"))
                                                .italics()
                                                .small()
                                                .color(p.ink(TEAL)),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(format!(
                                        "Behavioral stance on this decision:\n“{effect}”"
                                    ));
                                }
                                if let Some(parent) = b["reply_to"].as_str() {
                                    if ui.small_button("In reply to ↗").clicked() {
                                        selected = Some(parent.to_owned());
                                    }
                                }
                                let actor_raw = s(e, "actor");
                                let author = actor_raw
                                    .strip_prefix("operator:")
                                    .map(|name| format!("Operator {name}"))
                                    .unwrap_or_else(|| self.label(actor_raw).to_owned());
                                let route = match s(e, "target") {
                                    "*" => author,
                                    "user" => format!("{author} → You"),
                                    to => {
                                        let to_label = to
                                            .strip_prefix("operator:")
                                            .map(|name| format!("Operator {name}"))
                                            .unwrap_or_else(|| self.label(to).to_owned());
                                        format!("{author} → {to_label}")
                                    }
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("{route} · {activity}"))
                                            .small()
                                            .color(theme::palette(ui).muted),
                                    )
                                    .truncate(),
                                );
                            });
                        })
                    });
                }
            });
        if let Some(reference) = selected {
            self.open_resource(ui.ctx(), reference);
        }
    }
}
