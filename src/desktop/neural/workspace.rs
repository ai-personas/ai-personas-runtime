use super::*;

const COMPACT_ARTIFACT_PADDING: i8 = 7;
const ARTIFACT_ROW_GAP: f32 = 4.0_f32;

fn probe_badge(path: &str, media: Option<&str>) -> crate::desktop::renderers::FormatPresentation {
    crate::desktop::renderers::probe_path(path, media)
}

fn compact_artifact_badge(ui: &mut Ui, tag: &str, color: Color32, hover: &str) {
    let p = theme::palette(ui);
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.14_f32);
    let ink = p.ink_on(color, fill);
    let galley = egui::WidgetText::from(
        RichText::new(tag)
            .monospace()
            .strong()
            .size(9.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(5.0_f32, 1.5_f32);
    let size = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        4,
        fill,
        Stroke::new(0.75_f32, tint.gamma_multiply(0.42_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn room_broadcast_badge(ui: &mut Ui) -> egui::Response {
    let p = theme::palette(ui);
    let tint = p.ink(theme::BLUE);
    let dark = ui.visuals().dark_mode;
    let fill = tint.gamma_multiply(if dark { 0.10_f32 } else { 0.14_f32 });
    let ink = p.ink_on(theme::BLUE, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, tint.gamma_multiply(0.42_f32)))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.add(
                egui::Label::new(
                    RichText::new("Room broadcast")
                        .size(theme::SMALL_TEXT)
                        .strong()
                        .color(ink),
                )
                .selectable(false),
            );
        })
        .response
        .on_hover_text("Broadcast to all active and invited participants in this activity")
}

fn ribbon_divider(ui: &mut Ui, p: theme::Palette) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(5.0_f32, 18.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(r.center().x, r.top() + 2.0_f32),
            egui::pos2(r.center().x, r.bottom() - 2.0_f32),
        ],
        Stroke::new(1.0_f32, p.hairline),
    );
}

impl App {
    pub(super) fn constrained_sheet_layout(ui: &Ui) -> bool {
        ui.available_width() < 700.0_f32
    }

    pub(super) fn persona_state(&self, id: &str) -> String {
        self.persona_state_in(id, &self.work)
    }

