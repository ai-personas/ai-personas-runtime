//! A chronological score of actual work. Each column is one event, not a time
//! interval or a measure of progress. Addressed exchanges join lanes; room
//! broadcasts span all peers with a dashed track.
use super::*;

const COLUMNS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tool,
    File,
    Message,
    Request,
    Return,
    Issue,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Tool => "Tool",
            Self::File => "File",
            Self::Message => "Message",
            Self::Request => "Request",
            Self::Return => "Update",
            Self::Issue => "Issue",
        }
    }
    fn classify(e: &Value) -> Option<Self> {
        let (k, body) = (s(e, "kind"), &e["body"]);
        if e["invocation"].is_null() {
            return match k {
                "user_message" if body["human_request"].is_string() => Some(Self::Return),
                "human_request_progress" => Some(Self::Return),
                "user_message" => Some(Self::Message),
                _ => None,
            };
        }
        match k {
            "message" | "reply" => Some(Self::Message),
            "human_request" | "human_request_packet" if e["target"] == "user" => Some(Self::Request),
            // Ignore the second, broadcast summary of the very same issue.
            "delivery" if body["record"]["owner"] == e["actor"] && e["target"] != "*" => {
                Some(Self::Issue)
            }
            "tool_result" if body["context"] == "complete" && e["target"] == e["actor"] => {
                if e["tool_outcome"]["file_reference"].is_string() {
                    Some(Self::File)
                } else if body["effect"].is_string() {
                    Some(Self::Tool)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Mark {
    index: usize,
    kind: Kind,
}
#[derive(Default)]
struct Tracks {
    all: Vec<Mark>,
    exchanges: Vec<Mark>,
    handoffs: Vec<Mark>,
}
#[derive(Default)]
pub(in super::super) struct Loom {
    tracks: BTreeMap<String, Tracks>,
    filter: usize,
    selected: Option<String>,
    // Holding a page pins both its activity and its end while events arrive.
    held: Option<(String, usize)>,
}
impl Loom {
    pub(in super::super) fn observe(&mut self, rows: &[Value], start: usize) {
        for (i, event) in rows.iter().enumerate() {
            let Some(kind) = Kind::classify(event) else {
                continue;
            };
            let Some(work) = event["work"].as_str() else {
                continue;
            };
            let tracks = self.tracks.entry(work.into()).or_default();
            let mark = Mark {
                index: start + i,
                kind,
            };
            tracks.all.push(mark);
            match kind {
                Kind::Message => tracks.exchanges.push(mark),
                Kind::File | Kind::Issue | Kind::Request | Kind::Return => {
                    tracks.handoffs.push(mark)
                }
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lane<'a> {
    Persona(&'a str),
    Human(&'a str),
}
impl Lane<'_> {
    fn name(self, app: &App) -> String {
        match self {
            Self::Persona("*") | Self::Human("*") => "all peers".into(),
            Self::Persona("") => "Unknown".into(),
            Self::Persona(p) => app.label(p).into(),
            Self::Human("user") => "Requester".into(),
            Self::Human("") => "Human".into(),
            Self::Human(h) => format!("Human · {h}"),
        }
    }
    fn tint(self, ui: &Ui) -> Color32 {
        theme::palette(ui).ink(match self {
            Self::Persona("*") | Self::Human("*") => TEAL,
            Self::Persona("") => theme::palette(ui).muted,
            Self::Persona(p) => persona_color(p),
            Self::Human(_) => theme::palette(ui).muted,
        })
    }
}
struct Beat<'a> {
    event: &'a Value,
    kind: Kind,
    from: Lane<'a>,
    to: Option<Lane<'a>>,
    broadcast: bool,
}
impl<'a> Beat<'a> {
    fn new(event: &'a Value, kind: Kind) -> Self {
        let (actor, target) = (s(event, "actor"), s(event, "target"));
        let body_to = s(&event["body"], "to");
        let human = event["invocation"].is_null();
        let from = if human {
            Lane::Human(actor)
        } else {
            Lane::Persona(actor)
        };
        let addressed = matches!(
            kind,
            Kind::Message | Kind::Request | Kind::Return | Kind::Issue
        );
        let broadcast = addressed && (target == "*" || body_to == "*");
        let recipient = if !target.is_empty() { target } else { body_to };
        let to = (!broadcast && !recipient.is_empty() && recipient != "*" && addressed)
            .then(|| {
                if !human && recipient == "user" {
                    Lane::Human(recipient)
                } else {
                    Lane::Persona(recipient)
                }
            })
            .filter(|lane| *lane != from);
        Self {
            event,
            kind,
            from,
            to,
            broadcast,
        }
    }
    fn seq(&self) -> i64 {
        self.event["event"].as_i64().unwrap_or_default()
    }
    fn kind_label(&self) -> &'static str {
        if self.broadcast {
            "Room broadcast"
        } else {
            self.kind.label()
        }
    }
    fn column_label(&self) -> &'static str {
        if self.broadcast {
            "Broadcast"
        } else {
            self.kind.label()
        }
    }
    fn detail(&self) -> String {
        let e = self.event;
        let body = &e["body"];
        match self.kind {
            Kind::Tool => {
                let tool = s(body, "tool");
                let label = s(&e["tool_outcome"], "label");
                if label.is_empty() {
                    tool.into()
                } else {
                    format!("{tool} · {label}")
                }
            }
            Kind::File => s(&e["tool_outcome"], "file_path").into(),
            Kind::Issue => s(&body["record"], "title").into(),
            Kind::Request => s(body, "title").into(),
            Kind::Message | Kind::Return => short_text(s(body, "text"), 160),
        }
    }
    fn who(&self, app: &App) -> String {
        let mut who = self.from.name(app);
        if self.broadcast {
            who.push_str(" → all peers");
        } else if let Some(to) = self.to {
            who.push_str(" → ");
            who.push_str(&to.name(app));
        }
        who
    }
    fn caption(&self, app: &App) -> String {
        let who = self.who(app);
        let detail = self.detail();
        let label = self.kind_label();
        if detail.is_empty() {
            format!("#{seq}  {who} · {label}", seq = self.seq())
        } else {
            format!("#{seq}  {who} · {label}: {detail}", seq = self.seq())
        }
    }
    fn compact_broadcast_caption(&self, app: &App) -> String {
        let who = self.who(app);
        let detail = self.detail();
        if detail.is_empty() {
            format!("#{seq}  {who}", seq = self.seq())
        } else {
            format!("#{seq}  {who}: {detail}", seq = self.seq())
        }
    }
}

impl App {
    pub(super) fn activity_loom(&mut self, ui: &mut Ui) -> Option<(String, Option<i64>)> {
        let latest = self.home_index.activities.first()?;
        let latest = latest.id.clone();
        let mut open = None;
        ui.horizontal_wrapped(|ui| {
            theme::glyph(ui, Icon::Activity, theme::palette(ui).accent);
            ui.label(design::display("Activity timeline", 26.0_f32));
            theme::badge(
                ui,
                if self.home.loom.held.is_some() {
                    "Held"
                } else {
                    "Latest"
                },
                TEAL,
            );
            if self.home_index.activities.len() > 1 {
                let loom = &mut self.home.loom;
                egui::ComboBox::from_id_salt("loom-activity")
                    .selected_text("Choose activity")
                    .width(138.0_f32)
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.set_max_width(
                            (ui.ctx().content_rect().width() - 32.0_f32).clamp(120.0_f32, 440.0_f32),
                        );
                        if ui
                            .selectable_value(&mut loom.selected, None, "Follow workspace")
                            .clicked()
                        {
                            loom.held = None;
                        }
                        for a in &self.home_index.activities {
                            if ui
                                .selectable_value(
                                    &mut loom.selected,
                                    Some(a.id.clone()),
                                    short_text(&a.title, 60),
                                )
                                .on_hover_text(&a.title)
                                .clicked()
                            {
                                loom.held = None;
                            }
                        }
                    });
            }
        });
        ui.add_space(4.0_f32);
        let work = self
            .home
            .loom
            .held
            .as_ref()
            .map(|(w, _)| w)
            .or(self.home.loom.selected.as_ref())
            .unwrap_or(&latest)
            .clone();
        let activity = self.home_index.activity(&work)?;
        if title_link(ui, &activity.title, &activity.id).clicked() {
            open = Some(None);
        }
        ui.add_space(4.0_f32);
        let loom = &mut self.home.loom;
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["All marks", "Messages", "Files & handoffs"]
                .into_iter()
                .enumerate()
            {
                if ui.selectable_value(&mut loom.filter, i, label).changed() {
                    // Keep the selected activity if its reader had held it.
                    if let Some((_, end)) = &mut loom.held {
                        *end = usize::MAX;
                    }
                }
            }
        });
        ui.add_space(6.0_f32);
        let marks: &[Mark] = loom
            .tracks
            .get(&work)
            .map(|t| match loom.filter {
                1 => &t.exchanges,
                2 => &t.handoffs,
                _ => &t.all,
            })
            .map(Vec::as_slice)
            .unwrap_or_default();
        let total = marks.len();
        let end = loom.held.as_ref().map_or(total, |(_, n)| (*n).min(total));
        if let Some((_, n)) = &mut loom.held {
            *n = end;
        }
        let start = end.saturating_sub(COLUMNS);
        let beats: Vec<_> = marks[start..end]
            .iter()
            .filter_map(|m| self.events.get(m.index).map(|ev| Beat::new(ev, m.kind)))
            .collect();
        if beats.is_empty() {
            ui.small("No matching records in this activity yet.");
        } else {
            let lanes: BTreeSet<_> = beats
                .iter()
                .flat_map(|b| std::iter::once(b.from).chain(b.to))
                .collect();
            let has_broadcast = beats.iter().any(|b| b.broadcast);
            if ui.available_width() >= 395.0_f32 && lanes.len() <= 5 {
                if let Some(event) = score(ui, self, &beats, &lanes.into_iter().collect::<Vec<_>>())
                {
                    open = Some(Some(event));
                }
                ui.add_space(4.0_f32);
                ui.small(if has_broadcast {
                    "Read left to right. A solid mark shows the author, a ring shows the addressee, and a dashed track broadcasts to all peers. Select a column to read the record."
                } else {
                    "Read left to right. A solid mark shows the author and a ring shows the addressee. Select a column to read the record."
                });
            } else {
                for (idx, b) in beats.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(2.0_f32);
                    }
                    let detail = b.caption(self);
                    let summary = if b.broadcast {
                        b.compact_broadcast_caption(self)
                    } else {
                        detail.clone()
                    };
                    ui.horizontal(|ui| {
                        if b.broadcast {
                            theme::badge(ui, "Room broadcast", TEAL);
                        }
                        let prev_wrap = ui.style().wrap_mode;
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let link = ui
                            .link(short_text(&summary, row_limit(ui, 1.1_f32)))
                            .on_hover_ui(|ui| {
                                ui.set_max_width(360.0_f32);
                                if b.broadcast {
                                    ui.horizontal_wrapped(|ui| {
                                        theme::badge(ui, "Room broadcast", TEAL);
                                        ui.small("Delivered to all peers");
                                    });
                                }
                                ui.add(egui::Label::new(&detail).wrap());
                                let utc = s(b.event, "created_utc");
                                if !utc.is_empty() {
                                    ui.small(utc);
                                }
                            });
                        ui.style_mut().wrap_mode = prev_wrap;
                        if link.clicked() {
                            open = Some(Some(b.seq()));
                        }
                    });
                }
            }
        }
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            if total > 0 {
                ui.small(format!("{}–{end} of {total}", start + 1));
            }
            if ui
                .add_enabled(start > 0, egui::Button::new("Older").small())
                .clicked()
            {
                self.home.loom.held = Some((work.clone(), start));
            }
            if self.home.loom.held.is_some() {
                if ui
                    .add_enabled(end < total, egui::Button::new("Newer").small())
                    .clicked()
                {
                    self.home.loom.held = Some((work.clone(), (end + COLUMNS).min(total)));
                }
                if ui.small_button("Follow latest").clicked() {
                    self.home.loom.held = None;
                }
            } else if total > 0 && ui.small_button("Hold").clicked() {
                self.home.loom.held = Some((work.clone(), end));
            }
        });
        open.map(|event| (work, event))
    }
}

