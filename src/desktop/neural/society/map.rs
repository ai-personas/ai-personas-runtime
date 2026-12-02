use super::*;
use egui::{pos2, vec2, Pos2, Rect, Sense};

const PAGE: usize = 6;

struct Sender {
    node: usize,
    state: String,
    work: String,
    note: String,
    detail: String,
    live_worker: bool,
    epoch: Option<u64>,
    broadcast_messages: usize,
    broadcast_works: BTreeSet<String>,
}

fn is_broadcast_identity(identity: &Identity) -> bool {
    matches!(identity, Identity::Shared)
        || matches!(identity, Identity::Persona(id) if id == "*")
}

fn is_broadcast_event(event: &Value) -> bool {
    s(event, "target") == "*" || s(&event["body"], "to") == "*"
}

fn is_room_broadcast_message(event: &Value) -> bool {
    is_broadcast_event(event)
        && matches!(
            s(event, "kind"),
            "message" | "user_message" | "requester_message"
        )
}

fn is_broadcast_peer(app: &App, works: &BTreeSet<String>, peer_id: &str) -> bool {
    if works.is_empty() {
        return false;
    }
    let parts = app.records("participation");
    if let Some(indices) = app.home_index.participations.get(peer_id) {
        return indices.iter().any(|&idx| {
            let body = &parts[idx]["body"];
            works.contains(s(body, "work")) && body["declined"] != true
        });
    }
    works.iter().any(|w| {
        app.home_index
            .activity(w)
            .is_some_and(|a| a.members.iter().any(|m| m == peer_id))
    })
}

fn count_broadcast_messages(app: &App, history: &History, indices: &[usize]) -> usize {
    indices
        .iter()
        .filter(|&&idx| is_room_broadcast_message(&app.events[history.time.entries[idx].event]))
        .count()
}

