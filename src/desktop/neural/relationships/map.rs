//! Each connection represents recorded contact from the selected persona's perspective.
use super::*;

const PAGE_SIZE: usize = 4;

struct MapContact {
    person: Contact,
    label: String,
    name: String,
    role: &'static str,
    sent: u64,
    received: u64,
    shared: u64,
    latest: Option<String>,
}

#[derive(Default)]
pub(super) struct Map {
    filter: String,
    page: usize,
    source: Option<Arc<Vec<Value>>>,
    matches: Vec<MapContact>,
    pub detail: bool,
}

/// Strip inline markdown syntax (`**bold**`, `__bold__`, `` `code` ``, `[text](url)`,
/// heading prefixes) so correspondence previews never leak raw `**` markers.
pub(super) fn strip_inline_markdown(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line_start = true;
    while i < len {
        let ch = raw[i..].chars().next().unwrap_or(' ');
        if line_start {
            if ch == '#' || ch == '>' {
                i += ch.len_utf8();
                continue;
            }
            if (ch == '-' || ch == '*') && i + 1 < len && bytes[i + 1] == b' ' {
                i += 2;
                line_start = false;
                continue;
            }
            if !ch.is_whitespace() {
                line_start = false;
            }
        }
        if ch == '\n' || ch == '\r' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            line_start = true;
            i += ch.len_utf8();
            continue;
        }
        if raw[i..].starts_with("**") || raw[i..].starts_with("__") || raw[i..].starts_with("~~") {
            i += 2;
            continue;
        }
        if ch == '`' {
            i += 1;
            continue;
        }
        if ch == '[' {
            if let Some(close_bracket) = raw[i + 1..].find(']') {
                let after = i + 1 + close_bracket + 1;
                if after < len && bytes[after] == b'(' {
                    if let Some(close_paren) = raw[after + 1..].find(')') {
                        let link_text = &raw[i + 1..i + 1 + close_bracket];
                        out.push_str(link_text);
                        i = after + 1 + close_paren + 1;
                        continue;
                    }
                }
            }
        }
        if ch == '*' {
            // Drop emphasis markers while preserving standalone math/multiplication spaces
            let prev_space = i == 0 || raw[..i].chars().next_back().is_some_and(char::is_whitespace);
            let next_space = i + 1 >= len || raw[i + 1..].chars().next().is_some_and(char::is_whitespace);
            if !(prev_space && next_space) {
                i += 1;
                continue;
            }
        }
        if ch.is_whitespace() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out.trim().to_owned()
}

fn paint_operator_crest(ui: &Ui, rect: egui::Rect, p: theme::Palette) {
    let painter = ui.painter();
    let center = rect.center();
    let r = (rect.width().min(rect.height()) * 0.5_f32).max(4.0_f32);
    let accent = p.ink(theme::BLUE);
    painter.circle_filled(center, r, p.plinth);
    painter.circle_stroke(center, r - 0.75_f32, Stroke::new(1.25_f32, accent.gamma_multiply(0.70_f32)));
    let icon_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(r * 1.15_f32));
    theme::paint_icon(painter, icon_rect, theme::Icon::People, accent);
}

