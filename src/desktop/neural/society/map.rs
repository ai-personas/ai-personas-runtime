use super::*;
use egui::{pos2, vec2, Pos2, Rect, Sense};
use std::f32::consts::{FRAC_PI_2, TAU};

const MAX_RING_NODES: usize = 10;
const CORAL_PAUSED: Color32 = Color32::from_rgb(237, 133, 130);

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeStatus {
    Live,
    Paused,
    Waiting,
    Idle,
    Anchor,
}

struct OrbitalNode {
    node: usize,
    state: String,
    short_state: String,
    status: NodeStatus,
    work: String,
    note: String,
    detail: String,
    epoch: Option<u64>,
    sent: usize,
    received: usize,
    broadcast_messages: usize,
}

struct Chord {
    from_idx: usize,
    to_idx: usize,
    from_node: usize,
    to_node: usize,
    count: usize,
    broadcast_messages: usize,
    last_entry: usize,
    is_broadcast: bool,
    sender_live: bool,
    points: Vec<Pos2>,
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

fn count_broadcast_messages(app: &App, history: &History, indices: &[usize]) -> usize {
    indices
        .iter()
        .filter(|&&idx| is_room_broadcast_message(&app.events[history.time.entries[idx].event]))
        .count()
}

impl OrbitalNode {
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
        let sent_list = history
            .time
            .sent
            .get(&node)
            .map_or(&[][..], |v| through(v, end));
        let recv_list = history
            .time
            .received
            .get(&node)
            .map_or(&[][..], |v| through(v, end));
        let sent = sent_list.len();
        let received = recv_list.len();
        let broadcast_messages = count_broadcast_messages(app, history, sent_list);

        let last = history
            .time
            .last_by(node, end)
            .map(|entry| &app.events[entry.event]);

        let mut row = Self {
            node,
            state: String::new(),
            short_state: String::new(),
            status: match identity {
                Identity::Persona(_) => NodeStatus::Idle,
                _ => NodeStatus::Anchor,
            },
            work: String::new(),
            note: String::new(),
            detail: String::new(),
            epoch,
            sent,
            received,
            broadcast_messages,
        };