impl Sender {
    fn read(
        app: &App,
        history: &History,
        node: usize,
        end: usize,
        live: bool,
        activity: Option<&str>,
    ) -> Self {
        let identity = &history.nodes[node];
        let epoch = match identity {
            Identity::Persona(id) => app
                .records("personas")
                .iter()
                .find(|r| s(&r["body"], "id") == id.as_str())
                .and_then(|r| r["body"]["epoch"].as_u64())
                .filter(|&e| e > 0),
            _ => None,
        };
        let mut broadcast_messages = 0_usize;
        let mut broadcast_works = BTreeSet::new();
        if let Some(sent) = history.time.sent.get(&node) {
            for &entry_idx in through(sent, end) {
                let event = &app.events[history.time.entries[entry_idx].event];
                if is_room_broadcast_message(event) {
                    broadcast_messages += 1;
                    let work = s(event, "work");
                    if !work.is_empty() {
                        broadcast_works.insert(work.to_owned());
                    }
                }
            }
        }
        let last = history
            .time
            .last_by(node, end)
            .map(|entry| &app.events[entry.event]);
        let mut row = Self {
            node,
            state: String::new(),
            work: String::new(),
            note: String::new(),
            detail: String::new(),
            live_worker: false,
            epoch,
            broadcast_messages,
            broadcast_works,
        };
        if live {
            if let Identity::Persona(id) = identity {
                let lines = current_work(app, id, activity);
                if let Some(first) = lines.first() {
                    row.live_worker = app.runner_observation.has_worker(&first.work, id);
                    row.state = first.state.clone();
                    row.note = short_text(&first.note, 140);
                    row.work = work_title(app, &first.work).into();
                    let extra = lines
                        .iter()
                        .map(|line| &line.work)
                        .collect::<BTreeSet<_>>()
                        .len()
                        .saturating_sub(1);
                    if extra > 0 {
                        row.state.push_str(&format!(
                            " · +{}",
                            counted(extra as u64, "activity", "activities")
                        ));
                    }
                    row.detail = lines
                        .iter()
                        .take(3)
                        .map(|line| {
                            let note = if line.note.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", short_text(&line.note, 160))
                            };
                            format!(
                                "{} · {}{note}",
                                line.state,
                                short_text(work_title(app, &line.work), 100)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    if lines.len() > 3 {
                        row.detail
                            .push_str("\nSelect this sender for all participation records.");
                    }
                }
            }
        }
        if let Some(event) = last {
            let action = app.event_heading(event);
            if row.state.is_empty() {
                row.state = format!("Last · {action}");
                row.work = work_title(app, s(event, "work")).into();
                row.note = document::excerpt(&short_text(event_detail(event), 360), 140);
            }
            if !row.detail.is_empty() {
                row.detail.push('\n');
            }
            if activity.is_some() && row.note.is_empty() {
                row.note = format!("Last · {action}");
            }
            row.detail.push_str(&format!(
                "#{} · {action} · {}",
                event["event"],
                short_text(event_detail(event), 180)
            ));
        } else if row.state.is_empty() {
            row.state = if live {
                "No recorded work yet"
            } else {
                "No action by this point"
            }
            .into();
        }
        row
    }
}

impl View {
    pub(super) fn map(
        &mut self,
        ui: &mut Ui,
        app: &App,
        history: &History,
        end: usize,
        split: bool,
    ) -> bool {
        let mut authors = Vec::new();
        let mut targets = Vec::new();
        let mut shared = None;
        let activity = self
            .activity
            .as_deref()
            .and_then(|id| app.home_index.activity(id));
        for (node, identity) in history.nodes.iter().enumerate() {
            let sent = history
                .time
                .sent
                .get(&node)
                .is_some_and(|v| v.first().is_some_and(|i| *i < end));
            let received = history
                .time
                .received
                .get(&node)
                .is_some_and(|v| v.first().is_some_and(|i| *i < end));
            if is_broadcast_identity(identity) {
                if received {
                    shared = Some(node);
                }
                continue;
            }
            if matches!(identity, Identity::Persona(id) if self.person_visible(history, node, id, activity, end))
                || sent
            {
                authors.push(node);
            }
            if received {
                targets.push(node);
            }
        }
        let order = |&a: &usize, &b: &usize| {
            let (first, second) = (&history.nodes[a], &history.nodes[b]);
            let rank = |n: &Identity| match n {
                Identity::Persona(_) => 0,
                Identity::Operator(_) => 1,
                Identity::Inbox => 2,
                Identity::Shared => 3,
            };
            rank(first)
                .cmp(&rank(second))
                .then_with(|| history.name(a).cmp(history.name(b)))
                .then_with(|| first.cmp(second))
        };
        authors.sort_by(order);
        if self.held.is_none() {
            if let ai_personas::neural::live::RunnerObservation::Observed { workers, .. } =
                &app.runner_observation
            {
                authors.sort_by_key(|&node| !matches!(&history.nodes[node], Identity::Persona(id) if workers.get(id).is_some_and(|work| self.activity.as_ref().is_none_or(|a| a == work))));
            }
        }
        targets.sort_by(order);
        if authors.is_empty() {
            ui.weak(if self.activity.is_some() && self.held.is_some() {
                "This activity has no contributions by this point."
            } else if self.activity.is_some() {
                "No participants or contributions are recorded in this activity."
            } else {
                "Add a persona or invite someone to an activity to start the map."
            });
            return false;
        }
        let compact = ui.available_width() < 525.0_f32;
        let size = if compact { 3 } else { PAGE };
        self.sender_page = self.sender_page.min((authors.len() - 1) / size);
        self.recipient_page = self
            .recipient_page
            .min(targets.len().saturating_sub(1) / PAGE);
        let sources: Vec<_> = authors
            .iter()
            .skip(self.sender_page * size)
            .take(size)
            .map(|node| {
                Sender::read(
                    app,
                    history,
                    *node,
                    end,
                    self.held.is_none(),
                    self.activity.as_deref(),
                )
            })
            .collect();
        let destinations: Vec<_> = if compact {
            targets.iter().copied().chain(shared).collect()
        } else {
            targets
                .iter()
                .skip(self.recipient_page * PAGE)
                .take(PAGE)
                .copied()
                .chain(shared)
                .collect()
        };
        let previous_scope = self.scope;
        let picked_route = if compact {
            self.list_map(ui, app, history, end, &sources, &destinations)
        } else {
            self.draw_map(ui, app, history, end, &sources, &destinations)
        };
        if authors.len() > size || !compact && targets.len() > PAGE {
            ui.horizontal_wrapped(|ui| {
                page(ui, "Senders", &mut self.sender_page, authors.len(), size);
                if !compact {
                    page(
                        ui,
                        "Recipients",
                        &mut self.recipient_page,
                        targets.len(),
                        PAGE,
                    );
                }
            });
        }
        let mut read = picked_route
            || self.scope != previous_scope
                && self.scope != Scope::default()
                && (compact || self.scope.from.is_some() && self.scope.to.is_some());
        ui.horizontal_wrapped(|ui| {
            if destinations.is_empty() {
                ui.small("Select a persona to inspect their work.");
            } else if compact {
                ui.small("Select a name or an address to read its history.");
            } else {
                ui.small("Line width shows volume. Dashed lines and arcs show room broadcasts & shared posts.");
            }
            if !split && self.scope != Scope::default() {
                if ui.small_button("Read selection").clicked() {
                    read = true;
                }
                if ui.small_button("Clear selection").clicked() {
                    self.select(Scope::default());
                }
            }
        });
        read
    }

    fn toggle_from(&mut self, node: usize) {
        self.select(Scope {
            from: (self.scope.from != Some(node)).then_some(node),
            ..self.scope
        });
    }

    fn toggle_to(&mut self, node: usize) {
        self.select(Scope {
            to: (self.scope.to != Some(node)).then_some(node),
            ..self.scope
        });
    }

    fn selected_endpoint(&self, h: &History, node: usize, sender: bool) -> bool {
        let (primary, other) = if sender {
            (self.scope.from, self.scope.to)
        } else {
            (self.scope.to, self.scope.from)
        };
        if !h.is_pair(self.scope) {
            return primary == Some(node);
        }
        match self.direction {
            Direction::Both => primary == Some(node) || other == Some(node),
            Direction::Forward => primary == Some(node),
            Direction::Reverse => other == Some(node),
        }
    }

    fn list_map(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        sources: &[Sender],
        targets: &[usize],
    ) -> bool {
        let mut picked = false;
        let p = theme::palette(ui);
        let label = self.scope.to.map_or("All recipients", |n| {
            if is_broadcast_identity(&h.nodes[n]) {
                "Room broadcast (all peers)"
            } else {
                h.name(n)
            }
        });
        egui::ComboBox::from_id_salt("society-list-recipients")
            .selected_text(short_text(label, 30))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.scope.to.is_none(), "All recipients")
                    .clicked()
                {
                    self.select(Scope {
                        to: None,
                        ..self.scope
                    });
                }
                for &to in targets {
                    let who = &h.nodes[to];
                    let item_label = if is_broadcast_identity(who) {
                        let bcast = h
                            .time
                            .received
                            .get(&to)
                            .map_or(0, |v| count_broadcast_messages(app, h, through(v, end)));
                        if bcast > 0 {
                            "Room broadcast (all peers)".to_owned()
                        } else {
                            format!("{} · {}", h.name(to), who.role())
                        }
                    } else {
                        format!("{} · {}", h.name(to), who.role())
                    };
                    if ui
                        .selectable_label(self.scope.to == Some(to), item_label)
                        .clicked()
                    {
                        self.select(Scope {
                            to: Some(to),
                            ..self.scope
                        });
                    }
                }
            });
        for row in sources {
            ui.separator();
            let who = &h.nodes[row.node];
            ui.horizontal_wrapped(|ui| {
                let (r, _) =
                    ui.allocate_exact_size(vec2(29.0_f32, 29.0_f32), Sense::hover());
                mark(ui, r, h, row.node);
                if ui
                    .selectable_label(
                        self.selected_endpoint(h, row.node, true),
                        RichText::new(h.name(row.node)).strong(),
                    )
                    .clicked()
                {
                    self.toggle_from(row.node);
                }
                if let Some(epoch) = row.epoch {
                    theme::badge(ui, &format!("E{epoch}"), who.color(ui));
                }
                if row.broadcast_messages > 0 {
                    broadcast_badge(ui, row.broadcast_messages);
                }
                if row.live_worker {
                    let (dot, dot_response) =
                        ui.allocate_exact_size(vec2(9.0_f32, 9.0_f32), Sense::hover());
                    ui.painter()
                        .circle_filled(dot.center(), 3.5_f32, p.ink(TEAL));
                    dot_response.on_hover_text("Active worker");
                }
                if matches!(who, Identity::Operator(_)) {
                    ui.small("Human");
                }
            });
            ui.label(RichText::new(&row.state).small().color(if row.live_worker {
                p.ink(TEAL)
            } else {
                p.text
            }))
            .on_hover_text(&row.detail);
            if !row.note.is_empty() {
                ui.label(short_text(&row.note, 90))
                    .on_hover_text(&row.detail);
            }
            if self.activity.is_none() && !row.work.is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(&row.work).small().color(p.muted)).truncate(),
                )
                .on_hover_text(&row.work);
            }
            ui.horizontal_wrapped(|ui| {
                for &to in targets {
                    let Some(indices) = h.time.routes.get(&(row.node, to)) else {
                        continue;
                    };
                    let visible = through(indices, end);
                    let count = visible.len();
                    if count == 0 {
                        continue;
                    }
                    let is_bcast = is_broadcast_identity(&h.nodes[to]);
                    let bcast_msgs = if is_bcast {
                        count_broadcast_messages(app, h, visible)
                    } else {
                        0
                    };
                    let route_label = if is_bcast && bcast_msgs > 0 {
                        format!("→ All peers · {count}")
                    } else {
                        format!("→ {} · {count}", h.name(to))
                    };
                    let hover_label = if is_bcast && bcast_msgs > 0 {
                        format!(
                            "{} → Room broadcast (all peers) · {} ({count} total)",
                            h.name(row.node),
                            counted(bcast_msgs as u64, "broadcast", "broadcasts")
                        )
                    } else {
                        format!(
                            "{} to {} · {}",
                            h.name(row.node),
                            h.name(to),
                            counted(count as u64, "record", "records")
                        )
                    };

                    let pair = Scope {
                        from: Some(row.node),
                        to: Some(to),
                    };
                    if ui
                        .add(
                            egui::Button::selectable(
                                self.scope != Scope::default() && self.shows_route(h, row.node, to),
                                route_label,
                            )
                            .small(),
                        )
                        .on_hover_text(hover_label)
                        .clicked()
                    {
                        self.select(pair);
                        picked = true;
                    }
                }
            });
        }
        picked
    }

    fn draw_map(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        sources: &[Sender],
        targets: &[usize],
    ) -> bool {
        let mut picked = false;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let broadcast_hue = p.ink(PURPLE);
        let width = ui.available_width();
        let left = (width * if width < 780.0_f32 { 0.39_f32 } else { 0.35_f32 })
            .clamp(180.0_f32, 430.0_f32);
        let right = (width * 0.21_f32).clamp(118.0_f32, 240.0_f32);
        let lean = width < 780.0_f32;
        let rows = sources.len().max(targets.len()).max(1);
        let row_height = if lean { 52.0_f32 } else { 61.0_f32 };
        let height = rows as f32 * row_height;
        let (area, _) =
            ui.allocate_exact_size(vec2(width, height + 27.0_f32), Sense::hover());
        let body = Rect::from_min_max(area.min + vec2(0.0_f32, 24.0_f32), area.max);
        let x1 = body.left() + left;
        let x2 = body.right() - right;
        let draw = ui.painter().clone();
        let heading = if self.held.is_some() {
            "SENDER  /  LAST ACTION"
        } else {
            "SENDER  /  CURRENT WORK"
        };
        draw.text(
            area.min + vec2(3.0_f32, 3.0_f32),
            egui::Align2::LEFT_TOP,
            heading,
            FontId::monospace(11.0_f32),
            p.muted,
        );
        draw.text(
            pos2(x2 + 12.0_f32, area.top() + 3.0_f32),
            egui::Align2::LEFT_TOP,
            "RECIPIENT",
            FontId::monospace(11.0_f32),
            p.muted,
        );
        let mut center = body;
        center.set_left(x1);
        center.set_right(x2);
        draw.rect_filled(center, 6, p.field);
        draw.rect_stroke(
            center,
            6,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );
        let y =
            |i: usize, count: usize| body.top() + (i as f32 + 0.5_f32) * height / count as f32;
        let from_y = |i| y(i, sources.len());
        let to_y = |i| y(i, targets.len());
        let stage_draw = draw.with_clip_rect(draw.clip_rect().intersect(center.shrink(0.5_f32)));
        for t in [0.25_f32, 0.5_f32, 0.75_f32] {
            let alpha = if (t - 0.5_f32).abs() < 0.01_f32 {
                if dark { 0.55_f32 } else { 0.68_f32 }
            } else if dark {
                0.36_f32
            } else {
                0.48_f32
            };
            stage_draw.vline(
                egui::lerp(x1..=x2, t),
                center.y_range(),
                Stroke::new(0.6_f32, p.field.lerp_to_gamma(p.border, alpha)),
            );
        }
        // Subtle horizontal lane guides aligned to sender and recipient ports.
        let lane_stroke = Stroke::new(
            0.5_f32,
            p.border.gamma_multiply(if dark { 0.22_f32 } else { 0.28_f32 }),
        );
        let mid_x = egui::lerp(x1..=x2, 0.5_f32);
        if targets.is_empty() {
            for i in 0..sources.len() {
                stage_draw.hline(x1..=x2, from_y(i), lane_stroke);
            }
        } else {
            for i in 0..sources.len() {
                stage_draw.hline(x1..=mid_x, from_y(i), lane_stroke);
            }
            for j in 0..targets.len() {
                stage_draw.hline(mid_x..=x2, to_y(j), lane_stroke);
            }
        }
        // Spread the endpoints of a busy persona's lines so nearby paths remain traceable.
        let port = |slot: usize, slots: usize| {
            if slots <= 1 {
                0.0_f32
            } else {
                (slot as f32 / (slots - 1) as f32 - 0.5_f32) * 22.0_f32
            }
        };
        let mut paths = Vec::new();
        for (i, row) in sources.iter().enumerate() {
            for (j, &to) in targets.iter().enumerate() {
                let Some(events) = h.time.routes.get(&(row.node, to)) else {
                    continue;
                };
                let visible = through(events, end);
                if let Some(&last) = visible.last() {
                    let broadcast_messages = if is_broadcast_identity(&h.nodes[to]) {
                        count_broadcast_messages(app, h, visible)
                    } else {
                        0
                    };
                    paths.push(Path {
                        from: row.node,
                        to,
                        count: visible.len(),
                        broadcast_messages,
                        last,
                        points: curve(
                            pos2(x1, from_y(i) + port(j, targets.len())),
                            pos2(x2, to_y(j) + port(i, sources.len())),
                        ),
                    });
                }
            }
        }
        let surface = ui.interact(center, ui.id().with("society-connections"), Sense::click());
        let hovered = surface.hover_pos().and_then(|pos| {
            paths
                .iter()
                .enumerate()
                .map(|(i, path)| (i, distance(&path.points, pos)))
                .filter(|(_, d)| *d <= 7.0_f32)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        // Paint subtle room-broadcast wave rings and peer fan arcs behind direct routes.
        for (i, row) in sources.iter().enumerate() {
            if row.broadcast_messages == 0 {
                continue;
            }
            let origin = pos2(x1 + 1.0_f32, from_y(i));
            let broadcast_hovered = hovered.is_some_and(|idx| {
                paths[idx].from == row.node && is_broadcast_identity(&h.nodes[paths[idx].to])
            });
            let broadcast_selected = self
                .scope
                .to
                .is_some_and(|to| is_broadcast_identity(&h.nodes[to]))
                && self.scope.from.is_none_or(|from| from == row.node);
            let sender_only = self.scope.from == Some(row.node) && self.scope.to.is_none();
            let lit = broadcast_hovered
                || (hovered.is_none() && (broadcast_selected || sender_only));
            let faded = !lit && (hovered.is_some() || self.scope != Scope::default());
            let tint = h.nodes[row.node]
                .color(ui)
                .lerp_to_gamma(broadcast_hue, 0.45_f32);
            let fan_alpha = if lit {
                0.52_f32
            } else if faded {
                0.08_f32
            } else {
                0.22_f32
            };
            let fan_color = p.field.lerp_to_gamma(tint, fan_alpha);
            let fan_width = if lit { 1.4_f32 } else { 0.9_f32 };
            for (j, &to) in targets.iter().enumerate() {
                if to == row.node || is_broadcast_identity(&h.nodes[to]) {
                    continue;
                }
                let Identity::Persona(peer_id) = &h.nodes[to] else {
                    continue;
                };
                if !is_broadcast_peer(app, &row.broadcast_works, peer_id) {
                    continue;
                }
                let fan_points = curve(
                    pos2(x1, from_y(i)),
                    pos2(x2, to_y(j) + port(i, sources.len())),
                );
                stage_draw.extend(egui::Shape::dashed_line(
                    &fan_points,
                    Stroke::new(fan_width, fan_color),
                    3.0_f32,
                    5.0_f32,
                ));
                if lit {
                    if let Some(&end_pt) = fan_points.last() {
                        stage_draw.circle_filled(
                            end_pt + vec2(-3.0_f32, 0.0_f32),
                            2.4_f32,
                            fan_color,
                        );
                    }
                }
            }
            if center.width() >= 28.0_f32 {
                let scale = if lit {
                    1.0_f32
                } else if faded {
                    0.26_f32
                } else {
                    0.70_f32
                };
                for (radius, weight, alpha) in [
                    (8.0_f32, 1.3_f32, 0.72_f32),
                    (12.5_f32, 1.1_f32, 0.46_f32),
                    (17.0_f32, 0.9_f32, 0.24_f32),
                ] {
                    let ring_color = p.field.lerp_to_gamma(tint, alpha * scale);
                    stage_draw.add(egui::Shape::line(
                        broadcast_arc(origin, radius),
                        Stroke::new(weight, ring_color),
                    ));
                }
            }
        }
        let matches = |path: &Path| self.shows_route(h, path.from, path.to);
        let mut lit_pills = Vec::new();
        for highlight in [false, true] {
            // Pass 1: outer aura ribbons behind every satin core of this tier.
            for (i, path) in paths.iter().enumerate() {
                let lit = hovered.map_or_else(
                    || self.scope != Scope::default() && matches(path),
                    |n| n == i,
                );
                if lit != highlight {
                    continue;
                }
                let faded = !lit && (hovered.is_some() || self.scope != Scope::default());
                let base_ink = if path.broadcast_messages > 0 {
                    h.nodes[path.from]
                        .color(ui)
                        .lerp_to_gamma(broadcast_hue, 0.35_f32)
                } else {
                    h.nodes[path.from].color(ui)
                };
                let ink = p.field.lerp_to_gamma(
                    base_ink,
                    if faded {
                        0.19_f32
                    } else if lit {
                        1.0_f32
                    } else {
                        0.74_f32
                    },
                );
                let weight = (1.0_f32 + (path.count as f32).log2() * 0.64_f32).min(5.0_f32)
                    + if lit { 1.2_f32 } else { 0.0_f32 };
                let aura_color = if dark {
                    base_ink.gamma_multiply(if lit {
                        0.24_f32
                    } else if faded {
                        0.03_f32
                    } else {
                        0.11_f32
                    })
                } else {
                    p.field.lerp_to_gamma(
                        ink,
                        if lit {
                            0.26_f32
                        } else if faded {
                            0.04_f32
                        } else {
                            0.12_f32
                        },
                    )
                };
                let aura_stroke = Stroke::new(weight + 5.0_f32, aura_color);
                if is_broadcast_identity(&h.nodes[path.to]) {
                    stage_draw.extend(egui::Shape::dashed_line(
                        &path.points,
                        aura_stroke,
                        6.0_f32,
                        4.0_f32,
                    ));
                } else {
                    stage_draw.add(egui::Shape::line(path.points.clone(), aura_stroke));
                }
            }
            // Pass 2: satin core ribbons, specular filaments, mid-span chevrons and terminal arrowheads.
            for (i, path) in paths.iter().enumerate() {
                let lit = hovered.map_or_else(
                    || self.scope != Scope::default() && matches(path),
                    |n| n == i,
                );
                if lit != highlight {
                    continue;
                }
                let faded = !lit && (hovered.is_some() || self.scope != Scope::default());
                let is_bcast_path = is_broadcast_identity(&h.nodes[path.to]);
                let base_ink = if path.broadcast_messages > 0 {
                    h.nodes[path.from]
                        .color(ui)
                        .lerp_to_gamma(broadcast_hue, 0.35_f32)
                } else {
                    h.nodes[path.from].color(ui)
                };
                let ink = p.field.lerp_to_gamma(
                    base_ink,
                    if faded {
                        0.19_f32
                    } else if lit {
                        1.0_f32
                    } else {
                        0.74_f32
                    },
                );
                let weight = (1.0_f32 + (path.count as f32).log2() * 0.64_f32).min(5.0_f32)
                    + if lit { 1.2_f32 } else { 0.0_f32 };
                let core_stroke = Stroke::new(weight, ink);
                if is_bcast_path {
                    stage_draw.extend(egui::Shape::dashed_line(
                        &path.points,
                        core_stroke,
                        6.0_f32,
                        4.0_f32,
                    ));
                } else {
                    stage_draw.add(egui::Shape::line(path.points.clone(), core_stroke));
                    if !faded && (lit || path.count >= 5) {
                        let specular = ink.lerp_to_gamma(
                            if dark { p.text } else { Color32::WHITE },
                            0.42_f32,
                        );
                        stage_draw.add(egui::Shape::line(
                            path.points.clone(),
                            Stroke::new(1.0_f32, specular),
                        ));
                    }
                }
                if !faded && center.width() >= 64.0_f32 && path.points.len() > 25 {
                    let chevron_ink = if lit && dark {
                        ink.lerp_to_gamma(p.text, 0.25_f32)
                    } else {
                        ink
                    };
                    let back = if lit { 5.0_f32 } else { 4.2_f32 };
                    let wing = if lit { 3.4_f32 } else { 2.8_f32 };
                    for k in [13_usize, 24_usize] {
                        let pt = path.points[k];
                        let tangent = path.points[k + 1] - path.points[k - 1];
                        let len = tangent.length();
                        if len <= 0.001_f32 {
                            continue;
                        }
                        let dir = tangent / len;
                        let perp = vec2(-dir.y, dir.x);
                        if lit {
                            let bead = pt - dir * 1.8_f32;
                            stage_draw.circle_filled(
                                bead,
                                4.0_f32,
                                base_ink.gamma_multiply(if dark { 0.30_f32 } else { 0.20_f32 }),
                            );
                            stage_draw.circle_filled(bead, 2.0_f32, ink);
                            stage_draw.circle_filled(
                                bead,
                                0.95_f32,
                                if dark { p.text } else { Color32::WHITE },
                            );
                        }
                        let apex = pt + dir * (back * 0.42_f32);
                        stage_draw.add(egui::Shape::line(
                            vec![
                                apex - dir * back + perp * wing,
                                apex,
                                apex - dir * back - perp * wing,
                            ],
                            Stroke::new(1.3_f32, chevron_ink),
                        ));
                    }
                }
                let tip = path.points[path.points.len() - 1] + vec2(-3.0_f32, 0.0_f32);
                stage_draw.add(egui::Shape::convex_polygon(
                    vec![
                        tip,
                        tip + vec2(-6.0_f32, -3.0_f32),
                        tip + vec2(-6.0_f32, 3.0_f32),
                    ],
                    ink,
                    Stroke::NONE,
                ));
                if lit {
                    if let Some(&mid) = path.points.get(path.points.len() / 2) {
                        lit_pills.push((mid, path.count, ink));
                    }
                }
            }
        }
        for (mid, count, ink) in lit_pills {
            let galley = egui::WidgetText::from(
                RichText::new(count.to_string())
                    .monospace()
                    .size(11.0_f32)
                    .strong(),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Small,
            );
            let size = vec2(
                (galley.size().x + 12.0_f32).max(20.0_f32),
                galley.size().y + 4.0_f32,
            );
            let center_pos =
                if center.width() > size.x + 4.0_f32 && center.height() > size.y + 4.0_f32 {
                    pos2(
                        mid.x.clamp(
                            center.left() + size.x * 0.5_f32 + 2.0_f32,
                            center.right() - size.x * 0.5_f32 - 2.0_f32,
                        ),
                        mid.y.clamp(
                            center.top() + size.y * 0.5_f32 + 2.0_f32,
                            center.bottom() - size.y * 0.5_f32 - 2.0_f32,
                        ),
                    )
                } else {
                    mid
                };
            let pill = Rect::from_center_size(center_pos, size);
            draw.rect_filled(
                pill.expand(2.0_f32),
                ((size.y + 4.0_f32) * 0.5_f32).round() as u8,
                ink.gamma_multiply(if dark { 0.16_f32 } else { 0.10_f32 }),
            );
            draw.rect(
                pill,
                (size.y * 0.5_f32).round() as u8,
                p.panel,
                Stroke::new(1.0_f32, ink),
                egui::StrokeKind::Inside,
            );
            draw.galley(pill.center() - galley.size() * 0.5_f32, galley, ink);
        }
        if let Some(i) = hovered {
            let path = &paths[i];
            let event = &app.events[h.time.entries[path.last].event];
            if surface.clicked() {
                picked = true;
                self.select(Scope {
                    from: Some(path.from),
                    to: Some(path.to),
                });
            }
            surface
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    if is_broadcast_identity(&h.nodes[path.to]) && path.broadcast_messages > 0 {
                        ui.strong(format!(
                            "{} → Room broadcast (all peers)",
                            h.name(path.from)
                        ));
                        let other = path.count.saturating_sub(path.broadcast_messages);
                        if other > 0 {
                            ui.label(format!(
                                "{} · {}",
                                counted(
                                    path.broadcast_messages as u64,
                                    "room broadcast",
                                    "room broadcasts"
                                ),
                                counted(other as u64, "shared post", "shared posts")
                            ));
                        } else {
                            ui.label(counted(
                                path.broadcast_messages as u64,
                                "room broadcast",
                                "room broadcasts",
                            ));
                        }
                    } else {
                        ui.strong(format!("{} → {}", h.name(path.from), h.name(path.to)));
                        ui.label(counted(path.count as u64, "contribution", "contributions"));
                    }
                    ui.small(format!(
                        "Latest #{} · {}",
                        event["event"],
                        short_text(event_detail(event), 120)
                    ));
                });
        }
        if paths.is_empty() {
            let message = if targets.is_empty() {
                "No exchanges yet"
            } else {
                "No connections on this page"
            };
            draw.text(
                center.center(),
                egui::Align2::CENTER_CENTER,
                message,
                FontId::proportional(12.0_f32),
                p.muted,
            );
        }
        for (i, row) in sources.iter().enumerate() {
            let node = &h.nodes[row.node];
            let node_ink = node.color(ui);
            let mid = from_y(i);
            let half = (row_height - 2.0_f32) * 0.5_f32;
            let r = Rect::from_min_max(
                pos2(body.left(), mid - half),
                pos2(x1 - 5.0_f32, mid + half),
            );
            let selected = self.selected_endpoint(h, row.node, true);
            let response = endpoint(
                ui,
                r,
                ("from", row.node),
                selected,
                &format!("From {} · {}", h.name(row.node), row.state),
            );
            if response.clicked() {
                self.toggle_from(row.node);
            }
            response.on_hover_ui(|ui| {
                if let Some(epoch) = row.epoch {
                    ui.strong(format!(
                        "{} · {} · Epoch {epoch}",
                        h.name(row.node),
                        node.role()
                    ));
                } else {
                    ui.strong(format!("{} · {}", h.name(row.node), node.role()));
                }
                if row.broadcast_messages > 0 {
                    ui.label(
                        RichText::new(format!(
                            "Room broadcasts to all peers · {}",
                            counted(row.broadcast_messages as u64, "message", "messages")
                        ))
                        .small()
                        .color(broadcast_hue),
                    );
                }
                if !row.detail.is_empty() {
                    ui.label(&row.detail);
                } else {
                    ui.label(&row.state);
                }
            });
            mark(
                ui,
                Rect::from_center_size(pos2(r.left() + 22.0_f32, mid), vec2(38.0_f32, 42.0_f32)),
                h,
                row.node,
            );
            let x = r.left() + 49.0_f32;
            let text_right = r.right() - 8.0_f32;
            let room = (text_right - x).max(1.0_f32);
            let epoch_tag = row.epoch.map(|e| epoch_galley(ui, e));
            let tag_width = epoch_tag.as_ref().map_or(0.0_f32, |g| g.size().x + 8.0_f32);
            let broadcast_tag = (row.broadcast_messages > 0).then(|| {
                let label = if row.broadcast_messages == 1 {
                    "All peers".to_owned()
                } else {
                    format!("All peers · {}", row.broadcast_messages)
                };
                tag_galley(ui, &label)
            });
            let tag_reserve = if epoch_tag.is_some() {
                tag_width + 6.0_f32
            } else {
                0.0_f32
            };
            let name_size = if lean { 17.5_f32 } else { 19.5_f32 };
            if lean {
                let name_budget = (room - tag_reserve).max(20.0_f32).min(room);
                let name_width = text_line(
                    ui,
                    pos2(x, mid - 25.0_f32),
                    name_budget,
                    design::display(h.name(row.node), name_size),
                    p.text,
                );
                let mut after_name = x + name_width;
                if let Some(galley) = epoch_tag {
                    let tag_x = after_name + 6.0_f32;
                    if tag_x + tag_width <= text_right {
                        let tag_rect =
                            paint_tag(&draw, pos2(tag_x, mid - 14.0_f32), galley, node_ink, p);
                        after_name = tag_rect.right();
                    }
                }
                if let Some(galley) = broadcast_tag {
                    let bcast_width = galley.size().x + 8.0_f32;
                    let tag_x = after_name + 6.0_f32;
                    if tag_x + bcast_width <= text_right {
                        paint_tag(&draw, pos2(tag_x, mid - 14.0_f32), galley, broadcast_hue, p);
                    }
                }
                let mut state_x = x;
                if row.live_worker {
                    draw.circle_filled(
                        pos2(state_x + 4.0_f32, mid + 3.5_f32),
                        3.5_f32,
                        p.ink(TEAL),
                    );
                    state_x += 11.0_f32;
                }
                text_line(
                    ui,
                    pos2(state_x, mid - 4.0_f32),
                    (text_right - state_x).max(1.0_f32),
                    RichText::new(&row.state).size(12.0_f32),
                    if row.live_worker {
                        p.ink(TEAL)
                    } else {
                        node_ink
                    },
                );
                let detail = if self.activity.is_some() {
                    &row.note
                } else {
                    &row.work
                };
                if !detail.is_empty() {
                    text_line(
                        ui,
                        pos2(x, mid + 10.5_f32),
                        room,
                        RichText::new(short_text(detail, 100)).size(11.0_f32),
                        p.muted,
                    );
                }
                paint_terminal_orb(
                    &draw,
                    pos2(x1, mid),
                    node_ink,
                    p,
                    dark,
                    row.live_worker,
                    selected,
                );
                continue;
            }
            let name_budget = if row.note.is_empty() {
                (room - tag_reserve).max(20.0_f32).min(room)
            } else {
                (room * 0.56_f32 - tag_reserve).max(20.0_f32).min(room)
            };
            let name_width = text_line(
                ui,
                pos2(x, mid - 29.0_f32),
                name_budget,
                design::display(h.name(row.node), name_size),
                p.text,
            );
            let mut after_name = x + name_width;
            if let Some(galley) = epoch_tag {
                let tag_x = after_name + 6.0_f32;
                if tag_x + tag_width <= text_right {
                    let tag_rect =
                        paint_tag(&draw, pos2(tag_x, mid - 17.0_f32), galley, node_ink, p);
                    after_name = tag_rect.right();
                }
            }
            if let Some(galley) = broadcast_tag {
                let bcast_width = galley.size().x + 8.0_f32;
                let tag_x = after_name + 6.0_f32;
                let min_trailing = if row.note.is_empty() {
                    0.0_f32
                } else {
                    36.0_f32
                };
                if tag_x + bcast_width + min_trailing <= text_right {
                    let tag_rect =
                        paint_tag(&draw, pos2(tag_x, mid - 17.0_f32), galley, broadcast_hue, p);
                    after_name = tag_rect.right();
                }
            }
            let mut state = if row.note.is_empty() {
                pos2(x, mid - 4.5_f32)
            } else {
                pos2(after_name + 9.0_f32, mid - 23.5_f32)
            };
            if row.live_worker && text_right - state.x >= 12.0_f32 {
                draw.circle_filled(
                    pos2(state.x + 4.0_f32, state.y + 7.5_f32),
                    3.5_f32,
                    p.ink(TEAL),
                );
                state.x += 11.0_f32;
            }
            if text_right > state.x + 4.0_f32 {
                text_line(
                    ui,
                    state,
                    (text_right - state.x).max(1.0_f32),
                    RichText::new(&row.state).size(12.0_f32),
                    if row.live_worker {
                        p.ink(TEAL)
                    } else {
                        node_ink
                    },
                );
            }
            text_line(
                ui,
                pos2(x, mid - 4.5_f32),
                room,
                RichText::new(&row.note).size(13.0_f32),
                p.text,
            );
            text_line(
                ui,
                pos2(x, mid + 12.5_f32),
                room,
                RichText::new(short_text(&row.work, 140)).size(12.0_f32),
                p.muted,
            );
            paint_terminal_orb(
                &draw,
                pos2(x1, mid),
                node_ink,
                p,
                dark,
                row.live_worker,
                selected,
            );
        }
        for (i, &node) in targets.iter().enumerate() {
            let identity = &h.nodes[node];
            let mid = to_y(i);
            let r = Rect::from_min_max(
                pos2(x2 + 4.0_f32, mid - 21.0_f32),
                pos2(body.right(), mid + 21.0_f32),
            );
            let visible_received = h
                .time
                .received
                .get(&node)
                .map_or(&[][..], |v| through(v, end));
            let count = visible_received.len();
            let is_bcast = is_broadcast_identity(identity);
            let bcast_msgs = if is_bcast {
                count_broadcast_messages(app, h, visible_received)
            } else {
                0
            };
            let display_name = if is_bcast && bcast_msgs > 0 {
                "All peers"
            } else {
                h.name(node)
            };
            let selected = self.selected_endpoint(h, node, false);
            let response = endpoint(
                ui,
                r,
                ("to", node),
                selected,
                &format!(
                    "To {display_name} · {}",
                    counted(count as u64, "contribution", "contributions")
                ),
            );
            if response.clicked() {
                self.toggle_to(node);
            }
            let hover_detail = if is_bcast && bcast_msgs > 0 {
                let other = count.saturating_sub(bcast_msgs);
                if other > 0 {
                    format!(
                        "Room broadcast (all peers)\n{} · {} by this point",
                        counted(bcast_msgs as u64, "room broadcast", "room broadcasts"),
                        counted(other as u64, "shared post", "shared posts")
                    )
                } else {
                    format!(
                        "Room broadcast (all peers)\n{} received by this point",
                        counted(bcast_msgs as u64, "room broadcast", "room broadcasts")
                    )
                }
            } else {
                format!(
                    "{display_name} · {}\n{} received by this point",
                    identity.role(),
                    counted(count as u64, "contribution", "contributions")
                )
            };
            response.on_hover_text(hover_detail);
            let recipient_ink = if is_bcast && bcast_msgs > 0 {
                broadcast_hue
            } else {
                identity.color(ui)
            };
            let x = r.left() + 10.0_f32;
            let text_right = (r.right() - 4.0_f32).max(x + 1.0_f32);
            let orb_center = pos2(x + 3.5_f32, mid - 7.0_f32);
            draw.circle_filled(
                orb_center,
                5.0_f32,
                recipient_ink.gamma_multiply(if dark { 0.20_f32 } else { 0.15_f32 }),
            );
            draw.circle_filled(orb_center, 3.5_f32, recipient_ink);
            draw.circle_filled(
                orb_center,
                1.15_f32,
                if dark { p.text } else { Color32::WHITE },
            );
            let name_x = x + 13.0_f32;
            let name_color = if is_bcast && bcast_msgs > 0 {
                broadcast_hue
            } else if matches!(identity, Identity::Persona(_)) {
                identity.color(ui).lerp_to_gamma(p.text, 0.35_f32)
            } else {
                p.text
            };
            text_line(
                ui,
                pos2(name_x, mid - 16.0_f32),
                (text_right - name_x).max(1.0_f32),
                RichText::new(display_name).strong().size(15.0_f32),
                name_color,
            );
            let pair = h.is_pair(self.scope);
            let peer = if pair && self.scope.from == Some(node) {
                self.scope.to
            } else if !pair || self.scope.to == Some(node) {
                self.scope.from
            } else {
                None
            };
            let summary = match peer {
                Some(from) => {
                    let route_visible = h
                        .time
                        .routes
                        .get(&(from, node))
                        .map_or(&[][..], |v| through(v, end));
                    let sent = route_visible.len();
                    if is_bcast {
                        let sent_msgs = count_broadcast_messages(app, h, route_visible);
                        if sent_msgs > 0 && sent_msgs < sent {
                            format!(
                                "{} · {sent} from {}",
                                counted(sent_msgs as u64, "broadcast", "broadcasts"),
                                h.name(from)
                            )
                        } else if sent_msgs > 0 {
                            format!(
                                "{} from {}",
                                counted(sent_msgs as u64, "broadcast", "broadcasts"),
                                h.name(from)
                            )
                        } else {
                            format!("{sent} from {} · {count} total", h.name(from))
                        }
                    } else if pair {
                        format!("{sent} from {}", h.name(from))
                    } else {
                        format!("{sent} from {} · {count} total", h.name(from))
                    }
                }
                None => {
                    if is_bcast && bcast_msgs > 0 {
                        let other = count.saturating_sub(bcast_msgs);
                        if other > 0 {
                            format!(
                                "{} · {other} shared",
                                counted(bcast_msgs as u64, "broadcast", "broadcasts")
                            )
                        } else {
                            format!("Room broadcast · {bcast_msgs}")
                        }
                    } else {
                        match identity {
                            Identity::Shared => {
                                counted(count as u64, "shared post", "shared posts")
                            }
                            Identity::Operator(_) => format!("Human · {count} addressed"),
                            _ => format!("{count} addressed"),
                        }
                    }
                }
            };
            text_line(
                ui,
                pos2(x, mid + 3.0_f32),
                (text_right - x).max(1.0_f32),
                RichText::new(summary).size(12.0_f32),
                p.muted,
            );
            paint_terminal_orb(&draw, pos2(x2, mid), recipient_ink, p, dark, false, selected);
        }
        picked
    }
}