fn score(ui: &mut Ui, app: &App, beats: &[Beat<'_>], lanes: &[Lane<'_>]) -> Option<i64> {
    let p = theme::palette(ui);
    let top_pad = 32.0_f32;
    let row_step = 24.0_f32;
    let bottom_pad = 16.0_f32;
    let height = top_pad + row_step * lanes.len().saturating_sub(1) as f32 + bottom_pad;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0_f32), height),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0_f32, p.canvas);
    painter.rect_stroke(
        rect,
        6.0_f32,
        Stroke::new(1.0_f32, p.border.gamma_multiply(0.75_f32)),
        egui::StrokeKind::Inside,
    );
    let axis = rect.left() + (rect.width() * 0.25_f32).clamp(92.0_f32, 136.0_f32);
    let right_pad = 8.0_f32;
    let step = ((rect.right() - right_pad - axis) / beats.len().max(1) as f32).min(96.0_f32);
    let y = |i: usize| rect.top() + top_pad + row_step * i as f32;
    for (i, lane) in lanes.iter().enumerate() {
        let at = y(i);
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 9.0_f32, at - 10.0_f32),
            egui::pos2(axis - 6.0_f32, at + 10.0_f32),
        );
        let name = lane.name(app);
        let tint = lane.tint(ui);
        let galley = egui::WidgetText::from(
            RichText::new(&name)
                .font(FontId::proportional(13.0_f32))
                .color(tint),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            label_rect.width().max(1.0_f32),
            egui::TextStyle::Body,
        );
        ui.painter_at(label_rect).galley(
            egui::pos2(label_rect.left(), at - galley.size().y * 0.5_f32),
            galley,
            tint,
        );
        ui.interact(
            label_rect,
            ui.make_persistent_id(("loom-lane", i)),
            egui::Sense::hover(),
        )
        .on_hover_text(&name);
        painter.line_segment(
            [egui::pos2(axis, at), egui::pos2(rect.right() - right_pad, at)],
            Stroke::new(1.0_f32, p.border),
        );
    }
    let mut open = None;
    let bcast_color = p.ink(TEAL);
    for (i, b) in beats.iter().enumerate() {
        let left = axis + step * i as f32;
        let col = egui::Rect::from_min_max(
            egui::pos2(left, rect.top() + 1.0_f32),
            egui::pos2(left + step, rect.bottom() - 1.0_f32),
        );
        let caption = b.caption(app);
        let hit = ui
            .interact(
                col,
                ui.make_persistent_id(("loom-mark", i, b.seq())),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &caption));
        if hit.has_focus() || hit.hovered() {
            painter.rect_filled(
                col.shrink(1.5_f32),
                4.0_f32,
                p.accent.gamma_multiply(0.08_f32),
            );
            painter.rect_stroke(
                col.shrink(1.5_f32),
                4.0_f32,
                Stroke::new(1.0_f32, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        if hit
            .on_hover_ui(|ui| {
                ui.set_max_width(360.0_f32);
                if b.broadcast {
                    ui.horizontal_wrapped(|ui| {
                        theme::badge(ui, "Room broadcast", TEAL);
                        ui.small("Delivered to all peers");
                    });
                }
                ui.add(egui::Label::new(&caption).wrap());
                let utc = s(b.event, "created_utc");
                if !utc.is_empty() {
                    ui.small(utc);
                }
                ui.weak("Click to open timeline record");
            })
            .clicked()
        {
            open = Some(b.seq());
        }
        let x = col.center().x;
        let lane_y = |lane| {
            y(lanes
                .binary_search(&lane)
                .expect("lane gathered from these beats"))
        };
        let point = egui::pos2(x, lane_y(b.from));
        let color = b.from.tint(ui);
        let header_rect = egui::Rect::from_min_max(
            egui::pos2(col.left() + 2.0_f32, rect.top() + 2.0_f32),
            egui::pos2(col.right() - 2.0_f32, rect.top() + 20.0_f32),
        );
        let header_color = if b.broadcast { bcast_color } else { p.muted };
        let header_font = FontId::proportional(if step < 56.0_f32 {
            10.0_f32
        } else {
            11.0_f32
        });
        let header_galley = egui::WidgetText::from(
            RichText::new(b.column_label())
                .font(header_font)
                .color(header_color),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            header_rect.width().max(1.0_f32),
            egui::TextStyle::Small,
        );
        ui.painter_at(header_rect).galley(
            egui::pos2(
                (x - header_galley.size().x * 0.5_f32).max(header_rect.left()),
                header_rect.center().y - header_galley.size().y * 0.5_f32,
            ),
            header_galley,
            header_color,
        );
        if b.broadcast {
            if lanes.len() > 1 {
                painter.extend(egui::Shape::dashed_line(
                    &[egui::pos2(x, y(0)), egui::pos2(x, y(lanes.len() - 1))],
                    Stroke::new(1.4_f32, bcast_color.gamma_multiply(0.65_f32)),
                    3.0_f32,
                    2.5_f32,
                ));
                for (j, lane) in lanes.iter().enumerate() {
                    if *lane != b.from {
                        let peer = egui::pos2(x, y(j));
                        painter.circle_filled(peer, 2.8_f32, p.canvas);
                        painter.circle_stroke(
                            peer,
                            2.8_f32,
                            Stroke::new(1.3_f32, bcast_color.gamma_multiply(0.85_f32)),
                        );
                    }
                }
            }
            painter.circle_stroke(
                point,
                7.5_f32,
                Stroke::new(1.3_f32, bcast_color.gamma_multiply(0.8_f32)),
            );
        } else if let Some(to) = b.to {
            let target = egui::pos2(x, lane_y(to));
            painter.line_segment([point, target], Stroke::new(1.8_f32, color));
            painter.circle_filled(target, 4.3_f32, p.canvas);
            painter.circle_stroke(target, 4.3_f32, Stroke::new(1.6_f32, to.tint(ui)));
        }
        if matches!(b.kind, Kind::Tool | Kind::File | Kind::Issue) {
            painter.rect_filled(
                egui::Rect::from_center_size(point, egui::vec2(10.0_f32, 10.0_f32)),
                2.0_f32,
                color,
            );
        } else {
            painter.circle_filled(point, 4.8_f32, color);
        }
    }
    open
}