        if live {
            if let Identity::Persona(id) = identity {
                let paused_scope = format!("persona:{id}");
                let is_paused = app
                    .records("controls")
                    .iter()
                    .find(|c| s(c, "scope") == paused_scope && c["state"] != "running");
                let lines = current_work(app, id, activity);
                let has_live_worker = lines
                    .first()
                    .is_some_and(|first| app.runner_observation.has_worker(&first.work, id))
                    || app.snapshot.active.iter().any(|c| {
                        c["actor"] == id.as_str() && activity.is_none_or(|w| c["work"] == w)
                    })
                    || app.snapshot.active_effects.iter().any(|e| {
                        e["actor"] == id.as_str()
                            && e["state"] == "dispatched"
                            && activity.is_none_or(|w| e["work"] == w)
                    });

                if has_live_worker {
                    row.status = NodeStatus::Live;
                    row.short_state = "Active".into();
                } else if let Some(ctrl) = is_paused {
                    row.status = NodeStatus::Paused;
                    row.short_state = "Paused".into();
                    let reason = s(ctrl, "reason");
                    if !reason.is_empty() {
                        row.detail = format!("Paused — {reason}");
                    }
                }

                if let Some(first) = lines.first() {
                    row.state = first.state.clone();
                    row.note = short_text(&first.note, 140);
                    row.work = work_title(app, &first.work).into();
                    if row.status == NodeStatus::Idle {
                        if first.state.starts_with("Chose to wait") {
                            row.status = NodeStatus::Waiting;
                            row.short_state = "Waiting".into();
                        } else if first.state.starts_with("Ready to continue")
                            || first.state.starts_with("Resume requested")
                        {
                            row.status = NodeStatus::Waiting;
                            row.short_state = "Ready".into();
                        } else if first.state.starts_with("Stopped") {
                            row.short_state = "Stopped".into();
                        } else if !first.state.is_empty() {
                            row.short_state = short_text(&first.state, 16);
                        }
                    }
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
                    let work_summary = lines
                        .iter()
                        .take(3)
                        .map(|line| {
                            let note = if line.note.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", short_text(&line.note, 140))
                            };
                            format!(
                                "{} · {}{note}",
                                line.state,
                                short_text(work_title(app, &line.work), 90)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !work_summary.is_empty() {
                        if !row.detail.is_empty() {
                            row.detail.push('\n');
                        }
                        row.detail.push_str(&work_summary);
                    }
                }
            }
        }

        if let Some(event) = last {
            let action = app.event_heading(event);
            if row.state.is_empty() {
                row.state = format!("Last · {action}");
                row.work = work_title(app, s(event, "work")).into();
                row.note = document::excerpt(&short_text(event_detail(event), 280), 120);
            }
            if !row.detail.is_empty() {
                row.detail.push('\n');
            }
            row.detail.push_str(&format!(
                "#{} · {action} · {}",
                event["event"],
                short_text(event_detail(event), 160)
            ));
        } else if row.state.is_empty() {
            row.state = match identity {
                Identity::Inbox => "Human desk".into(),
                Identity::Shared => "Room broadcast".into(),
                _ if live => "No recorded work yet".into(),
                _ => "No action by this point".into(),
            };
        }

        if row.short_state.is_empty() {
            row.short_state = match identity {
                Identity::Persona(_) => "Idle".into(),
                Identity::Operator(_) => "Human".into(),
                Identity::Inbox => "Inbox".into(),
                Identity::Shared => "Room".into(),
            };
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
        budget_h: Option<f32>,
    ) -> bool {
        let activity = self
            .activity
            .as_deref()
            .and_then(|id| app.home_index.activity(id));

        let mut personas = Vec::new();
        let mut anchors = Vec::new();
        for (node, identity) in history.nodes.iter().enumerate() {
            let sent = history
                .time
                .sent
                .get(&node)
                .map_or(0, |v| through(v, end).len());
            let received = history
                .time
                .received
                .get(&node)
                .map_or(0, |v| through(v, end).len());
            match identity {
                Identity::Persona(id) => {
                    if self.person_visible(history, node, id, activity, end)
                        || sent > 0
                        || received > 0
                    {
                        personas.push(node);
                    }
                }
                _ => {
                    if sent > 0 || received > 0 {
                        anchors.push((node, sent + received));
                    }
                }
            }
        }

        personas.sort_by(|a, b| history.name(*a).cmp(history.name(*b)));
        anchors.sort_by(|(a, va), (b, vb)| {
            let rank = |n: usize| match &history.nodes[n] {
                Identity::Operator(_) => 0,
                Identity::Inbox => 1,
                Identity::Shared => 2,
                Identity::Persona(_) => 3,
            };
            rank(*a)
                .cmp(&rank(*b))
                .then_with(|| vb.cmp(va))
                .then_with(|| history.name(*a).cmp(history.name(*b)))
        });

        let mut ring_ids: Vec<usize> = personas;
        let anchor_budget = MAX_RING_NODES.saturating_sub(ring_ids.len()).max(2);
        // Always include Shared & Inbox if active when space permits; prioritize top operators.
        for (node, _) in anchors.into_iter().take(anchor_budget) {
            if !ring_ids.contains(&node) {
                ring_ids.push(node);
            }
        }

        if ring_ids.is_empty() {
            ui.weak(if self.activity.is_some() && self.held.is_some() {
                "This activity has no contributions by this point."
            } else if self.activity.is_some() {
                "No participants or contributions are recorded in this activity."
            } else {
                "Add a persona or invite someone to an activity to start the harmonic map."
            });
            return false;
        }

        let nodes: Vec<OrbitalNode> = ring_ids
            .iter()
            .map(|&n| {
                OrbitalNode::read(
                    app,
                    history,
                    n,
                    end,
                    self.held.is_none(),
                    self.activity.as_deref(),
                )
            })
            .collect();

        let previous_scope = self.scope;
        let compact = ui.available_width() < 460.0_f32;
        let picked_route = if compact {
            self.list_map(ui, app, history, end, &nodes)
        } else {
            self.draw_orbital_map(ui, app, history, end, &nodes, budget_h)
        };

        let mut read = picked_route
            || (self.scope != previous_scope
                && self.scope != Scope::default()
                && (compact || (self.scope.from.is_some() && self.scope.to.is_some())));

        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0_f32;
            let p = theme::palette(ui);
            ui.label(
                RichText::new(if compact {
                    "Select a participant or route to filter the chronicle."
                } else {
                    "Solid chords = direct exchanges · Dashed = room broadcasts · Click node or chord (Shift+click pairs)"
                })
                .size(11.0_f32)
                .color(p.muted),
            );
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

    fn selected_node(&self, h: &History, node: usize) -> bool {
        if h.is_pair(self.scope) {
            match self.direction {
                Direction::Both => self.scope.from == Some(node) || self.scope.to == Some(node),
                Direction::Forward => self.scope.from == Some(node),
                Direction::Reverse => self.scope.to == Some(node),
            }
        } else {
            self.scope.from == Some(node) || self.scope.to == Some(node)
        }
    }

    fn toggle_orbital_node(&mut self, node: usize, has_sent: bool, shift: bool) {
        if shift {
            if let Some(first) = self.scope.from.or(self.scope.to) {
                if first != node {
                    self.select(Scope {
                        from: Some(first),
                        to: Some(node),
                    });
                    return;
                }
            }
        }
        if self.scope == (Scope { from: Some(node), to: None })
            || self.scope == (Scope { from: None, to: Some(node) })
        {
            self.select(Scope::default());
        } else if has_sent {
            self.select(Scope {
                from: Some(node),
                to: None,
            });
        } else {
            self.select(Scope {
                from: None,
                to: Some(node),
            });
        }
    }

    fn draw_orbital_map(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        nodes: &[OrbitalNode],
        budget_h: Option<f32>,
    ) -> bool {
        let mut picked = false;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let broadcast_hue = p.ink(PURPLE);
        let width = ui.available_width().max(420.0_f32);
        let stage_h = budget_h
            .map(|b| (b - 92.0_f32).clamp(380.0_f32, 640.0_f32))
            .unwrap_or(500.0_f32);

        let (stage, _) = ui.allocate_exact_size(vec2(width, stage_h), Sense::hover());
        let painter = ui.painter_at(stage);

        // Recessed Dark Basalt / Archival Vellum orbital stage floor
        let stage_floor = if dark {
            Color32::from_rgb(19, 21, 24)
        } else {
            Color32::from_rgb(241, 237, 228)
        };
        painter.rect_filled(stage, 9, stage_floor);
        painter.rect_stroke(
            stage,
            9,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );

        let center = stage.center();
        let n_nodes = nodes.len();
        let sigil_d = if n_nodes <= 7 {
            44.0_f32
        } else if n_nodes <= 9 {
            40.0_f32
        } else {
            36.0_f32
        };
        let node_r = sigil_d * 0.5_f32;
        let margin_x = if width >= 620.0_f32 {
            168.0_f32
        } else {
            140.0_f32
        };
        let margin_y = 66.0_f32;
        let rx_max = (stage.width() * 0.5_f32 - margin_x).max(84.0_f32);
        let ry_max = (stage.height() * 0.5_f32 - margin_y).max(86.0_f32);
        let rx = rx_max.min(ry_max * 1.06_f32);
        let ry = ry_max.min(rx * 1.24_f32);

        // Precision orbital calibration reticle (degree ticks, main orbit, inner horizon, corner fiducials)
        paint_orbital_reticle(&painter, stage, center, rx, ry, p, dark);

        // Compute angular positions around the harmonic ring starting at top (-PI/2) clockwise
        let mut node_angles = Vec::with_capacity(n_nodes);
        let mut node_centers = Vec::with_capacity(n_nodes);
        let mut node_hit_rects = Vec::with_capacity(n_nodes);
        for i in 0..n_nodes {
            let theta = if n_nodes == 1 {
                -FRAC_PI_2
            } else {
                -FRAC_PI_2 + TAU * (i as f32 / n_nodes as f32)
            };
            let pos = pos2(center.x + rx * theta.cos(), center.y + ry * theta.sin());
            node_angles.push(theta);
            node_centers.push(pos);
            node_hit_rects.push(Rect::from_center_size(
                pos,
                vec2(sigil_d + 14.0_f32, sigil_d + 14.0_f32),
            ));
        }

        // Compute label box rects outside the orbit so clicks on labels also select the node!
        let label_rects: Vec<Rect> = (0..n_nodes)
            .map(|i| {
                let pos = node_centers[i];
                let theta = node_angles[i];
                let cos_a = theta.cos();
                let sin_a = theta.sin();
                let box_h = 34.0_f32;
                if sin_a < -0.78_f32 {
                    let w = 188.0_f32.min(stage.width() - 24.0_f32);
                    Rect::from_center_size(pos2(pos.x, pos.y - node_r - 22.0_f32), vec2(w, box_h))
                } else if sin_a > 0.78_f32 {
                    let w = 188.0_f32.min(stage.width() - 24.0_f32);
                    Rect::from_center_size(pos2(pos.x, pos.y + node_r + 22.0_f32), vec2(w, box_h))
                } else if cos_a >= 0.0_f32 {
                    let left = pos.x + node_r + 8.0_f32;
                    let right = (stage.right() - 6.0_f32).max(left + 44.0_f32);
                    Rect::from_min_max(
                        pos2(left, pos.y - box_h * 0.5_f32),
                        pos2(right, pos.y + box_h * 0.5_f32),
                    )
                } else {
                    let right = pos.x - node_r - 8.0_f32;
                    let left = (stage.left() + 6.0_f32).min(right - 44.0_f32);
                    Rect::from_min_max(
                        pos2(left, pos.y - box_h * 0.5_f32),
                        pos2(right, pos.y + box_h * 0.5_f32),
                    )
                }
            })
            .collect();

        // Register background chord surface FIRST so foreground node medallions & labels take hit-test priority
        let chord_surface = ui.interact(
            stage.shrink(4.0_f32),
            ui.id().with("orbital-chord-surface"),
            Sense::click(),
        );

        // Register foreground node interactions on top of the chord basin
        let mut node_resps = Vec::with_capacity(n_nodes);
        for (i, n) in nodes.iter().enumerate() {
            let union_rect = node_hit_rects[i].union(label_rects[i]);
            let r = ui.interact(union_rect, ui.id().with(("orbital-node", n.node)), Sense::click());
            node_resps.push(r);
        }
        let hovered_node_idx: Option<usize> = node_resps.iter().position(|r| r.hovered());

        // Build all active directional harmonic chords between ring members
        let mut chords: Vec<Chord> = Vec::new();
        let mut max_vol: usize = 1;
        for (i, src) in nodes.iter().enumerate() {
            for (j, dst) in nodes.iter().enumerate() {
                if i == j {
                    continue;
                }
                let Some(events) = h.time.routes.get(&(src.node, dst.node)) else {
                    continue;
                };
                let visible = through(events, end);
                let Some(&last_entry) = visible.last() else {
                    continue;
                };
                let is_bcast = is_broadcast_identity(&h.nodes[dst.node]);
                let broadcast_messages = if is_bcast {
                    count_broadcast_messages(app, h, visible)
                } else {
                    0
                };
                let has_reverse = h
                    .time
                    .routes
                    .get(&(dst.node, src.node))
                    .is_some_and(|v| !through(v, end).is_empty());
                let p0_center = node_centers[i];
                let p3_center = node_centers[j];
                let points = orbital_chord_points(
                    p0_center,
                    p3_center,
                    center,
                    node_r + 5.0_f32,
                    has_reverse,
                );
                max_vol = max_vol.max(visible.len());
                chords.push(Chord {
                    from_idx: i,
                    to_idx: j,
                    from_node: src.node,
                    to_node: dst.node,
                    count: visible.len(),
                    broadcast_messages,
                    last_entry,
                    is_broadcast: is_bcast,
                    sender_live: src.status == NodeStatus::Live,
                    points,
                });
            }
        }

        let hovered_chord_idx: Option<usize> = if hovered_node_idx.is_some() {
            None
        } else {
            chord_surface.hover_pos().and_then(|pos| {
                chords
                    .iter()
                    .enumerate()
                    .map(|(idx, ch)| (idx, distance(&ch.points, pos)))
                    .filter(|(_, d)| *d <= 7.5_f32)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(idx, _)| idx)
            })
        };

        // Soft GPU radial focal glow behind hovered or selected node
        let focal_node_idx = hovered_node_idx.or_else(|| {
            nodes
                .iter()
                .position(|n| self.scope.from == Some(n.node) || self.scope.to == Some(n.node))
        });
        if let Some(fi) = focal_node_idx {
            let tint = h.nodes[nodes[fi].node].color(ui);
            paint_radial_glow(
                &painter,
                node_centers[fi],
                128.0_f32,
                tint.gamma_multiply(if dark { 0.16_f32 } else { 0.09_f32 }),
            );
        }

        // Top-right corner telemetry HUD stamp (clear of orbital basin so Bezier chords never cross text)
        let hub_title = if let Some(ci) = hovered_chord_idx {
            let ch = &chords[ci];
            format!("{} → {}", h.name(ch.from_node), h.name(ch.to_node))
        } else if let (Some(a), Some(b)) = (self.scope.from, self.scope.to) {
            if h.is_pair(self.scope) {
                format!("{} ↔ {}", h.name(a), h.name(b))
            } else {
                format!("{} → {}", h.name(a), h.name(b))
            }
        } else if let Some(fi) = focal_node_idx {
            h.name(nodes[fi].node).to_owned()
        } else {
            let p_count = nodes
                .iter()
                .filter(|n| matches!(h.nodes[n.node], Identity::Persona(_)))
                .count();
            counted(p_count as u64, "MIND", "MINDS").to_uppercase()
        };
        let hub_sub = if let Some(ci) = hovered_chord_idx {
            counted(chords[ci].count as u64, "exchange", "exchanges")
        } else if let (Some(a), Some(b)) = (self.scope.from, self.scope.to) {
            let cnt = if h.is_pair(self.scope) {
                h.time.between(a, b, end).len()
            } else {
                h.time
                    .routes
                    .get(&(a, b))
                    .map_or(0, |v| through(v, end).len())
            };
            counted(cnt as u64, "exchange", "exchanges")
        } else if let Some(fi) = focal_node_idx {
            format!("↑{} · ↓{}", nodes[fi].sent, nodes[fi].received)
        } else {
            format!("{end} records")
        };
        let hud_line = format!("{} · {hub_sub}", short_text(&hub_title, 26));
        let hud_focused =
            hovered_chord_idx.is_some() || hovered_node_idx.is_some() || self.scope != Scope::default();
        let hud_ink = if hud_focused { p.text } else { p.muted };
        let hud_galley = egui::WidgetText::from(
            RichText::new(hud_line).monospace().size(9.5_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            (stage.width() * 0.45_f32).max(120.0_f32),
            egui::TextStyle::Small,
        );
        let hud_pad = vec2(8.0_f32, 3.5_f32);
        let hud_sz = hud_galley.size() + hud_pad * 2.0_f32;
        let hud_rect = Rect::from_min_size(
            pos2(stage.right() - 18.0_f32 - hud_sz.x, stage.top() + 14.0_f32),
            hud_sz,
        );
        painter.rect(
            hud_rect,
            5,
            p.panel.gamma_multiply(if dark { 0.88_f32 } else { 0.92_f32 }),
            Stroke::new(
                0.85_f32,
                if hud_focused {
                    p.accent.gamma_multiply(0.55_f32)
                } else {
                    p.border.gamma_multiply(0.80_f32)
                },
            ),
            egui::StrokeKind::Inside,
        );
        painter.galley(hud_rect.min + hud_pad, hud_galley, hud_ink);

        let any_focus =
            hovered_node_idx.is_some() || hovered_chord_idx.is_some() || self.scope != Scope::default();
        let chord_is_lit = |idx: usize, ch: &Chord| -> bool {
            if let Some(hi) = hovered_node_idx {
                ch.from_idx == hi || ch.to_idx == hi
            } else if let Some(ci) = hovered_chord_idx {
                idx == ci
                    || (chords[ci].from_idx == ch.to_idx && chords[ci].to_idx == ch.from_idx)
            } else if self.scope != Scope::default() {
                self.shows_route(h, ch.from_node, ch.to_node)
            } else {
                false
            }
        };

        let mut has_live_pulse = false;
        let pulse_phase = ((ui.input(|i| i.time) * 0.40_f64) % 1.0_f64) as f32;
        let mut lit_pills: Vec<(Pos2, usize, Color32)> = Vec::new();

        // Paint chords in 2 crisp tiers: serene background filaments first, luminous focused chords on top!
        for pass_lit in [false, true] {
            for (idx, ch) in chords.iter().enumerate() {
                let lit = chord_is_lit(idx, ch);
                if lit != pass_lit {
                    continue;
                }
                let base_src = if ch.is_broadcast && ch.broadcast_messages > 0 {
                    h.nodes[ch.from_node]
                        .color(ui)
                        .lerp_to_gamma(broadcast_hue, 0.40_f32)
                } else {
                    h.nodes[ch.from_node].color(ui)
                };
                let base_dst = if ch.is_broadcast {
                    broadcast_hue
                } else {
                    h.nodes[ch.to_node].color(ui)
                };
                let rel = ((ch.count as f32) / (max_vol as f32)).sqrt().clamp(0.15_f32, 1.0_f32);
                let (width_px, alpha, aura_alpha) = if lit {
                    (
                        (1.6_f32 + rel * 2.2_f32).min(3.8_f32),
                        if ch.is_broadcast { 0.88_f32 } else { 0.95_f32 },
                        if dark { 0.22_f32 } else { 0.14_f32 },
                    )
                } else if any_focus {
                    (0.85_f32, if dark { 0.09_f32 } else { 0.11_f32 }, 0.0_f32)
                } else {
                    (
                        1.0_f32 + rel * 1.9_f32,
                        if ch.is_broadcast {
                            0.18_f32 + rel * 0.28_f32
                        } else {
                            0.20_f32 + rel * 0.44_f32
                        },
                        if rel > 0.65_f32 { 0.07_f32 } else { 0.0_f32 },
                    )
                };

                if ch.is_broadcast {
                    if aura_alpha > 0.0_f32 {
                        painter.extend(egui::Shape::dashed_line(
                            &ch.points,
                            Stroke::new(width_px + 4.0_f32, base_src.gamma_multiply(aura_alpha)),
                            6.0_f32,
                            4.5_f32,
                        ));
                    }
                    painter.extend(egui::Shape::dashed_line(
                        &ch.points,
                        Stroke::new(width_px, base_src.gamma_multiply(alpha)),
                        6.0_f32,
                        4.5_f32,
                    ));
                } else {
                    paint_gradient_chord(
                        &painter,
                        &ch.points,
                        base_src,
                        base_dst,
                        width_px,
                        alpha,
                        aura_alpha,
                        lit,
                        dark,
                        p.text,
                    );
                }

                // Directional chevron & terminal arrowhead on lit or prominent chords
                if (lit || (!any_focus && rel >= 0.45_f32)) && ch.points.len() >= 18 {
                    let mid_i = (ch.points.len() * 55) / 100;
                    let pt = ch.points[mid_i];
                    let tan = ch.points[mid_i + 1] - ch.points[mid_i - 1];
                    let len = tan.length();
                    if len > 0.001_f32 {
                        let dir = tan / len;
                        let perp = vec2(-dir.y, dir.x);
                        let chev_col = base_src.lerp_to_gamma(base_dst, 0.55_f32).gamma_multiply(
                            if lit { 0.96_f32 } else { 0.70_f32 },
                        );
                        let back = if lit { 5.2_f32 } else { 4.0_f32 };
                        let wing = if lit { 3.3_f32 } else { 2.5_f32 };
                        let apex = pt + dir * 1.8_f32;
                        painter.add(egui::Shape::line(
                            vec![
                                apex - dir * back + perp * wing,
                                apex,
                                apex - dir * back - perp * wing,
                            ],
                            Stroke::new(if lit { 1.45_f32 } else { 1.1_f32 }, chev_col),
                        ));
                    }
                }

                // Terminal arrowhead at destination port for lit chords
                if lit && ch.points.len() >= 4 {
                    let tip = ch.points[ch.points.len() - 1];
                    let prev = ch.points[ch.points.len() - 3];
                    let tan = tip - prev;
                    let len = tan.length();
                    if len > 0.001_f32 {
                        let dir = tan / len;
                        let perp = vec2(-dir.y, dir.x);
                        let arrow_col = base_dst.gamma_multiply(0.95_f32);
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                tip,
                                tip - dir * 6.5_f32 + perp * 3.1_f32,
                                tip - dir * 6.5_f32 - perp * 3.1_f32,
                            ],
                            arrow_col,
                            Stroke::NONE,
                        ));
                    }
                }

                // Animated live flow bead STRICTLY ONLY when sender has an active worker (0Hz idle!)
                if ch.sender_live && (lit || !any_focus) && ch.points.len() >= 8 {
                    has_live_pulse = true;
                    let f_idx = ((pulse_phase * (ch.points.len() - 1) as f32) as usize)
                        .min(ch.points.len() - 1);
                    let bp = ch.points[f_idx];
                    let bead_col = base_src.lerp_to_gamma(base_dst, pulse_phase);
                    painter.circle_filled(bp, 5.2_f32, bead_col.gamma_multiply(0.26_f32));
                    painter.circle_filled(bp, 2.5_f32, bead_col);
                    painter.circle_filled(
                        bp,
                        1.0_f32,
                        if dark { p.text } else { Color32::WHITE },
                    );
                }

                if lit {
                    let pill_idx = (ch.points.len() * 44) / 100;
                    if let Some(&pt) = ch.points.get(pill_idx) {
                        lit_pills.push((pt, ch.count, base_src));
                    }
                }
            }
        }

        if has_live_pulse {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }

        // Paint collision-avoided count pills on lit chords (top 8 max so never cluttered)
        let mut placed_pills: Vec<Rect> = Vec::new();
        for (mut pt, count, ink) in lit_pills.into_iter().take(8) {
            let galley = egui::WidgetText::from(
                RichText::new(format!("×{count}"))
                    .monospace()
                    .size(9.5_f32)
                    .strong(),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                48.0_f32,
                egui::TextStyle::Small,
            );
            let sz = vec2((galley.size().x + 9.0_f32).max(20.0_f32), 15.0_f32);
            for _ in 0..5 {
                let test = Rect::from_center_size(pt, sz);
                if let Some(prev) = placed_pills.iter().find(|r| r.intersects(test)) {
                    if pt.y >= prev.center().y {
                        pt.y = prev.bottom() + sz.y * 0.5_f32 + 2.0_f32;
                    } else {
                        pt.y = prev.top() - sz.y * 0.5_f32 - 2.0_f32;
                    }
                } else {
                    break;
                }
            }
            let pr = Rect::from_center_size(pt, sz);
            placed_pills.push(pr.expand(1.5_f32));
            painter.rect(
                pr,
                5,
                p.panel,
                Stroke::new(0.95_f32, ink),
                egui::StrokeKind::Inside,
            );
            painter.galley(pr.center() - galley.size() * 0.5_f32, galley, ink);
        }

        // Chord click & hover feedback
        if let Some(ci) = hovered_chord_idx {
            let ch = &chords[ci];
            let event = &app.events[h.time.entries[ch.last_entry].event];
            if chord_surface.clicked() {
                picked = true;
                self.select(Scope {
                    from: Some(ch.from_node),
                    to: Some(ch.to_node),
                });
            }
            chord_surface
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    if ch.is_broadcast && ch.broadcast_messages > 0 {
                        ui.strong(format!(
                            "{} → Room broadcast (all peers)",
                            h.name(ch.from_node)
                        ));
                        ui.label(counted(
                            ch.broadcast_messages as u64,
                            "room broadcast",
                            "room broadcasts",
                        ));
                    } else {
                        ui.strong(format!(
                            "{} → {}",
                            h.name(ch.from_node),
                            h.name(ch.to_node)
                        ));
                        ui.label(counted(ch.count as u64, "contribution", "contributions"));
                    }
                    ui.small(format!(
                        "Latest #{} · {}",
                        event["event"],
                        short_text(event_detail(event), 110)
                    ));
                });
        } else {
            if chord_surface.clicked() && self.scope != Scope::default() {
                self.select(Scope::default());
            }
            if chords.is_empty() {
                painter.text(
                    pos2(center.x, center.y + 24.0_f32),
                    egui::Align2::CENTER_CENTER,
                    "No exchanges recorded yet",
                    FontId::proportional(11.5_f32),
                    p.muted,
                );
            }
        }

