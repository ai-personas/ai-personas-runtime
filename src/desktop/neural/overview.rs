use super::*;

fn is_display_safe(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii()
            || matches!(
                c,
                '“' | '”' | '‘' | '’' | '—' | '–' | '…' | '·' | '•' | '×' | '÷' | '°' | '−'
                    | 'À'..='Ö'
                    | 'Ø'..='ö'
                    | 'ø'..='ÿ'
            )
    })
}

fn safe_display(text: &str, size: f32, color: Color32) -> RichText {
    if is_display_safe(text) {
        design::display(text, size).color(color)
    } else {
        RichText::new(text)
            .size((size * 0.88_f32).max(13.0_f32))
            .strong()
            .color(color)
    }
}

fn paint_human_crest(ui: &Ui, rect: egui::Rect, accent: Color32, active: bool) {
    let size = rect.width().min(rect.height());
    if !(size.is_finite() && size > 1.0_f32) {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(accent);
    let center = rect.center();
    let r = size * 0.5_f32;
    let painter = ui.painter();
    painter.circle_filled(center, r, widgets::dual_wash(p, dark, accent));
    let ring_alpha = if active { 0.72_f32 } else { 0.44_f32 };
    painter.circle_stroke(
        center,
        (r - 0.5_f32).max(1.0_f32),
        Stroke::new(1.0_f32, ink.gamma_multiply(ring_alpha)),
    );
    theme::paint_icon(painter, rect.shrink(size * 0.23_f32), Icon::People, ink);
}

fn paint_overview_spectrum(ui: &mut Ui, segments: &[(usize, Color32, &str)], height: f32) {
    let total: usize = segments.iter().map(|(n, _, _)| *n).sum();
    if total == 0 {
        return;
    }
    let width = ui.available_width().max(48.0_f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let painter = ui.painter();
    let rounding = (height * 0.5_f32).round().clamp(2.0_f32, 5.0_f32) as u8;
    painter.rect_filled(rect, rounding, p.plinth);
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(0.75_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(1.0_f32);
    if inner.width() > 2.0_f32 && inner.height() > 1.0_f32 {
        let active_segs: Vec<(usize, Color32, &str)> = segments
            .iter()
            .copied()
            .filter(|(n, _, _)| *n > 0)
            .collect();
        let gap = 1.5_f32;
        let total_gap = gap * (active_segs.len().saturating_sub(1) as f32);
        let usable_w = (inner.width() - total_gap).max(1.0_f32);
        let mut cursor_x = inner.left();
        let inner_r = rounding.saturating_sub(1);
        for (idx, &(count, col, _)) in active_segs.iter().enumerate() {
            let is_first = idx == 0;
            let is_last = idx + 1 == active_segs.len();
            let seg_w = if is_last {
                (inner.right() - cursor_x).max(2.0_f32)
            } else {
                ((count as f32 / total as f32) * usable_w).max(4.0_f32)
            };
            let x1 = (cursor_x + seg_w).min(inner.right());
            let seg_rect = egui::Rect::from_min_max(
                egui::pos2(cursor_x, inner.top()),
                egui::pos2(x1, inner.bottom()),
            );
            let fill = p
                .ink(col)
                .gamma_multiply(if dark { 0.90_f32 } else { 0.85_f32 });
            let corners = egui::CornerRadius {
                nw: if is_first { inner_r } else { 0 },
                sw: if is_first { inner_r } else { 0 },
                ne: if is_last { inner_r } else { 0 },
                se: if is_last { inner_r } else { 0 },
            };
            painter.rect_filled(seg_rect, corners, fill);
            cursor_x = x1 + gap;
        }
    }
    let tip = segments
        .iter()
        .map(|(n, _, label)| {
            let pct = ((*n as f64) * 100.0_f64 / (total as f64)).round() as u64;
            format!("{label}: {n} ({pct}%)")
        })
        .collect::<Vec<_>>()
        .join("\n");
    resp.on_hover_text(tip);
}

fn command_jump_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    badge: Option<&str>,
    accent: Color32,
    hint: &str,
) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let base_fill = widgets::dual_wash(p, dark, accent);
    let pill_fill = p
        .plinth
        .lerp_to_gamma(accent, if dark { 0.18_f32 } else { 0.12_f32 });
    let ink = p.ink_on(accent, base_fill);
    let pill_ink = p.ink_on(accent, pill_fill);
    let pad = egui::vec2(8.0_f32, 4.0_f32);
    let icon_sz = 13.0_f32;
    let gap = 5.0_f32;
    let lbl_galley = egui::WidgetText::from(
        RichText::new(label)
            .size(12.5_f32)
            .strong()
            .color(p.text),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let badge_galley = badge.filter(|b| !b.is_empty()).map(|b| {
        egui::WidgetText::from(
            RichText::new(b)
                .monospace()
                .size(10.5_f32)
                .strong()
                .color(pill_ink),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        )
    });
    let badge_w = badge_galley
        .as_ref()
        .map_or(0.0_f32, |g| gap + g.size().x + 8.0_f32);
    let total_w = pad.x * 2.0_f32 + icon_sz + gap + lbl_galley.size().x + badge_w;
    let total_h = (lbl_galley.size().y.max(icon_sz) + pad.y * 2.0_f32).max(26.0_f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if hovered {
        p.hover
            .lerp_to_gamma(accent, if dark { 0.16_f32 } else { 0.10_f32 })
    } else {
        base_fill
    };
    let active_ink = p.ink_on(accent, fill);
    let (border_w, border) = if resp.has_focus() {
        (1.5_f32, active_ink)
    } else if resp.hovered() {
        (0.95_f32, active_ink.gamma_multiply(0.75_f32))
    } else {
        (0.85_f32, widgets::dual_border(p, dark, accent))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6, fill);
    painter.rect_stroke(
        rect,
        6,
        Stroke::new(border_w, border),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.left() + pad.x;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(x + icon_sz * 0.5_f32, rect.center().y),
        egui::Vec2::splat(icon_sz),
    );
    theme::paint_icon(painter, icon_rect, icon, active_ink);
    x += icon_sz + gap;

    let lbl_y = rect.center().y - lbl_galley.size().y * 0.5_f32;
    let lbl_w = lbl_galley.size().x;
    painter.galley(egui::pos2(x, lbl_y), lbl_galley, p.text);
    x += lbl_w;

    if let Some(bg) = badge_galley {
        x += gap;
        let bg_size = bg.size();
        let pill_w = bg_size.x + 8.0_f32;
        let pill_h = (bg_size.y + 2.0_f32).max(16.0_f32);
        let pill_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - pill_h * 0.5_f32),
            egui::vec2(pill_w, pill_h),
        );
        painter.rect_filled(pill_rect, 4, pill_fill);
        painter.rect_stroke(
            pill_rect,
            4,
            Stroke::new(0.65_f32, ink.gamma_multiply(0.35_f32)),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                pill_rect.center().x - bg_size.x * 0.5_f32,
                pill_rect.center().y - bg_size.y * 0.5_f32,
            ),
            bg,
            pill_ink,
        );
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}

pub(super) fn repeated_file_names(files: &[Value]) -> BTreeSet<&str> {
    let mut seen = BTreeMap::new();
    let mut repeated = BTreeSet::new();
    for file in files {
        let (Some(name), Some(reference)) = (file["name"].as_str(), file["reference"].as_str()) else {
            continue;
        };
        if seen
            .insert(name, reference)
            .is_some_and(|prior| prior != reference)
        {
            repeated.insert(name);
        }
    }
    repeated
}

pub(super) fn source_file_link(
    ui: &mut Ui,
    file: &Value,
    source: &str,
    repeated: &BTreeSet<&str>,
) -> Option<(String, String)> {
    let name = file["name"].as_str()?;
    let reference = file["reference"].as_str()?;
    let p = theme::palette(ui);
    let (tag, tag_color) = widgets::format_pill(name);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        theme::glyph(ui, Icon::Files, p.ink(tag_color));
        theme::badge(ui, tag, tag_color);
        let prev_wrap = ui.style().wrap_mode;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let link = ui
            .link(name)
            .on_hover_text(format!("{name}\n{reference}\n{source}"));
        ui.style_mut().wrap_mode = prev_wrap;
        if let Some(bytes) = file["bytes"].as_u64() {
            ui.small(size(bytes))
                .on_hover_text(counted(bytes, "byte", "bytes"));
        }
        if repeated.contains(name) {
            if let Some(digest) = reference.strip_prefix("object:").and_then(|s| s.get(..10)) {
                ui.weak(digest).on_hover_text(reference);
            }
        }
        link.clicked().then(|| (reference.to_owned(), name.to_owned()))
    })
    .inner
}