struct Path {
    from: usize,
    to: usize,
    count: usize,
    broadcast_messages: usize,
    last: usize,
    points: Vec<Pos2>,
}

fn broadcast_arc(origin: Pos2, radius: f32) -> Vec<Pos2> {
    let steps = 10_usize;
    let half_angle = 0.65_f32;
    (0..=steps)
        .map(|k| {
            let t = k as f32 / steps as f32;
            let angle = -half_angle + t * 2.0_f32 * half_angle;
            pos2(
                origin.x + radius * angle.cos(),
                origin.y + radius * angle.sin(),
            )
        })
        .collect()
}

fn broadcast_badge(ui: &mut Ui, count: usize) {
    let tint = theme::palette(ui).ink(PURPLE);
    let text = if count == 1 {
        "All peers".to_owned()
    } else {
        format!("All peers · {count}")
    };
    let galley = egui::WidgetText::from(RichText::new(text).size(11.5_f32).color(tint))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
    let pad = vec2(6.0_f32, 1.5_f32);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0_f32, Sense::hover());
    ui.painter().rect(
        rect,
        6,
        tint.gamma_multiply(0.12_f32),
        Stroke::new(0.75_f32, tint.gamma_multiply(0.32_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        tint,
    );
    resp.on_hover_text(format!(
        "Sent {} to all peers in the room",
        counted(count as u64, "room broadcast", "room broadcasts")
    ));
}

fn curve(start: Pos2, end: Pos2) -> Vec<Pos2> {
    let middle = (start.x + end.x) * 0.5_f32;
    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
        [start, pos2(middle, start.y), pos2(middle, end.y), end],
        false,
        Color32::TRANSPARENT,
        Stroke::NONE,
    );
    (0..=36).map(|n| curve.sample(n as f32 / 36.0_f32)).collect()
}