        // Paint Orbital Astrolabe Nodes + Quadrant-Aligned Outer Identity Plates
        let shift_held = ui.input(|i| i.modifiers.shift);
        for (i, (row, resp)) in nodes.iter().zip(node_resps.into_iter()).enumerate() {
            let identity = &h.nodes[row.node];
            let node_ink = identity.color(ui);
            let pos = node_centers[i];
            let theta = node_angles[i];
            let selected = self.selected_node(h, row.node);
            let hovered = resp.hovered();
            let connected_to_hover = hovered_node_idx.is_some_and(|hi| {
                hi == i
                    || chords
                        .iter()
                        .any(|c| (c.from_idx == hi && c.to_idx == i) || (c.to_idx == hi && c.from_idx == i))
            }) || hovered_chord_idx.is_some_and(|ci| {
                chords[ci].from_idx == i || chords[ci].to_idx == i
            });
            let dimmed = (hovered_node_idx.is_some() || hovered_chord_idx.is_some())
                && !connected_to_hover;

            // Live / Selection status bezel behind the medallion
            let halo_col = match row.status {
                NodeStatus::Live => p.ink(TEAL),
                NodeStatus::Paused => p.ink(CORAL_PAUSED),
                NodeStatus::Waiting => p.ink(p.amber),
                NodeStatus::Idle | NodeStatus::Anchor => node_ink,
            };
            // Clean backdrop disc so orbital ring & chords terminate cleanly at medallion edge
            painter.circle_filled(pos, node_r + 4.5_f32, stage_floor);
            if selected || hovered {
                painter.circle_filled(
                    pos,
                    node_r + 7.5_f32,
                    node_ink.gamma_multiply(if dark { 0.22_f32 } else { 0.14_f32 }),
                );
                painter.circle_stroke(
                    pos,
                    node_r + 4.0_f32,
                    Stroke::new(2.0_f32, node_ink),
                );
            } else if matches!(
                row.status,
                NodeStatus::Live | NodeStatus::Paused | NodeStatus::Waiting
            ) {
                painter.circle_stroke(
                    pos,
                    node_r + 3.5_f32,
                    Stroke::new(
                        1.6_f32,
                        halo_col.gamma_multiply(if dimmed { 0.30_f32 } else { 0.85_f32 }),
                    ),
                );
            } else {
                painter.circle_stroke(
                    pos,
                    node_r + 2.5_f32,
                    Stroke::new(
                        1.0_f32,
                        p.border.gamma_multiply(if dimmed { 0.35_f32 } else { 0.80_f32 }),
                    ),
                );
            }

            let sigil_rect = Rect::from_center_size(pos, vec2(sigil_d, sigil_d));
            mark(ui, app, sigil_rect, h, row.node, self.activity.as_deref());
            if dimmed {
                painter.circle_filled(
                    pos,
                    node_r + 1.0_f32,
                    stage_floor.gamma_multiply(0.45_f32),
                );
            }

            // Outer Identity Plate (quadrant-aligned, guaranteed zero overlap!)
            let lrect = label_rects[i];
            if selected || hovered {
                painter.rect(
                    lrect.expand2(vec2(4.0_f32, 2.0_f32)),
                    6,
                    if selected {
                        p.panel.lerp_to_gamma(node_ink, 0.14_f32)
                    } else {
                        p.panel.lerp_to_gamma(p.hover, 0.70_f32)
                    },
                    Stroke::new(
                        1.0_f32,
                        if selected {
                            node_ink.gamma_multiply(0.65_f32)
                        } else {
                            p.border
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
            }

            let sin_a = theta.sin();
            let cos_a = theta.cos();
            let align_center = sin_a < -0.78_f32 || sin_a > 0.78_f32;
            let align_right = !align_center && cos_a < 0.0_f32;

            let display_name = if is_broadcast_identity(identity) {
                "Shared room"
            } else if matches!(identity, Identity::Inbox) {
                "Human desk"
            } else {
                h.name(row.node)
            };
            let name_txt = if let Some(ep) = row.epoch {
                format!("{display_name} E{ep}")
            } else {
                display_name.to_owned()
            };
            let name_col = if dimmed {
                p.muted.gamma_multiply(0.75_f32)
            } else if matches!(identity, Identity::Persona(_)) {
                p.text
            } else {
                p.text.lerp_to_gamma(p.muted, 0.15_f32)
            };
            let name_galley = egui::WidgetText::from(
                RichText::new(&name_txt).size(12.5_f32).strong(),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                lrect.width().max(36.0_f32),
                egui::TextStyle::Body,
            );

            let (state_dot, state_col) = match row.status {
                NodeStatus::Live => ("● ", p.ink(TEAL)),
                NodeStatus::Paused => ("▪ ", p.ink(CORAL_PAUSED)),
                NodeStatus::Waiting => ("○ ", p.ink(p.amber)),
                NodeStatus::Idle => ("", p.muted),
                NodeStatus::Anchor => ("", p.muted),
            };
            let sub_txt = format!(
                "{state_dot}{} · ↑{} ↓{}",
                row.short_state, row.sent, row.received
            );
            let sub_col = if dimmed {
                p.muted.gamma_multiply(0.60_f32)
            } else {
                state_col
            };
            let sub_galley = egui::WidgetText::from(RichText::new(sub_txt).size(10.0_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    lrect.width().max(36.0_f32),
                    egui::TextStyle::Small,
                );

            let line1_y = lrect.top() + 2.0_f32;
            let line2_y = line1_y + 16.0_f32;
            let line1_x = if align_center {
                lrect.center().x - name_galley.size().x * 0.5_f32
            } else if align_right {
                lrect.right() - name_galley.size().x
            } else {
                lrect.left()
            };
            let line2_x = if align_center {
                lrect.center().x - sub_galley.size().x * 0.5_f32
            } else if align_right {
                lrect.right() - sub_galley.size().x
            } else {
                lrect.left()
            };
            painter.galley(pos2(line1_x, line1_y), name_galley, name_col);
            painter.galley(pos2(line2_x, line2_y), sub_galley, sub_col);

            if resp.clicked() {
                self.toggle_orbital_node(row.node, row.sent > 0, shift_held);
            }
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    ui.set_max_width(300.0_f32);
                    if let Some(ep) = row.epoch {
                        ui.strong(format!(
                            "{} · {} · Epoch {ep}",
                            h.name(row.node),
                            identity.role()
                        ));
                    } else {
                        ui.strong(format!("{} · {}", h.name(row.node), identity.role()));
                    }
                    ui.label(
                        RichText::new(format!(
                            "↑ {} sent · ↓ {} received{}",
                            row.sent,
                            row.received,
                            if row.broadcast_messages > 0 {
                                format!(" · {} room broadcasts", row.broadcast_messages)
                            } else {
                                String::new()
                            }
                        ))
                        .small()
                        .color(p.muted),
                    );
                    if !row.detail.is_empty() {
                        ui.label(RichText::new(&row.detail).small());
                    } else if !row.state.is_empty() {
                        ui.label(RichText::new(&row.state).small());
                    }
                    ui.small("Click to focus · Shift+click second node to inspect bilateral pair");
                });
        }

        picked
    }

    fn list_map(
        &mut self,
        ui: &mut Ui,
        app: &App,
        h: &History,
        end: usize,
        nodes: &[OrbitalNode],
    ) -> bool {
        let mut picked = false;
        let p = theme::palette(ui);
        for row in nodes {
            ui.separator();
            let who = &h.nodes[row.node];
            ui.horizontal_wrapped(|ui| {
                let (r, _) =
                    ui.allocate_exact_size(vec2(28.0_f32, 28.0_f32), Sense::hover());
                mark(ui, app, r, h, row.node, self.activity.as_deref());
                if ui
                    .selectable_label(
                        self.selected_node(h, row.node),
                        RichText::new(h.name(row.node)).strong(),
                    )
                    .clicked()
                {
                    self.toggle_orbital_node(row.node, row.sent > 0, false);
                }
                if let Some(epoch) = row.epoch {
                    theme::badge(ui, &format!("E{epoch}"), who.color(ui));
                }
                ui.small(format!("↑{} ↓{}", row.sent, row.received));
            });
            if !row.state.is_empty() {
                ui.label(
                    RichText::new(&row.state)
                        .small()
                        .color(match row.status {
                            NodeStatus::Live => p.ink(TEAL),
                            NodeStatus::Paused => p.ink(CORAL_PAUSED),
                            NodeStatus::Waiting => p.ink(p.amber),
                            _ => p.muted,
                        }),
                );
            }
            if !row.note.is_empty() {
                ui.label(RichText::new(&row.note).small().color(p.text));
            }
            if self.activity.is_none() && !row.work.is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(&row.work).small().color(p.muted)).truncate(),
                );
            }
            ui.horizontal_wrapped(|ui| {
                for dst in nodes {
                    if dst.node == row.node {
                        continue;
                    }
                    let Some(indices) = h.time.routes.get(&(row.node, dst.node)) else {
                        continue;
                    };
                    let count = through(indices, end).len();
                    if count == 0 {
                        continue;
                    }
                    let label = format!("→ {} · {count}", h.name(dst.node));
                    if ui
                        .add(
                            egui::Button::selectable(
                                self.scope != Scope::default()
                                    && self.shows_route(h, row.node, dst.node),
                                label,
                            )
                            .small(),
                        )
                        .clicked()
                    {
                        self.select(Scope {
                            from: Some(row.node),
                            to: Some(dst.node),
                        });
                        picked = true;
                    }
                }
            });
        }
        picked
    }
}

