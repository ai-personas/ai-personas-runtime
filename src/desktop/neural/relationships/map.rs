//! Orbital Inter-Persona Flow & Bond Observatory.
//! Each connection represents recorded contact & real `FlowLedger` traffic from the selected persona's perspective.
use super::*;
use crate::desktop::flow::{FlowLedger, PairFlowEdge};

const PAGE_SIZE: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccountStatus {
    Current,
    Retired,
    None,
}

impl AccountStatus {
    fn from_row(row: &Value) -> Self {
        match row["note"]["status"].as_str() {
            Some("current") => Self::Current,
            Some("retired") => Self::Retired,
            _ => Self::None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Current => "Current account",
            Self::Retired => "Retired account",
            Self::None => "No account note",
        }
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::Current => "Current",
            Self::Retired => "Retired",
            Self::None => "Unnoted",
        }
    }
}

struct MapContact {
    person: Contact,
    label: String,
    name: String,
    role: &'static str,
    sent: u64,
    received: u64,
    shared: u64,
    activity_count: u64,
    note_status: AccountStatus,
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
        flow: &FlowLedger,
        page_scrolls: bool,
        paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
    ) -> Option<Action> {
        let viewport_h = (!page_scrolls).then(|| ui.available_height());
        people::scroll_section(ui, ("correspondence-map", owner), page_scrolls, |ui| {
            self.contacts(
                ui,
                status,
                owner,
                contacts,
                events,
                flow,
                viewport_h,
                paint_sigil,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn contacts(
        &mut self,
        ui: &mut Ui,
        status: &Value,
        owner: &str,
        contacts: &Arc<Vec<Value>>,
        events: &[Value],
        flow: &FlowLedger,
        viewport_h: Option<f32>,
        paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
    ) -> Option<Action> {
        if contacts.is_empty() {
            ui.weak("No named contacts have been recorded yet.");
            return None;
        }
        let content_top_y = ui.cursor().top();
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
                        activity_count: row["activity_count"].as_u64().unwrap_or(0),
                        note_status: AccountStatus::from_row(row),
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
        let used_above_graph = (ui.cursor().top() - content_top_y).max(0.0_f32);
        let fold_room = viewport_h.map(|vh| vh - used_above_graph - 6.0_f32);
        let selected = if ui.available_width() >= 640.0_f32 {
            graph(
                ui,
                visible,
                owner,
                name(status, owner),
                flow,
                fold_room,
                paint_sigil,
            )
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
                    .on_hover_text(format!(
                        "Read exchanges with {} · {}",
                        contact.label,
                        contact.note_status.label()
                    ))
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
    paint_account_ring(&painter, icon_rect.center(), 19.5_f32, contact.note_status, p);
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

fn paint_account_ring(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    status: AccountStatus,
    p: theme::Palette,
) {
    match status {
        AccountStatus::Current => {
            painter.circle_stroke(center, radius, Stroke::new(2.0_f32, p.ink(TEAL)));
        }
        AccountStatus::Retired => {
            let dashes = 14usize;
            let step = std::f32::consts::TAU / dashes as f32;
            let span = step * 0.52_f32;
            let stroke = Stroke::new(1.8_f32, p.muted.gamma_multiply(0.85_f32));
            for i in 0..dashes {
                let a0 = i as f32 * step - std::f32::consts::FRAC_PI_2;
                let a1 = a0 + span;
                let p0 = center + egui::vec2(a0.cos() * radius, a0.sin() * radius);
                let p1 = center + egui::vec2(a1.cos() * radius, a1.sin() * radius);
                painter.line_segment([p0, p1], stroke);
            }
        }
        AccountStatus::None => {
            painter.circle_stroke(
                center,
                radius,
                Stroke::new(1.0_f32, p.hairline.lerp_to_gamma(p.border, 0.5_f32)),
            );
        }
    }
}

fn is_recent_timestamp(created: i64, window_secs: i64) -> bool {
    if created <= 0 {
        return false;
    }
    let Ok(now_dur) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
        return false;
    };
    let created_secs = if created > 1_000_000_000_000 {
        created / 1000
    } else {
        created
    };
    let age = (now_dur.as_secs() as i64).saturating_sub(created_secs);
    (0..=window_secs).contains(&age)
}

fn orbital_angles_deg(count: usize) -> &'static [f32] {
    match count {
        0 => &[],
        1 => &[-26.0_f32],
        2 => &[-154.0_f32, -26.0_f32],
        3 => &[-154.0_f32, -90.0_f32, -26.0_f32],
        4 => &[-154.0_f32, -26.0_f32, 26.0_f32, 154.0_f32],
        5 => &[-154.0_f32, -90.0_f32, -26.0_f32, 26.0_f32, 154.0_f32],
        6 => &[-154.0_f32, -114.0_f32, -66.0_f32, -26.0_f32, 26.0_f32, 154.0_f32],
        7 => &[
            -154.0_f32, -116.0_f32, -64.0_f32, -26.0_f32, 26.0_f32, 118.0_f32, 154.0_f32,
        ],
        _ => &[
            -154.0_f32, -118.0_f32, -62.0_f32, -26.0_f32, 26.0_f32, 62.0_f32, 118.0_f32,
            154.0_f32,
        ],
    }
}

fn make_dual_lane_ctrl(
    origin: egui::Pos2,
    target: egui::Pos2,
    r_start: f32,
    r_end: f32,
    lane_sign: f32,
    lane_sep: f32,
) -> [egui::Pos2; 4] {
    let delta = target - origin;
    let dist = delta.length().max(1.0_f32);
    let dir = delta / dist;
    let perp = egui::vec2(-dir.y, dir.x);
    let p0 = origin + dir * r_start + perp * (lane_sign * (lane_sep * 0.55_f32));
    let p3 = target - dir * r_end + perp * (lane_sign * (lane_sep * 0.55_f32));
    let chord_len = (p3 - p0).length().max(1.0_f32);
    let bow = (chord_len * 0.16_f32).clamp(11.0_f32, 32.0_f32) + lane_sep;
    let c1 = p0 + dir * (chord_len * 0.34_f32) + perp * (lane_sign * bow);
    let c2 = p3 - dir * (chord_len * 0.34_f32) + perp * (lane_sign * bow);
    [p0, c1, c2, p3]
}

fn paint_channel_ticks(
    painter: &egui::Painter,
    ctrl: [egui::Pos2; 4],
    count: u32,
    color: Color32,
) {
    let ticks = count.clamp(1, 3) as usize;
    let params: &[f32] = match ticks {
        1 => &[0.50_f32],
        2 => &[0.44_f32, 0.56_f32],
        _ => &[0.40_f32, 0.50_f32, 0.60_f32],
    };
    for &t in params {
        let pos = chord_point(ctrl, t);
        let tang = chord_tangent(ctrl, t);
        let len = tang.length();
        if len <= 1e-4_f32 {
            continue;
        }
        let dir = tang / len;
        let perp = egui::vec2(-dir.y, dir.x);
        painter.line_segment(
            [pos - perp * 3.8_f32, pos + perp * 3.8_f32],
            Stroke::new(1.3_f32, color),
        );
    }
}

fn paint_warning_diamond(painter: &egui::Painter, center: egui::Pos2, radius: f32, p: theme::Palette) {
    let amber = p.ink(p.amber);
    let fill = p.wash(p.amber);
    let pts = vec![
        egui::pos2(center.x, center.y - radius),
        egui::pos2(center.x + radius, center.y),
        egui::pos2(center.x, center.y + radius),
        egui::pos2(center.x - radius, center.y),
    ];
    painter.add(egui::Shape::convex_polygon(
        pts,
        fill,
        Stroke::new(1.4_f32, amber),
    ));
    painter.circle_filled(center, 1.4_f32, amber);
}

fn paint_signal_beads(
    painter: &egui::Painter,
    ctrl: [egui::Pos2; 4],
    forward: bool,
    volume: u64,
    time: f64,
    phase_seed: f32,
    color: Color32,
    dark: bool,
) {
    let bead_count: usize = if volume >= 8 {
        3
    } else if volume >= 3 {
        2
    } else {
        1
    };
    let speed = 0.42_f64;
    let base_phase = ((time * speed) as f32 + phase_seed).rem_euclid(1.0_f32);
    let core_col = if dark {
        Color32::from_rgb(255, 252, 244)
    } else {
        color
    };
    for k in 0..bead_count {
        let raw_t = (base_phase + (k as f32) / (bead_count as f32)).rem_euclid(1.0_f32);
        let t = if forward { raw_t } else { 1.0_f32 - raw_t };
        let fade = (t * (1.0_f32 - t) * 4.0_f32).clamp(0.25_f32, 1.0_f32);
        let pos = chord_point(ctrl, t);
        painter.circle_filled(
            pos,
            4.8_f32,
            color.gamma_multiply(if dark { 0.30_f32 } else { 0.22_f32 } * fade),
        );
        painter.circle_filled(pos, 2.35_f32, core_col.gamma_multiply(fade));
    }
}

#[allow(clippy::too_many_arguments)]
fn graph(
    ui: &mut Ui,
    contacts: &[MapContact],
    owner: &str,
    owner_name: &str,
    flow: &FlowLedger,
    fold_room: Option<f32>,
    paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
) -> Option<Contact> {
    let width = ui.available_width();
    let base_height = if contacts.len() > 4 {
        324.0_f32
    } else {
        280.0_f32
    };
    let min_height = if contacts.len() > 4 {
        264.0_f32
    } else {
        252.0_f32
    };
    let height = match fold_room {
        Some(room) if room.is_finite() && room > 0.0_f32 => base_height.min(room.max(min_height)),
        _ => base_height,
    };
    let (bounds, bg_resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let palette = theme::palette(ui);
    let dark = palette.dark;
    let sw_gl = design::is_software_gl();
    let owner_ink = palette.ink(persona_color(owner));
    let amber_ink = palette.ink(palette.amber);
    let teal_ink = palette.ink(TEAL);

    let readout_h = 30.0_f32;
    let header_h = 22.0_f32;
    let stage = egui::Rect::from_min_max(
        egui::pos2(bounds.left() + 14.0_f32, bounds.top() + header_h + 2.0_f32),
        egui::pos2(bounds.right() - 14.0_f32, bounds.bottom() - readout_h - 4.0_f32),
    );
    let readout_rect = egui::Rect::from_min_max(
        egui::pos2(bounds.left() + 1.0_f32, bounds.bottom() - readout_h),
        egui::pos2(bounds.right() - 1.0_f32, bounds.bottom() - 1.0_f32),
    );
    let center = stage.center();
    let rx = (stage.width() * 0.40_f32).clamp(140.0_f32, 310.0_f32);
    let max_ry = if contacts.len() >= 7 {
        ((stage.height() * 0.5_f32 - 39.0_f32) / 0.883_f32).max(64.0_f32)
    } else {
        (stage.height() * 0.5_f32 - 24.0_f32).max(64.0_f32)
    };
    let ry = (stage.height() * 0.365_f32)
        .clamp(64.0_f32, 108.0_f32)
        .min(max_ry);

    struct OrbitalSlot<'a> {
        pos: egui::Pos2,
        sigil_rect: egui::Rect,
        pill_rect: egui::Rect,
        hit_rect: egui::Rect,
        out_ctrl: [egui::Pos2; 4],
        in_ctrl: [egui::Pos2; 4],
        mid: egui::Pos2,
        peer_ink: Color32,
        out_edge: Option<&'a PairFlowEdge>,
        in_edge: Option<&'a PairFlowEdge>,
        out_count: u64,
        in_count: u64,
        problem_count: u32,
        has_recent: bool,
    }

    let angles = orbital_angles_deg(contacts.len());
    let slots: Vec<OrbitalSlot<'_>> = contacts
        .iter()
        .enumerate()
        .map(|(n, contact)| {
            let deg = angles
                .get(n)
                .copied()
                .unwrap_or_else(|| -154.0_f32 + (n as f32) * (308.0_f32 / contacts.len().max(1) as f32));
            let rad = deg.to_radians();
            let pos = egui::pos2(center.x + rad.cos() * rx, center.y + rad.sin() * ry);
            let sigil_rect = egui::Rect::from_center_size(pos, egui::Vec2::splat(34.0_f32));
            let pill_w = (contact.name.chars().count() as f32 * 7.2_f32 + 20.0_f32).clamp(56.0_f32, 126.0_f32);
            let pill_center = egui::pos2(
                pos.x.clamp(stage.left() + pill_w * 0.5_f32, stage.right() - pill_w * 0.5_f32),
                (pos.y + 29.0_f32).min(stage.bottom() - 10.0_f32),
            );
            let pill_rect = egui::Rect::from_center_size(pill_center, egui::vec2(pill_w, 18.0_f32));
            let hit_rect = sigil_rect.expand(6.0_f32).union(pill_rect.expand(2.0_f32));

            let (out_edge, in_edge) = match contact.person.kind {
                Kind::Persona => flow.pair_summary(owner, &contact.person.id),
                Kind::Operator => (None, None),
            };
            let out_count = out_edge.map_or(0, |e| u64::from(e.total)).max(contact.sent);
            let in_count = in_edge.map_or(0, |e| u64::from(e.total)).max(contact.received);
            let problem_count = out_edge.map_or(0, |e| e.problem_count)
                + in_edge.map_or(0, |e| e.problem_count);
            let has_recent = out_edge.is_some_and(|e| is_recent_timestamp(e.latest_created, 15))
                || in_edge.is_some_and(|e| is_recent_timestamp(e.latest_created, 15));

            let both_lanes = out_count > 0 && in_count > 0;
            let lane_sep = if both_lanes { 6.5_f32 } else { 5.2_f32 };
            let out_ctrl = make_dual_lane_ctrl(center, pos, 32.0_f32, 23.0_f32, 1.0_f32, lane_sep);
            let in_ctrl = make_dual_lane_ctrl(center, pos, 32.0_f32, 23.0_f32, -1.0_f32, lane_sep);
            let mid = egui::pos2((center.x + pos.x) * 0.5_f32, (center.y + pos.y) * 0.5_f32);
            let peer_ink = match contact.person.kind {
                Kind::Persona => palette.ink(persona_color(&contact.person.id)),
                Kind::Operator => palette.ink(theme::BLUE),
            };

            OrbitalSlot {
                pos,
                sigil_rect,
                pill_rect,
                hit_rect,
                out_ctrl,
                in_ctrl,
                mid,
                peer_ink,
                out_edge,
                in_edge,
                out_count,
                in_count,
                problem_count,
                has_recent,
            }
        })
        .collect();

    // Hit-test orbital nodes first, then dual-lane ribbons so hover/click highlights on the same frame.
    let mut selected = None;
    let mut node_hovered: Option<usize> = None;
    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        let mut tip = format!(
            "{} ({}) · {}\n→ {} outbound · ← {} inbound · {} shared · {} {}",
            contact.name,
            contact.role,
            contact.note_status.label(),
            slot.out_count,
            slot.in_count,
            contact.shared,
            contact.activity_count,
            if contact.activity_count == 1 {
                "activity"
            } else {
                "activities"
            }
        );
        if slot.problem_count > 0 {
            tip.push_str(&format!("\n⚠ {} flow problem(s) recorded", slot.problem_count));
        }
        let resp = ui
            .interact(
                slot.hit_rect,
                ui.id().with(("orbital-contact-node", n, &contact.person.id)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip);
        if resp.hovered() || resp.has_focus() {
            node_hovered = Some(n);
        }
        if resp.clicked() {
            selected = Some(contact.person.clone());
        }
    }

    let mut ribbon_hovered: Option<usize> = None;
    if node_hovered.is_none() && bg_resp.hovered() {
        if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
            let mut best_d2 = 121.0_f32; // within 11px of either lane
            for (n, slot) in slots.iter().enumerate() {
                let d2 = point_to_chord_dist_sq(ptr, slot.out_ctrl)
                    .min(point_to_chord_dist_sq(ptr, slot.in_ctrl));
                if d2 < best_d2 {
                    best_d2 = d2;
                    ribbon_hovered = Some(n);
                }
            }
        }
    }
    if let Some(ri) = ribbon_hovered {
        let c = &contacts[ri];
        let s = &slots[ri];
        let tip = format!(
            "{owner_name} ↔ {}\n→ {} outbound · ← {} inbound · {} shared\nClick to inspect exchanges",
            c.name, s.out_count, s.in_count, c.shared
        );
        if bg_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
        {
            selected = Some(c.person.clone());
        }
    }

    let focused_idx = node_hovered.or(ribbon_hovered);

    // Strict 0.0 Hz idle CPU: ONLY schedule calm animation repaint when a pair is hovered/focused
    // OR has a live/recent (<15s) relay.
    let any_animated = focused_idx.is_some() || slots.iter().any(|s| s.has_recent);
    let anim_time = if any_animated {
        ui.ctx()
            .request_repaint_after(design::calm_animation_interval(45));
        ui.input(|i| i.time)
    } else {
        0.0_f64
    };

    // Paint Observatory enclosure + subtle orbital calibration ellipse.
    let painter = ui.painter_at(bounds);
    painter.rect(
        bounds,
        9.0_f32,
        palette.field,
        Stroke::new(1.0_f32, palette.border),
        egui::StrokeKind::Inside,
    );
    design::specimen_card_chrome(&painter, bounds, 9.0_f32, None, palette, dark);

    // Subtle astronomical orbital track ellipse
    {
        const SEGMENTS: usize = 64;
        let mut ring_pts = Vec::with_capacity(SEGMENTS + 1);
        for i in 0..=SEGMENTS {
            let a = (i as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
            ring_pts.push(egui::pos2(center.x + a.cos() * rx, center.y + a.sin() * ry));
        }
        painter.extend(egui::Shape::dashed_line(
            &ring_pts,
            Stroke::new(
                0.85_f32,
                palette
                    .hairline
                    .gamma_multiply(if dark { 0.85_f32 } else { 0.95_f32 }),
            ),
            4.0_f32,
            5.0_f32,
        ));
    }

    // Minimal observatory header caption inside top margin (zero extra toolbar!)
    let hdr_y = bounds.top() + 13.0_f32;
    painter.text(
        egui::pos2(bounds.left() + 14.0_f32, hdr_y),
        egui::Align2::LEFT_CENTER,
        "ORBITAL FLOW OBSERVATORY",
        FontId::monospace(10.0_f32),
        palette.muted,
    );
    painter.text(
        egui::pos2(bounds.right() - 14.0_f32, hdr_y),
        egui::Align2::RIGHT_CENTER,
        "→ outbound   ← inbound   ○ account ring",
        FontId::monospace(10.0_f32),
        palette.muted,
    );

    // Paint luminous dual-lane directional Bezier ribbons (unfocused first, focused on top)
    let paint_pair_ribbons = |n: usize, contact: &MapContact, slot: &OrbitalSlot<'_>| {
        let is_focused = focused_idx == Some(n);
        let dimmed = focused_idx.is_some() && !is_focused;
        let alpha_scale = if dimmed {
            0.22_f32
        } else if is_focused {
            1.0_f32
        } else {
            0.86_f32
        };
        let animate_this = is_focused || slot.has_recent;

        if slot.out_count == 0 && slot.in_count == 0 {
            if contact.shared > 0 {
                let col = palette
                    .muted
                    .gamma_multiply(if is_focused { 0.92_f32 } else { 0.58_f32 * alpha_scale });
                let neutral_ctrl =
                    make_dual_lane_ctrl(center, slot.pos, 32.0_f32, 23.0_f32, 1.0_f32, 4.0_f32);
                paint_chord_curve(
                    &painter,
                    neutral_ctrl,
                    Stroke::new(if is_focused { 1.5_f32 } else { 1.0_f32 }, col),
                    true,
                );
            }
            return;
        }

        let paint_lane = |ctrl: [egui::Pos2; 4],
                          count: u64,
                          forward: bool,
                          hue: Color32,
                          edge: Option<&PairFlowEdge>,
                          seed_offset: f32| {
            if count == 0 {
                return;
            }
            let base_w = (1.2_f32 + (count as f32).ln_1p() * 0.92_f32).clamp(1.2_f32, 4.4_f32);
            let stroke_w = if is_focused {
                (base_w + 0.55_f32).min(4.8_f32)
            } else {
                base_w
            };

            // Soft outer atmospheric bloom (skipped on non-hovered edges under software GL)
            if !sw_gl || is_focused {
                let bloom_alpha = if is_focused {
                    if dark { 0.28_f32 } else { 0.17_f32 }
                } else {
                    (if dark { 0.16_f32 } else { 0.09_f32 }) * alpha_scale
                };
                paint_chord_curve(
                    &painter,
                    ctrl,
                    Stroke::new(stroke_w + 4.4_f32, hue.gamma_multiply(bloom_alpha)),
                    false,
                );
            }

            let core_col = if is_focused {
                hue
            } else {
                palette
                    .border
                    .lerp_to_gamma(hue, if dark { 0.68_f32 } else { 0.62_f32 })
                    .gamma_multiply(alpha_scale)
            };
            paint_chord_curve(&painter, ctrl, Stroke::new(stroke_w, core_col), false);

            // Tension core overlay when this lane recorded problems
            let lane_problems = edge.map_or(0, |e| e.problem_count);
            if lane_problems > 0 {
                paint_chord_curve(
                    &painter,
                    ctrl,
                    Stroke::new(1.25_f32, amber_ink.gamma_multiply(alpha_scale)),
                    false,
                );
            }

            // Channel calibration ticks for files / deliveries on this lane
            let channel_items = edge.map_or(0, |e| e.file_count.saturating_add(e.deliveries));
            if channel_items > 0 {
                paint_channel_ticks(
                    &painter,
                    ctrl,
                    channel_items,
                    hue.gamma_multiply(alpha_scale),
                );
            }

            // Crisp directional chevron
            let chev_size = if is_focused { 6.2_f32 } else { 5.0_f32 };
            paint_micro_chevron(
                &painter,
                ctrl,
                if forward { 0.64_f32 } else { 0.36_f32 },
                forward,
                chev_size,
                hue.gamma_multiply(alpha_scale),
            );

            // Terminal port pips
            let pip_r = if is_focused { 2.4_f32 } else { 1.8_f32 };
            painter.circle_filled(ctrl[0], pip_r, hue.gamma_multiply(alpha_scale));
            painter.circle_filled(ctrl[3], pip_r, hue.gamma_multiply(alpha_scale));

            // Directional luminous signal beads ONLY when hovered/focused or recent (<15s)
            if animate_this {
                paint_signal_beads(
                    &painter,
                    ctrl,
                    forward,
                    count,
                    anim_time,
                    (n as f32) * 0.19_f32 + seed_offset,
                    hue,
                    dark,
                );
            }
        };

        paint_lane(
            slot.out_ctrl,
            slot.out_count,
            true,
            owner_ink,
            slot.out_edge,
            0.0_f32,
        );
        paint_lane(
            slot.in_ctrl,
            slot.in_count,
            false,
            slot.peer_ink,
            slot.in_edge,
            0.47_f32,
        );

        if slot.problem_count > 0 {
            paint_warning_diamond(&painter, slot.mid, if is_focused { 6.0_f32 } else { 5.0_f32 }, palette);
        }
    };

    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        if focused_idx != Some(n) {
            paint_pair_ribbons(n, contact, slot);
        }
    }
    if let Some(hi) = focused_idx {
        paint_pair_ribbons(hi, &contacts[hi], &slots[hi]);
    }

    // Center focal persona 56px trait-seeded Optical Astrolabe sigil + subtle focal halo + name pill
    let focal_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(56.0_f32));
    painter.circle_stroke(
        center,
        31.5_f32,
        Stroke::new(
            1.4_f32,
            owner_ink.gamma_multiply(if dark { 0.55_f32 } else { 0.45_f32 }),
        ),
    );
    paint_sigil(ui, focal_rect, owner);
    {
        let owner_max_w = 136.0_f32;
        let owner_galley = egui::WidgetText::from(
            RichText::new(owner_name).size(12.0_f32).strong().color(owner_ink),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            owner_max_w,
            egui::FontSelection::Default,
        );
        let osz = owner_galley.size();
        let pill_rect = egui::Rect::from_center_size(
            center + egui::vec2(0.0_f32, 41.0_f32),
            egui::vec2((osz.x + 14.0_f32).min(owner_max_w + 14.0_f32), 19.0_f32),
        );
        painter.rect(
            pill_rect,
            6.0_f32,
            palette.panel,
            Stroke::new(1.0_f32, owner_ink.gamma_multiply(0.45_f32)),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                pill_rect.center().x - osz.x * 0.5_f32,
                pill_rect.center().y - osz.y * 0.5_f32,
            ),
            owner_galley,
            owner_ink,
        );
    }

    // Orbital counterparty nodes: 34px trait-seeded sigil + 2px Relationship Account Ring + activity indicator + name pill
    for (n, (contact, slot)) in contacts.iter().zip(&slots).enumerate() {
        let is_focused = focused_idx == Some(n);
        let dimmed = focused_idx.is_some() && !is_focused;

        // Soft focus halo behind hovered/focused sigil
        if is_focused {
            painter.circle_filled(
                slot.pos,
                24.0_f32,
                slot.peer_ink
                    .gamma_multiply(if dark { 0.22_f32 } else { 0.13_f32 }),
            );
        }

        // Recessed plinth behind sigil so dashed orbital track never cuts through it
        painter.circle_filled(slot.pos, 20.0_f32, palette.field);

        match contact.person.kind {
            Kind::Persona => paint_sigil(ui, slot.sigil_rect, &contact.person.id),
            Kind::Operator => paint_operator_crest(ui, slot.sigil_rect, palette),
        }

        // 2px Relationship Account Ring (Current = solid TEAL, Retired = dashed muted, None = hairline)
        paint_account_ring(&painter, slot.pos, 20.5_f32, contact.note_status, palette);

        // Subtle activity indicator badge at top-right of the orbital ring
        if contact.activity_count > 0 {
            let act_center = slot.pos + egui::vec2(15.5_f32, -15.5_f32);
            let act_txt = if contact.activity_count > 99 {
                "99+".to_owned()
            } else {
                contact.activity_count.to_string()
            };
            let act_galley =
                painter.layout_no_wrap(act_txt, FontId::monospace(9.0_f32), palette.muted);
            let act_w = (act_galley.size().x + 7.0_f32).max(14.0_f32);
            let act_rect = egui::Rect::from_center_size(act_center, egui::vec2(act_w, 13.0_f32));
            painter.rect(
                act_rect,
                5.0_f32,
                palette.panel,
                Stroke::new(0.9_f32, palette.border),
                egui::StrokeKind::Inside,
            );
            let asz = act_galley.size();
            painter.galley(
                egui::pos2(
                    act_rect.center().x - asz.x * 0.5_f32,
                    act_rect.center().y - asz.y * 0.5_f32,
                ),
                act_galley,
                if is_focused { palette.text } else { palette.muted },
            );
        }

        // Crisp name pill cleanly below the sigil
        let pill_fill = if is_focused {
            palette.panel.lerp_to_gamma(slot.peer_ink, if dark { 0.16_f32 } else { 0.09_f32 })
        } else {
            palette.panel
        };
        let pill_border = if is_focused {
            slot.peer_ink.gamma_multiply(0.80_f32)
        } else if dimmed {
            palette.hairline
        } else {
            palette.border
        };
        let pill_text_col = if is_focused {
            palette.ink_on(slot.peer_ink, pill_fill)
        } else if dimmed {
            palette.muted
        } else {
            palette.text
        };
        let max_label_w = (slot.pill_rect.width() - 10.0_f32).max(36.0_f32);
        let name_galley = egui::WidgetText::from(
            RichText::new(&contact.name)
                .size(11.5_f32)
                .color(pill_text_col),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_label_w,
            egui::FontSelection::Default,
        );
        let nsz = name_galley.size();
        let tight_pill = egui::Rect::from_center_size(
            slot.pill_rect.center(),
            egui::vec2((nsz.x + 12.0_f32).min(slot.pill_rect.width()), 18.0_f32),
        );
        painter.rect(
            tight_pill,
            5.0_f32,
            pill_fill,
            Stroke::new(if is_focused { 1.2_f32 } else { 0.9_f32 }, pill_border),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                tight_pill.center().x - nsz.x * 0.5_f32,
                tight_pill.center().y - nsz.y * 0.5_f32,
            ),
            name_galley,
            pill_text_col,
        );
    }

    // Docked single-strip Observatory Readout Bar along the bottom edge of the map canvas
    painter.rect_filled(
        readout_rect,
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: 8,
            se: 8,
        },
        palette.header,
    );
    painter.line_segment(
        [
            egui::pos2(readout_rect.left(), readout_rect.top()),
            egui::pos2(readout_rect.right(), readout_rect.top()),
        ],
        Stroke::new(1.0_f32, palette.hairline),
    );

    let readout_idx = focused_idx.or_else(|| {
        slots
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| s.out_count + s.in_count)
            .map(|(i, _)| i)
    });
    if let Some(idx) = readout_idx {
        let c = &contacts[idx];
        let s = &slots[idx];
        let files = s.out_edge.map_or(0, |e| e.file_count) + s.in_edge.map_or(0, |e| e.file_count);
        let reviews = s.out_edge.map_or(0, |e| e.reviews) + s.in_edge.map_or(0, |e| e.reviews);
        let agreements =
            s.out_edge.map_or(0, |e| e.agreements) + s.in_edge.map_or(0, |e| e.agreements);
        let latest_headline = match (s.out_edge, s.in_edge) {
            (Some(a), Some(b)) => {
                if a.latest_created >= b.latest_created {
                    a.latest_headline.as_deref().or(b.latest_headline.as_deref())
                } else {
                    b.latest_headline.as_deref().or(a.latest_headline.as_deref())
                }
            }
            (Some(a), None) => a.latest_headline.as_deref(),
            (None, Some(b)) => b.latest_headline.as_deref(),
            (None, None) => None,
        };

        let mut x = readout_rect.left() + 12.0_f32;
        let cy = readout_rect.center().y;
        let max_x = readout_rect.right() - 12.0_f32;

        let mut paint_seg = |text: &str, color: Color32, mono: bool, bold: bool| {
            if x >= max_x - 24.0_f32 {
                return;
            }
            let mut rt = RichText::new(text).size(11.0_f32).color(color);
            if mono {
                rt = rt.monospace();
            }
            if bold {
                rt = rt.strong();
            }
            let avail = (max_x - x).max(20.0_f32);
            let galley = egui::WidgetText::from(rt).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                avail,
                egui::FontSelection::Default,
            );
            let sz = galley.size();
            painter.galley(egui::pos2(x, cy - sz.y * 0.5_f32), galley, color);
            x += sz.x + 8.0_f32;
        };

        let prefix = if focused_idx.is_some() { "" } else { "Top · " };
        paint_seg(&format!("{prefix}{}", c.name), palette.text, false, true);
        paint_seg(
            &format!("→{}", s.out_count),
            palette.ink_on(owner_ink, palette.header),
            true,
            true,
        );
        paint_seg(
            &format!("←{}", s.in_count),
            palette.ink_on(s.peer_ink, palette.header),
            true,
            true,
        );
        let status_col = match c.note_status {
            AccountStatus::Current => palette.ink_on(teal_ink, palette.header),
            AccountStatus::Retired | AccountStatus::None => palette.muted,
        };
        paint_seg(c.note_status.short_label(), status_col, true, false);
        if files > 0 {
            paint_seg(&format!("{files} files"), palette.muted, true, false);
        }
        if reviews > 0 {
            paint_seg(&format!("{reviews} rev"), palette.muted, true, false);
        }
        if agreements > 0 {
            paint_seg(&format!("{agreements} agr"), palette.muted, true, false);
        }
        if s.problem_count > 0 {
            paint_seg(
                &format!("⚠ {} tension", s.problem_count),
                palette.ink_on(amber_ink, palette.header),
                true,
                true,
            );
        }
        if let Some(hl) = latest_headline {
            paint_seg(&format!("· {hl}"), palette.muted, false, false);
        }
    }

    selected
}
