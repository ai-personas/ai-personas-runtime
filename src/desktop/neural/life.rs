use super::*;
use std::collections::BTreeMap;

const LIFE_PAGE_SIZE: usize = 40;

const LIFE_FILTERS: [(usize, &str); 6] = [
    (0, "All"),
    (1, "Tasks"),
    (2, "Social"),
    (3, "Character"),
    (4, "Feedback"),
    (5, "Participation"),
];

impl App {
    pub(super) fn life_history(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let search_id = egui::Id::new(("persona-life-search", self.persona.as_str()));
        let page_id = egui::Id::new(("persona-life-page", self.persona.as_str()));
        let mut search_query = ui
            .ctx()
            .data(|d| d.get_temp::<String>(search_id).unwrap_or_default());
        let mut page = ui
            .ctx()
            .data(|d| d.get_temp::<usize>(page_id).unwrap_or(0));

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

        let base_events: Vec<&Value> = self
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
                visible
                    && (is_membership_event(kind) || is_general_life_event(kind))
                    && !(kind == "delivery" && e["target"] == "user")
            })
            .collect();

        let mut counts = [0usize; 6];
        counts[0] = base_events.len();
        for e in &base_events {
            let kind = s(e, "kind");
            let social = activities
                .get(s(e, "work"))
                .is_some_and(|(_, social)| *social);
            if !social {
                counts[1] += 1;
            } else {
                counts[2] += 1;
            }
            if matches!(kind, "model_changed" | "personal_trial_proposed") {
                counts[3] += 1;
            }
            if is_feedback_event(kind) {
                counts[4] += 1;
            }
            if is_membership_event(kind) {
                counts[5] += 1;
            }
        }

        let mut next_filter = self.life_filter;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
            for (idx, label) in LIFE_FILTERS {
                let active = next_filter == idx;
                if life_filter_pill(ui, label, counts[idx], active) && !active {
                    next_filter = idx;
                }
            }
        });
        let filter_changed = next_filter != self.life_filter;
        ui.add_space(5.0_f32);
        let search_changed = design::search_field(
            ui,
            &mut search_query,
            "Filter timeline by event, activity, participant, or text…",
            ("persona-life-search-input", self.persona.as_str()),
        );
        if filter_changed || search_changed {
            page = 0;
        }

        let needle = search_query.trim().to_lowercase();
        let events: Vec<&Value> = base_events
            .into_iter()
            .filter(|e| {
                let kind = s(e, "kind");
                let work = s(e, "work");
                let (activity, social) = activities
                    .get(work)
                    .map(|(label, s)| (label.as_str(), *s))
                    .unwrap_or((work, false));
                let category_ok = match next_filter {
                    1 => !social,
                    2 => social,
                    3 => matches!(kind, "model_changed" | "personal_trial_proposed"),
                    4 => is_feedback_event(kind),
                    5 => is_membership_event(kind),
                    _ => true,
                };
                if !category_ok {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                let b = &e["body"];
                let heading = life_event_heading(kind, b);
                let body_text = self.life_event_body(kind, b);
                let stance_quote = e["invocation"]
                    .as_str()
                    .and_then(|inv| stances.get(&(inv, s(e, "actor"))).copied())
                    .unwrap_or("");
                let route = self.life_event_route(e);
                heading.to_lowercase().contains(&needle)
                    || body_text.to_lowercase().contains(&needle)
                    || activity.to_lowercase().contains(&needle)
                    || route.to_lowercase().contains(&needle)
                    || stance_quote.to_lowercase().contains(&needle)
                    || kind.to_lowercase().contains(&needle)
            })
            .collect();

        ui.add_space(5.0_f32);
        let total = events.len();
        let is_filtered = next_filter != 0 || !needle.is_empty();
        if total == 0 {
            let (empty_title, empty_detail) = if is_filtered {
                (
                    "No matching timeline events",
                    "No recorded experiences match the active filter and search query.",
                )
            } else {
                (
                    "No recorded experiences yet",
                    "Timeline events will appear here as this persona participates in tasks or conversations.",
                )
            };
            design::state_card(ui, design::StateKind::Empty, empty_title, empty_detail, |ui| {
                if is_filtered
                    && ui
                        .button("Show all")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    next_filter = 0;
                    search_query.clear();
                    page = 0;
                }
            });
            drop(events);
            drop(stances);
            drop(invitations);
            self.life_filter = next_filter;
            ui.ctx().data_mut(|d| {
                d.insert_temp(search_id, search_query);
                d.insert_temp(page_id, page);
            });
            return;
        }

        let last_page = total.saturating_sub(1) / LIFE_PAGE_SIZE;
        page = page.min(last_page);
        let start = page * LIFE_PAGE_SIZE;
        let end = (start + LIFE_PAGE_SIZE).min(total);
        let slice = &events[start..end];
        let range_label = if total <= LIFE_PAGE_SIZE {
            counted(total as u64, "event", "events")
        } else if start + 1 == end {
            format!("{} of {}", number((start + 1) as u64), number(total as u64))
        } else {
            format!(
                "{}–{} of {}",
                number((start + 1) as u64),
                number(end as u64),
                number(total as u64)
            )
        };

        let mut page_next = page;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0_f32;
            if total > LIFE_PAGE_SIZE {
                let (prev, next) =
                    design::editorial_pager(ui, &range_label, page > 0, page < last_page);
                if prev {
                    page_next = page.saturating_sub(1);
                } else if next {
                    page_next = (page + 1).min(last_page);
                }
            } else {
                ui.label(
                    RichText::new(&range_label)
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                );
            }
            if is_filtered
                && ui
                    .small_button("Show all")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                next_filter = 0;
                search_query.clear();
                page_next = 0;
            }
        });
        ui.add_space(6.0_f32);

        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt(("persona-life", &self.persona, next_filter, page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut spine_nodes: Vec<(f32, f32, f32, f32, Color32)> =
                    Vec::with_capacity(slice.len());
                for (row_idx, &e) in slice.iter().enumerate() {
                    if row_idx > 0 {
                        ui.add_space(6.0_f32);
                    }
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
                    let ink = p.ink(color);
                    let heading = life_event_heading(kind, b);
                    let text = self.life_event_body(kind, b);
                    let stance_quote = e["invocation"]
                        .as_str()
                        .and_then(|inv| stances.get(&(inv, s(e, "actor"))).copied());
                    let route = self.life_event_route(e);
                    let sequence = e["event"].as_i64().unwrap_or_default();

                    let spine_x = ui.cursor().left() + 9.0_f32;
                    let card_rect = ui
                        .push_id(sequence, |ui| {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0_f32;
                                ui.add_space(22.0_f32);
                                egui::Frame::new()
                                    .fill(p.panel)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(7)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.spacing_mut().item_spacing.y = 3.0_f32;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(7.0_f32, 2.0_f32);
                                                ui.strong(&heading);
                                                ui.label(
                                                    RichText::new(s(e, "created_utc"))
                                                        .monospace()
                                                        .size(11.0_f32)
                                                        .color(p.muted),
                                                );
                                                if ui
                                                    .small_button("Inspect")
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    selected = Some(format!(
                                                        "experience:event-{sequence}@1"
                                                    ));
                                                }
                                            });
                                            if !text.is_empty() {
                                                ui.add(egui::Label::new(&text).truncate())
                                                    .on_hover_text(&text);
                                            }
                                            if let Some(effect) = stance_quote {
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
                                                if ui
                                                    .small_button("In reply to ↗")
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    selected = Some(parent.to_owned());
                                                }
                                            }
                                            let meta = format!("{route} · {activity}");
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&meta).small().color(p.muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(meta);
                                        });
                                    })
                                    .response
                                    .rect
                            })
                            .inner
                        })
                        .inner;

                    let dot_y = (card_rect.top() + 14.0_f32).min(card_rect.center().y);
                    spine_nodes.push((spine_x, card_rect.top(), dot_y, card_rect.bottom(), ink));
                }

                // Paint the continuous timeline spine dynamically from each card's actual rect
                let painter = ui.painter();
                for (i, &(x, top, dot_y, bottom, ink)) in spine_nodes.iter().enumerate() {
                    let seg_top = if i == 0 {
                        if page == 0 { dot_y } else { top }
                    } else {
                        spine_nodes[i - 1].3
                    };
                    let seg_bottom = if i + 1 == spine_nodes.len() && end == total {
                        dot_y
                    } else {
                        bottom
                    };
                    if seg_bottom > seg_top {
                        painter.line_segment(
                            [egui::pos2(x, seg_top), egui::pos2(x, seg_bottom)],
                            Stroke::new(1.5_f32, ink.gamma_multiply(0.48_f32)),
                        );
                    }
                    let center = egui::pos2(x, dot_y);
                    painter.circle_filled(center, 6.0_f32, ink.gamma_multiply(0.18_f32));
                    painter.circle_filled(center, 4.5_f32, p.canvas);
                    painter.circle_filled(center, 3.5_f32, ink);
                }

                if total > LIFE_PAGE_SIZE {
                    ui.add_space(10.0_f32);
                    let (prev, next) =
                        design::editorial_pager(ui, &range_label, page > 0, page < last_page);
                    if prev {
                        page_next = page.saturating_sub(1);
                    } else if next {
                        page_next = (page + 1).min(last_page);
                    }
                }
            });

        drop(events);
        drop(stances);
        drop(invitations);
        self.life_filter = next_filter;
        ui.ctx().data_mut(|d| {
            d.insert_temp(search_id, search_query);
            d.insert_temp(page_id, page_next);
        });
        if let Some(reference) = selected {
            self.open_resource(ui.ctx(), reference);
        }
    }

    fn life_event_body(&self, kind: &str, b: &Value) -> String {
        match kind {
            "invitation" | "contribution_proposal" => s(b, "contribution").into(),
            "invitation_response" => {
                if b["accept"] == true {
                    format!("Accepted · {}", s(b, "commitment"))
                } else {
                    format!("Declined · {}", s(b, "reason"))
                }
            }
            "model_changed" => format!("Epoch {} · {}", b["epoch"], s(&b["choice"], "reason")),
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
                    (false, false) => format!("{} · {criterion}", title(verdict)),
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
        }
    }

    fn life_event_route(&self, e: &Value) -> String {
        let actor_raw = s(e, "actor");
        let author = actor_raw
            .strip_prefix("operator:")
            .map(|name| format!("Operator {name}"))
            .unwrap_or_else(|| self.label(actor_raw).to_owned());
        match s(e, "target") {
            "*" => author,
            "user" => format!("{author} → You"),
            to => {
                let to_label = to
                    .strip_prefix("operator:")
                    .map(|name| format!("Operator {name}"))
                    .unwrap_or_else(|| self.label(to).to_owned());
                format!("{author} → {to_label}")
            }
        }
    }
}