fn paint_orbital_reticle(
    painter: &egui::Painter,
    stage: Rect,
    center: Pos2,
    rx: f32,
    ry: f32,
    p: theme::Palette,
    dark: bool,
) {
    let fine = p.border.gamma_multiply(if dark { 0.34_f32 } else { 0.42_f32 });
    let faint = p.border.gamma_multiply(if dark { 0.18_f32 } else { 0.24_f32 });

    // Subtle orthogonal crosshairs through center
    painter.line_segment(
        [pos2(center.x - rx * 0.42_f32, center.y), pos2(center.x + rx * 0.42_f32, center.y)],
        Stroke::new(0.6_f32, faint),
    );
    painter.line_segment(
        [pos2(center.x, center.y - ry * 0.42_f32), pos2(center.x, center.y + ry * 0.42_f32)],
        Stroke::new(0.6_f32, faint),
    );

    // Main orbital ellipse & inner harmonic basin ring
    let steps = 72_usize;
    let ellipse_pts = |erx: f32, ery: f32| -> Vec<Pos2> {
        (0..=steps)
            .map(|k| {
                let a = TAU * (k as f32 / steps as f32);
                pos2(center.x + erx * a.cos(), center.y + ery * a.sin())
            })
            .collect()
    };
    painter.add(egui::Shape::line(
        ellipse_pts(rx, ry),
        Stroke::new(0.9_f32, fine),
    ));
    let inner_pts = ellipse_pts(rx * 0.54_f32, ry * 0.54_f32);
    painter.extend(egui::Shape::dashed_line(
        &inner_pts,
        Stroke::new(0.75_f32, faint),
        4.0_f32,
        5.0_f32,
    ));

    // Subtle calibration ticks around the orbital track (every 15 degrees)
    for k in 0..24 {
        let a = TAU * (k as f32 / 24.0_f32);
        let major = k % 6 == 0;
        let len = if major { 6.5_f32 } else { 3.5_f32 };
        let cos_a = a.cos();
        let sin_a = a.sin();
        let p0 = pos2(center.x + rx * cos_a, center.y + ry * sin_a);
        let p1 = pos2(
            center.x + (rx + len) * cos_a,
            center.y + (ry + len) * sin_a,
        );
        painter.line_segment(
            [p0, p1],
            Stroke::new(
                if major { 0.9_f32 } else { 0.6_f32 },
                if major { fine } else { faint },
            ),
        );
    }

    // Four crisp architectural corner fiducial marks
    let fid = 9.0_f32;
    let ins = 7.0_f32;
    let corners = [
        (pos2(stage.left() + ins, stage.top() + ins), 1.0_f32, 1.0_f32),
        (pos2(stage.right() - ins, stage.top() + ins), -1.0_f32, 1.0_f32),
        (pos2(stage.left() + ins, stage.bottom() - ins), 1.0_f32, -1.0_f32),
        (pos2(stage.right() - ins, stage.bottom() - ins), -1.0_f32, -1.0_f32),
    ];
    for (pt, dx, dy) in corners {
        painter.line_segment(
            [pt, pos2(pt.x + dx * fid, pt.y)],
            Stroke::new(1.0_f32, fine),
        );
        painter.line_segment(
            [pt, pos2(pt.x, pt.y + dy * fid)],
            Stroke::new(1.0_f32, fine),
        );
    }
}