impl Map {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        status: &Value,
        owner: &str,
        contacts: &Arc<Vec<Value>>,
        events: &[Value],
        page_scrolls: bool,
        paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
    ) -> Option<Action> {
        people::scroll_section(ui, ("correspondence-map", owner), page_scrolls, |ui| {
            self.contacts(ui, status, owner, contacts, events, paint_sigil)
        })
    }

    fn contacts(
        &mut self,
        ui: &mut Ui,
        status: &Value,
        owner: &str,
        contacts: &Arc<Vec<Value>>,
        events: &[Value],
        paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
    ) -> Option<Action> {
        if contacts.is_empty() {
            ui.weak("No named contacts have been recorded yet.");
            return None;
        }
        let search_w = ui.available_width().min(340.0_f32);
        let changed = ui
            .scope(|ui| {
                ui.set_max_width(search_w);
                design::search_field(
                    ui,
                    &mut self.filter,
                    "Find a person or operator…",
                    ("correspondence-map-search", owner),
                )
            })
            .inner;
        if changed
            || !self
                .source
                .as_ref()
                .is_some_and(|prior| Arc::ptr_eq(prior, contacts))
        {
            if changed {
                self.page = 0;
            }
            self.source = Some(Arc::clone(contacts));
            let query = self.filter.trim().to_lowercase();
            self.matches = contacts
                .iter()
                .filter_map(|row| {
                    let person: Contact =
                        serde_json::from_value(row["counterpart"].clone()).ok()?;
                    let label = contact_label(status, &person);
                    if !query.is_empty()
                        && !label.to_lowercase().contains(&query)
                        && !person.id.to_lowercase().contains(&query)
                    {
                        return None;
                    }
                    let (display, role_name) = match person.kind {
                        Kind::Persona => (name(status, &person.id).to_owned(), "Persona"),
                        Kind::Operator => (person.id.clone(), "Operator"),
                    };
                    Some(MapContact {
                        person,
                        label,
                        name: display,
                        role: role_name,
                        sent: row["sent"].as_u64()?,
                        received: row["received"].as_u64()?,
                        shared: row["shared_in_activity"].as_u64()?,
                        latest: row["latest_encounter"].as_str().map(str::to_owned),
                    })
                })
                .collect();
        }
        if self.matches.is_empty() {
            ui.weak("No matching contacts.");
            return None;
        }
        let total = self.matches.len();
        self.page = self.page.min((total - 1) / PAGE_SIZE);
        let start = self.page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(total);
        let visible = &self.matches[start..end];
        ui.add_space(8.0_f32);
        let selected = if ui.available_width() >= 640.0_f32 {
            graph(ui, visible, owner, name(status, owner), paint_sigil)
        } else {
            let mut selected = None;
            for contact in visible {
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 56.0_f32),
                    egui::Sense::click(),
                );
                paint_contact_card(ui, rect, contact, resp.hovered(), paint_sigil);
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("Read exchanges with {}", contact.label))
                    .clicked()
                {
                    selected = Some(contact.person.clone());
                }
                ui.add_space(5.0_f32);
            }
            selected
        };
        ui.add_space(6.0_f32);
        if total > PAGE_SIZE {
            let range = format!("{}–{end} of {total}", start + 1);
            let (prev, next) = design::editorial_pager(ui, &range, start > 0, end < total);
            if prev {
                self.page -= 1;
            } else if next {
                self.page += 1;
            }
        }
        ui.weak("Sent and received count addressed exchanges. Shared counts contributions visible in a common activity.");
        let encounter = latest_encounters(ui, visible, events, status, paint_sigil);
        selected.map(Action::Select).or(encounter)
    }
}

fn paint_contact_card(
    ui: &Ui,
    rect: egui::Rect,
    contact: &MapContact,
    hovered: bool,
    paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
) {
    let p = theme::palette(ui);
    let painter = ui.painter_at(rect);
    let accent = match contact.person.kind {
        Kind::Persona => p.ink(persona_color(&contact.person.id)),
        Kind::Operator => p.ink(theme::BLUE),
    };
    let fill = if hovered { p.hover } else { p.panel };
    let border = if hovered {
        accent.gamma_multiply(0.75_f32)
    } else {
        p.border
    };
    painter.rect(
        rect,
        8.0_f32,
        fill,
        Stroke::new(if hovered { 1.3_f32 } else { 1.0_f32 }, border),
        egui::StrokeKind::Inside,
    );
    let icon_side = 34.0_f32;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.0_f32 + icon_side * 0.5_f32, rect.center().y),
        egui::Vec2::splat(icon_side),
    );
    match contact.person.kind {
        Kind::Persona => paint_sigil(ui, icon_rect, &contact.person.id),
        Kind::Operator => paint_operator_crest(ui, icon_rect, p),
    }
    let text_x = icon_rect.right() + 10.0_f32;
    let max_text_w = (rect.right() - text_x - 10.0_f32).max(40.0_f32);
    let name_galley = egui::WidgetText::from(
        RichText::new(format!("{} · {}", contact.name, contact.role))
            .size(14.5_f32)
            .color(p.text),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::FontSelection::Default,
    );
    painter.galley(
        egui::pos2(text_x, rect.top() + 11.0_f32),
        name_galley,
        p.text,
    );
    let counts = format!(
        "{} sent · {} received · {} shared",
        contact.sent, contact.received, contact.shared
    );
    let counts_galley = egui::WidgetText::from(
        RichText::new(counts)
            .monospace()
            .size(11.5_f32)
            .color(p.muted),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::FontSelection::Default,
    );
    painter.galley(
        egui::pos2(text_x, rect.bottom() - 22.0_f32),
        counts_galley,
        p.muted,
    );
}