fn is_membership_event(kind: &str) -> bool {
    matches!(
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
    )
}

fn is_general_life_event(kind: &str) -> bool {
    matches!(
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
    )
}

fn is_feedback_event(kind: &str) -> bool {
    matches!(
        kind,
        "user_message"
            | "user_acceptance"
            | "requirements_amended"
            | "package_review"
            | "asset_feedback"
    )
}

fn life_event_heading(kind: &str, b: &Value) -> String {
    match kind {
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
    }
}

fn life_filter_pill(ui: &mut Ui, label: &str, count: usize, active: bool) -> bool {
    let p = theme::palette(ui);
    let label_rt = if active {
        RichText::new(label).size(12.0_f32).strong()
    } else {
        RichText::new(label).size(12.0_f32)
    };
    let label_g = egui::WidgetText::from(label_rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let count_text = count.to_string();
    let count_g = egui::WidgetText::from(RichText::new(&count_text).monospace().size(10.5_f32))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        );
    let pad_x = 9.0_f32;
    let pad_y = 3.5_f32;
    let gap = 5.0_f32;
    let badge_w = count_g.size().x + 8.0_f32;
    let total_w = (pad_x * 2.0_f32 + label_g.size().x + gap + badge_w).ceil();
    let total_h = (label_g.size().y.max(count_g.size().y) + pad_y * 2.0_f32)
        .max(24.0_f32)
        .ceil();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered() || resp.has_focus();

    let (fill, border, text_col, count_fill, count_col) = if active {
        let f = p.wash(TEAL);
        let ink = p.ink_on(TEAL, f);
        let cf = p
            .panel
            .lerp_to_gamma(TEAL, if p.dark { 0.26_f32 } else { 0.16_f32 });
        let ci = p.ink_on(TEAL, cf);
        (f, p.border_for(TEAL), ink, cf, ci)
    } else if hovered {
        (p.hover, p.border, p.text, p.header, p.text)
    } else {
        (p.field, p.border, p.muted, p.header, p.muted)
    };

    let painter = ui.painter();
    painter.rect(
        rect,
        12.0_f32,
        fill,
        Stroke::new(if active { 1.1_f32 } else { 0.85_f32 }, border),
        egui::StrokeKind::Inside,
    );
    let label_x = rect.left() + pad_x;
    let label_w = label_g.size().x;
    let label_h = label_g.size().y;
    painter.galley(
        egui::pos2(label_x, rect.center().y - label_h * 0.5_f32),
        label_g,
        text_col,
    );
    let badge_h = (count_g.size().y + 2.0_f32).min(rect.height() - 5.0_f32);
    let badge_rect = egui::Rect::from_center_size(
        egui::pos2(label_x + label_w + gap + badge_w * 0.5_f32, rect.center().y),
        egui::vec2(badge_w, badge_h),
    );
    painter.rect_filled(badge_rect, 6.0_f32, count_fill);
    let cg_sz = count_g.size();
    painter.galley(
        egui::pos2(
            badge_rect.center().x - cg_sz.x * 0.5_f32,
            badge_rect.center().y - cg_sz.y * 0.5_f32,
        ),
        count_g,
        count_col,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
    });
    resp.clicked()
}
