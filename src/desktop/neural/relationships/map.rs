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
        let field = egui::TextEdit::singleline(&mut self.filter)
            .hint_text("Find a person or operator…")
            .desired_width(ui.available_width().min(340.0_f32));
        let changed = ui.add(field).changed();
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
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(start > 0, egui::Button::new("Previous").small())
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.small(format!("{}–{end} of {total}", start + 1));
                if ui
                    .add_enabled(end < total, egui::Button::new("Next").small())
                    .clicked()
                {
                    self.page += 1;
                }
            });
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
    let name_galley = painter.layout(
        format!("{} · {}", contact.name, contact.role),
        egui::FontId::proportional(14.5_f32),
        p.text,
        max_text_w,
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
    let counts_galley = painter.layout(
        counts,
        egui::FontId::monospace(11.5_f32),
        p.muted,
        max_text_w,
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
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let (sig_rect, _) =
                ui.allocate_exact_size(egui::vec2(22.0_f32, 22.0_f32), egui::Sense::hover());
            match contact.person.kind {
                Kind::Persona => paint_sigil(ui, sig_rect, &contact.person.id),
                Kind::Operator => paint_operator_crest(ui, sig_rect, p),
            }
            ui.strong(&contact.label);
            let kind = event
                .map(|e| format!("{} from {}", title(s(e, "kind")), reader::sender(status, e)))
                .unwrap_or_else(|| "Open exchange".to_owned());
            if ui.link(kind).on_hover_text(reference).clicked() {
                action = Some(Action::Inspect(reference.to_owned()));
            }
            if let Some(event) = event {
                ui.small(s(event, "created_utc"));
            }
        });
        if let Some(event) = event {
            let body = &event["body"];
            if let Some(extract) = [
                "text",
                "reason",
                "title",
                "contribution",
                "finding",
                "description",
            ]
            .iter()
            .find_map(|key| body[*key].as_str().filter(|v| !v.trim().is_empty()))
            {
                let clean = strip_inline_markdown(extract);
                ui.add(egui::Label::new(home::short_text(&clean, 160)).truncate())
                    .on_hover_text(home::short_text(&clean, 480));
            }
        }
    }
    action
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
    let (bounds, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let palette = theme::palette(ui);
    ui.painter().rect(
        bounds,
        9.0_f32,
        palette.field,
        Stroke::new(1.0_f32, palette.border),
        egui::StrokeKind::Inside,
    );
    let center = bounds.center();
    let node_width = (width * 0.32_f32).clamp(210.0_f32, 300.0_f32);
    let mut selected = None;
    for (n, contact) in contacts.iter().enumerate() {
        let column = n % 2;
        let count = (contacts.len() + 1 - column) / 2;
        let y = bounds.top() + height * (n / 2 + 1) as f32 / (count + 1) as f32;
        let x = if column == 0 {
            bounds.left() + 14.0_f32 + node_width * 0.5_f32
        } else {
            bounds.right() - 14.0_f32 - node_width * 0.5_f32
        };
        let node = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(node_width, 62.0_f32));
        let edge = if column == 0 {
            node.right_center()
        } else {
            node.left_center()
        };
        connection(ui, center, edge, contact);
        let resp = ui
            .interact(node, ui.id().with(("contact-node", n, &contact.person.id)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("Read exchanges with {}", contact.label));
        paint_contact_card(ui, node, contact, resp.hovered(), paint_sigil);
        if resp.clicked() {
            selected = Some(contact.person.clone());
        }
    }
    // Center Optical Astrolabe crystal for the owner persona (zero monogram circles!)
    let sigil_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(56.0_f32));
    paint_sigil(ui, sigil_rect, owner);
    let label = egui::Rect::from_center_size(
        center + egui::vec2(0.0_f32, 42.0_f32),
        egui::vec2((width - 2.0_f32 * node_width - 56.0_f32).max(60.0_f32), 20.0_f32),
    );
    ui.place(
        label,
        egui::Label::new(
            RichText::new(owner_name)
                .strong()
                .color(palette.ink(persona_color(owner))),
        )
        .truncate(),
    )
    .on_hover_text(owner_name);
    selected
}

fn connection(ui: &Ui, from: egui::Pos2, to: egui::Pos2, contact: &MapContact) {
    let palette = theme::palette(ui);
    let dir = (to - from).normalized();
    let start = from + dir * 30.0_f32;
    if contact.sent == 0 && contact.received == 0 {
        if contact.shared > 0 {
            ui.painter().extend(egui::Shape::dashed_line(
                &[start, to],
                Stroke::new(1.0_f32, palette.muted.gamma_multiply(0.70_f32)),
                4.0_f32,
                4.0_f32,
            ));
        }
        return;
    }
    ui.painter().line_segment(
        [start, to],
        Stroke::new(1.25_f32, palette.border.lerp_to_gamma(palette.muted, 0.45_f32)),
    );
    let middle = start + (to - start) * 0.5_f32;
    for (count, direction, color) in [(contact.sent, dir, TEAL), (contact.received, -dir, PURPLE)] {
        if count == 0 {
            continue;
        }
        let base = middle + direction * 3.0_f32;
        let normal = egui::vec2(-direction.y, direction.x) * 3.5_f32;
        ui.painter().add(egui::Shape::convex_polygon(
            vec![base + direction * 9.0_f32, base + normal, base - normal],
            palette.ink(color),
            Stroke::NONE,
        ));
    }
}