    pub(super) fn persona_state_in(&self, id: &str, work: &str) -> String {
        if let Some(active) = self.snapshot.active.iter().find(|a| a["actor"] == id && a["work"] == work) {
            return live_board::call_stage(active, ai_personas::neural::now(), self.runner_observation.has_worker(work,id)).into();
        }
        if let Some(effect) = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["actor"] == id && e["work"] == work)
            .min_by_key(|e| match s(e, "state") { "dispatched" => 0, "uncertain" => 1, _ => 2 })
        {
            return live_board::effect_stage(effect,self.runner_observation.has_worker(work,id)).into();
        }
        let participation = self.records("participation").iter()
            .map(|r| &r["body"]).find(|p| p["persona"] == id && p["work"] == work);
        if let Some(p) = participation {
            if p["closed_by_activity"].is_string() || self.records("work").iter()
                .any(|w| w["body"]["id"] == work && w["body"]["phase"] == "dissolved") {
                return "Activity ended".into();
            }
            if p["departure"].is_string() { return "Left this activity".into(); }
            if p["declined"] == true { return "Declined invitation".into(); }
        }
        if self.snapshot.active.iter().any(|a| a["actor"] == id && self.runner_observation.has_worker(s(a,"work"),id)) {
            return "Model call on another activity".into();
        }
        if self.snapshot.active_effects.iter().any(|e| e["actor"] == id && e["state"] == "dispatched" && self.runner_observation.has_worker(s(e,"work"),id)) {
            return "Running a tool on another activity".into();
        }
        let Some(p) = participation else { return "No task participation".into(); };
        let resuming = p["pending_resume"].is_object();
        let invited = !resuming && p["accepted"] != true;
        if resuming || !matches!(s(&p["continuation"], "kind"), "stop" | "stopped") {
            if let Some(control) = self.records("controls").iter().find(|c| {
                let scope = s(c, "scope");
                c["state"] != "running" && (matches!(scope, "global" | "admission")
                    || scope.strip_prefix("persona:") == Some(id)
                    || scope.strip_prefix("work:") == Some(work))
            }) {
                return if invited { format!("Invited · scheduling {}", s(control, "state")) }
                    else { format!("Scheduling {}", s(control, "state")) };
            }
            if let Some(recovery) = self.snapshot.inference_recovery.get(id).filter(|_| !invited) {
                let seconds = recovery["not_before_unix"].as_i64().unwrap_or(0)
                    .saturating_sub(ai_personas::neural::now());
                if recovery["cause"] == "provider_overload" && seconds > 0 {
                    return format!("Provider busy · retry in {seconds}s");
                }
                return if seconds > 0 { format!("Inference recovery · {seconds}s") }
                    else { "Inference recovery eligible".into() };
            }
        }
        if invited { return "Invited".into(); }
        if resuming { return "Resume requested".into(); }
        match s(&p["continuation"], "kind") {
            "ready" => "Ready to continue",
            "wait" | "waiting" => "Chose to wait",
            "stop" | "stopped" => "Stopped on this task",
            _ => "Participating",
        }
        .into()
    }
    fn message_recipient(event: &Value) -> &str {
        if matches!(
            s(event, "kind"),
            "request_message_sent" | "request_review_sent"
        ) {
            s(&event["body"], "to")
        } else {
            s(event, "target")
        }
    }

    fn is_room_broadcast(event: &Value) -> bool {
        let published_to_operator =
            event["kind"] == "asset_feedback" && event["body"]["recipient_kind"] == "operator";
        !published_to_operator && Self::message_recipient(event) == "*"
    }

    pub(super) fn studio(&mut self, ui: &mut Ui) {
        if self.show_activity_view(ui) {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("studio-overview",self.work.clone()))
            .show(ui, |ui| {
                self.activity_overview(ui);
                if self.work.is_empty() { return; }
                ui.add_space(12.0_f32);
                ui.collapsing("Collaboration map",|ui| self.collaboration_map(ui));
                ui.add_space(14.0_f32);
                let messages: Vec<Value> = self
                    .events
                    .iter()
                    .rev()
                    .filter(|e| {
                        e["work"] == self.work && matches!(s(e, "kind"), "message" | "reply" | "request_reply" | "requester_message" | "requester_review")
                    })
                    .take(3)
                    .cloned()
                    .collect();
                let assets: Vec<Value> = self
                    .snapshot
                    .assets
                    .iter()
                    .filter(|a| a["body"]["work"] == self.work && a["body"]["retired"] != true && a["current"] != false)
                    .take(6)
                    .cloned()
                    .collect();
                if ui.available_width() >= 680.0_f32 {
                    let column_gap = ui.spacing().item_spacing.x;
                    ui.spacing_mut().item_spacing.x = 18.0_f32;
                    ui.columns(2, |cols| {
                        cols[0].spacing_mut().item_spacing.x = column_gap;
                        cols[1].spacing_mut().item_spacing.x = column_gap;
                        self.studio_recent_conversations(&mut cols[0], &messages);
                        self.studio_created_here(&mut cols[1], &assets);
                    });
                    ui.spacing_mut().item_spacing.x = column_gap;
                } else {
                    self.studio_recent_conversations(ui, &messages);
                    ui.add_space(14.0_f32);
                    self.studio_created_here(ui, &assets);
                }
                ui.add_space(16.0_f32);
                section(ui, "Intended outcomes", "Authored by the personas");
                let outcomes:Vec<_>=self.records("outcomes").iter().filter(|o|o["body"]["work"]==self.work).cloned().collect();
                for outcome in outcomes {
                    let b = &outcome["body"];
                    let reference=format!("outcome:{}@{}",s(&outcome["reference"],"id"),outcome["reference"]["revision"]);
                    let ownership=self.snapshot.status["outcome_ownership"][&reference].clone();
                    let gap=ownership["state"]=="follow_through_gap";
                    let unowned=ownership["state"]=="unowned";
                    ui.collapsing(
                        format!(
                            "{}{} · {}",
                            if gap{"Follow-through gap · "}else{""},
                            if unowned{"Unowned"}else{self.label(s(b, "owner"))},
                            excerpt(s(b, "description"), 55)
                        ),
                        |ui| {
                            ui.label(s(b, "description"));
                            if unowned{ui.label("The former participant released this duty. A volunteer can explicitly accept it.");}
                            if gap{ui.label("The named owner stopped or has no accepted participation. This outcome remains unfinished.");}
                            if let Some(accepted)=ownership["accepted_handoff"].as_str(){
                                if ui.small_button("Accepted handoff ↗").clicked(){self.open_resource(ui.ctx(),accepted.into());}
                            }
                            for item in b["remaining"].as_array().into_iter().flatten() {
                                ui.label(format!("• {}", item.as_str().unwrap_or("")));
                            }
                        },
                    );
                }
                let offers:Vec<_>=self.records("handoffs").iter().filter(|h|h["work"]==self.work).cloned().collect();
                if !offers.is_empty(){
                    ui.add_space(12.0_f32);section(ui,"Responsibility handoffs",&offers.len().to_string());
                    for h in offers{
                        ui.horizontal_wrapped(|ui|{
                            ui.strong(format!("{} → {}",self.label(s(&h,"from")),self.label(s(&h,"to"))));
                            theme::badge(ui,if h["basis_current"]==false{"Original scope changed"}else{s(&h,"state")},PURPLE);
                            if ui.small_button("Inspect handoff ↗").clicked(){self.open_resource(ui.ctx(),s(&h,"reference").into());}
                        });
                        ui.label(h["answer"]["reason"].as_str().unwrap_or(s(&h,"reason")));
                    }
                }
            });
    }
    fn studio_recent_conversations(&mut self, ui: &mut Ui, messages: &[Value]) {
        section(ui, "Recent conversations", "");
        for message in messages {
            card(ui).show(ui, |ui| {
                self.message_heading(ui, message);
                ui.add_space(6.0_f32);
                let text = s(&message["body"], "text");
                ui.add(egui::Label::new(document::excerpt(text, 230)).wrap());
                if let Some(reference) = self.message_editions(ui, text) {
                    self.open_message_edition(ui.ctx(), reference);
                }
                if ui.small_button("Open conversation →").clicked() {
                    if let Some(seq) = message["event"].as_i64() {
                        self.open_home_event(&self.work.clone(), seq);
                    } else {
                        self.live_board.show_activity(&self.work);
                    }
                }
            });
            ui.add_space(8.0_f32);
        }
        if messages.is_empty() {
            ui.weak("Messages will appear as personas exchange ideas and results.");
        }
    }
    fn studio_created_here(&mut self, ui: &mut Ui, assets: &[Value]) {
        section(ui, "Created here", "Recent files");
        if assets.is_empty() {
            ui.weak("Files created in this activity will appear here.");
        }
        for asset in assets {
            self.artifact_row(ui, asset, false);
            ui.add_space(5.0_f32);
        }
        if ui.button("Browse all artifacts →").clicked() {
            self.tool = Some(Tool::Artifacts);
            self.artifact_mode = ArtifactView::Retained;
            self.stage.artifacts_sidebar_open = true;
            self.stage.artifacts_sidebar_init = true;
        }
    }
    fn collaboration_map(&mut self, ui: &mut Ui) {
        let people: Vec<Value> = self.records("personas").iter()
            .filter(|p| self.work.is_empty() || !self.participation(s(&p["body"], "id")).is_null()).cloned().collect();
        let n = people.len();
        if n == 0 {
            ui.weak("Personas appear here after the workspace loads.");
            return;
        }
        let height = if n <= 6 {
            230.0_f32
        } else {
            (n as f32 * 35.0_f32).max(230.0_f32)
        };
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let p = ui.painter_at(rect);
        let colors = theme::palette(ui);
        p.rect_filled(rect, 6, colors.field);
        p.rect_stroke(
            rect,
            6,
            Stroke::new(1.0_f32, colors.border),
            egui::StrokeKind::Inside,
        );
        for x in (0..rect.width() as i32).step_by(24) {
            for y in (0..height as i32).step_by(24) {
                p.circle_filled(
                    rect.min + egui::vec2(x as f32, y as f32),
                    0.7_f32,
                    colors.muted.gamma_multiply(0.13_f32),
                );
            }
        }
        let radius_x = (rect.width() / 2.0_f32 - 80.0_f32).max(10.0_f32);
        let center = rect.center() - egui::vec2(0.0_f32, 3.0_f32);
        let positions: Vec<_> = (0..n)
            .map(|i| {
                let angle =
                    std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
                center
                    + egui::vec2(
                        angle.cos() * radius_x,
                        angle.sin() * (height / 2.0_f32 - 42.0_f32),
                    )
            })
            .collect();
        let mut links = std::collections::BTreeMap::<(usize, usize), usize>::new();
        for e in self
            .events
            .iter()
            .filter(|e| e["work"] == self.work && e["kind"] == "message")
        {
            if let (Some(a), Some(b)) = (
                people.iter().position(|v| v["body"]["id"] == e["actor"]),
                people.iter().position(|v| v["body"]["id"] == e["target"]),
            ) {
                if a != b {
                    *links.entry((a, b)).or_default() += 1;
                }
            }
        }
        for ((a, b), count) in links {
            let direction = (positions[b] - positions[a]).normalized();
            let start = positions[a] + direction * 38.0_f32;
            let end = positions[b] - direction * 43.0_f32;
            let selected =
                people[a]["body"]["id"] == self.persona || people[b]["body"]["id"] == self.persona;
            let color = if selected {
                colors.ink(TEAL).gamma_multiply(0.42_f32)
            } else {
                colors.muted.gamma_multiply(0.17_f32)
            };
            p.line_segment(
                [start, end],
                Stroke::new(0.8_f32 + (count as f32).ln_1p() / 4.0_f32, color),
            );
            let normal = egui::vec2(-direction.y, direction.x);
            p.add(egui::Shape::convex_polygon(
                vec![
                    end,
                    end - direction * 7.0_f32 + normal * 3.0_f32,
                    end - direction * 7.0_f32 - normal * 3.0_f32,
                ],
                color,
                Stroke::NONE,
            ));
        }
        for (i, person) in people.iter().enumerate() {
            let b = &person["body"];
            let id = s(b, "id");
            let label = s(b, "label");
            let color = colors.ink(self.color(id));
            let box_rect =
                egui::Rect::from_center_size(positions[i], egui::vec2(138.0_f32, 50.0_f32));
            let response = ui.interact(
                box_rect,
                ui.id().with(("persona-node", id)),
                egui::Sense::click(),
            );
            p.rect_filled(
                box_rect,
                6,
                if response.hovered() {
                    colors.hover
                } else {
                    colors.panel
                },
            );
            p.rect_stroke(
                box_rect,
                6,
                Stroke::new(
                    if self.persona == id { 2.0_f32 } else { 1.0_f32 },
                    if self.persona == id {
                        color
                    } else {
                        colors.border
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let sigil_rect = egui::Rect::from_center_size(
                box_rect.left_center() + egui::vec2(21.0_f32, 0.0_f32),
                egui::Vec2::splat(28.0_f32),
            );
            let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
            self.paint_persona_sigil(ui, sigil_rect, id, work_filter);
            p.text(
                box_rect.min + egui::vec2(42.0_f32, 10.0_f32),
                egui::Align2::LEFT_TOP,
                label,
                FontId::proportional(14.5_f32),
                colors.text,
            );
            p.text(
                box_rect.min + egui::vec2(42.0_f32, 30.0_f32),
                egui::Align2::LEFT_TOP,
                if self.snapshot.active.iter().any(|a| a["actor"] == id && a["work"] == self.work) {
                    "INFERENCE"
                } else if self
                    .snapshot
                    .active_effects
                    .iter()
                    .any(|a| a["actor"] == id && a["work"] == self.work)
                {
                    "TOOL"
                } else {
                    "PERSONA"
                },
                FontId::proportional(9.0_f32),
                colors.muted,
            );
            if response.clicked() {
                self.persona = id.into();
            }
            if response.double_clicked() {
                self.tool = Some(Tool::Character);
            }
            response.on_hover_text(format!(
                "{}\n{}\nArrows show actual saved peer messages.",
                label,
                self.persona_state(id)
            ));
        }
    }
    pub(super) fn message_heading(&mut self, ui: &mut Ui, event: &Value) {
        let palette = theme::palette(ui);
        let actor = s(event, "actor");
        let target = Self::message_recipient(event);
        let published = event["kind"] == "asset_feedback";
        let published_to_operator = published && event["body"]["recipient_kind"] == "operator";
        let operator = operator_desk::author(event);
        let broadcast = Self::is_room_broadcast(event);
        let from = operator.map_or_else(
            || self.label(actor).to_owned(),
            |name| format!("Operator · {name}"),
        );
        let to = if published_to_operator {
            let recipient = s(&event["body"], "recipient");
            if recipient.is_empty() {
                "Operator".to_owned()
            } else {
                format!("Operator · {recipient}")
            }
        } else if broadcast || target.is_empty() {
            String::new()
        } else if target == "user" {
            "Workspace inbox".to_owned()
        } else {
            self.label(target).to_owned()
        };
        let actor_color = self.color(actor);
        let target_color = (!broadcast
            && !published_to_operator
            && target != "user"
            && !target.is_empty())
        .then(|| palette.ink(self.color(target)));
        let mut select_actor = false;
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let actor_is_persona = operator.is_none() && self.is_persona(actor);
        let target_is_persona = !broadcast
            && !published_to_operator
            && target != "user"
            && self.is_persona(target);
        ui.horizontal_wrapped(|ui| {
            let ink = if operator.is_some() {
                let ink = palette.ink(theme::ACCENT);
                theme::glyph(ui, Icon::People, ink);
                ink
            } else if actor_is_persona {
                let (av_rect, av_resp) =
                    ui.allocate_exact_size(egui::Vec2::splat(30.0_f32), egui::Sense::click());
                self.paint_persona_sigil(ui, av_rect, actor, work_filter);
                if av_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{from} · {}", self.persona_state(actor)))
                    .clicked()
                {
                    select_actor = true;
                }
                palette.ink(actor_color)
            } else {
                let (av_rect, av_resp) =
                    ui.allocate_exact_size(egui::Vec2::splat(26.0_f32), egui::Sense::click());
                design::persona_mark(ui, av_rect, &from, actor_color);
                if av_resp.clicked() {
                    select_actor = true;
                }
                palette.ink(actor_color)
            };
            if operator.is_some() {
                ui.label(RichText::new(&from).size(15.5_f32).strong().color(ink));
            } else {
                ui.label(design::display(&from, 20.0_f32).color(ink));
            }
            if broadcast || to == "*" {
                ui.weak("→");
                room_broadcast_badge(ui);
            } else if !to.is_empty() {
                ui.weak("→");
                if target == "user" || published_to_operator {
                    ui.label(
                        RichText::new(&to)
                            .strong()
                            .color(palette.ink(theme::ACCENT)),
                    );
                } else if target_is_persona {
                    let (t_rect, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(18.0_f32), egui::Sense::hover());
                    self.paint_persona_sigil(ui, t_rect, target, work_filter);
                    ui.label(
                        RichText::new(&to)
                            .strong()
                            .color(target_color.unwrap_or(palette.text)),
                    );
                } else if let Some(color) = target_color {
                    ui.label(RichText::new(&to).strong().color(color));
                } else {
                    ui.strong(&to);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let seq = event["event"].as_i64().unwrap_or(0);
                let stamp = time_label(event["created"].as_i64().unwrap_or(0));
                let created_utc = s(event, "created_utc");
                let meta = if seq > 0 {
                    format!("{}  ·  #{seq}", stamp.trim_end_matches(" UTC"))
                } else {
                    stamp.trim_end_matches(" UTC").to_owned()
                };
                let hover = if seq > 0 && !created_utc.is_empty() {
                    format!("Event #{seq} · {created_utc}")
                } else if seq > 0 {
                    format!("Event #{seq} · {stamp}")
                } else {
                    stamp
                };
                ui.label(
                    RichText::new(meta)
                        .monospace()
                        .size(11.0_f32)
                        .color(palette.muted),
                )
                .on_hover_text(hover);
            });
        });
        if select_actor {
            self.persona = actor.into();
        }
    }
    fn artifact_line_height(ui: &Ui) -> f32 {
        ui.spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Body))
            .max(ui.text_style_height(&egui::TextStyle::Small))
            .max(16.0_f32)
    }
    pub(super) fn compact_artifact_height(&self, ui: &Ui, show_path: bool) -> f32 {
        let lines = if show_path { 3.0_f32 } else { 2.0_f32 };
        lines * Self::artifact_line_height(ui) + (lines - 1.0_f32) * ui.spacing().item_spacing.y
            + 2.0_f32 * f32::from(COMPACT_ARTIFACT_PADDING) + ARTIFACT_ROW_GAP
    }
    pub(super) fn artifact_row(&mut self, ui: &mut Ui, asset: &Value, compact: bool) {
        let line_height = Self::artifact_line_height(ui);
        let b = &asset["body"];
        let path = s(b, "path");
        let (folder, filename) = ai_personas::library_folders::split(path);
        let ext_lower = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let media = s(asset, "media");
        let fmt = probe_badge(path, (!media.is_empty()).then_some(media));
        let (pill_tag, pill_color) = (fmt.tag, fmt.color);
        let palette = theme::palette(ui);
        let show_work = compact && self.home_index.activities.len() > 1 && self.asset_work.is_empty();
        let selected = asset["reference"] == self.selected_reference;
        let row_fill = if selected {
            palette.selection.gamma_multiply(0.7_f32)
        } else {
            palette.header
        };
        let pill_ink = palette.ink_on(pill_color, row_fill);
        let owner = s(b, "owner");
        let author = b["last_content_author"].as_str().unwrap_or(owner);
        let credit = if author == owner {
            self.label(author).to_owned()
        } else {
            format!("By {} · owner {}", self.label(author), self.label(owner))
        };
        let response = egui::Frame::new()
            .fill(row_fill)
            .inner_margin(if compact { COMPACT_ARTIFACT_PADDING } else { 10 })
            .corner_radius(4)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    theme::glyph(ui, Icon::Files, pill_ink);
                    ui.add(egui::Label::new(RichText::new(filename).strong()).truncate());
                });
                if compact && (!self.asset_filter.trim().is_empty() || show_work) {
                    ui.horizontal(|ui| {
                        ui.set_height(line_height);
                        let sub = if !self.asset_filter.trim().is_empty() {
                            if folder.is_empty() {
                                "Library root".to_owned()
                            } else {
                                folder.to_owned()
                            }
                        } else {
                            let work_id = s(b, "work");
                            if work_id.is_empty() {
                                "Workspace".to_owned()
                            } else {
                                widgets::short_text(&self.work_name(work_id), 28)
                            }
                        };
                        ui.add(egui::Label::new(RichText::new(sub).small().weak()).truncate())
                            .on_hover_text(path);
                    });
                }
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(asset_size(asset)).small())
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        if let Some(version) = asset["revision"].as_u64() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("v{version}")).size(10.0_f32).weak(),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                        let left_width = ui.available_width().max(1.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_width, line_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(left_width);
                                let badge_hover = if ext_lower.is_empty() {
                                    fmt.display_name.to_owned()
                                } else {
                                    format!(".{ext_lower} · {}", fmt.display_name)
                                };
                                compact_artifact_badge(ui, pill_tag, pill_color, &badge_hover);
                                if !compact && self.is_persona(author) {
                                    let (a_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let wf = (!self.work.is_empty()).then_some(self.work.as_str());
                                    self.paint_persona_sigil(ui, a_rect, author, wf);
                                }
                                ui.add(
                                    egui::Label::new(RichText::new(&credit).small()).truncate(),
                                )
                                .on_hover_text(credit);
                            },
                        );
                    });
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_text(format!("{}\n{}", path, s(asset, "reference")));
        if response.clicked() {
            self.open_resource(ui.ctx(), s(asset, "reference").into());
        }
    }
    pub(super) fn artifacts(&mut self, ui: &mut Ui) {
        if !self.stage.artifacts_sidebar_init {
            self.stage.artifacts_sidebar_open = self.selected_reference.is_empty();
            self.stage.artifacts_sidebar_init = true;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        if self.artifact_mode == ArtifactView::Retained {
            let prev_gap = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            let mut any_ret = false;
            any_ret |= stage::paint_return_pill(ui, p, dark, |ui| self.delivery_return_link(ui));
            any_ret |= stage::paint_return_pill(ui, p, dark, |ui| self.packet_return_link(ui));
            any_ret |= stage::paint_return_pill(ui, p, dark, |ui| self.finding_return_link(ui));
            ui.spacing_mut().item_spacing.y = prev_gap;
            if any_ret {
                ui.add_space(6.0_f32);
            }
        }

        let compact = ui.available_width() < 620.0_f32 || ui.available_height() < 500.0_f32;
        let has_active_file = self.artifact_mode == ArtifactView::Retained
            && !self.selected_reference.is_empty()
            && !self.preview_pending;

        // Pre-resolve active retained file metadata for the single unified header bar.
        let member = if has_active_file {
            self.viewer.viewed_member()
        } else {
            None
        };
        let enclosing = member.is_some();
        let projected =
            has_active_file && self.preview_metadata["view"] == "provider_receipt_metadata";
        let meta_path = if has_active_file {
            s(&self.preview_metadata, "path").to_owned()
        } else {
            String::new()
        };
        let display_name = if has_active_file {
            member
                .as_ref()
                .map(|m| m.name().to_owned())
                .or_else(|| self.viewer.current_source_name())
                .unwrap_or_else(|| {
                    meta_path
                        .rsplit('/')
                        .next()
                        .filter(|n| !n.is_empty())
                        .unwrap_or(&self.selected_reference)
                        .to_owned()
                })
        } else {
            String::new()
        };
        let meta_media = if has_active_file {
            s(&self.preview_metadata, "media").to_owned()
        } else {
            String::new()
        };
        let active_fmt = has_active_file
            .then(|| probe_badge(&display_name, (!meta_media.is_empty()).then_some(meta_media.as_str())));
        let asset_record_info = if has_active_file {
            self.snapshot
                .assets
                .iter()
                .find(|a| a["reference"] == self.selected_reference)
                .map(|a| {
                    let rev = a["revision"].as_u64();
                    let sha = a["body"]["sha256"].as_str().map(str::to_owned);
                    (rev, sha)
                })
        } else {
            None
        };
        let version_pill: Option<String> = if has_active_file {
            asset_record_info
                .as_ref()
                .and_then(|(rev, _)| *rev)
                .map(|rev| format!("v{rev}"))
                .or_else(|| {
                    self.selected_reference
                        .rsplit_once('@')
                        .map(|(_, rev)| format!("v{rev}"))
                })
        } else {
            None
        };
        let short_sha: Option<String> = if has_active_file {
            self.preview_metadata["sha256"]
                .as_str()
                .or_else(|| asset_record_info.as_ref().and_then(|(_, sha)| sha.as_deref()))
                .filter(|h| h.len() >= 8)
                .map(|h| h[..8].to_owned())
        } else {
            None
        };
        let preview_kind = if has_active_file {
            self.viewer.preview_kind_label().to_owned()
        } else {
            String::new()
        };
        let can_external = has_active_file && self.viewer.can_open_external();
        let edition_note = if has_active_file {
            self.preview_metadata["package_edition"]
                .as_str()
                .map(str::to_owned)
        } else {
            None
        };

        // Deferred actions from the unified segmented header bar.
        let mut do_save_member = false;
        let mut do_save_root = false;
        let mut do_external: Option<bool> = None;
        let mut do_reload = false;
        let mut do_bytes = false;
        let mut do_print: Option<egui::Id> = None;
        let mut do_copy_ref = false;
        let mut do_history = false;
        let mut do_feedback = false;
        let mut do_measure_mesh = false;
        let mut do_render_scad = false;
        let mut do_mount_cmd = false;
        let mut do_find_doc = false;
        let mut do_cmd_receipts = false;
        let mut do_registrations = false;
        let mut do_pkg_reviews = false;
        let mut do_pop_out = false;

        // ONE calm segmented header bar (replaces triple-stacked headers).
        let can_pop_out = has_active_file || self.artifact_mode == ArtifactView::Workspace;
        let bar_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(0.9_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if compact {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        if self.artifact_mode == ArtifactView::Retained
                            && !self.selected_reference.is_empty()
                        {
                            let back_btn = egui::Button::new(
                                RichText::new("← Library").size(11.5_f32).color(p.text),
                            )
                            .fill(p.field)
                            .stroke(Stroke::new(0.8_f32, p.border))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0_f32, 22.0_f32));
                            if ui
                                .add(back_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.clear_file_preview();
                            }
                        }
                        self.artifact_segmented_tabs(ui, p, dark);
                        if has_active_file {
                            let save_label = if enclosing {
                                "Save member…"
                            } else if projected {
                                "Save metadata…"
                            } else {
                                "Save…"
                            };
                            let save_fill = p
                                .panel
                                .lerp_to_gamma(TEAL, if dark { 0.16_f32 } else { 0.10_f32 });
                            let save_ink = p.ink_on(TEAL, save_fill);
                            let save_btn = egui::Button::new(
                                RichText::new(save_label)
                                    .size(11.5_f32)
                                    .strong()
                                    .color(save_ink),
                            )
                            .fill(save_fill)
                            .stroke(Stroke::new(0.85_f32, save_ink.gamma_multiply(0.45_f32)))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0_f32, 22.0_f32));
                            if ui
                                .add_enabled(
                                    enclosing || !self.preview_metadata.is_null(),
                                    save_btn,
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if enclosing {
                                    do_save_member = true;
                                } else {
                                    do_save_root = true;
                                }
                            }
                        }
                        if can_pop_out {
                            let pop_btn = egui::Button::new(
                                RichText::new("Pop out ↗").size(11.5_f32).color(p.muted),
                            )
                            .fill(p.field)
                            .stroke(Stroke::new(0.8_f32, p.border))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0_f32, 22.0_f32));
                            if ui
                                .add(pop_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Open standalone File viewer window")
                                .clicked()
                            {
                                do_pop_out = true;
                            }
                        }
                        ui.menu_button("Tools ▾", |ui| {
                            ui.set_min_width(200.0_f32);
                            if has_active_file {
                                if ui.button("Copy reference").clicked() {
                                    do_copy_ref = true;
                                    ui.close();
                                }
                                if self.selected_reference.starts_with("asset:") {
                                    if ui.button("File history…").clicked() {
                                        do_history = true;
                                        ui.close();
                                    }
                                    if ui.button("Send feedback…").clicked() {
                                        do_feedback = true;
                                        ui.close();
                                    }
                                }
                                if ui.button("Reload preview").clicked() {
                                    do_reload = true;
                                    ui.close();
                                }
                                if ui.button("Inspect raw bytes").clicked() {
                                    do_bytes = true;
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(can_external, egui::Button::new("Open external"))
                                    .clicked()
                                {
                                    do_external = Some(false);
                                    ui.close();
                                }
                                ui.separator();
                            }
                            for index in [1, 0, 2, 3, 4] {
                                self.artifact_utility_button(ui, index);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            ui.menu_button("Tools ▾", |ui| {
                                ui.set_min_width(205.0_f32);
                                if has_active_file {
                                    if ui.button("Copy reference").clicked() {
                                        do_copy_ref = true;
                                        ui.close();
                                    }
                                    if self.selected_reference.starts_with("asset:") {
                                        if ui.button("File history…").clicked() {
                                            do_history = true;
                                            ui.close();
                                        }
                                        if ui.button("Send feedback…").clicked() {
                                            do_feedback = true;
                                            ui.close();
                                        }
                                    }
                                    if !projected
                                        && (self.selected_reference.starts_with("asset:")
                                            || self.selected_reference.starts_with("object:"))
                                        && print_preview::is_html(&meta_path, &meta_media)
                                    {
                                        let print = ui.button("Print preview…");
                                        if print.clicked() {
                                            do_print = Some(print.id);
                                            ui.close();
                                        }
                                    }
                                    if meta_path.to_ascii_lowercase().ends_with(".stl")
                                        || self.preview_metadata["format"] == "stl"
                                    {
                                        if ui.button("Measure mesh…").clicked() {
                                            do_measure_mesh = true;
                                            ui.close();
                                        }
                                    }
                                    if self.selected_reference.starts_with("asset:")
                                        && meta_path.to_ascii_lowercase().ends_with(".scad")
                                        && ui.button("Render model…").clicked()
                                    {
                                        do_render_scad = true;
                                        ui.close();
                                    }
                                    if enclosing
                                        && ui
                                            .add_enabled(
                                                !self.preview_metadata.is_null(),
                                                egui::Button::new("Save whole archive…"),
                                            )
                                            .clicked()
                                    {
                                        do_save_root = true;
                                        ui.close();
                                    }
                                    if !projected
                                        && (self.selected_reference.starts_with("asset:")
                                            || self.selected_reference.starts_with("object:"))
                                    {
                                        ui.separator();
                                        if ui.button("Use in command bench…").clicked() {
                                            do_mount_cmd = true;
                                            ui.close();
                                        }
                                        if ui.button("Find in this version…").clicked() {
                                            do_find_doc = true;
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                !self.busy,
                                                egui::Button::new("Command receipts…"),
                                            )
                                            .clicked()
                                        {
                                            do_cmd_receipts = true;
                                            ui.close();
                                        }
                                        if ui.button("Matching registrations…").clicked() {
                                            do_registrations = true;
                                            ui.close();
                                        }
                                        if ui.button("Package reviews…").clicked() {
                                            do_pkg_reviews = true;
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Reload preview").clicked() {
                                        do_reload = true;
                                        ui.close();
                                    }
                                    if ui.button("Inspect raw bytes").clicked() {
                                        do_bytes = true;
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(can_external, egui::Button::new("Open external"))
                                        .clicked()
                                    {
                                        do_external = Some(false);
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(can_external, egui::Button::new("Open with…"))
                                        .clicked()
                                    {
                                        do_external = Some(true);
                                        ui.close();
                                    }
                                    ui.separator();
                                }
                                self.artifact_utility_button(ui, 1);
                                self.artifact_utility_button(ui, 0);
                                self.artifact_utility_button(ui, 2);
                                self.artifact_utility_button(ui, 3);
                                self.artifact_utility_button(ui, 4);
                            });

                            if can_pop_out {
                                let pop_btn = egui::Button::new(
                                    RichText::new("Pop out ↗").size(11.5_f32).color(p.muted),
                                )
                                .fill(p.field)
                                .stroke(Stroke::new(0.8_f32, p.border))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0_f32, 23.0_f32))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add(pop_btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Open standalone File viewer window")
                                    .clicked()
                                {
                                    do_pop_out = true;
                                }
                            }

                            if has_active_file {
                                let save_label = if enclosing {
                                    "Save member…"
                                } else if projected {
                                    "Save metadata…"
                                } else {
                                    "Save…"
                                };
                                let save_fill = p
                                    .panel
                                    .lerp_to_gamma(TEAL, if dark { 0.16_f32 } else { 0.10_f32 });
                                let save_ink = p.ink_on(TEAL, save_fill);
                                let save_btn = egui::Button::new(
                                    RichText::new(save_label)
                                        .size(11.5_f32)
                                        .strong()
                                        .color(save_ink),
                                )
                                .fill(save_fill)
                                .stroke(Stroke::new(0.85_f32, save_ink.gamma_multiply(0.45_f32)))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0_f32, 23.0_f32))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add_enabled(
                                        enclosing || !self.preview_metadata.is_null(),
                                        save_btn,
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    if enclosing {
                                        do_save_member = true;
                                    } else {
                                        do_save_root = true;
                                    }
                                }
                            }

                            // Left side: Library sidebar toggle + segmented mode switcher + active file title.
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                                    if self.artifact_mode == ArtifactView::Retained {
                                        let open = self.stage.artifacts_sidebar_open;
                                        let (lib_fill, lib_ink, lib_stroke) = if open {
                                            let bg = p.panel.lerp_to_gamma(
                                                TEAL,
                                                if dark { 0.18_f32 } else { 0.11_f32 },
                                            );
                                            let fg = p.ink_on(TEAL, bg);
                                            (bg, fg, Stroke::new(0.9_f32, fg.gamma_multiply(0.55_f32)))
                                        } else {
                                            (p.field, p.muted, Stroke::new(0.8_f32, p.border))
                                        };
                                        let lib_label = if open { "▾ Library" } else { "▸ Library" };
                                        let mut rt = RichText::new(lib_label).size(11.5_f32).color(lib_ink);
                                        if open {
                                            rt = rt.strong();
                                        }
                                        let lib_btn = egui::Button::new(rt)
                                            .fill(lib_fill)
                                            .stroke(lib_stroke)
                                            .corner_radius(6)
                                            .min_size(egui::vec2(0.0_f32, 23.0_f32))
                                            .wrap_mode(egui::TextWrapMode::Extend);
                                        if ui
                                            .add(lib_btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(if open {
                                                "Hide file library sidebar"
                                            } else {
                                                "Show file library sidebar"
                                            })
                                            .clicked()
                                        {
                                            self.stage.artifacts_sidebar_open = !open;
                                        }
                                    }

                                    self.artifact_segmented_tabs(ui, p, dark);

                                    if let Some(fmt) = active_fmt {
                                        if ui.available_width() > 90.0_f32 {
                                            ribbon_divider(ui, p);
                                            compact_artifact_badge(
                                                ui,
                                                fmt.tag,
                                                fmt.color,
                                                &preview_kind,
                                            );
                                            let name_hover = if meta_path.is_empty() {
                                                format!(
                                                    "{display_name}\n{preview_kind}\n{}",
                                                    self.selected_reference
                                                )
                                            } else {
                                                format!(
                                                    "{meta_path}\n{preview_kind}\n{}",
                                                    self.selected_reference
                                                )
                                            };
                                            let meta_str = version_pill.as_deref().map(|v| {
                                                match short_sha.as_deref() {
                                                    Some(sha) => format!("{v} · {sha}"),
                                                    None => v.to_owned(),
                                                }
                                            });
                                            let meta_reserve = meta_str.as_deref().map_or(0.0_f32, |m| {
                                                egui::WidgetText::from(
                                                    RichText::new(m).monospace().size(10.0_f32),
                                                )
                                                .into_galley(
                                                    ui,
                                                    Some(egui::TextWrapMode::Extend),
                                                    f32::INFINITY,
                                                    egui::TextStyle::Small,
                                                )
                                                .size()
                                                .x
                                                    + 10.0_f32
                                            });
                                            let show_meta = meta_str.is_some()
                                                && ui.available_width() - meta_reserve >= 84.0_f32;
                                            let title_budget = (ui.available_width()
                                                - if show_meta { meta_reserve } else { 0.0_f32 }
                                                - 4.0_f32)
                                                .max(48.0_f32);
                                            let natural_w = egui::WidgetText::from(
                                                RichText::new(&display_name).strong().size(12.5_f32),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(egui::TextWrapMode::Extend),
                                                f32::INFINITY,
                                                egui::TextStyle::Body,
                                            )
                                            .size()
                                            .x
                                            .ceil()
                                                + 2.0_f32;
                                            ui.add_sized(
                                                [natural_w.min(title_budget), 18.0_f32],
                                                egui::Label::new(
                                                    RichText::new(&display_name)
                                                        .strong()
                                                        .size(12.5_f32)
                                                        .color(p.text),
                                                )
                                                .truncate()
                                                .halign(egui::Align::Min),
                                            )
                                            .on_hover_text(&name_hover);
                                            if show_meta {
                                                if let Some(m) = meta_str {
                                                    ui.label(
                                                        RichText::new(m)
                                                            .monospace()
                                                            .size(10.0_f32)
                                                            .color(p.muted),
                                                    )
                                                    .on_hover_text(&self.selected_reference);
                                                }
                                            }
                                        }
                                    }
                                },
                            );
                        });
                    });
                }
            });
        design::specimen_card_chrome(
            ui.painter(),
            bar_resp.response.rect,
            7.0_f32,
            active_fmt.map(|f| f.color),
            p,
            dark,
        );

        // Dispatch any header actions cleanly before rendering the viewport body.
        if do_pop_out {
            file_desk::request(ui.ctx(), false);
        }
        if do_save_member {
            if let Some(entry) = member {
                self.save_artifact(Some(entry));
            }
        } else if do_save_root {
            self.save_artifact(None);
        }
        if let Some(choose) = do_external {
            self.viewer.open_current_external(ui.ctx(), choose);
        }
        if do_reload {
            self.viewer.reload_current();
        }
        if do_bytes {
            self.viewer.inspect_current_bytes();
        }
        if let Some(btn_id) = do_print {
            let path = self.preview_metadata["path"]
                .as_str()
                .unwrap_or("document.html")
                .to_owned();
            let reference = self.selected_reference.clone();
            let package = self.preview_package.clone();
            self.open_print_preview(ui.ctx(), &reference, &path, package, Some(btn_id));
        }
        if do_copy_ref {
            ui.ctx().copy_text(self.selected_reference.clone());
            self.notice = "Reference copied".into();
        }
        if do_history {
            let r = self.selected_reference.clone();
            self.open_file_history(ui.ctx(), &r);
        }
        if do_feedback {
            self.asset_feedback.open(
                ui.ctx(),
                &self.root,
                &self.selected_reference,
                &self.work,
            );
        }
        if do_measure_mesh {
            self.mesh_profile.open(
                ui.ctx(),
                &self.root,
                &self.operator,
                &self.selected_reference,
                &self.work,
                None,
                self.preview_package.clone(),
            );
        }
        if do_render_scad {
            self.dialog = Some(Dialog::Render(super::render::RenderDialog::new(
                &meta_path,
                &self.selected_reference,
            )));
        }
        if do_mount_cmd {
            self.command_bench.mount(&self.selected_reference, &meta_path);
        }
        if do_find_doc {
            self.library_search.document(self.selected_reference.clone());
        }
        if do_cmd_receipts {
            let command = self.command_bench.locate(self.selected_reference.clone());
            self.command(ui.ctx(), command);
        }
        if do_registrations {
            self.library_search.registrations(
                ui.ctx(),
                &self.root,
                self.selected_reference.clone(),
            );
        }
        if do_pkg_reviews {
            let delivery = self
                .selected_reference
                .starts_with("delivery:")
                .then_some(self.selected_reference.as_str());
            self.package_reviews
                .open(ui.ctx(), &self.root, &self.work, delivery);
        }

        self.artifact_body(ui, compact, edition_note.as_deref());
    }

    fn artifact_segmented_tabs(&mut self, ui: &mut Ui, p: theme::Palette, dark: bool) {
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(0.75_f32, p.hairline))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0_f32;
                    ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 2.0_f32);
                    let tabs = [
                        (ArtifactView::Retained, "Project files"),
                        (ArtifactView::Editions, "Issued editions"),
                        (ArtifactView::Workspace, "Workspace files"),
                    ];
                    for (mode, label) in tabs {
                        let active = self.artifact_mode == mode;
                        let fill = if active {
                            p.panel.lerp_to_gamma(
                                p.accent,
                                if dark { 0.14_f32 } else { 0.08_f32 },
                            )
                        } else {
                            Color32::TRANSPARENT
                        };
                        let ink = if active { p.text } else { p.muted };
                        let stroke = if active {
                            Stroke::new(0.75_f32, p.border)
                        } else {
                            Stroke::NONE
                        };
                        let mut text = RichText::new(label).size(11.5_f32).color(ink);
                        if active {
                            text = text.strong();
                        }
                        let btn = egui::Button::new(text)
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(4)
                            .min_size(egui::vec2(0.0_f32, 20.0_f32))
                            .wrap_mode(egui::TextWrapMode::Extend);
                        if ui
                            .add(btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                            && !active
                        {
                            match mode {
                                ArtifactView::Retained => {
                                    self.artifact_mode = ArtifactView::Retained;
                                }
                                ArtifactView::Editions => {
                                    self.browse_editions();
                                }
                                ArtifactView::Workspace => {
                                    self.artifact_mode = ArtifactView::Workspace;
                                    self.files.workspace_mode();
                                }
                            }
                        }
                    }
                });
            });
    }

    fn artifact_utility_button(&mut self, ui: &mut Ui, index: usize) {
        match index {
            0 => {
                if ui
                    .add(
                        egui::Button::new("Package reviews…")
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    let delivery = self
                        .selected_reference
                        .starts_with("delivery:")
                        .then_some(self.selected_reference.as_str());
                    self.package_reviews
                        .open(ui.ctx(), &self.root, &self.work, delivery);
                }
            }
            1 => {
                if ui
                    .add(
                        egui::Button::new("Search library…").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    self.library_search.catalogue(self.asset_filter.clone());
                }
            }
            2 => {
                egui::containers::menu::MenuButton::new("Open reference")
                    .config(
                        egui::containers::menu::MenuConfig::new()
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    )
                    .ui(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.reference_input)
                                .hint_text("asset:…@revision or object:…")
                                .desired_width(330.0_f32),
                        );
                        if ui.button("Open exact resource").clicked() {
                            let reference = self.reference_input.trim().to_owned();
                            self.open_resource(ui.ctx(), reference);
                            ui.close();
                        }
                    });
            }
            3 => {
                if ui
                    .add(
                        egui::Button::new("Command bench…").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    self.command_bench.open = true;
                }
            }
            4 => {
                let has_issue = self
                    .records("deliveries")
                    .iter()
                    .any(|d| self.work.is_empty() || d["body"]["work"] == self.work);
                if ui
                    .add_enabled(
                        has_issue,
                        egui::Button::new("Export deliveries…")
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_disabled_hover_text("No issued deliveries in this selection.")
                    .clicked()
                {
                    self.export_deliveries();
                }
            }
            _ => {}
        }
    }
    fn artifact_body(&mut self, ui: &mut Ui, compact: bool, edition_note: Option<&str>) {
        ui.add_space(if compact { 4.0_f32 } else { 6.0_f32 });
        if self.artifact_mode == ArtifactView::Editions {
            self.edition_library(ui);
            return;
        }
        if self.artifact_mode == ArtifactView::Workspace {
            let directory = self.snapshot.directory.clone();
            if directory.as_os_str().is_empty() {
                ui.weak("The workspace location is unavailable.");
            } else {
                self.files
                    .ui(ui, &directory, "editable-workspace-files", None);
            }
            return;
        }
        if compact {
            if self.selected_reference.is_empty() {
                self.retained_library(ui);
                return;
            }
        } else if self.stage.artifacts_sidebar_open {
            egui::SidePanel::left("retained-artifact-list")
                .resizable(true)
                .show_separator_line(false)
                .default_width(255.0_f32)
                .width_range(190.0_f32..=420.0_f32)
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: 0,
                    right: 8,
                    top: 2,
                    bottom: 4,
                }))
                .show_inside(ui, |ui| self.retained_library(ui));
        }
        let vp_p = theme::palette(ui);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(vp_p.field)
                    .stroke(Stroke::new(1.0_f32, vp_p.border))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    }),
            )
            .show_inside(ui, |ui| {
                if self.preview_pending {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label("Loading exact retained bytes…");
                        if self.selected_reference.starts_with("asset:")
                            && ui.small_button("File history…").clicked()
                        {
                            self.open_file_history(ui.ctx(), &self.selected_reference.clone());
                        }
                    });
                } else if self.selected_reference.is_empty() {
                    self.artifact_empty_breakdown(ui);
                } else {
                    if let Some(edition) = edition_note {
                        let revision = self
                            .selected_reference
                            .rsplit_once('@')
                            .map_or("?", |(_, n)| n);
                        ui.small(format!(
                            "Verified attachment · File revision {revision} · {edition}"
                        ))
                        .on_hover_text(&self.selected_reference);
                        ui.add_space(4.0_f32);
                    }
                    self.viewer.embedded_ui(ui);
                }
            });
    }
    fn artifact_empty_breakdown(&mut self, ui: &mut Ui) {
        struct SpecimenCard {
            reference: String,
            path: String,
            folder: String,
            filename: String,
            ext_tag: &'static str,
            ext_col: Color32,
            ext_hover: String,
            author_id: String,
            author_name: String,
            owner_name: String,
            author_is_persona: bool,
            work_id: String,
            work_label: String,
            size_label: String,
            revision: Option<u64>,
            created: i64,
            meta_line: String,
        }

        let mut active_files = 0usize;
        let mut retired_files = 0usize;
        let mut in_scope_total = 0usize;
        let mut top_folders: BTreeSet<String> = BTreeSet::new();
        let mut formats_seen: BTreeSet<&'static str> = BTreeSet::new();
        let mut specimens: Vec<SpecimenCard> = Vec::with_capacity(12);

        let raw_filter = self.asset_filter.trim();
        let filter_lower = raw_filter.to_ascii_lowercase();
        let type_filter = filter_lower.strip_prefix("type:");
        let active_dir = self.artifact_folders.directory.trim_matches('/');
        let show_work = self.home_index.activities.len() > 1 && self.asset_work.is_empty();

        for asset in &self.snapshot.assets {
            let b = &asset["body"];
            if (!self.asset_owner.is_empty() && b["owner"] != self.asset_owner)
                || (!self.asset_work.is_empty() && b["work"] != self.asset_work)
            {
                continue;
            }
            let is_retired = b["retired"] == true;
            if is_retired {
                retired_files += 1;
                if !self.retired_assets {
                    continue;
                }
            } else {
                if asset["current"] == false {
                    continue;
                }
                active_files += 1;
                let path = s(b, "path");
                let (folder, _) = ai_personas::library_folders::split(path);
                if let Some(root_folder) = folder.split('/').next().filter(|seg| !seg.is_empty()) {
                    top_folders.insert(root_folder.to_owned());
                }
                let media = s(asset, "media");
                let fmt = probe_badge(path, (!media.is_empty()).then_some(media));
                formats_seen.insert(fmt.tag);
                if self.retired_assets {
                    continue;
                }
            }

            let path = s(b, "path");
            let (folder, filename) = ai_personas::library_folders::split(path);
            if !active_dir.is_empty() {
                let in_dir = folder == active_dir
                    || folder
                        .strip_prefix(active_dir)
                        .is_some_and(|rest| rest.starts_with('/'));
                if !in_dir {
                    continue;
                }
            }

            let ext_lower = std::path::Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let media = s(asset, "media");
            let fmt = probe_badge(path, (!media.is_empty()).then_some(media));
            let (badge_tag, badge_col) = (fmt.tag, fmt.color);

            if let Some(wanted) = type_filter {
                if !badge_tag.eq_ignore_ascii_case(wanted)
                    && !fmt.discipline.eq_ignore_ascii_case(wanted)
                {
                    continue;
                }
            } else if !filter_lower.is_empty() && !filter_lower.starts_with("disc:") {
                let path_hit = path.to_ascii_lowercase().contains(&filter_lower);
                let cue_hit = b["cues"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|c| c.to_ascii_lowercase().contains(&filter_lower));
                let media_hit = s(asset, "media")
                    .to_ascii_lowercase()
                    .contains(&filter_lower);
                if !path_hit && !cue_hit && !media_hit {
                    continue;
                }
            }

            in_scope_total += 1;
            if specimens.len() >= 12 {
                continue;
            }

            let owner = s(b, "owner");
            let author = b["last_content_author"]
                .as_str()
                .filter(|a| !a.is_empty())
                .unwrap_or(owner);
            let author_is_persona = self.is_persona(author);
            let author_name = if author.is_empty() {
                "Unattributed".to_owned()
            } else {
                self.label(author).to_owned()
            };
            let owner_name = if owner.is_empty() || owner == author {
                String::new()
            } else {
                self.label(owner).to_owned()
            };
            let work_id = s(b, "work").to_owned();
            let work_label = if show_work && !work_id.is_empty() {
                widgets::short_text(&self.work_name(&work_id), 28)
            } else {
                String::new()
            };
            let cue_summary = b["cues"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .take(2)
                .collect::<Vec<_>>()
                .join(" · ");
            let media = s(asset, "media");
            let meta_line = if !cue_summary.is_empty() {
                excerpt(&cue_summary, 96)
            } else if !media.is_empty() {
                media.to_owned()
            } else {
                String::new()
            };
            let ext_hover = if ext_lower.is_empty() {
                fmt.display_name.to_owned()
            } else {
                format!(".{ext_lower} · {}", fmt.display_name)
            };

            specimens.push(SpecimenCard {
                reference: s(asset, "reference").to_owned(),
                path: path.to_owned(),
                folder: folder.to_owned(),
                filename: filename.to_owned(),
                ext_tag: badge_tag,
                ext_col: badge_col,
                ext_hover,
                author_id: author.to_owned(),
                author_name,
                owner_name,
                author_is_persona,
                work_id,
                work_label,
                size_label: asset_size(asset),
                revision: asset["revision"].as_u64(),
                created: asset["created"].as_i64().unwrap_or(0),
                meta_line,
            });
        }

        let scope_note = match (!self.asset_work.is_empty(), !self.asset_owner.is_empty()) {
            (true, true) => Some(format!(
                "{} · {}",
                widgets::short_text(&self.work_name(&self.asset_work), 32),
                self.label(&self.asset_owner)
            )),
            (true, false) => Some(widgets::short_text(&self.work_name(&self.asset_work), 40)),
            (false, true) => Some(self.label(&self.asset_owner).to_owned()),
            (false, false) => None,
        };

        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let mut clear_filter = false;
        let mut clear_dir = false;
        let mut show_active = false;
        let mut open_ref: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("artifact-empty-breakdown")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(10.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    theme::glyph(ui, Icon::Files, palette.ink(theme::ACCENT));
                    eyebrow(ui, "IN-SCOPE ARTIFACT SPECIMENS");
                    if let Some(scope) = &scope_note {
                        ui.weak("·");
                        ui.label(RichText::new(scope).size(11.5_f32).color(palette.muted));
                    }
                    if !active_dir.is_empty() {
                        ui.weak("·");
                        ui.label(
                            RichText::new(format!("{active_dir}/"))
                                .monospace()
                                .size(11.0_f32)
                                .color(palette.ink(TEAL)),
                        );
                        if ui.small_button("All folders").clicked() {
                            clear_dir = true;
                        }
                    }
                    if self.retired_assets {
                        theme::badge(ui, "Viewing retired", palette.muted);
                        if ui.small_button("Show active").clicked() {
                            show_active = true;
                        }
                    }
                    if !raw_filter.is_empty() {
                        theme::badge(ui, raw_filter, palette.accent);
                        if ui.small_button("Clear filter").clicked() {
                            clear_filter = true;
                        }
                    }
                });
                ui.add_space(2.0_f32);
                ui.label(design::display("Select an artifact", 26.0_f32).color(palette.text));

                // Quiet borderless factual summary (zero SaaS stat boxes, zero duplicated filter chrome).
                let mut summary_parts = vec![counted(active_files as u64, "active file", "active files")];
                if !top_folders.is_empty() {
                    summary_parts.push(counted(top_folders.len() as u64, "folder", "folders"));
                }
                if !formats_seen.is_empty() {
                    summary_parts.push(counted(formats_seen.len() as u64, "format", "formats"));
                }
                if retired_files > 0 {
                    summary_parts.push(format!("{} retired", number(retired_files as u64)));
                }
                ui.label(
                    RichText::new(format!(
                        "{} — open any specimen below to inspect exact bytes, version history, and provenance.",
                        summary_parts.join(" · ")
                    ))
                    .size(12.5_f32)
                    .color(palette.muted),
                );
                ui.add_space(12.0_f32);

                if specimens.is_empty() {
                    egui::Frame::new()
                        .fill(palette.panel)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(7)
                        .inner_margin(14)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(620.0_f32));
                            if !raw_filter.is_empty() || !active_dir.is_empty() || self.retired_assets {
                                ui.label("No artifacts match the active scope or filter.");
                            } else {
                                ui.weak(
                                    "Retained files created or imported in this workspace will appear here.",
                                );
                            }
                        });
                    return;
                }

                let max_grid_w = ui.available_width().min(860.0_f32);
                let cols = if max_grid_w >= 540.0_f32 { 2usize } else { 1usize };
                let col_gap = 10.0_f32;
                let card_w = ((max_grid_w - col_gap * (cols.saturating_sub(1)) as f32)
                    / cols as f32)
                    .max(220.0_f32)
                    .floor();

                for row in specimens.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = col_gap;
                        for card in row {
                            let id = ui.make_persistent_id(("artifact-specimen-card", &card.reference));
                            let hovered = ui
                                .ctx()
                                .read_response(id)
                                .is_some_and(|r| r.hovered() || r.has_focus());
                            let card_fill = if hovered { palette.hover } else { palette.panel };
                            let card_border = if hovered {
                                palette.border.lerp_to_gamma(palette.accent, 0.55_f32)
                            } else {
                                palette.border
                            };

                            let frame_resp = egui::Frame::new()
                                .fill(card_fill)
                                .stroke(Stroke::new(if hovered { 1.1_f32 } else { 0.9_f32 }, card_border))
                                .corner_radius(7)
                                .inner_margin(egui::Margin::symmetric(11, 9))
                                .show(ui, |ui| {
                                    ui.set_width((card_w - 22.0_f32).max(190.0_f32));
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 5.0_f32;

                                        // Row 1: Extension badge + bold filename | right: vN · size
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                                            let meta_right = match card.revision {
                                                Some(v) => format!("v{v} · {}", card.size_label),
                                                None => card.size_label.clone(),
                                            };
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&meta_right)
                                                                .monospace()
                                                                .size(10.0_f32)
                                                                .color(palette.muted),
                                                        )
                                                        .wrap_mode(egui::TextWrapMode::Extend)
                                                        .selectable(false),
                                                    );
                                                    let left_w = ui.available_width().max(60.0_f32);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(left_w, 19.0_f32),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_max_width(left_w);
                                                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                            compact_artifact_badge(
                                                                ui,
                                                                card.ext_tag,
                                                                card.ext_col,
                                                                &card.ext_hover,
                                                            );
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(&card.filename)
                                                                        .size(13.0_f32)
                                                                        .strong()
                                                                        .color(palette.text),
                                                                )
                                                                .truncate()
                                                                .selectable(false),
                                                            );
                                                        },
                                                    );
                                                },
                                            );
                                        });

                                        // Row 2: Folder / scope path + recorded cue/media detail
                                        let loc = if card.folder.is_empty() {
                                            "Library root".to_owned()
                                        } else {
                                            format!("{}/", card.folder)
                                        };
                                        let sub_line = if !card.work_label.is_empty() {
                                            format!("{loc}  ·  {}", card.work_label)
                                        } else {
                                            loc
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&sub_line)
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(palette.muted),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        if !card.meta_line.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&card.meta_line)
                                                        .size(11.5_f32)
                                                        .color(palette.muted),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            );
                                        }

                                        // Row 3: 18px author Astrolabe (or operator crest) + attribution | right: timestamp
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                            let stamp = if card.created > 0 {
                                                let ts = time_label(card.created);
                                                ts.get(..5).unwrap_or(ts.as_str()).to_owned()
                                            } else {
                                                String::new()
                                            };
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if !stamp.is_empty() {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(format!("{stamp} UTC"))
                                                                    .monospace()
                                                                    .size(10.0_f32)
                                                                    .color(palette.muted),
                                                            )
                                                            .wrap_mode(egui::TextWrapMode::Extend)
                                                            .selectable(false),
                                                        );
                                                    }
                                                    let left_w = ui.available_width().max(60.0_f32);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(left_w, 19.0_f32),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_max_width(left_w);
                                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                                            if card.author_is_persona {
                                                                let (sig_rect, _) = ui.allocate_exact_size(
                                                                    egui::Vec2::splat(18.0_f32),
                                                                    egui::Sense::hover(),
                                                                );
                                                                let wf = (!card.work_id.is_empty())
                                                                    .then_some(card.work_id.as_str())
                                                                    .or_else(|| {
                                                                        (!self.work.is_empty())
                                                                            .then_some(self.work.as_str())
                                                                    });
                                                                self.paint_persona_sigil(
                                                                    ui,
                                                                    sig_rect,
                                                                    &card.author_id,
                                                                    wf,
                                                                );
                                                            } else if !card.author_id.is_empty() {
                                                                theme::glyph(ui, Icon::People, palette.muted);
                                                            }
                                                            let author_col = if card.author_is_persona {
                                                                palette.ink_on(
                                                                    self.color(&card.author_id),
                                                                    card_fill,
                                                                )
                                                            } else {
                                                                palette.muted
                                                            };
                                                            let credit = if card.owner_name.is_empty() {
                                                                card.author_name.clone()
                                                            } else {
                                                                format!(
                                                                    "{} · owner {}",
                                                                    card.author_name,
                                                                    card.owner_name
                                                                )
                                                            };
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(credit)
                                                                        .size(11.5_f32)
                                                                        .color(author_col),
                                                                )
                                                                .truncate()
                                                                .selectable(false),
                                                            );
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    });
                                });

                            design::specimen_card_chrome(
                                ui.painter(),
                                frame_resp.response.rect,
                                7.0_f32,
                                None,
                                palette,
                                dark,
                            );
                            let resp = ui
                                .interact(frame_resp.response.rect, id, egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}\n{}\nClick to inspect exact retained artifact",
                                    card.path, card.reference
                                ));
                            if resp.has_focus() {
                                ui.painter().rect_stroke(
                                    frame_resp.response.rect,
                                    7.0_f32,
                                    Stroke::new(1.5_f32, palette.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if resp.clicked() {
                                open_ref = Some(card.reference.clone());
                            }
                        }
                    });
                    ui.add_space(8.0_f32);
                }

                if in_scope_total > specimens.len() {
                    ui.add_space(2.0_f32);
                    ui.label(
                        RichText::new(format!(
                            "Showing {} most recent of {} in-scope artifacts — use Files or press Ctrl+F to search workspace text (Ctrl+K for quick jump).",
                            specimens.len(),
                            number(in_scope_total as u64)
                        ))
                        .size(11.5_f32)
                        .color(palette.muted),
                    );
                }
            });

        if show_active {
            self.retired_assets = false;
            self.artifact_folders.directory.clear();
        }
        if clear_dir {
            self.artifact_folders.directory.clear();
        }
        if clear_filter {
            self.asset_filter.clear();
        }
        if let Some(reference) = open_ref {
            self.open_resource(ui.ctx(), reference);
        }
    }
}
