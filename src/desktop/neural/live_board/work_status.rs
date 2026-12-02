//! Keep a chosen continuation, a matching wake and actual execution distinct.
use super::*;

pub(in crate::desktop::neural) fn peer_wakes<'a>(
    c: &'a Value,
    label: impl Fn(&'a str) -> &'a str + 'a,
) -> impl Iterator<Item = String> + 'a {
    c["on_peer_settled"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|reference| format!("peer waits or stops after {reference}"))
        .chain(c["on_peer_publication"].as_array().into_iter().flatten().filter_map(move |watch| {
            let kind = match watch["kind"].as_str()? {
                "delivery" => "public delivery",
                "package_review" => "public finding",
                _ => return None,
            };
            let id = watch["peer"].as_str()?;
            let name = label(id);
            Some(if name == id {
                format!("{kind} from {id}")
            } else {
                format!("{kind} from {name} ({id})")
            })
        }))
}

pub(in crate::desktop::neural) fn wake_event_name(event: &str) -> String {
    if event.contains(':') {
        event.to_owned()
    } else {
        event.replace('_', " ")
    }
}

pub(in crate::desktop::neural) fn wake_labels<'a>(
    c: &'a Value,
    label: impl Fn(&'a str) -> &'a str + 'a,
) -> Vec<String> {
    c["on_events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(wake_event_name)
        .chain(peer_wakes(c, label))
        .collect()
}

pub(super) fn current_wait(b: &Value) -> bool {
    b["continuation"]["kind"] == "wait"
        && b["declined"] == false
        && b["departure"].is_null()
        && b["closed_by_activity"].is_null()
        && b["pending_resume"].is_null()
}

enum Source {
    Event(i64),
    Edition(String),
}

// The match and the participation come from one read transaction. Don't open
// an older cached timeline row as its witness if the index no longer agrees.
fn match_source(ui: &mut Ui, app: &App, record: &Value) -> Option<Source> {
    let source = &record["wake_check"]["source"];
    let part = &record["body"];
    match s(source, "kind") {
        "inbox" | "peer_publication" => {
            let seq = source["event"].as_i64()?;
            let envelope = record["wake_check"]["entry"].as_object()?;
            let entry = app.events.binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(-1)).ok()
                .map(|i| &app.events[i]).filter(|e| e["work"] == part["work"] && envelope.iter().all(|(k,v)| e.get(k) == Some(v)));
            let Some(e) = entry else {
                ui.small("Matching event unavailable in this timeline.");
                return None;
            };
            let label = if source["kind"] == "peer_publication" { "Public issue" }
                else if message_receipt::is_peer_message(e) { "Peer message" } else { "Inbox event" };
            ui.link(format!("{label} #{seq} ↗")).on_hover_text(app.event_heading(e)).clicked().then_some(Source::Event(seq))
        }
        "outside_step" | "peer_choice" => {
            let reference = source["reference"].as_str()?;
            let label = if source["kind"] == "outside_step" { "Outside step" } else { "Peer choice" };
            let (_, rev) = reference.rsplit_once('@')?;
            ui.link(format!("{label} · rev {rev} ↗")).on_hover_text(reference).clicked().then(|| Source::Edition(reference.into()))
        }
        _ => None,
    }
}