fn paint_radial_glow(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let segments = 28_usize;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for k in 0..=segments {
        let a = TAU * (k as f32 / segments as f32);
        let edge = pos2(center.x + radius * a.cos(), center.y + radius * a.sin());
        mesh.colored_vertex(edge, Color32::TRANSPARENT);
    }
    for k in 0..segments {
        mesh.add_triangle(0, (k + 1) as u32, (k + 2) as u32);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn orbital_chord_points(
    src: Pos2,
    dst: Pos2,
    center: Pos2,
    port_inset: f32,
    has_reverse: bool,
) -> Vec<Pos2> {
    let dir_src = (center - src).normalized();
    let dir_dst = (center - dst).normalized();
    let chord_dir = (dst - src).normalized();
    let perp = vec2(-chord_dir.y, chord_dir.x);
    let side = if has_reverse { 1.0_f32 } else { 0.0_f32 };

    let p0 = src + dir_src * port_inset + perp * (side * 4.5_f32);
    let p3 = dst + dir_dst * port_inset + perp * (side * 4.5_f32);
    let bend = if has_reverse { 16.0_f32 } else { 0.0_f32 };
    let c1 = p0.lerp(center, 0.55_f32) + perp * bend;
    let c2 = p3.lerp(center, 0.55_f32) + perp * bend;

    let bez = egui::epaint::CubicBezierShape::from_points_stroke(
        [p0, c1, c2, p3],
        false,
        Color32::TRANSPARENT,
        Stroke::NONE,
    );
    const STEPS: usize = 26;
    (0..=STEPS)
        .map(|k| bez.sample(k as f32 / STEPS as f32))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn paint_gradient_chord(
    painter: &egui::Painter,
    points: &[Pos2],
    src_col: Color32,
    dst_col: Color32,
    width: f32,
    alpha: f32,
    aura_alpha: f32,
    lit: bool,
    dark: bool,
    text_col: Color32,
) {
    if points.len() < 2 {
        return;
    }
    let segs = (points.len() - 1) as f32;
    if aura_alpha > 0.0_f32 {
        for (k, w) in points.windows(2).enumerate() {
            let t = (k as f32 + 0.5_f32) / segs;
            let col = src_col.lerp_to_gamma(dst_col, t).gamma_multiply(aura_alpha);
            painter.line_segment([w[0], w[1]], Stroke::new(width + 4.4_f32, col));
        }
    }
    for (k, w) in points.windows(2).enumerate() {
        let t = (k as f32 + 0.5_f32) / segs;
        let col = src_col.lerp_to_gamma(dst_col, t).gamma_multiply(alpha);
        painter.line_segment([w[0], w[1]], Stroke::new(width, col));
        if lit {
            let spec = col.lerp_to_gamma(if dark { text_col } else { Color32::WHITE }, 0.35_f32);
            painter.line_segment([w[0], w[1]], Stroke::new(0.85_f32, spec));
        }
    }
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

pub(super) fn mark(
    ui: &Ui,
    app: &App,
    rect: Rect,
    history: &History<'_>,
    index: usize,
    work_filter: Option<&str>,
) {
    let node = &history.nodes[index];
    match node {
        Identity::Persona(id) => {
            app.paint_persona_sigil(ui, rect, id, work_filter);
        }
        Identity::Shared => {
            let p = theme::palette(ui);
            let tint = p.ink(PURPLE);
            let c = rect.center();
            let r = rect.width().min(rect.height()) * 0.5_f32;
            ui.painter().circle_filled(c, r, p.panel);
            ui.painter().circle_stroke(c, r - 0.5_f32, Stroke::new(1.1_f32, tint.gamma_multiply(0.55_f32)));
            ui.painter().circle_stroke(c, r * 0.62_f32, Stroke::new(1.0_f32, tint.gamma_multiply(0.75_f32)));
            ui.painter().circle_filled(c, (r * 0.24_f32).max(2.0_f32), tint);
        }
        Identity::Inbox => {
            let p = theme::palette(ui);
            let tint = node.color(ui);
            let r = rect.width().min(rect.height()) * 0.5_f32;
            ui.painter().circle_filled(rect.center(), r, p.panel);
            ui.painter().circle_stroke(
                rect.center(),
                r - 0.5_f32,
                Stroke::new(1.0_f32, tint.gamma_multiply(0.50_f32)),
            );
            theme::paint_icon(ui.painter(), rect.shrink(r * 0.44_f32), Icon::Questions, tint);
        }
        Identity::Operator(_) => {
            let p = theme::palette(ui);
            let tint = node.color(ui);
            let r = rect.width().min(rect.height()) * 0.5_f32;
            ui.painter().circle_filled(rect.center(), r, p.panel);
            ui.painter().circle_stroke(
                rect.center(),
                r - 0.5_f32,
                Stroke::new(1.0_f32, tint.gamma_multiply(0.50_f32)),
            );
            theme::paint_icon(ui.painter(), rect.shrink(r * 0.44_f32), Icon::People, tint);
        }
    }
}