fn latest_encounters(
    ui: &mut Ui,
    contacts: &[MapContact],
    events: &[Value],
    status: &Value,
    paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
) -> Option<Action> {
    let mut entries: Vec<_> = contacts
        .iter()
        .filter_map(|contact| {
            let reference = contact.latest.as_deref()?;
            Some((contact, reference, reader::event(events, reference)))
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|(_, _, event)| std::cmp::Reverse(event.and_then(|e| e["event"].as_i64())));
    let p = theme::palette(ui);
    ui.add_space(14.0_f32);
    eyebrow(ui, "Latest encounter with each contact");
    ui.add_space(4.0_f32);
    let mut action = None;
    for (contact, reference, event) in entries {
        ui.push_id(("latest-encounter", reference), |ui| {
            let card_id = ui.id().with("card-hover");
            let was_hovered = ui.data(|d| d.get_temp::<bool>(card_id).unwrap_or(false));
            let accent = match contact.person.kind {
                Kind::Persona => p.ink(persona_color(&contact.person.id)),
                Kind::Operator => p.ink(theme::BLUE),
            };
            let fill = if was_hovered { p.hover } else { p.panel };
            let border = if was_hovered {
                accent.gamma_multiply(0.70_f32)
            } else {
                p.border
            };
            let extract_clean = event.and_then(|ev| {
                let body = &ev["body"];
                [
                    "text",
                    "reason",
                    "title",
                    "contribution",
                    "finding",
                    "description",
                ]
                .iter()
                .find_map(|key| body[*key].as_str().filter(|v| !v.trim().is_empty()))
                .map(strip_inline_markdown)
            });
            let frame_resp = egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(if was_hovered { 1.2_f32 } else { 1.0_f32 }, border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(11, 8))
                .shadow(p.shadow())
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let (sig_rect, _) = ui.allocate_exact_size(
                            egui::vec2(22.0_f32, 22.0_f32),
                            egui::Sense::hover(),
                        );
                        match contact.person.kind {
                            Kind::Persona => paint_sigil(ui, sig_rect, &contact.person.id),
                            Kind::Operator => paint_operator_crest(ui, sig_rect, p),
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&contact.label).strong().color(p.text),
                            )
                            .selectable(false),
                        );
                        let kind = event
                            .map(|e| {
                                format!(
                                    "{} from {}",
                                    title(s(e, "kind")),
                                    reader::sender(status, e)
                                )
                            })
                            .unwrap_or_else(|| "Open exchange".to_owned());
                        ui.add(
                            egui::Label::new(
                                RichText::new(kind)
                                    .size(theme::SMALL_TEXT)
                                    .color(p.ink(TEAL)),
                            )
                            .selectable(false),
                        );
                        if let Some(ev) = event {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(s(ev, "created_utc"))
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .selectable(false),
                            );
                        }
                    });
                    if let Some(clean) = &extract_clean {
                        ui.add_space(3.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(widgets::short_text(clean, 160))
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                })
                .response;
            let hover_tip = match &extract_clean {
                Some(clean) => format!("{}\n\n{reference}", widgets::short_text(clean, 480)),
                None => reference.to_owned(),
            };
            let click_resp = ui
                .interact(frame_resp.rect, card_id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hover_tip);
            let is_hovered = click_resp.hovered() || click_resp.has_focus();
            if is_hovered != was_hovered {
                ui.data_mut(|d| d.insert_temp(card_id, is_hovered));
                ui.ctx().request_repaint();
            }
            if click_resp.clicked() {
                action = Some(Action::Inspect(reference.to_owned()));
            }
        });
        ui.add_space(6.0_f32);
    }
    action
}

