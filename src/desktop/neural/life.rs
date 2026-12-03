use super::*;
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
};

const LIFE_PAGE_SIZE: usize = 40;

const FLAG_SOCIAL: u8 = 1 << 0;
const FLAG_CHARACTER: u8 = 1 << 1;
const FLAG_FEEDBACK: u8 = 1 << 2;
const FLAG_MEMBERSHIP: u8 = 1 << 3;

const LIFE_FILTERS: [(usize, &str); 6] = [
    (0, "All"),
    (1, "Tasks"),
    (2, "Social"),
    (3, "Character"),
    (4, "Feedback"),
    (5, "Participation"),
];

#[derive(Clone, PartialEq, Eq)]
struct LifeBaseKey {
    root: PathBuf,
    persona: String,
    events_len: usize,
    first_event_seq: Option<i64>,
    last_event_seq: Option<i64>,
    cursor: i64,
    decisions_len: usize,
    last_decision_order: Option<i64>,
    meta_sig: u64,
}

struct LifeBaseEntry {
    event_idx: usize,
    flags: u8,
}

struct LifeBaseData {
    activities: HashMap<String, (String, bool)>,
    stances: HashMap<String, HashMap<String, String>>,
    candidate_intents: HashMap<String, String>,
    entries: Vec<LifeBaseEntry>,
    counts: [usize; 6],
}

#[derive(Clone)]
struct LifeCache {
    seen_generation: u64,
    base_key: LifeBaseKey,
    base: Arc<LifeBaseData>,
    filter: usize,
    needle: String,
    filtered_indices: Arc<Vec<usize>>,
}

fn stance_for<'a>(base: &'a LifeBaseData, e: &Value) -> Option<&'a str> {
    let inv = e["invocation"].as_str()?;
    base.stances
        .get(inv)
        .and_then(|by_actor| by_actor.get(s(e, "actor")))
        .map(String::as_str)
}

impl App {
    fn life_meta_sig(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let works = self.records("work");
        works.len().hash(&mut h);
        for r in works {
            s(&r["body"], "id").hash(&mut h);
            r["reference"]["revision"].as_i64().hash(&mut h);
            activity_title(&r["body"]).hash(&mut h);
            (r["body"]["kind"] == "social").hash(&mut h);
        }
        let personas = self.records("personas");
        personas.len().hash(&mut h);
        for r in personas {
            let id = s(&r["body"], "id");
            id.hash(&mut h);
            self.label(id).hash(&mut h);
        }
        self.snapshot.candidates.len().hash(&mut h);
        for c in &self.snapshot.candidates {
            s(c, "reference").hash(&mut h);
            s(&c["body"], "intent").hash(&mut h);
        }
        h.finish()
    }