pub(super) fn source_file_links(
    ui: &mut Ui,
    files: &Value,
    source: &str,
) -> Option<(String, String)> {
    let files = files.as_array()?;
    let repeated = repeated_file_names(files);
    let mut selected = None;
    for (index, file) in files.iter().enumerate() {
        ui.push_id((source, index), |ui| {
            if let Some(file) = source_file_link(ui, file, source, &repeated) {
                selected = Some(file);
            }
        });
    }
    selected
}

impl App {
    pub(super) fn source_file_links(&mut self, ui: &mut Ui, files: &Value, source: &str) {
        if let Some((reference, name)) = source_file_links(ui, files, source) {
            self.open_named_resource(ui.ctx(), reference, Some((source.to_owned(), name)));
        }
    }

    pub(super) fn activity_overview(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        if self.work.is_empty() {
            let empty_card = egui::Frame::new()
                .fill(p.header)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(18, 16))
                .shadow(widgets::folio_shadow(dark))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        theme::glyph(ui, Icon::Task, p.ink(TEAL));
                        eyebrow(ui, "WORK BRIEF  /  GET STARTED");
                    });
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(safe_display("Your workspace", 26.0_f32, p.text)).wrap(),
                    );
                    ui.add_space(3.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Start an activity with a need and choose the first persona to contact.",
                            )
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.0_f32);
                    if ui.add(theme::primary("Create an activity…")).clicked() {
                        self.dialog = Some(Dialog::activity(false));
                    }
                });
            design::specimen_card_chrome(
                ui.painter(),
                empty_card.response.rect,
                10.0_f32,
                Some(TEAL),
                p,
                dark,
            );
            return;
        }

        let brief = self.task_title().to_owned();
        let record = self
            .records("work")
            .iter()
            .find(|r| r["body"]["id"] == self.work)
            .cloned()
            .unwrap_or_default();
        let active = self
            .snapshot
            .active
            .iter()
            .filter(|c| {
                c["work"] == self.work && self.runner_observation.has_worker(&self.work, s(c, "actor"))
            })
            .count();
        let ended = record["body"]["phase"] == "dissolved";
        let focus_files = self.live_board.take_files_focus();
        let original_files = record["body"]["materials"]
            .as_array()
            .is_some_and(|files| !files.is_empty());
        let social = record["body"]["kind"] == "social";

        // Gather real activity telemetry once for the above-the-fold command strip
        let mut open_requests_count = 0usize;
        let mut first_request_id: Option<String> = None;
        for r in self.records("human_requests") {
            if r["body"]["work"] == self.work
                && matches!(s(&r["body"], "state"), "open" | "in_progress")
            {
                if first_request_id.is_none() {
                    first_request_id = Some(s(&r["reference"], "id").to_owned());
                }
                open_requests_count += 1;
            }
        }
        let active_human_roles = self
            .records("human_task_roles")
            .iter()
            .filter(|r| r["body"]["work"] == self.work && r["body"]["state"] == "active")
            .count();
        let deliveries = self.delivered_packages(|body| body["work"] == self.work);
        let work_scope = format!("work:{}", self.work);
        let member_ids: BTreeSet<&str> = self
            .records("participation")
            .iter()
            .filter(|r| r["body"]["work"] == self.work)
            .filter_map(|r| r["body"]["persona"].as_str())
            .filter(|pid| !pid.is_empty())
            .collect();
        let paused_count = self
            .records("controls")
            .iter()
            .filter(|c| {
                if c["state"] == "running" {
                    return false;
                }
                let scope = s(c, "scope");
                if scope.starts_with("job:") {
                    return false;
                }
                scope == "global"
                    || scope == "admission"
                    || scope == work_scope
                    || scope
                        .strip_prefix("persona:")
                        .is_some_and(|pid| member_ids.contains(pid))
            })
            .count();
        let mut unreviewed_deliveries = 0usize;
        let mut first_unreviewed_delivery: Option<String> = None;
        for d in &deliveries {
            let href = inbox::handle(d);
            let review = &self.snapshot.status["delivery_reviews"][&href];
            if review["decision_count"].as_u64().unwrap_or(0) == 0
                && review["accepted"].as_bool().is_none()
            {
                if first_unreviewed_delivery.is_none() {
                    first_unreviewed_delivery = Some(href);
                }
                unreviewed_deliveries += 1;
            }
        }
        let urgent_human = open_requests_count + paused_count;

        let mut outcomes_gap = 0usize;
        let mut outcomes_active = 0usize;
        let mut outcomes_complete = 0usize;
        let mut owned_outcomes: BTreeMap<String, usize> = BTreeMap::new();
        for o in self.records("outcomes") {
            if o["body"]["work"] != self.work {
                continue;
            }
            let o_ref = inbox::handle(o);
            let own_state = s(&self.snapshot.status["outcome_ownership"][&o_ref], "state");
            match own_state {
                "claimed_complete" => outcomes_complete += 1,
                "ready_owner" | "waiting_owner" => outcomes_active += 1,
                _ => outcomes_gap += 1,
            }
            let owner = s(&o["body"], "owner");
            if !owner.is_empty() {
                *owned_outcomes.entry(owner.to_owned()).or_insert(0) += 1;
            }
        }
        let outcomes_total = outcomes_gap + outcomes_active + outcomes_complete;
        let mut owned_deliveries: BTreeMap<String, usize> = BTreeMap::new();
        for d in &deliveries {
            let owner = s(&d["body"], "owner");
            if !owner.is_empty() {
                *owned_deliveries.entry(owner.to_owned()).or_insert(0) += 1;
            }
        }

        let mut jump_live = false;
        let mut jump_responsibilities = false;
        let mut jump_agreements = false;
        let mut jump_deliveries = false;
        let mut open_first_unreviewed = false;
        let mut open_first_request = false;
        let mut jump_inbox = false;

        let hero_accent = if urgent_human > 0 {
            theme::ACCENT
        } else if ended {
            p.muted
        } else {
            TEAL
        };
        let hero = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(egui::Margin {
                left: 16,
                right: 14,
                top: 10,
                bottom: 10,
            })
            .shadow(widgets::folio_shadow(dark))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                    theme::glyph(
                        ui,
                        if social {
                            Icon::Conversation
                        } else {
                            Icon::Task
                        },
                        p.ink(TEAL),
                    );
                    eyebrow(
                        ui,
                        if social {
                            "Social activity"
                        } else {
                            "Current activity"
                        },
                    );
                    if ended {
                        theme::badge(ui, "Ended", p.muted);
                    } else if active > 0 {
                        theme::badge(ui, &format!("{active} working now"), TEAL);
                    } else {
                        theme::badge(ui, "Open", theme::GREEN);
                    }
                    // Human vs Autonomous clarity readout matching W1/W2/W5 scoped urgent contract
                    let (crest_r, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(17.0_f32), egui::Sense::hover());
                    if urgent_human > 0 {
                        paint_human_crest(ui, crest_r, theme::ACCENT, true);
                        let req_btn = egui::Button::new(
                            RichText::new(counted(
                                urgent_human as u64,
                                "needs you",
                                "need you",
                            ))
                            .size(11.5_f32)
                            .strong()
                            .color(p.ink(theme::ACCENT)),
                        )
                        .small()
                        .fill(widgets::dual_wash(p, dark, theme::ACCENT))
                        .stroke(Stroke::new(
                            0.75_f32,
                            widgets::dual_border(p, dark, theme::ACCENT),
                        ))
                        .corner_radius(5);
                        let tip = format!(
                            "{} · {}",
                            counted(open_requests_count as u64, "open request", "open requests"),
                            counted(paused_count as u64, "paused hold", "paused holds"),
                        );
                        if ui.add(req_btn).on_hover_text(tip).clicked() {
                            if open_requests_count > 0 {
                                open_first_request = true;
                            } else {
                                jump_inbox = true;
                            }
                        }
                    } else if unreviewed_deliveries > 0 {
                        paint_human_crest(ui, crest_r, theme::BLUE, true);
                        let rev_btn = egui::Button::new(
                            RichText::new(format!(
                                "{} awaiting review",
                                counted(unreviewed_deliveries as u64, "delivery", "deliveries")
                            ))
                            .size(11.5_f32)
                            .strong()
                            .color(p.ink(theme::BLUE)),
                        )
                        .small()
                        .fill(widgets::dual_wash(p, dark, theme::BLUE))
                        .stroke(Stroke::new(
                            0.75_f32,
                            widgets::dual_border(p, dark, theme::BLUE),
                        ))
                        .corner_radius(5);
                        if ui
                            .add(rev_btn)
                            .on_hover_text("No urgent blockers · Review unreviewed delivery")
                            .clicked()
                        {
                            open_first_unreviewed = true;
                        }
                    } else if active_human_roles > 0 {
                        paint_human_crest(ui, crest_r, theme::BLUE, true);
                        compact_pill(
                            ui,
                            &format!(
                                "{} · no human blockers",
                                counted(active_human_roles as u64, "human role", "human roles")
                            ),
                            theme::BLUE,
                            false,
                            "Active human operator roles declared on this activity",
                        );
                    } else {
                        paint_human_crest(ui, crest_r, TEAL, false);
                        compact_pill(
                            ui,
                            "Autonomous run · no human blockers",
                            TEAL,
                            false,
                            "No paused holds or open human requests; personas own execution autonomously",
                        );
                    }
                });

                ui.add_space(4.0_f32);
                ui.add(
                    egui::Label::new(safe_display(&excerpt(&brief, 180), 22.0_f32, p.text)).wrap(),
                );
                if brief.chars().count() > 180 {
                    ui.collapsing("Read full brief", |ui| {
                        ui.add(egui::Label::new(&brief).wrap());
                    });
                }

                if original_files {
                    ui.add_space(5.0_f32);
                    if focus_files {
                        ui.scroll_to_cursor(Some(egui::Align::Min));
                    }
                    ui.strong("Files in the original brief");
                    ui.add_space(2.0_f32);
                    let source = format!("work:{}@1", s(&record["reference"], "id"));
                    self.source_file_links(ui, &record["body"]["materials"], &source);
                }

                if outcomes_total > 0 {
                    ui.add_space(6.0_f32);
                    paint_overview_spectrum(
                        ui,
                        &[
                            (outcomes_gap, theme::ACCENT, "Needs follow-through"),
                            (outcomes_active, TEAL, "Active with participant"),
                            (outcomes_complete, PURPLE, "Claimed complete"),
                        ],
                        5.0_f32,
                    );
                }

                ui.add_space(7.0_f32);
                ui.painter().hline(
                    ui.available_rect_before_wrap().x_range(),
                    ui.cursor().min.y,
                    Stroke::new(0.75_f32, p.hairline),
                );
                ui.add_space(6.0_f32);

                // Instant 4-destination Studio command links
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 5.0_f32);
                    let live_badge = (active > 0).then(|| format!("{active} live"));
                    if command_jump_button(
                        ui,
                        Icon::Activity,
                        "Live stream",
                        live_badge.as_deref(),
                        TEAL,
                        "Jump to the live activity stream and causal turn timeline",
                    ) {
                        jump_live = true;
                    }
                    let resp_badge = (outcomes_total > 0).then(|| {
                        if outcomes_gap > 0 {
                            format!("{outcomes_gap} gap")
                        } else {
                            format!("{outcomes_complete}/{outcomes_total}")
                        }
                    });
                    if command_jump_button(
                        ui,
                        Icon::Task,
                        "Responsibilities",
                        resp_badge.as_deref(),
                        if outcomes_gap > 0 {
                            theme::ACCENT
                        } else {
                            theme::BLUE
                        },
                        "Open the Responsibility Board: outcomes, human roles, and outside steps",
                    ) {
                        jump_responsibilities = true;
                    }
                    if command_jump_button(
                        ui,
                        Icon::Conversation,
                        "Agreements",
                        None,
                        PURPLE,
                        "Open the Agreement book for this activity",
                    ) {
                        jump_agreements = true;
                    }
                    let deliv_badge = (!deliveries.is_empty()).then(|| deliveries.len().to_string());
                    if command_jump_button(
                        ui,
                        Icon::Files,
                        "Deliveries",
                        deliv_badge.as_deref(),
                        if deliveries.is_empty() {
                            p.muted
                        } else {
                            theme::GREEN
                        },
                        "Browse issued editions and verification seals",
                    ) {
                        jump_deliveries = true;
                    }
                });

                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if self.running
                        || matches!(
                            self.runner_observation,
                            ai_personas::neural::live::RunnerObservation::Observed { .. }
                        )
                    {
                        ui.add(egui::Label::new(self.runner_status_text()).wrap());
                        self.finish_run_button(ui);
                    } else if ui
                        .add_enabled(!ended && self.can_start_run(), theme::primary("Run activity"))
                        .on_hover_text("Run this activity and its requests. Keep listening for the events each persona chose while Studio is open.")
                        .clicked()
                    {
                        self.follow_activity(ui.ctx());
                    }
                    if self.resume_all_button(ui) {
                        self.review_resume_all();
                    }
                    if ui
                        .small_button("Intake record…")
                        .on_hover_text("Opening brief, setup observation and operator or host events")
                        .clicked()
                    {
                        self.intake = Some(intake::Window::open(ui.ctx(), &self.root, &self.work));
                    }
                    if ui.small_button("Activity thread").clicked() {
                        self.requested_activities.open(
                            ui.ctx(),
                            &self.root,
                            &self.work,
                            self.cursor,
                        );
                    }
                });
            });
        design::specimen_card_chrome(
            ui.painter(),
            hero.response.rect,
            10.0_f32,
            Some(hero_accent),
            p,
            dark,
        );
        let rect = hero.response.rect.shrink(1.0_f32);
        ui.painter().line_segment(
            [
                rect.left_top() + egui::vec2(1.0_f32, 10.0_f32),
                rect.left_bottom() + egui::vec2(1.0_f32, -10.0_f32),
            ],
            Stroke::new(3.0_f32, p.ink(hero_accent)),
        );

        if jump_live {
            self.live_board.show_activity(&self.work);
            return;
        }
        if jump_responsibilities {
            self.tool = Some(Tool::Responsibilities);
            return;
        }
        if jump_agreements {
            self.show_agreements(None);
            return;
        }
        if jump_deliveries {
            self.browse_editions();
            return;
        }
        if open_first_unreviewed {
            if let Some(reference) = first_unreviewed_delivery {
                let work = self.work.clone();
                self.open_home_delivery(&reference, &work);
            } else {
                self.browse_editions();
            }
            return;
        }
        if open_first_request {
            if let Some(id) = first_request_id {
                self.show_human_request(&id);
                return;
            }
        }
        if jump_inbox {
            self.tool = Some(Tool::Inbox);
            return;
        }

        ui.add_space(10.0_f32);
        self.brief_amendments(ui, &record, focus_files, original_files);

        if open_requests_count > 0 {
            let mut open_request = None;
            {
                let requests: Vec<&Value> = self
                    .records("human_requests")
                    .iter()
                    .filter(|r| {
                        r["body"]["work"] == self.work
                            && matches!(s(&r["body"], "state"), "open" | "in_progress")
                    })
                    .collect();
                if !requests.is_empty() {
                    let needs_card = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(
                            1.0_f32,
                            p.border.lerp_to_gamma(p.ink(theme::ACCENT), 0.32_f32),
                        ))
                        .corner_radius(8)
                        .inner_margin(egui::Margin {
                            left: 15,
                            right: 13,
                            top: 10,
                            bottom: 10,
                        })
                        .shadow(widgets::folio_shadow(dark))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                let (crest_r, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(20.0_f32),
                                    egui::Sense::hover(),
                                );
                                paint_human_crest(ui, crest_r, theme::ACCENT, true);
                                ui.label(
                                    RichText::new("Needs from you")
                                        .size(15.0_f32)
                                        .strong()
                                        .color(p.ink(theme::ACCENT)),
                                );
                                compact_pill(
                                    ui,
                                    &format!("{} active", requests.len()),
                                    theme::ACCENT,
                                    true,
                                    "Open human requests waiting on operator action",
                                );
                            });
                            ui.add_space(5.0_f32);
                            for (index, r) in requests.iter().enumerate() {
                                if index > 0 {
                                    ui.add_space(4.0_f32);
                                }
                                let b = &r["body"];
                                let req_title = s(b, "title");
                                let requester = s(b, "requester");
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                    if !requester.is_empty() {
                                        let (sig_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(20.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            sig_rect,
                                            requester,
                                            Some(self.work.as_str()),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(self.label(requester))
                                            .strong()
                                            .color(p.ink(self.color(requester))),
                                    );
                                    let prev_wrap = ui.style().wrap_mode;
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    let link = ui.link(req_title).on_hover_text(req_title);
                                    ui.style_mut().wrap_mode = prev_wrap;
                                    if link.clicked() {
                                        open_request = Some(s(&r["reference"], "id").to_owned());
                                    }
                                    ui.label(RichText::new("→").color(p.muted));
                                    if let Some(who) = b["claimed_by"].as_str() {
                                        let (hc, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(16.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        paint_human_crest(ui, hc, TEAL, true);
                                        ui.weak(format!("Taken by {who}"));
                                    } else {
                                        let (hc, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(16.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        paint_human_crest(ui, hc, theme::ACCENT, true);
                                        compact_pill(
                                            ui,
                                            "Awaiting human",
                                            theme::ACCENT,
                                            false,
                                            "Not yet claimed by a human operator",
                                        );
                                    }
                                });
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        needs_card.response.rect,
                        8.0_f32,
                        Some(theme::ACCENT),
                        p,
                        dark,
                    );
                    let nr = needs_card.response.rect;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(nr.left() + 1.0_f32, nr.top() + 6.0_f32),
                            egui::pos2(nr.left() + 3.5_f32, nr.bottom() - 6.0_f32),
                        ),
                        1.5_f32,
                        p.ink(theme::ACCENT),
                    );
                }
            }
            if let Some(id) = open_request {
                self.show_human_request(&id);
            }
            ui.add_space(10.0_f32);
        }

        let mut open_person_id = None;
        let mut open_lab_id = None;
        {
            let members: Vec<&Value> = self
                .records("participation")
                .iter()
                .filter(|r| r["body"]["work"] == self.work)
                .map(|r| &r["body"])
                .collect();
            let persona_epochs: BTreeMap<&str, u64> = self
                .records("personas")
                .iter()
                .filter_map(|r| Some((r["body"]["id"].as_str()?, r["body"]["epoch"].as_u64()?)))
                .collect();
            section(
                ui,
                "People on this activity",
                &counted(members.len() as u64, "persona", "personas"),
            );
            if members.is_empty() {
                ui.weak("No persona has been invited to this activity.");
            }
            let columns = if ui.available_width() >= 880.0_f32 {
                3
            } else if ui.available_width() >= 560.0_f32 {
                2
            } else {
                1
            };
            let columns = columns.min(members.len().max(1));
            let base_spacing_x = ui.spacing().item_spacing.x;
            let drive_limit = if columns >= 3 { 2 } else { 3 };
            for row in members.chunks(columns) {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    ui.columns(columns, |cols| {
                        for (col, &member) in cols.iter_mut().zip(row) {
                            col.spacing_mut().item_spacing.x = base_spacing_x;
                            let person = s(member, "persona");
                            let name = self.label(person);
                            let color = self.color(person);
                            let ink = p.ink(color);
                            let state = self.persona_state(person);
                            let reason = member["continuation"]["purpose"]
                                .as_str()
                                .or(member["continuation"]["reason"].as_str())
                                .unwrap_or("");
                            let epoch = persona_epochs.get(person).copied().unwrap_or(0);
                            let my_outcomes = owned_outcomes.get(person).copied().unwrap_or(0);
                            let my_deliveries = owned_deliveries.get(person).copied().unwrap_or(0);
                            let (has_eval, basis_code, basis_label, drives) = {
                                let (live_eval, base_eval, code, label) =
                                    widgets::persona_live_eval(self, person, Some(&self.work));
                                let top: Vec<(String, f64, Option<f64>)> = live_eval
                                    .map(|ev| {
                                        widgets::top_drives(ev, 3)
                                            .into_iter()
                                            .map(|(k, v)| {
                                                let delta = if code == "contextual" {
                                                    base_eval
                                                        .and_then(|b| b.outputs.get(&k))
                                                        .map(|b| v - b.value)
                                                        .filter(|d| d.abs() >= 0.08_f64)
                                                } else {
                                                    None
                                                };
                                                (title(&k), v, delta)
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                (live_eval.is_some(), code, label, top)
                            };
                            let person_card = egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8)
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 12,
                                    top: 10,
                                    bottom: 10,
                                })
                                .shadow(widgets::folio_shadow(dark))
                                .show(col, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                                        let (av_rect, av_resp) = ui.allocate_exact_size(
                                            egui::vec2(34.0_f32, 34.0_f32),
                                            egui::Sense::click(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            av_rect,
                                            person,
                                            Some(self.work.as_str()),
                                        );
                                        if av_resp
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(format!("Open {name} profile"))
                                            .clicked()
                                        {
                                            open_person_id = Some(person.to_owned());
                                        }
                                        ui.vertical(|ui| {
                                            ui.set_width(ui.available_width());
                                            ui.spacing_mut().item_spacing.y = 1.0_f32;
                                            let prev_wrap = ui.style().wrap_mode;
                                            ui.style_mut().wrap_mode =
                                                Some(egui::TextWrapMode::Truncate);
                                            if ui
                                                .link(safe_display(name, 19.0_f32, ink))
                                                .on_hover_text(name)
                                                .clicked()
                                            {
                                                open_person_id = Some(person.to_owned());
                                            }
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&state).small().color(p.muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&state);
                                            ui.style_mut().wrap_mode = prev_wrap;
                                        });
                                    });
                                    if epoch > 0 || has_eval || my_outcomes > 0 || my_deliveries > 0 {
                                        ui.add_space(5.0_f32);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing =
                                                egui::vec2(5.0_f32, 3.0_f32);
                                            if epoch > 0 {
                                                compact_pill(
                                                    ui,
                                                    &format!("E{epoch}"),
                                                    color,
                                                    true,
                                                    &format!("Active character epoch {epoch}"),
                                                );
                                            }
                                            if has_eval {
                                                let basis_short = if basis_code == "contextual" {
                                                    "Contextual"
                                                } else {
                                                    basis_label
                                                };
                                                let basis_color = if basis_code == "contextual" {
                                                    TEAL
                                                } else {
                                                    p.muted
                                                };
                                                compact_pill(
                                                    ui,
                                                    basis_short,
                                                    basis_color,
                                                    false,
                                                    basis_label,
                                                );
                                            }
                                            if my_outcomes > 0 {
                                                compact_pill(
                                                    ui,
                                                    &counted(
                                                        my_outcomes as u64,
                                                        "outcome",
                                                        "outcomes",
                                                    ),
                                                    theme::BLUE,
                                                    false,
                                                    "Outcomes owned by this persona",
                                                );
                                            }
                                            if my_deliveries > 0 {
                                                compact_pill(
                                                    ui,
                                                    &counted(
                                                        my_deliveries as u64,
                                                        "delivery",
                                                        "deliveries",
                                                    ),
                                                    theme::GREEN,
                                                    false,
                                                    "Packages delivered by this persona",
                                                );
                                            }
                                            if epoch > 0 || has_eval {
                                                let prev_wrap = ui.style().wrap_mode;
                                                ui.style_mut().wrap_mode =
                                                    Some(egui::TextWrapMode::Extend);
                                                if ui
                                                    .link(RichText::new("Mind →").size(11.5_f32))
                                                    .on_hover_text(
                                                        "Inspect live character network in Character Lab",
                                                    )
                                                    .clicked()
                                                {
                                                    open_lab_id = Some(person.to_owned());
                                                }
                                                ui.style_mut().wrap_mode = prev_wrap;
                                            }
                                        });
                                        if !drives.is_empty() {
                                            ui.add_space(4.0_f32);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(5.0_f32, 3.0_f32);
                                                for (axis, val, delta) in
                                                    drives.iter().take(drive_limit)
                                                {
                                                    bipolar_stance_chip(ui, axis, *val, *delta);
                                                }
                                                if drives.len() > drive_limit {
                                                    let extra = drives.len() - drive_limit;
                                                    let full = drives
                                                        .iter()
                                                        .map(|(axis, val, delta)| match delta {
                                                            Some(d) => {
                                                                format!("{axis} {val:+.2} ({d:+.2})")
                                                            }
                                                            None => format!("{axis} {val:+.2}"),
                                                        })
                                                        .collect::<Vec<_>>()
                                                        .join("\n");
                                                    widgets::micro_badge(
                                                        ui,
                                                        &format!("+{extra}"),
                                                        p.muted,
                                                        &full,
                                                    );
                                                }
                                            });
                                        }
                                    }
                                    if !reason.is_empty() {
                                        ui.add_space(5.0_f32);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(excerpt(
                                                    reason,
                                                    if columns == 1 { 220 } else { 112 },
                                                ))
                                                .size(13.0_f32),
                                            )
                                            .wrap(),
                                        )
                                        .on_hover_text(reason);
                                    }
                                });
                            design::specimen_card_chrome(
                                col.painter(),
                                person_card.response.rect,
                                8.0_f32,
                                None,
                                p,
                                dark,
                            );
                            let rect = person_card.response.rect.shrink(1.0_f32);
                            col.painter().line_segment(
                                [
                                    rect.left_top() + egui::vec2(1.25_f32, 8.0_f32),
                                    rect.left_bottom() + egui::vec2(1.25_f32, -8.0_f32),
                                ],
                                Stroke::new(2.5_f32, ink),
                            );
                        }
                    });
                });
                ui.add_space(6.0_f32);
            }
        }
        if let Some(person) = open_person_id {
            self.show_person(&person);
        } else if let Some(person) = open_lab_id {
            self.persona = person;
            self.tool = Some(Tool::Character);
        }

        ui.add_space(8.0_f32);
        if self.live_board.take_delivery_focus() {
            ui.scroll_to_cursor(Some(egui::Align::Min));
        }
        ui.horizontal(|ui| {
            ui.strong("Delivered work");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !deliveries.is_empty()
                    && ui
                        .link(RichText::new("Issued editions →").size(12.0_f32))
                        .on_hover_text("Browse issued editions")
                        .clicked()
                {
                    self.browse_editions();
                }
                ui.small(counted(deliveries.len() as u64, "package", "packages"));
            });
        });
        ui.add_space(6.0_f32);
        if deliveries.is_empty() {
            ui.weak("No package has been delivered in this activity yet.");
        }
        let inline_limit = 2usize;
        for d in deliveries.iter().take(inline_limit) {
            self.delivery_card(ui, d);
            ui.add_space(7.0_f32);
        }
        if deliveries.len() > inline_limit {
            ui.collapsing(
                counted(
                    (deliveries.len() - inline_limit) as u64,
                    "earlier delivery",
                    "earlier deliveries",
                ),
                |ui| {
                    for (index, d) in deliveries[inline_limit..].iter().enumerate() {
                        if index > 0 {
                            ui.add_space(7.0_f32);
                        }
                        self.delivery_card(ui, d);
                    }
                },
            );
        }
        ui.add_space(16.0_f32);
    }

    fn brief_amendments(
        &mut self,
        ui: &mut Ui,
        record: &Value,
        focus_files: bool,
        original_files: bool,
    ) {
        let Some(amendments) = record["body"]["amendments"]
            .as_array()
            .filter(|rows| !rows.is_empty())
        else {
            return;
        };
        let p = theme::palette(ui);
        let mut selected = None;
        egui::CollapsingHeader::new(format!("Brief amendments · {}", amendments.len()))
            .id_salt(("brief-amendments", &self.work))
            .default_open(true)
            .open(focus_files.then_some(true))
            .show(ui, |ui| {
                let events: Vec<_> = self
                    .events
                    .iter()
                    .filter(|event| {
                        event["work"] == self.work && event["kind"] == "requirements_amended"
                    })
                    .collect();
                let current = inbox::handle(record);
                let mut focus_amendment = focus_files && !original_files;
                for (index, amendment) in amendments.iter().enumerate().rev() {
                    if index + 1 < amendments.len() {
                        ui.add_space(4.0_f32);
                        ui.painter().hline(
                            ui.available_rect_before_wrap().x_range(),
                            ui.cursor().min.y,
                            Stroke::new(0.75_f32, p.hairline),
                        );
                        ui.add_space(4.0_f32);
                    }
                    if focus_amendment
                        && amendment["attachments"]
                            .as_array()
                            .is_some_and(|files| !files.is_empty())
                    {
                        ui.scroll_to_cursor(Some(egui::Align::Min));
                        focus_amendment = false;
                    }
                    let event = events.get(index).copied().filter(|event| {
                        event["actor"] == amendment["author"]
                            && event["body"]["text"] == amendment["text"]
                            && event["body"]["attachments"] == amendment["attachments"]
                    });
                    let revision = event.and_then(|e| e["body"]["reference"].as_str());
                    ui.horizontal_wrapped(|ui| {
                        let (crest_r, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(16.0_f32),
                            egui::Sense::hover(),
                        );
                        paint_human_crest(ui, crest_r, theme::ACCENT, false);
                        ui.strong(s(amendment, "author"));
                        compact_pill(ui, "Operator", theme::ACCENT, false, "Human brief amendment");
                        if let Some(when) = event.and_then(|e| e["created_utc"].as_str()) {
                            ui.small(when);
                        }
                        if let Some(reference) = revision {
                            if let Some((_, number)) = reference.rsplit_once('@') {
                                if ui
                                    .link(format!("Brief revision {number}"))
                                    .on_hover_text(reference)
                                    .clicked()
                                {
                                    selected = Some((reference.to_owned(), None));
                                }
                            }
                        }
                    });
                    ui.add(egui::Label::new(s(amendment, "text")).wrap());
                    let source = revision.unwrap_or(&current);
                    if let Some((reference, name)) =
                        source_file_links(ui, &amendment["attachments"], source)
                    {
                        selected = Some((reference, Some((source.to_owned(), name))));
                    }
                }
            });
        if let Some((reference, named)) = selected {
            self.open_named_resource(ui.ctx(), reference, named);
        }
        ui.add_space(10.0_f32);
    }

    pub(super) fn delivered_packages(&self, include: impl Fn(&Value) -> bool) -> Vec<Value> {
        let packages = self.records("deliveries");
        self.home_index
            .deliveries
            .iter()
            .filter_map(|i| packages.get(*i))
            .filter(|d| include(&d["body"]))
            .cloned()
            .collect()
    }

    pub(super) fn delivery_card(&mut self, ui: &mut Ui, d: &Value) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let b = &d["body"];
        let from_profile = self.tool == Some(Tool::Profile);
        let handle = inbox::handle(d);
        let files: Vec<&str> = b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let n = files.len();
        let check_summary = self.delivery_check_summary(&handle);
        let check_all_passed = check_summary
            .as_ref()
            .is_some_and(widgets::DeliveryCheckSummary::all_passed);
        let check_has_issues = check_summary
            .as_ref()
            .is_some_and(widgets::DeliveryCheckSummary::has_issues);
        let operator_accepted = self.snapshot.status["delivery_reviews"][&handle]["accepted"].as_bool();
        let seal_via_operator = check_summary.is_none() && operator_accepted == Some(true);
        let issue_col = check_summary
            .as_ref()
            .filter(|sum| sum.has_issues())
            .map(|sum| {
                if sum.passed > 0 {
                    theme::ACCENT
                } else {
                    widgets::PEER_CONCERN_COLOR
                }
            });
        let seal_accent = if check_all_passed || seal_via_operator {
            Some(theme::GREEN)
        } else {
            issue_col
        };
        let gaps = b["remaining"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let mut format_counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        for f in &files {
            let path = self
                .snapshot
                .assets
                .iter()
                .find(|a| a["reference"] == *f)
                .map(|a| s(&a["body"], "path"))
                .filter(|path| !path.is_empty())
                .unwrap_or(*f);
            let (tag, col) = widgets::format_pill(path);
            format_counts.entry(tag).or_insert((0, col)).0 += 1;
        }
        let card_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 11))
            .shadow(widgets::folio_shadow(dark))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    if check_all_passed || seal_via_operator {
                        let hover = if let Some(ref sum) = check_summary {
                            sum.hover_text()
                        } else {
                            "Operator accepted this edition".to_owned()
                        };
                        let (med_rect, med_resp) = ui.allocate_exact_size(
                            egui::vec2(16.0_f32, 22.0_f32),
                            egui::Sense::hover(),
                        );
                        widgets::paint_seal_medallion(
                            ui.painter(),
                            med_rect.center(),
                            14.0_f32,
                            theme::GREEN,
                            p,
                            dark,
                            false,
                        );
                        med_resp.on_hover_text(hover);
                    } else if let Some(col) = issue_col {
                        let hover = check_summary
                            .as_ref()
                            .map(widgets::DeliveryCheckSummary::hover_text)
                            .unwrap_or_default();
                        let (med_rect, med_resp) = ui.allocate_exact_size(
                            egui::vec2(16.0_f32, 22.0_f32),
                            egui::Sense::hover(),
                        );
                        widgets::paint_seal_medallion(
                            ui.painter(),
                            med_rect.center(),
                            14.0_f32,
                            col,
                            p,
                            dark,
                            true,
                        );
                        if !hover.is_empty() {
                            med_resp.on_hover_text(hover);
                        }
                    } else {
                        let (icon_rect, _) = ui.allocate_exact_size(
                            egui::vec2(16.0_f32, 22.0_f32),
                            egui::Sense::hover(),
                        );
                        theme::paint_icon(
                            ui.painter(),
                            egui::Rect::from_center_size(
                                icon_rect.center(),
                                egui::vec2(16.0_f32, 16.0_f32),
                            ),
                            Icon::Files,
                            p.ink(TEAL),
                        );
                    }
                    ui.add(
                        egui::Label::new(safe_display(s(b, "title"), 19.5_f32, p.text)).wrap(),
                    );
                });
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                    let (label, c) = match s(b, "scope") {
                        "partial" => ("Partial delivery", theme::ACCENT),
                        "claimed_complete" => ("Author claims complete", TEAL),
                        _ => ("Delivered", TEAL),
                    };
                    widgets::micro_badge(
                        ui,
                        label,
                        c,
                        "Issuer's declared scope for this edition",
                    );
                    if let Some(ref sum) = check_summary {
                        if check_has_issues {
                            let col = issue_col.unwrap_or(widgets::PEER_CONCERN_COLOR);
                            let issue_lbl = if sum.total > 1 {
                                format!("! CHECK ISSUE · {}/{}", sum.issues, sum.total)
                            } else {
                                "! CHECK ISSUE".to_owned()
                            };
                            widgets::micro_badge(ui, &issue_lbl, col, &sum.hover_text());
                        } else if check_all_passed {
                            let ok_lbl = format!(
                                "✓ {} passed",
                                counted(sum.total as u64, "receiving check", "receiving checks")
                            );
                            widgets::micro_badge(
                                ui,
                                &ok_lbl,
                                theme::GREEN,
                                &sum.hover_text(),
                            );
                        } else if sum.is_partially_resolved() {
                            widgets::micro_badge(
                                ui,
                                &format!("{}/{} checks passed", sum.passed, sum.total),
                                p.muted,
                                &sum.hover_text(),
                            );
                        } else {
                            widgets::micro_badge(
                                ui,
                                &counted(sum.total as u64, "receiving check", "receiving checks"),
                                p.muted,
                                &sum.hover_text(),
                            );
                        }
                    } else if seal_via_operator {
                        widgets::micro_badge(
                            ui,
                            "✓ Verified · Accepted",
                            theme::GREEN,
                            "Operator accepted this edition",
                        );
                    }
                    let owner = s(b, "owner");
                    if !owner.is_empty() {
                        let (sig_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(18.0_f32),
                            egui::Sense::hover(),
                        );
                        let deliv_work = s(b, "work");
                        self.paint_persona_sigil(
                            ui,
                            sig_rect,
                            owner,
                            (!deliv_work.is_empty()).then_some(deliv_work),
                        );
                        ui.label(
                            RichText::new(self.label(owner))
                                .small()
                                .strong()
                                .color(p.ink(self.color(owner))),
                        );
                    } else {
                        ui.weak("by unknown");
                    }
                });
                if !format_counts.is_empty() {
                    ui.add_space(3.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 4.0_f32);
                        for (tag, (count, col)) in &format_counts {
                            let label = if *count > 1 {
                                format!("{count} {tag}")
                            } else {
                                (*tag).to_owned()
                            };
                            widgets::micro_badge(ui, &label, *col, "");
                        }
                    });
                }
                if edition_review::summary(
                    ui,
                    &self.snapshot.status["delivery_reviews"][&handle],
                ) {
                    ui.add_space(2.0_f32);
                }
                if from_profile {
                    let activity = self.work_name(s(b, "work"));
                    ui.add(
                        egui::Label::new(
                            RichText::new(excerpt(&activity, 100))
                                .small()
                                .color(p.muted),
                        )
                        .wrap(),
                    )
                    .on_hover_text(activity);
                }
                let supported_use = s(b, "supported_use").trim();
                if !supported_use.is_empty() {
                    ui.add_space(4.0_f32);
                    ui.add(egui::Label::new(supported_use).wrap());
                }
                if let Some(first) = gaps.first().and_then(Value::as_str) {
                    ui.add_space(2.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Open at issue · {}", excerpt(first, 190)))
                                .small()
                                .color(p.muted),
                        )
                        .wrap(),
                    )
                    .on_hover_text(first);
                }
                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if ui.small_button("Save handoff…").clicked() {
                        self.save_delivery_handoff(&handle, s(b, "title"), n);
                    }
                    if n > 1 && ui.small_button("Save files ZIP…").clicked() {
                        self.export_package(&handle, s(b, "title"));
                    }
                    if ui.small_button("Open delivery ↗").clicked() {
                        self.open_home_delivery(&handle, s(b, "work"));
                    }
                });
                ui.add_space(3.0_f32);
                ui.push_id(&handle, |ui| {
                    let mut contents = format!("{n} {}", if n == 1 { "file" } else { "files" });
                    if !gaps.is_empty() {
                        contents.push_str(&format!("  ·  {} open at issue", gaps.len()));
                    }
                    egui::CollapsingHeader::new(contents)
                        .default_open(self.tool == Some(Tool::Delivery))
                        .show(ui, |ui| {
                            let prev_wrap = ui.style().wrap_mode;
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            self.attachment_links(ui, &b["artifacts"], Some(&handle));
                            ui.style_mut().wrap_mode = prev_wrap;
                            for gap in gaps.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("• {gap}")).wrap());
                            }
                        })
                });
            });
        design::specimen_card_chrome(
            ui.painter(),
            card_resp.response.rect,
            8.0_f32,
            seal_accent,
            p,
            dark,
        );
        if from_profile && self.tool == Some(Tool::Artifacts) {
            self.work = s(b, "work").into();
        }
    }
}