fn chord_point(ctrl: [egui::Pos2; 4], t: f32) -> egui::Pos2 {
    let u = 1.0_f32 - t;
    let tt = t * t;
    let uu = u * u;
    let uuu = uu * u;
    let ttt = tt * t;
    egui::pos2(
        uuu * ctrl[0].x
            + 3.0_f32 * uu * t * ctrl[1].x
            + 3.0_f32 * u * tt * ctrl[2].x
            + ttt * ctrl[3].x,
        uuu * ctrl[0].y
            + 3.0_f32 * uu * t * ctrl[1].y
            + 3.0_f32 * u * tt * ctrl[2].y
            + ttt * ctrl[3].y,
    )
}

fn chord_tangent(ctrl: [egui::Pos2; 4], t: f32) -> egui::Vec2 {
    let u = 1.0_f32 - t;
    let d0 = ctrl[1] - ctrl[0];
    let d1 = ctrl[2] - ctrl[1];
    let d2 = ctrl[3] - ctrl[2];
    d0 * (3.0_f32 * u * u) + d1 * (6.0_f32 * u * t) + d2 * (3.0_f32 * t * t)
}

fn point_to_chord_dist_sq(pos: egui::Pos2, ctrl: [egui::Pos2; 4]) -> f32 {
    let mut best = f32::INFINITY;
    const SAMPLES: usize = 12;
    let mut prev = ctrl[0];
    for i in 1..=SAMPLES {
        let cur = chord_point(ctrl, i as f32 / SAMPLES as f32);
        let seg = cur - prev;
        let len_sq = seg.length_sq();
        let proj = if len_sq > 1e-6_f32 {
            ((pos - prev).dot(seg) / len_sq).clamp(0.0_f32, 1.0_f32)
        } else {
            0.0_f32
        };
        best = best.min(pos.distance_sq(prev + seg * proj));
        prev = cur;
    }
    best
}

fn paint_chord_curve(painter: &egui::Painter, ctrl: [egui::Pos2; 4], stroke: Stroke, dashed: bool) {
    const STEPS: usize = 18;
    let mut pts = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        pts.push(chord_point(ctrl, i as f32 / STEPS as f32));
    }
    if dashed {
        painter.extend(egui::Shape::dashed_line(&pts, stroke, 4.0_f32, 3.5_f32));
    } else {
        painter.add(egui::Shape::line(pts, stroke));
    }
}

fn paint_micro_chevron(
    painter: &egui::Painter,
    ctrl: [egui::Pos2; 4],
    t: f32,
    forward: bool,
    size: f32,
    color: Color32,
) {
    let pos = chord_point(ctrl, t);
    let raw_tang = chord_tangent(ctrl, t);
    let len = raw_tang.length();
    if len <= 1e-4_f32 {
        return;
    }
    let dir = (raw_tang / len) * if forward { 1.0_f32 } else { -1.0_f32 };
    let perp = egui::vec2(-dir.y, dir.x);
    let tip = pos + dir * (size * 0.55_f32);
    let back = pos - dir * (size * 0.45_f32);
    let wing = perp * (size * 0.48_f32);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, back + wing, back - wing],
        color,
        Stroke::NONE,
    ));
}