impl App {
    pub(super) fn activity_work_status(&mut self, ui: &mut Ui) {
        let Some(work) = self
            .records("work")
            .iter()
            .find(|r| r["body"]["id"] == self.work)
        else {
            ui.weak("No activity selected.");
            return;
        };
        let open = work["body"]["phase"] == "open";
        let parts: Vec<_> = self
            .records("participation")
            .iter()
            .filter(|r| r["body"]["work"] == self.work)
            .collect();
        let waits: Vec<_> = parts
            .iter()
            .filter(|r| open && current_wait(&r["body"]))
            .collect();
        let matched = waits
            .iter()
            .filter(|r| r["wake_check"]["matched"] == true)
            .count();
        let checked = waits
            .iter()
            .filter(|r| r["wake_check"]["matched"].is_boolean())
            .count();
        let deciding = waits.iter().filter(|r| self.snapshot.active.iter().any(|call|
            call["work"] == self.work && call["actor"] == r["body"]["persona"] && call["stage"] == "ordinary"
        )).count();
        let deciding_all = self.snapshot.active.iter().filter(|call|
            call["work"] == self.work && call["stage"] == "ordinary"
        ).count();
        let (unfinished, claims): (Vec<_>, Vec<_>) = self
            .records("outcomes")
            .iter()
            .filter(|r| r["body"]["work"] == self.work)
            .partition(|r| r["body"]["state"] != "claimed_complete");
        let qualified: Vec<_> = claims
            .into_iter()
            .filter(|r| {
                r["body"]["remaining"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
            })
            .collect();
        let requests: Vec<_> = self
            .records("human_requests")
            .iter()
            .filter(|r| {
                r["body"]["work"] == self.work
                    && matches!(s(&r["body"], "state"), "open" | "in_progress")
            })
            .collect();
        let (mut request, mut choice, mut inspect, mut receipt) = (None, None, None, None);
        let mut source = None;
        let mut open_person: Option<String> = None;
        let mut resume_all = false;
        let now = ai_personas::neural::now();
        egui::ScrollArea::vertical()
            .id_salt(("work-status", &self.work))
            .auto_shrink([false, false])
            .show(ui, |ui| {
            let p = theme::palette(ui);
            eyebrow(ui, "Activity  /  Work status");
            ui.label(
                RichText::new(if !open {
                    "Activity ended".into()
                } else if waits.len() == 1 {
                    "One persona chose to wait".into()
                } else if !waits.is_empty() {
                    format!("{} personas chose to wait", waits.len())
                } else {
                    "No current waits".into()
                })
                .strong()
                .size(22.0_f32),
            );
            ui.small(format!(
                "Choices through workspace event #{} · Waiting is not completion.",
                self.cursor
            ));
            ui.add_space(8.0_f32);
            let kpis: [(&str, String, String, Color32, &str); 5] = [
                (
                    "WAITING",
                    waits.len().to_string(),
                    if !open {
                        "Activity ended".into()
                    } else {
                        format!("of {} in activity", parts.len())
                    },
                    if !waits.is_empty() { theme::ACCENT } else { p.muted },
                    "Current participations whose chosen continuation is wait. Waiting is not completion.",
                ),
                (
                    "MATCHED WAKES",
                    matched.to_string(),
                    if waits.is_empty() {
                        "No current waits".into()
                    } else if checked == waits.len() {
                        format!("of {checked} checked")
                    } else {
                        format!("{checked} of {} checked", waits.len())
                    },
                    if matched > 0 { TEAL } else { p.muted },
                    "Waiting participations with a recorded matching arrival. Permits reconsideration; does not start a runner.",
                ),
                (
                    "DECIDING",
                    deciding_all.to_string(),
                    if deciding_all == 0 {
                        "None in flight".into()
                    } else if deciding > 0 {
                        format!("{deciding} from wait")
                    } else {
                        "Ordinary in flight".into()
                    },
                    if deciding_all > 0 { TEAL } else { p.muted },
                    "Ordinary decisions recorded as prepared, dispatched or returned, not yet accepted. This is not a worker count.",
                ),
                (
                    "OPEN OUTCOMES",
                    unfinished.len().to_string(),
                    if !qualified.is_empty() {
                        format!("+{} with remaining notes", qualified.len())
                    } else if unfinished.is_empty() {
                        "None unfinished".into()
                    } else {
                        "Not claimed complete".into()
                    },
                    if !unfinished.is_empty() { PURPLE } else { theme::GREEN },
                    "Individual commitments not claimed complete by their owners.",
                ),
                (
                    "OPEN OUTSIDE STEPS",
                    requests.len().to_string(),
                    if requests.is_empty() {
                        "All clear".into()
                    } else {
                        "Awaiting human return".into()
                    },
                    if !requests.is_empty() { theme::ACCENT } else { theme::GREEN },
                    "Open or in-progress human requests in this activity.",
                ),
            ];
            let content_w = ui.available_width().floor().max(160.0_f32);
            let cols = if content_w >= 760.0_f32 {
                5
            } else if content_w >= 450.0_f32 {
                3
            } else if content_w >= 260.0_f32 {
                2
            } else {
                1
            };
            let gap = 8.0_f32;
            let usable = (content_w - gap * (cols - 1) as f32).max(0.0_f32);
            let base_tile_w = (usable / cols as f32).floor().max(80.0_f32);
            let remainder = if base_tile_w * cols as f32 <= usable {
                (usable - base_tile_w * cols as f32).floor() as usize
            } else {
                0
            };
            let pad_x = 10_i8;
            let base_spacing_x = ui.spacing().item_spacing.x;
            for row in kpis.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (col_idx, (label, value, sub, tint, tip)) in row.iter().enumerate() {
                        let tile_w =
                            base_tile_w + if col_idx < remainder { 1.0_f32 } else { 0.0_f32 };
                        let inner_w = (tile_w - 2.0_f32 * f32::from(pad_x)).max(60.0_f32);
                        let ink = p.ink(*tint);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = base_spacing_x;
                            ui.set_width(tile_w);
                            ui.set_max_width(tile_w);
                            let resp = egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8)
                                .inner_margin(egui::Margin::symmetric(pad_x, 8))
                                .show(ui, |ui| {
                                    ui.set_width(inner_w);
                                    ui.set_max_width(inner_w);
                                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(*label)
                                                .monospace()
                                                .size(10.0_f32)
                                                .color(p.muted)
                                                .extra_letter_spacing(0.5_f32),
                                        )
                                        .truncate(),
                                    );
                                    ui.add_space(2.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(value)
                                                .size(20.0_f32)
                                                .strong()
                                                .color(ink),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(sub).size(11.5_f32).color(p.muted),
                                        )
                                        .truncate(),
                                    );
                                })
                                .response;
                            let r = resp.rect;
                            if r.width() > 16.0_f32 {
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(r.left() + 8.0_f32, r.top() + 1.0_f32),
                                        egui::pos2(r.right() - 8.0_f32, r.top() + 1.0_f32),
                                    ],
                                    Stroke::new(2.0_f32, ink),
                                );
                            }
                            resp.interact(egui::Sense::hover()).on_hover_text(*tip);
                        });
                    }
                });
                ui.add_space(6.0_f32);
            }
            ui.add_space(4.0_f32);
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    let w = ui.available_width();
                    ui.set_width(w);
                    ui.set_max_width(w);
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("Execution");
                        match &self.runner_observation {
                            RunnerObservation::Observed { workers, .. } => {
                                let here = workers.values().filter(|w| **w == self.work).count();
                                theme::badge(
                                    ui,
                                    &format!(
                                        "{} here",
                                        counted(
                                            here as u64,
                                            "observed worker",
                                            "observed workers",
                                        )
                                    ),
                                    if here > 0 { TEAL } else { p.muted },
                                );
                                ui.label(self.runner_status_text());
                            }
                            RunnerObservation::Unobserved if !self.running => {
                                theme::badge(ui, "No runner observed", p.muted);
                            }
                            _ => {
                                ui.label(self.runner_status_text());
                            }
                        }
                    });
                    resume_all = self.resume_all_button(ui);
                    if !waits.is_empty() {
                        if checked == waits.len() {
                            ui.label(format!(
                                "Matching arrival: {matched} of {}",
                                counted(checked as u64, "wait", "waits")
                            ));
                        } else {
                            ui.label(format!(
                                "Matching arrival: {matched} of {checked} checked"
                            ));
                            ui.weak(format!(
                                "Could not check {}.",
                                counted((waits.len() - checked) as u64, "wait", "waits")
                            ));
                        }
                        ui.label(format!(
                            "With a decision in flight: {deciding} of {}",
                            waits.len()
                        ))
                        .on_hover_text("An ordinary decision is recorded as prepared, dispatched or returned, not yet accepted. This is not a worker count.");
                        ui.small("A match or a due timer permits reconsideration. It does not prove receipt, start a runner or lift a hold.");
                    }
                });
            ui.add_space(9.0_f32);
            for (label, note, outcomes, show_empty) in [
                ("Unfinished outcomes", "Not claimed complete by their owners. These are individual commitments, not an exhaustive list of the original need.", &unfinished, true),
                ("Completion claims with remaining notes", "The owner marked this scope complete and also listed remaining work or qualifications. This is not user acceptance.", &qualified, false),
            ] {
                if outcomes.is_empty() && !show_empty { continue; }
                egui::CollapsingHeader::new(format!("{label} · {}", outcomes.len()))
                    .id_salt(("work-status-outcomes", &self.work, label)).show(ui, |ui| {
                ui.small(note);
                for r in outcomes {
                    let b = &r["body"]; let reference = inbox::handle(r);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if let Some(owner) = b["owner"].as_str() {
                            let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(18.0_f32),
                                egui::Sense::click(),
                            );
                            self.paint_persona_sigil(
                                ui,
                                sig_rect,
                                owner,
                                Some(self.work.as_str()),
                            );
                            let sig_clicked = sig_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Open {}", self.label(owner)))
                                .clicked();
                            let name_clicked = ui
                                .link(
                                    RichText::new(self.label(owner))
                                        .strong()
                                        .color(p.ink(persona_color(owner))),
                                )
                                .on_hover_text(format!("Open {}", self.label(owner)))
                                .clicked();
                            if sig_clicked || name_clicked {
                                open_person = Some(owner.to_owned());
                            }
                        } else {
                            ui.strong("No current owner");
                        }
                        theme::badge(ui, &s(b, "state").replace('_', " "), p.muted);
                        if ui.link("Open outcome").on_hover_text(&reference).clicked() { inspect = Some(reference); }
                    });
                    ui.label(s(b, "description"));
                    for note in b["remaining"].as_array().into_iter().flatten().filter_map(Value::as_str) { ui.label(format!("• {note}")); }
                }
                });
            }
            if !requests.is_empty() {
                egui::CollapsingHeader::new(format!("Outside steps · {}",requests.len())).id_salt(("work-status-requests", &self.work)).show(ui, |ui| {
                    ui.small("An open request does not suspend unrelated work.");
                    for r in &requests {
                        let b=&r["body"];
                        let requester = s(b, "requester");
                        ui.horizontal_wrapped(|ui| {
                            let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(18.0_f32),
                                egui::Sense::click(),
                            );
                            self.paint_persona_sigil(
                                ui,
                                sig_rect,
                                requester,
                                Some(self.work.as_str()),
                            );
                            let sig_clicked = sig_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Open {}", self.label(requester)))
                                .clicked();
                            let name_clicked = ui
                                .link(
                                    RichText::new(self.label(requester))
                                        .strong()
                                        .color(p.ink(persona_color(requester))),
                                )
                                .on_hover_text(format!("Open {}", self.label(requester)))
                                .clicked();
                            if sig_clicked || name_clicked {
                                open_person = Some(requester.to_owned());
                            }
                            if ui.link(s(b,"title")).on_hover_text(s(b,"action")).clicked() { request=Some(s(&r["reference"],"id").to_owned()); }
                            if let Some(who)=b["claimed_by"].as_str() { ui.weak(format!("Taken by {who}")); }
                        });
                    }
                });
            }
            ui.add_space(8.0_f32);
            let history = self.home_index.decision_requests(&self.work);
            if !history.is_empty() {
                egui::CollapsingHeader::new(format!("Decision requests · {}", history.len())).id_salt(("status-resumes", &self.work)).show(ui, |ui| {
                    ui.small("Follow a request to the decisions made on it. Opening a receipt does not resume anyone.");
                    let key = ui.id().with("limit");
                    let limit = ui.data(|d| d.get_temp::<usize>(key)).unwrap_or(PAGE);
                    for seq in history.iter().rev().take(limit) {
                        if let Ok(i) = self.events.binary_search_by_key(seq, |e| e["event"].as_i64().unwrap_or_default()) {
                            let e = &self.events[i];
                            ui.horizontal_wrapped(|ui| {
                                if ui.link(format!("#{seq} · {}", self.label(s(e, "target")))).on_hover_text(s(&e["body"], "reason")).clicked() {receipt=Some(*seq);}
                                ui.small(format!("from {} · {}", s(e,"actor"),time_label(e["created"].as_i64().unwrap_or_default())));
                            });
                        }
                    }
                    if limit < history.len() && ui.small_button("Show earlier requests").clicked() { ui.data_mut(|d| d.insert_temp(key,limit.saturating_add(PAGE))); }
                });
            }
            eyebrow(ui, "Individual choices");
            ui.add_space(5.0_f32);
            for r in &parts {
                let b = &r["body"];
                let person = s(b, "persona");
                let c = &b["continuation"];
                let hue = persona_color(person);
                let ink = p.ink(hue);
                let name = self.label(person);
                let state_text = self.persona_state_in(person, &self.work);
                let state_color = if self.runner_observation.has_worker(&self.work, person) {
                    TEAL
                } else if !open
                    || b["closed_by_activity"].is_string()
                    || b["departure"].is_string()
                    || b["declined"] == true
                {
                    p.muted
                } else if b["pending_resume"].is_object() {
                    PURPLE
                } else {
                    match s(c, "kind") {
                        "ready" => TEAL,
                        "wait" | "waiting" => theme::ACCENT,
                        "stop" | "stopped" => p.muted,
                        _ => p.muted,
                    }
                };
                ui.push_id(inbox::handle(r), |ui| {
                    let frame = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 12,
                            top: 11,
                            bottom: 11,
                        })
                        .show(ui, |ui| {
                            let w = ui.available_width();
                            ui.set_width(w);
                            ui.set_max_width(w);
                            ui.horizontal_wrapped(|ui| {
                                let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                    egui::Vec2::splat(32.0_f32),
                                    egui::Sense::click(),
                                );
                                self.paint_persona_sigil(
                                    ui,
                                    sig_rect,
                                    person,
                                    Some(self.work.as_str()),
                                );
                                if sig_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(format!("Open {name}"))
                                    .clicked()
                                {
                                    open_person = Some(person.to_owned());
                                }
                                if ui
                                    .link(RichText::new(name).strong().size(15.0_f32).color(ink))
                                    .on_hover_text(format!("Open {name}’s profile"))
                                    .clicked()
                                {
                                    open_person = Some(person.to_owned());
                                }
                                theme::badge(ui, &state_text, state_color);
                            });
                            if let Some(reason) = c["reason"].as_str().or(c["purpose"].as_str()) {
                                ui.add_space(3.0_f32);
                                ui.label(reason);
                            }
                            if open && current_wait(b) {
                                let triggers = wake_labels(c, |id| self.label(id));
                                let (signal_label, signal_tint) =
                                    match r["wake_check"]["matched"].as_bool() {
                                        Some(true) => ("Matching arrival recorded", TEAL),
                                        Some(false) => ("No matching arrival", p.muted),
                                        None => ("Arrival check unavailable", theme::ACCENT),
                                    };
                                let (timer_label, timer_tint) = match c["wake_at_unix"].as_i64() {
                                    Some(t) if t <= now => (
                                        format!("Time reached · {}", time_label(t)),
                                        theme::ACCENT,
                                    ),
                                    Some(t) => (format!("Wake at {}", time_label(t)), PURPLE),
                                    None => ("No timer set".into(), p.muted),
                                };
                                ui.add_space(4.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    theme::badge(ui, signal_label, signal_tint);
                                    theme::badge(ui, &timer_label, timer_tint);
                                })
                                .response
                                .interact(egui::Sense::hover())
                                .on_hover_text(
                                    r["wake_check"]["error"].as_str().unwrap_or(
                                        "Checked against this participation’s inbox cursor and selected conditions.",
                                    ),
                                );
                                ui.small(format!(
                                    "Wake on: {}",
                                    if triggers.is_empty() {
                                        "any new arrival".into()
                                    } else {
                                        triggers.join(" or ")
                                    }
                                ));
                                if r["wake_check"]["matched"] == true {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.small("One matching source:");
                                        if let Some(link) = match_source(ui, self, r) {
                                            source = Some(link);
                                        }
                                    });
                                }
                            }
                            if let Some(state) = dialogs::RecipientState::read(r, open) {
                                if let Some(selected) =
                                    state.show(ui, self.dialog.is_none() && !self.busy)
                                {
                                    choice = Some(selected);
                                }
                            }
                        });
                    let r = frame.response.rect;
                    if r.height() > 16.0_f32 {
                        let bar = egui::Rect::from_min_max(
                            egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                            egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                        );
                        ui.painter().rect_filled(bar, 2, ink);
                    }
                });
                ui.add_space(6.0_f32);
            }
        });
        if resume_all {
            self.review_resume_all();
        }
        if let Some(person) = open_person {
            self.show_person(&person);
        }
        if let Some(id) = request {
            self.show_human_request(&id);
        }
        if let Some(reference) = inspect {
            self.open_resource(ui.ctx(), reference);
        }
        match source {
            Some(Source::Event(seq)) => self.live_board.show_event(&self.work, seq, self.cursor),
            Some(Source::Edition(r)) => self.open_resource(ui.ctx(), r),
            None => (),
        }
        if let Some(seq) = receipt {
            self.open_message_receipt(ui.ctx(), seq);
        }
        if let Some(selected) = choice {
            self.review_continuation(selected);
        }
    }
}