fn compact_pill(ui: &mut Ui, text: &str, color: Color32, monospace: bool, hint: &str) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let fill = widgets::dual_wash(p, dark, color);
    let ink = p.ink_on(color, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, widgets::dual_border(p, dark, color)))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .corner_radius(5)
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let mut rt = RichText::new(text).size(11.0_f32).color(ink);
            if monospace {
                rt = rt.monospace().strong();
            }
            ui.add(egui::Label::new(rt).selectable(false));
        })
        .response
        .on_hover_text(hint);
}

/// Sleek miniature bipolar inclination chip: axis label, `28×6px` calibrated track with
/// `>=3:1` outline/endpoints, center `0` tick, teal (positive) / warm coral (negative) fill
/// bar, and signed monospace readout.
fn bipolar_stance_chip(ui: &mut Ui, axis: &str, value: f64, delta: Option<f64>) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let clamped = if value.is_finite() {
        value.clamp(-1.0_f64, 1.0_f64)
    } else {
        0.0_f64
    };
    let v = clamped as f32;
    let tint = if v > 0.02_f32 {
        TEAL
    } else if v < -0.02_f32 {
        theme::ACCENT
    } else {
        p.muted
    };
    let chip_bg = widgets::dual_wash(p, dark, tint);
    let ink = p.ink_on(tint, chip_bg);
    let pad = egui::vec2(6.0_f32, 3.0_f32);
    let gap = 5.0_f32;
    let track_w = 28.0_f32;
    let track_h = 6.0_f32;

    let val_text = match delta {
        Some(d) if d.is_finite() => format!("{clamped:+.2} ({d:+.2})"),
        _ => format!("{clamped:+.2}"),
    };
    let val_galley = egui::WidgetText::from(
        RichText::new(&val_text)
            .monospace()
            .size(10.0_f32)
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let avail_w = ui.max_rect().width().max(72.0_f32);
    let fixed_w = pad.x * 2.0_f32 + gap * 2.0_f32 + track_w + val_galley.size().x;
    let max_axis_w = (avail_w - fixed_w).max(24.0_f32);
    let axis_galley = egui::WidgetText::from(RichText::new(axis).size(10.5_f32).color(p.text))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_axis_w,
            egui::TextStyle::Small,
        );

    let content_h = axis_galley
        .size()
        .y
        .max(val_galley.size().y)
        .max(track_h + 2.0_f32);
    let total_w = (pad.x * 2.0_f32
        + axis_galley.size().x
        + gap
        + track_w
        + gap
        + val_galley.size().x)
        .min(avail_w);
    let total_h = content_h + pad.y * 2.0_f32;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::hover());

    ui.painter().rect(
        rect,
        5,
        chip_bg,
        Stroke::new(0.75_f32, widgets::dual_border(p, dark, tint)),
        egui::StrokeKind::Inside,
    );

    let inner_clip = ui.painter().clip_rect().intersect(rect.shrink(1.0_f32));
    if inner_clip.width() > 0.0_f32 && inner_clip.height() > 0.0_f32 {
        let painter = ui.painter().with_clip_rect(inner_clip);
        let axis_x = rect.left() + pad.x;
        let axis_w = axis_galley.size().x;
        let axis_h = axis_galley.size().y;
        painter.galley(
            egui::pos2(axis_x, rect.center().y - axis_h * 0.5_f32),
            axis_galley,
            p.text,
        );

        let track_x = axis_x + axis_w + gap;
        let track_rect = egui::Rect::from_min_size(
            egui::pos2(track_x, rect.center().y - track_h * 0.5_f32),
            egui::vec2(track_w, track_h),
        );
        let track_bg = if dark {
            p.plinth
        } else {
            p.header.lerp_to_gamma(p.border, 0.25_f32)
        };
        // Verified >=3.5:1 against both `chip_bg` and `track_bg` in Graphite Dark & Paper Light
        let track_outline = p.muted.lerp_to_gamma(p.border, 0.25_f32);
        painter.rect_filled(track_rect, egui::CornerRadius::same(2), track_bg);

        let cx = track_rect.center().x;
        let inner_track = track_rect.shrink(0.75_f32);
        let half_w = (inner_track.width() * 0.5_f32).max(1.0_f32);
        if v.abs() > 0.01_f32 {
            let bar_len = (v.abs() * half_w).max(1.5_f32).min(half_w);
            let (fill_rect, fill_col, rounding) = if v >= 0.0_f32 {
                (
                    egui::Rect::from_min_max(
                        egui::pos2(cx, inner_track.top()),
                        egui::pos2(cx + bar_len, inner_track.bottom()),
                    ),
                    p.ink_on(TEAL, track_bg),
                    egui::CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 1,
                        se: 1,
                    },
                )
            } else {
                (
                    egui::Rect::from_min_max(
                        egui::pos2(cx - bar_len, inner_track.top()),
                        egui::pos2(cx, inner_track.bottom()),
                    ),
                    p.ink_on(theme::ACCENT, track_bg),
                    egui::CornerRadius {
                        nw: 1,
                        sw: 1,
                        ne: 0,
                        se: 0,
                    },
                )
            };
            painter.rect_filled(fill_rect, rounding, fill_col);
        }

        painter.rect_stroke(
            track_rect,
            egui::CornerRadius::same(2),
            Stroke::new(1.0_f32, track_outline),
            egui::StrokeKind::Inside,
        );
        for end_x in [track_rect.left() + 0.5_f32, track_rect.right() - 0.5_f32] {
            painter.line_segment(
                [
                    egui::pos2(end_x, track_rect.top() - 0.75_f32),
                    egui::pos2(end_x, track_rect.bottom() + 0.75_f32),
                ],
                Stroke::new(1.0_f32, track_outline),
            );
        }

        let tick_col = p
            .muted
            .lerp_to_gamma(p.text, if dark { 0.45_f32 } else { 0.35_f32 });
        painter.line_segment(
            [
                egui::pos2(cx, track_rect.top() - 1.0_f32),
                egui::pos2(cx, track_rect.bottom() + 1.0_f32),
            ],
            Stroke::new(1.0_f32, tick_col),
        );

        let val_x = track_rect.right() + gap;
        let val_h = val_galley.size().y;
        painter.galley(
            egui::pos2(val_x, rect.center().y - val_h * 0.5_f32),
            val_galley,
            ink,
        );
    }

    let hover = match delta {
        Some(d) if d.is_finite() => format!(
            "{axis}: {clamped:+.2} ({d:+.2} vs baseline)\nBipolar inclination scale: -1.00 to +1.00"
        ),
        _ => format!("{axis}: {clamped:+.2}\nBipolar inclination scale: -1.00 to +1.00"),
    };
    resp.on_hover_text(hover);
}