fn distance(points: &[Pos2], pos: Pos2) -> f32 {
    points
        .windows(2)
        .map(|line| {
            let delta = line[1] - line[0];
            let t = ((pos - line[0]).dot(delta) / delta.length_sq().max(0.0001_f32))
                .clamp(0.0_f32, 1.0_f32);
            pos.distance(line[0] + delta * t)
        })
        .fold(f32::INFINITY, f32::min)
}

fn page(ui: &mut Ui, name: &str, page: &mut usize, total: usize, size: usize) {
    if total <= size {
        return;
    }
    let start = *page * size;
    ui.push_id(name, |ui| {
        ui.horizontal(|ui| {
            ui.small(format!(
                "{name} {}–{} of {total}",
                start + 1,
                (start + size).min(total)
            ));
            if ui
                .add_enabled(*page > 0, egui::Button::new("‹").small())
                .on_hover_text(format!("Previous {name}"))
                .clicked()
            {
                *page -= 1;
            }
            if ui
                .add_enabled(start + size < total, egui::Button::new("›").small())
                .on_hover_text(format!("Next {name}"))
                .clicked()
            {
                *page += 1;
            }
        })
    });
}

fn endpoint(
    ui: &mut Ui,
    rect: Rect,
    id: (&str, usize),
    selected: bool,
    label: &str,
) -> egui::Response {
    let r = ui.interact(rect, ui.id().with(id), Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    let p = theme::palette(ui);
    if selected || r.has_focus() || r.hovered() {
        ui.painter()
            .rect_filled(rect, 4, if selected { p.selection } else { p.hover });
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_terminal_orb(
    painter: &egui::Painter,
    center: Pos2,
    ink: Color32,
    p: theme::Palette,
    dark: bool,
    live_worker: bool,
    selected: bool,
) {
    let bracket_ink = if selected {
        ink.gamma_multiply(0.75_f32)
    } else {
        ink.gamma_multiply(if dark { 0.42_f32 } else { 0.48_f32 })
    };
    painter.vline(
        center.x,
        center.y - 9.0_f32..=center.y + 9.0_f32,
        Stroke::new(1.25_f32, bracket_ink),
    );
    if live_worker {
        painter.circle_stroke(
            center,
            8.8_f32,
            Stroke::new(
                1.1_f32,
                p.ink(TEAL)
                    .gamma_multiply(if dark { 0.68_f32 } else { 0.74_f32 }),
            ),
        );
    }
    painter.circle_filled(
        center,
        6.0_f32,
        ink.gamma_multiply(if dark {
            if selected { 0.34_f32 } else { 0.22_f32 }
        } else if selected {
            0.28_f32
        } else {
            0.18_f32
        }),
    );
    if selected {
        painter.circle_stroke(
            center,
            6.0_f32,
            Stroke::new(0.9_f32, ink.gamma_multiply(0.65_f32)),
        );
    }
    painter.circle_filled(center, 3.4_f32, ink);
    painter.circle_filled(
        center,
        1.3_f32,
        if dark { p.text } else { Color32::WHITE },
    );
}

pub(super) fn text_line(ui: &Ui, pos: Pos2, width: f32, text: RichText, ink: Color32) -> f32 {
    let max_width = width.max(1.0_f32);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_width,
        egui::TextStyle::Body,
    );
    let rendered = galley.size().x.min(max_width);
    let clip = ui.painter().clip_rect();
    let bounded = clip.intersect(Rect::from_min_max(
        pos2(pos.x - 2.0_f32, clip.top()),
        pos2(pos.x + max_width, clip.bottom()),
    ));
    ui.painter().with_clip_rect(bounded).galley(pos, galley, ink);
    rendered
}

fn epoch_galley(ui: &Ui, epoch: u64) -> Arc<egui::Galley> {
    tag_galley(ui, &format!("E{epoch}"))
}

fn tag_galley(ui: &Ui, text: &str) -> Arc<egui::Galley> {
    egui::WidgetText::from(RichText::new(text).monospace().size(10.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    )
}

fn paint_tag(
    painter: &egui::Painter,
    left_center: Pos2,
    galley: Arc<egui::Galley>,
    color: Color32,
    p: theme::Palette,
) -> Rect {
    let size = vec2(galley.size().x + 8.0_f32, galley.size().y + 2.0_f32);
    let rect = Rect::from_min_size(
        pos2(left_center.x, left_center.y - size.y * 0.5_f32),
        size,
    );
    painter.rect(
        rect,
        4,
        p.panel.lerp_to_gamma(color, 0.10_f32),
        Stroke::new(0.75_f32, color.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.center() - galley.size() * 0.5_f32, galley, color);
    rect
}

pub(super) fn mark(ui: &Ui, rect: Rect, history: &History<'_>, index: usize) {
    let node = &history.nodes[index];
    if let Identity::Persona(id) = node {
        design::persona_mark(ui, rect, history.name(index), persona_color(id));
    } else {
        let p = theme::palette(ui);
        ui.painter().rect_filled(rect, 5, p.field);
        theme::paint_icon(
            ui.painter(),
            rect.shrink(6.0_f32),
            Icon::People,
            node.color(ui),
        );
    }
}