    fn build_life_base(&self) -> LifeBaseData {
        let work_records = self.records("work");
        let mut activities: HashMap<String, (String, bool)> =
            HashMap::with_capacity(work_records.len());
        for r in work_records {
            activities.insert(
                s(&r["body"], "id").to_owned(),
                (
                    activity_title(&r["body"]).to_owned(),
                    r["body"]["kind"] == "social",
                ),
            );
        }

        let mut invitations: HashMap<&str, i64> = HashMap::new();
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

        let mut stances: HashMap<String, HashMap<String, String>> = HashMap::new();
        for d in &self.character_decisions {
            let Some(inv) = d["invocation"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            let Some(actor) = d["actor"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            let Some(effect) = d
                .get("character_stance")
                .and_then(|st| st.get("discretionary_effect"))
                .and_then(Value::as_str)
                .map(|raw| {
                    raw.trim()
                        .trim_matches(|c| matches!(c, '"' | '“' | '”'))
                        .trim()
                })
                .filter(|v| !v.is_empty())
            else {
                continue;
            };
            stances
                .entry(inv.to_owned())
                .or_default()
                .insert(actor.to_owned(), effect.to_owned());
        }

        let mut candidate_intents: HashMap<String, String> =
            HashMap::with_capacity(self.snapshot.candidates.len());
        for c in &self.snapshot.candidates {
            let reference = s(c, "reference");
            if reference.is_empty() {
                continue;
            }
            let intent = s(&c["body"], "intent");
            if !intent.trim().is_empty() {
                candidate_intents
                    .entry(reference.to_owned())
                    .or_insert_with(|| intent.to_owned());
            }
        }

        let mut entries = Vec::new();
        let mut counts = [0usize; 6];
        for (event_idx, e) in self.events.iter().enumerate().rev() {
            let kind = s(e, "kind");
            let work = s(e, "work");
            let visible = e["actor"] == self.persona
                || e["target"] == self.persona
                || (e["target"] == "*"
                    && invitations.get(work).is_some_and(|joined| {
                        e["event"].as_i64().is_some_and(|seq| seq >= *joined)
                    }));
            if !(visible
                && (is_membership_event(kind) || is_general_life_event(kind))
                && !(kind == "delivery" && e["target"] == "user"))
            {
                continue;
            }
            let social = activities.get(work).is_some_and(|(_, social)| *social);
            let mut flags = 0u8;
            if social {
                flags |= FLAG_SOCIAL;
                counts[2] += 1;
            } else {
                counts[1] += 1;
            }
            if matches!(kind, "model_changed" | "personal_trial_proposed") {
                flags |= FLAG_CHARACTER;
                counts[3] += 1;
            }
            if is_feedback_event(kind) {
                flags |= FLAG_FEEDBACK;
                counts[4] += 1;
            }
            if is_membership_event(kind) {
                flags |= FLAG_MEMBERSHIP;
                counts[5] += 1;
            }
            entries.push(LifeBaseEntry { event_idx, flags });
        }
        counts[0] = entries.len();

        LifeBaseData {
            activities,
            stances,
            candidate_intents,
            entries,
            counts,
        }
    }

    fn filter_life_entries(
        &self,
        base: &LifeBaseData,
        filter: usize,
        needle: &str,
    ) -> Vec<usize> {
        let mut out = Vec::with_capacity(if needle.is_empty() && filter == 0 {
            base.entries.len()
        } else {
            base.entries.len().min(64)
        });
        for entry in &base.entries {
            let category_ok = match filter {
                1 => (entry.flags & FLAG_SOCIAL) == 0,
                2 => (entry.flags & FLAG_SOCIAL) != 0,
                3 => (entry.flags & FLAG_CHARACTER) != 0,
                4 => (entry.flags & FLAG_FEEDBACK) != 0,
                5 => (entry.flags & FLAG_MEMBERSHIP) != 0,
                _ => true,
            };
            if !category_ok {
                continue;
            }
            if needle.is_empty() {
                out.push(entry.event_idx);
                continue;
            }
            let Some(e) = self.events.get(entry.event_idx) else {
                continue;
            };
            let kind = s(e, "kind");
            let work = s(e, "work");
            let activity = base
                .activities
                .get(work)
                .map(|(label, _)| label.as_str())
                .unwrap_or(work);
            let b = &e["body"];
            let heading = life_event_heading(kind, b);
            let body_text = self.life_event_body(kind, b, &base.candidate_intents);
            let stance_quote = stance_for(base, e).unwrap_or("");
            let route = self.life_event_route(e);
            if heading.to_lowercase().contains(needle)
                || body_text.to_lowercase().contains(needle)
                || activity.to_lowercase().contains(needle)
                || route.to_lowercase().contains(needle)
                || stance_quote.to_lowercase().contains(needle)
                || kind.to_lowercase().contains(needle)
            {
                out.push(entry.event_idx);
            }
        }
        out
    }

    pub(super) fn life_history(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let search_id = egui::Id::new(("persona-life-search", self.persona.as_str()));
        let page_id = egui::Id::new(("persona-life-page", self.persona.as_str()));
        let cache_id = egui::Id::new(("persona-life-cache", self.persona.as_str()));
        let (mut search_query, mut page, cached) = ui.ctx().data(|d| {
            (
                d.get_temp::<String>(search_id).unwrap_or_default(),
                d.get_temp::<usize>(page_id).unwrap_or(0),
                d.get_temp::<LifeCache>(cache_id),
            )
        });

        let generation = self.home_index.generation;
        let events_len = self.events.len();
        let first_event_seq = self.events.first().and_then(|e| e["event"].as_i64());
        let last_event_seq = self.events.last().and_then(|e| e["event"].as_i64());
        let cursor = self.cursor;
        let decisions_len = self.character_decisions.len();
        let last_decision_order = self
            .character_decisions
            .last()
            .and_then(|d| d["order"].as_i64());

        let fast_base_hit = cached.as_ref().is_some_and(|c| {
            c.seen_generation == generation
                && c.base_key.root == self.root
                && c.base_key.persona == self.persona
                && c.base_key.events_len == events_len
                && c.base_key.first_event_seq == first_event_seq
                && c.base_key.last_event_seq == last_event_seq
                && c.base_key.cursor == cursor
                && c.base_key.decisions_len == decisions_len
                && c.base_key.last_decision_order == last_decision_order
        });

        let (base_key, base, base_reused, gen_updated) = if fast_base_hit {
            let c = cached.as_ref().unwrap();
            (c.base_key.clone(), Arc::clone(&c.base), true, false)
        } else {
            let key = LifeBaseKey {
                root: self.root.clone(),
                persona: self.persona.clone(),
                events_len,
                first_event_seq,
                last_event_seq,
                cursor,
                decisions_len,
                last_decision_order,
                meta_sig: self.life_meta_sig(),
            };
            if let Some(c) = cached.as_ref().filter(|c| c.base_key == key) {
                (key, Arc::clone(&c.base), true, c.seen_generation != generation)
            } else {
                (key, Arc::new(self.build_life_base()), false, true)
            }
        };

        let counts = base.counts;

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
        let filter_hit = base_reused
            && cached
                .as_ref()
                .is_some_and(|c| c.filter == next_filter && c.needle == needle);
        let filtered_indices: Arc<Vec<usize>> = if filter_hit {
            Arc::clone(&cached.as_ref().unwrap().filtered_indices)
        } else {
            Arc::new(self.filter_life_entries(&base, next_filter, &needle))
        };
        let cache_dirty = !base_reused || !filter_hit || gen_updated;
        if cache_dirty {
            let next_cache = LifeCache {
                seen_generation: generation,
                base_key,
                base: Arc::clone(&base),
                filter: next_filter,
                needle: needle.clone(),
                filtered_indices: Arc::clone(&filtered_indices),
            };
            ui.ctx().data_mut(|d| {
                d.insert_temp(cache_id, next_cache);
            });
        }

        ui.add_space(5.0_f32);
        let total = filtered_indices.len();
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
        let slice = &filtered_indices[start..end];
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
                for (row_idx, &event_idx) in slice.iter().enumerate() {
                    let Some(e) = self.events.get(event_idx) else {
                        continue;
                    };
                    if row_idx > 0 {
                        ui.add_space(6.0_f32);
                    }
                    let b = &e["body"];
                    let work = s(e, "work");
                    let kind = s(e, "kind");
                    let (activity, social) = base
                        .activities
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
                    let text = self.life_event_body(kind, b, &base.candidate_intents);
                    let stance_quote = stance_for(&base, e);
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

        self.life_filter = next_filter;
        ui.ctx().data_mut(|d| {
            d.insert_temp(search_id, search_query);
            d.insert_temp(page_id, page_next);
        });
        if let Some(reference) = selected {
            self.open_resource(ui.ctx(), reference);
        }
    }

    fn life_event_body(
        &self,
        kind: &str,
        b: &Value,
        candidate_intents: &HashMap<String, String>,
    ) -> String {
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
                let intent = candidate_intents.get(cand_ref).map(String::as_str);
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