fn graph(
    ui: &mut Ui,
    contacts: &[MapContact],
    owner: &str,
    owner_name: &str,
    paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
) -> Option<Contact> {
    let width = ui.available_width();
    let height = if contacts.len() > 2 { 224.0_f32 } else { 148.0_f32 };
    let (bounds, bg_resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let palette = theme::palette(ui);
    let dark = palette.panel.r() < 128;
    let teal_ink = palette.ink(TEAL);
    let purple_ink = palette.ink(PURPLE);

    let center = bounds.center();
    let node_width = (width * 0.32_f32).clamp(210.0_f32, 300.0_f32);

    // Precompute contact cards & smooth cubic Bezier bond chords
    struct ChordSlot {
        node: egui::Rect,
        ctrl: [egui::Pos2; 4],
        mid: egui::Pos2,
    }
    let slots: Vec<ChordSlot> = contacts
        .iter()
        .enumerate()
        .map(|(n, _)| {
            let column = n % 2;
            let count = (contacts.len() + 1 - column) / 2;
            let y = bounds.top() + height * (n / 2 + 1) as f32 / (count + 1) as f32;
            let x = if column == 0 {
                bounds.left() + 14.0_f32 + node_width * 0.5_f32
            } else {
                bounds.right() - 14.0_f32 - node_width * 0.5_f32
            };
            let node = egui::Rect::from_center_size(
                egui::pos2(x, y),
                egui::vec2(node_width, 62.0_f32),
            );
            let edge = if column == 0 {
                node.right_center()
            } else {
                node.left_center()
            };
            let raw_dir = edge - center;
            let dir = if raw_dir.length_sq() > 1e-4_f32 {
                raw_dir.normalized()
            } else {
                egui::vec2(1.0_f32, 0.0_f32)
            };
            let start = center + dir * 30.0_f32;
            let dx = (edge.x - start.x) * 0.46_f32;
            let ctrl = [
                start,
                egui::pos2(start.x + dx, start.y),
                egui::pos2(edge.x - dx, edge.y),
                edge,
            ];
            let mid = chord_point(ctrl, 0.5_f32);
            ChordSlot { node, ctrl, mid }
        })
        .collect();

    // Hit-test cards first, then bond chords in the open corridor so hover/click highlights on the same frame
    let mut selected = None;
    let mut card_hovered: Option<usize> = None;
    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        let resp = ui
            .interact(
                slot.node,
                ui.id().with(("contact-node", n, &contact.person.id)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "Read exchanges with {}\n↑ {} sent · ↓ {} received · {} shared",
                contact.label, contact.sent, contact.received, contact.shared
            ));
        if resp.hovered() {
            card_hovered = Some(n);
        }
        if resp.clicked() {
            selected = Some(contact.person.clone());
        }
    }

    let mut chord_hovered: Option<usize> = None;
    if card_hovered.is_none() && bg_resp.hovered() {
        if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
            let mut best_d2 = 100.0_f32; // within 10px of chord
            for (n, slot) in slots.iter().enumerate() {
                let d2 = point_to_chord_dist_sq(ptr, slot.ctrl);
                if d2 < best_d2 {
                    best_d2 = d2;
                    chord_hovered = Some(n);
                }
            }
        }
    }
    if let Some(ch_idx) = chord_hovered {
        let c = &contacts[ch_idx];
        let tip = format!(
            "{owner_name} ↔ {} ({})\n↑ Sent: {} · ↓ Received: {} · Shared: {}\nClick to read exchanges",
            c.name, c.role, c.sent, c.received, c.shared
        );
        if bg_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
        {
            selected = Some(c.person.clone());
        }
    }

    let focused_idx = card_hovered.or(chord_hovered);

    // Paint recessed well + subtle top legend strip (0px added height inside existing top margin)
    let painter = ui.painter_at(bounds);
    painter.rect(
        bounds,
        9.0_f32,
        palette.field,
        Stroke::new(1.0_f32, palette.border),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            egui::pos2(bounds.left() + 8.0_f32, bounds.top() + 1.0_f32),
            egui::pos2(bounds.right() - 8.0_f32, bounds.top() + 1.0_f32),
        ],
        Stroke::new(1.0_f32, palette.specular),
    );
    let hdr_y = bounds.top() + 13.0_f32;
    painter.text(
        egui::pos2(bounds.left() + 14.0_f32, hdr_y),
        egui::Align2::LEFT_CENTER,
        "BOND CHORDS",
        FontId::monospace(10.0_f32),
        palette.muted,
    );
    painter.text(
        egui::pos2(bounds.right() - 14.0_f32, hdr_y),
        egui::Align2::RIGHT_CENTER,
        "↑ sent   ↓ recv   ┈ shared",
        FontId::monospace(10.0_f32),
        palette.muted,
    );

    // Paint bond chords (unfocused first, focused chord on top)
    let paint_bond = |n: usize, contact: &MapContact, slot: &ChordSlot| {
        let is_focused = focused_idx == Some(n);
        let dimmed = focused_idx.is_some() && !is_focused;
        let alpha_scale = if dimmed {
            0.25_f32
        } else if is_focused {
            1.0_f32
        } else {
            0.84_f32
        };

        if contact.sent == 0 && contact.received == 0 {
            if contact.shared > 0 {
                let col = palette
                    .muted
                    .gamma_multiply(if is_focused { 0.92_f32 } else { 0.62_f32 * alpha_scale });
                paint_chord_curve(
                    &painter,
                    slot.ctrl,
                    Stroke::new(if is_focused { 1.5_f32 } else { 1.0_f32 }, col),
                    true,
                );
                painter.circle_filled(slot.ctrl[0], 2.0_f32, col);
                painter.circle_filled(slot.ctrl[3], 2.0_f32, col);
            }
            return;
        }

        let dom_col = if contact.sent >= contact.received {
            teal_ink
        } else {
            purple_ink
        };
        let direct_total = (contact.sent + contact.received) as f32;
        let base_w = 1.2_f32 + direct_total.ln_1p().min(2.2_f32) * 0.55_f32;
        let stroke_w = if is_focused { base_w + 0.65_f32 } else { base_w };

        if is_focused {
            paint_chord_curve(
                &painter,
                slot.ctrl,
                Stroke::new(
                    stroke_w + 3.2_f32,
                    dom_col.gamma_multiply(if dark { 0.24_f32 } else { 0.15_f32 }),
                ),
                false,
            );
        }
        let line_col = if is_focused {
            dom_col.gamma_multiply(0.95_f32)
        } else {
            palette
                .border
                .lerp_to_gamma(dom_col, if dark { 0.52_f32 } else { 0.48_f32 })
                .gamma_multiply(alpha_scale)
        };
        paint_chord_curve(&painter, slot.ctrl, Stroke::new(stroke_w, line_col), false);

        // Terminal port pips on Astrolabe rim and contact card port
        let pip_col = dom_col.gamma_multiply(alpha_scale);
        painter.circle_filled(slot.ctrl[0], if is_focused { 2.6_f32 } else { 2.0_f32 }, pip_col);
        painter.circle_filled(slot.ctrl[3], if is_focused { 2.6_f32 } else { 2.0_f32 }, pip_col);

        // Subtle directional micro-chevrons along the chord (outbound TEAL, inbound PURPLE)
        let chev_size = if is_focused { 6.2_f32 } else { 5.2_f32 };
        if contact.sent > 0 && contact.received > 0 {
            paint_micro_chevron(
                &painter,
                slot.ctrl,
                0.34_f32,
                true,
                chev_size,
                teal_ink.gamma_multiply(alpha_scale),
            );
            paint_micro_chevron(
                &painter,
                slot.ctrl,
                0.66_f32,
                false,
                chev_size,
                purple_ink.gamma_multiply(alpha_scale),
            );
        } else if contact.sent > 0 {
            paint_micro_chevron(
                &painter,
                slot.ctrl,
                0.50_f32,
                true,
                chev_size,
                teal_ink.gamma_multiply(alpha_scale),
            );
        } else if contact.received > 0 {
            paint_micro_chevron(
                &painter,
                slot.ctrl,
                0.50_f32,
                false,
                chev_size,
                purple_ink.gamma_multiply(alpha_scale),
            );
        }
    };

    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        if focused_idx != Some(n) {
            paint_bond(n, contact, slot);
        }
    }
    if let Some(hi) = focused_idx {
        paint_bond(hi, &contacts[hi], &slots[hi]);
    }

    // Paint contact cards
    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        paint_contact_card(ui, slot.node, contact, focused_idx == Some(n), paint_sigil);
    }

    // Center Optical Astrolabe crystal for the owner persona (zero monogram circles!)
    let sigil_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(56.0_f32));
    paint_sigil(ui, sigil_rect, owner);
    let owner_ink = palette.ink(persona_color(owner));
    let owner_max_w = (width - 2.0_f32 * node_width - 56.0_f32).max(60.0_f32);
    let owner_galley = egui::WidgetText::from(
        RichText::new(owner_name).strong().color(owner_ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        owner_max_w,
        egui::FontSelection::Default,
    );
    let owner_sz = owner_galley.size();
    let owner_rect = egui::Rect::from_center_size(
        center + egui::vec2(0.0_f32, 42.0_f32),
        egui::vec2(owner_sz.x.min(owner_max_w), owner_sz.y.max(16.0_f32)),
    );
    painter.galley(
        egui::pos2(
            owner_rect.center().x - owner_sz.x * 0.5_f32,
            owner_rect.center().y - owner_sz.y * 0.5_f32,
        ),
        owner_galley,
        owner_ink,
    );
    ui.interact(
        owner_rect,
        ui.id().with(("correspondence-owner-label", owner)),
        egui::Sense::hover(),
    )
    .on_hover_text(owner_name);

    // Hover exchange-count badge anchored cleanly over the focused chord midpoint
    if let Some(hi) = focused_idx {
        let c = &contacts[hi];
        let slot = &slots[hi];
        let badge_text = if c.sent > 0 && c.received > 0 {
            format!("↑{} · ↓{}", c.sent, c.received)
        } else if c.sent > 0 {
            format!("↑{} sent", c.sent)
        } else if c.received > 0 {
            format!("↓{} recv", c.received)
        } else if c.shared > 0 {
            format!("{} shared", c.shared)
        } else {
            "0 exchanges".to_owned()
        };
        let badge_col = if c.sent == 0 && c.received == 0 {
            palette.muted
        } else if c.sent >= c.received {
            teal_ink
        } else {
            purple_ink
        };
        let badge_galley = painter.layout_no_wrap(
            badge_text,
            FontId::monospace(10.0_f32),
            badge_col,
        );
        let badge_sz = badge_galley.size();
        let badge_w = (badge_sz.x + 14.0_f32).max(52.0_f32);
        let badge_h = (badge_sz.y + 6.0_f32).max(18.0_f32);
        let bx = slot.mid.x.clamp(
            bounds.left() + badge_w * 0.5_f32 + 6.0_f32,
            (bounds.right() - badge_w * 0.5_f32 - 6.0_f32).max(bounds.left() + badge_w * 0.5_f32 + 6.0_f32),
        );
        let by = slot.mid.y.clamp(bounds.top() + 26.0_f32, bounds.bottom() - 16.0_f32);
        let badge_rect =
            egui::Rect::from_center_size(egui::pos2(bx, by), egui::vec2(badge_w, badge_h));
        let badge_bg = Color32::from_rgba_unmultiplied(
            palette.panel.r(),
            palette.panel.g(),
            palette.panel.b(),
            242,
        );
        painter.rect(
            badge_rect,
            5,
            badge_bg,
            Stroke::new(1.0_f32, badge_col.gamma_multiply(0.80_f32)),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                badge_rect.center().x - badge_sz.x * 0.5_f32,
                badge_rect.center().y - badge_sz.y * 0.5_f32,
            ),
            badge_galley,
            badge_col,
        );
    }

    selected
}
