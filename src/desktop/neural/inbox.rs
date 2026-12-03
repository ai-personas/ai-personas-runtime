use super::*;
use ai_personas::neural::human_requests::{FieldReport, Response, ReturnForm};
mod changes;
mod correspondence;
mod field_report;
mod packet;

const ALERT_RED: Color32 = Color32::from_rgb(237, 133, 130);

fn is_display_safe(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii()
            || matches!(
                c,
                '“' | '”' | '‘' | '’' | '—' | '–' | '…' | '·' | '×' | '•' | '°'
                    | 'À'..='Ö' | 'Ø'..='ö' | 'ø'..='ÿ'
            )
    })
}

pub(super) fn safe_display(text: &str, size: f32, color: Color32) -> RichText {
    if is_display_safe(text) {
        design::display(text, size).color(color)
    } else {
        RichText::new(text)
            .size((size * 0.88_f32).max(13.0_f32))
            .strong()
            .color(color)
    }
}

/// Interactive self-measured pill button for the compact Field Triage Command Bar.
fn clickable_triage_pill(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    selected: bool,
    hover: &str,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let base_ink = p.ink(color);
    let max_text_w = (ui.max_rect().width() - 18.0_f32).max(48.0_f32);
    let mut rt = RichText::new(text).size(12.0_f32);
    if selected {
        rt = rt.strong();
    }
    let galley = egui::WidgetText::from(rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(8.0_f32, 3.5_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(48.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            text,
        )
    });
    let fill = if selected {
        base_ink.gamma_multiply(if dark { 0.22_f32 } else { 0.16_f32 })
    } else if resp.hovered() || resp.has_focus() {
        base_ink.gamma_multiply(if dark { 0.16_f32 } else { 0.12_f32 })
    } else {
        base_ink.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 })
    };
    let text_ink = p.ink_on(color, fill);
    let stroke_w = if selected { 1.1_f32 } else { 0.8_f32 };
    let stroke_col = base_ink.gamma_multiply(if selected { 0.72_f32 } else { 0.38_f32 });
    ui.painter()
        .rect(rect, 6, fill, Stroke::new(stroke_w, stroke_col), egui::StrokeKind::Inside);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(0.5_f32),
            egui::CornerRadius::same(6),
            Stroke::new(1.5_f32, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        text_ink,
    );
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !hover.is_empty() {
        resp.on_hover_text(hover)
    } else {
        resp
    }
}

#[derive(Default)]
pub(super) struct Inbox {
    tab: InboxTab,
    selected: String,
    drafts: BTreeMap<String, Draft>,
    detail_tab: Option<DetailTab>,
    correspondence: correspondence::Panel,
    changes: Option<changes::Reader>,
}

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
enum InboxTab {
    #[default]
    Active,
    Deliveries,
    Paused,
    Open,
    InProgress,
    Closed,
    Messages,
}

impl InboxTab {
    fn includes(self, state: &str) -> bool {
        match self {
            Self::Active => matches!(state, "open" | "in_progress"),
            Self::Open => state == "open",
            Self::InProgress => state == "in_progress",
            Self::Closed => matches!(state, "completed" | "unable" | "withdrawn"),
            Self::Deliveries | Self::Paused | Self::Messages => false,
        }
    }
}

enum PausedAction {
    Enable { scope: String, reason: String },
    OpenActivity(String),
    OpenPerson(String),
    OpenResource(String),
}

enum DeliveryAction {
    InspectDelivery(String, String),
    OpenActivity(String),
    OpenPerson(String),
    OpenFile(String, String),
    SaveHandoff(String, String, usize),
    SaveZip(String, String),
}

enum RequestCardAction {
    OpenRequest(String),
    OpenActivity(String),
    InspectDelivery(String),
    OpenPerson(String),
}

fn delivery_is_unreviewed(status: &Value, href: &str) -> bool {
    let review = &status["delivery_reviews"][href];
    review["decision_count"].as_u64().unwrap_or(0) == 0 && review["accepted"].as_bool().is_none()
}

fn short_utc(utc: &str) -> String {
    if let Some((date, rest)) = utc.split_once('T') {
        if date.len() == 10 {
            if let Some(hm) = rest.get(..5) {
                if hm.as_bytes().get(2) == Some(&b':') {
                    return format!("{date} {hm} UTC");
                }
            }
        }
    }
    utc.to_owned()
}

/// Atomic self-measured pill badge so `horizontal_wrapped` wraps cleanly with zero overflow.
fn pill_badge(ui: &mut Ui, text: &str, color: Color32, hover: &str) {
    let p = theme::palette(ui);
    let base_ink = p.ink(color);
    let max_text_w = (ui.max_rect().width() - 16.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(RichText::new(text).size(11.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.5_f32, 2.5_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(40.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let fill = base_ink.gamma_multiply(0.11_f32);
    let text_ink = p.ink_on(color, fill);
    ui.painter().rect(
        rect,
        5,
        fill,
        Stroke::new(0.8_f32, base_ink.gamma_multiply(0.36_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        text_ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn triage_section(ui: &mut Ui, title_txt: &str, detail: &str, tint: Color32) {
    let p = theme::palette(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
        ui.label(
            RichText::new(title_txt)
                .size(15.5_f32)
                .strong()
                .color(p.text),
        );
        if !detail.is_empty() {
            pill_badge(ui, detail, tint, "");
        }
    });
    ui.add_space(6.0_f32);
}

fn triage_card(ui: &mut Ui, accent: Color32, add: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let ink = p.ink(accent);
    let resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin {
            left: 15,
            right: 13,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            let inner_w = ui.available_width().max(120.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            add(ui);
        })
        .response;
    let r = resp.rect;
    if r.height() > 16.0_f32 {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(r.left() + 2.0_f32, r.top() + 7.0_f32),
                egui::pos2(r.left() + 5.0_f32, r.bottom() - 7.0_f32),
            ),
            2,
            ink,
        );
    }
}

fn context_strip(ui: &mut Ui, rail_color: Color32, add: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let rail = p.ink(rail_color);
    let resp = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.75_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin {
            left: 10,
            right: 9,
            top: 5,
            bottom: 5,
        })
        .show(ui, |ui| {
            let inner_w = ui.available_width().max(80.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            add(ui);
        })
        .response;
    let r = resp.rect;
    if r.height() > 10.0_f32 {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(r.left() + 1.0_f32, r.top() + 4.0_f32),
                egui::pos2(r.left() + 3.0_f32, r.bottom() - 4.0_f32),
            ),
            1.0_f32,
            rail.gamma_multiply(0.85_f32),
        );
    }
}

fn epoch_micro_badge(ui: &mut Ui, epoch: u64, hue: Color32) {
    let p = theme::palette(ui);
    let ink = p.ink(hue);
    let galley = egui::WidgetText::from(
        RichText::new(format!("E{epoch}"))
            .monospace()
            .size(10.5_f32)
            .strong(),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        60.0_f32,
        egui::TextStyle::Monospace,
    );
    let pad = egui::vec2(5.0_f32, 1.5_f32);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + pad.x * 2.0_f32, galley.size().y + pad.y * 2.0_f32),
        egui::Sense::hover(),
    );
    ui.painter().rect(
        rect,
        5,
        ink.gamma_multiply(0.11_f32),
        Stroke::new(0.75_f32, ink.gamma_multiply(0.35_f32)),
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
    resp.on_hover_text(format!("Active character epoch {epoch}"));
}

fn paint_format_spectrum_bar(
    ui: &mut Ui,
    format_counts: &BTreeMap<&'static str, (usize, Color32)>,
    total_files: usize,
) {
    if total_files == 0 || format_counts.is_empty() {
        return;
    }
    let p = theme::palette(ui);
    let mut entries: Vec<(&'static str, usize, Color32)> = format_counts
        .iter()
        .map(|(&tag, &(count, col))| (tag, count, col))
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let (bar, resp) =
        ui.allocate_exact_size(egui::vec2(76.0_f32, 6.5_f32), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(
        bar,
        3,
        p.plinth,
        Stroke::new(0.75_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let inner = bar.shrink(1.0_f32);
    if inner.width() > 2.0_f32 && inner.height() > 1.0_f32 {
        let gap = if entries.len() > 1 && inner.width() > 20.0_f32 {
            1.0_f32
        } else {
            0.0_f32
        };
        let usable = (inner.width() - gap * (entries.len().saturating_sub(1) as f32)).max(0.0_f32);
        let mut x = inner.left();
        for (idx, &(_, count, col)) in entries.iter().enumerate() {
            let last = idx + 1 == entries.len();
            let seg_w = if last {
                (inner.right() - x).max(0.0_f32)
            } else {
                (usable * (count as f32 / total_files as f32)).max(2.0_f32)
            };
            if seg_w > 0.0_f32 {
                let x_end = (x + seg_w).min(inner.right());
                let seg = egui::Rect::from_min_max(
                    egui::pos2(x, inner.top()),
                    egui::pos2(x_end, inner.bottom()),
                );
                let corners = egui::CornerRadius {
                    nw: if idx == 0 { 2 } else { 1 },
                    sw: if idx == 0 { 2 } else { 1 },
                    ne: if last { 2 } else { 1 },
                    se: if last { 2 } else { 1 },
                };
                painter.rect_filled(seg, corners, p.ink(col));
                if seg.width() > 4.0_f32 {
                    painter.hline(
                        (seg.left() + 1.0_f32)..=(seg.right() - 1.0_f32),
                        seg.top() + 0.5_f32,
                        Stroke::new(0.6_f32, p.specular),
                    );
                }
            }
            x += seg_w + gap;
        }
    }
    let breakdown = entries
        .iter()
        .map(|(tag, n, _)| format!("{n} {tag}"))
        .collect::<Vec<_>>()
        .join(" · ");
    resp.on_hover_text(format!(
        "Recorded file composition ({}): {breakdown}",
        counted(total_files as u64, "file", "files"),
    ));
}

fn truncated_link(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    size: f32,
    strong: bool,
    hover: &str,
) -> egui::Response {
    let mut rt = RichText::new(text).size(size).color(color);
    if strong {
        rt = rt.strong();
    }
    let mut resp = ui
        .add(egui::Label::new(rt).truncate().sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    if resp.hovered() {
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left(), r.bottom() - 1.0_f32),
                egui::pos2(r.right(), r.bottom() - 1.0_f32),
            ],
            Stroke::new(1.0_f32, color.gamma_multiply(0.75_f32)),
        );
    }
    resp
}

fn wrapped_title_link(ui: &mut Ui, text: &str, size: f32, hover: &str) -> egui::Response {
    let p = theme::palette(ui);
    let id = ui.id().with(("inbox-title-hover", text, hover));
    let hovered = ui.ctx().data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let col = if hovered { p.accent } else { p.text };
    let mut resp = ui
        .add(
            egui::Label::new(RichText::new(text).size(size).strong().color(col))
                .wrap()
                .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, resp.hovered()));
    resp
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum DetailTab {
    Request,
    Conversation,
    Response,
}

#[derive(Default)]
struct Draft {
    basis: String,
    note: String,
    picker: super::input_files::Picker,
    attachments: Vec<ai_personas::neural::input_files::CapturedFile>,
    field: field_report::Reader,
    attempt: Option<Attempt>,
}

#[derive(Clone)]
struct Attempt {
    id: String,
    basis: String,
    operator: String,
    action: Response,
    note: String,
    attachments: Vec<ai_personas::neural::input_files::CapturedFile>,
    field: Option<Arc<FieldReport>>,
}

impl Attempt {
    fn same_draft(&self, draft: &Draft) -> bool {
        self.basis == draft.basis
            && self.note == draft.note
            && self.field.as_ref().map(|f| (f.source().name(), f.source().sha256()))
                == draft.field.report.as_ref().map(|f| (f.source().name(), f.source().sha256()))
            && self.attachments.len() == draft.attachments.len()
            && self
                .attachments
                .iter()
                .zip(&draft.attachments)
                .all(|(a, b)| a.sha256() == b.sha256() && a.name() == b.name())
    }
}

impl Inbox {
    pub(super) fn showing(&self, id: &str) -> bool {
        self.selected_id() == id
    }

    pub(super) fn selected_id(&self) -> &str {
        &self.selected
    }

    pub(super) fn list(&mut self) {
        self.selected.clear();
        self.detail_tab = None;
    }
    pub(super) fn response_saved(&mut self, reference: &str) {
        let Some((key, rev)) = reference.rsplit_once('@') else {
            return;
        };
        let Some(prior) = rev.parse::<u64>().ok().and_then(|n| n.checked_sub(1)) else {
            return;
        };
        let Some(draft) = self.drafts.get_mut(key) else {
            return;
        };
        let Some(sent) = draft
            .attempt
            .as_ref()
            .filter(|sent| sent.basis == format!("{key}@{prior}"))
        else {
            return;
        };
        if sent.same_draft(draft) {
            self.drafts.remove(key);
        } else {
            draft.attempt = None;
        }
    }
}

pub(super) fn handle(record: &Value) -> String {
    let r = &record["reference"];
    format!("{}:{}@{}", s(r, "kind"), s(r, "id"), r["revision"])
}

pub(super) fn phase(state: &str) -> (&'static str, Color32) {
    match state {
        "open" => ("Open", theme::ACCENT),
        "in_progress" => ("In progress", TEAL),
        "completed" => ("Reported complete", theme::GREEN),
        "unable" => ("Unable to complete", PURPLE),
        "withdrawn" => ("Withdrawn by requester", Color32::GRAY),
        _ => ("Unknown state", Color32::GRAY),
    }
}

impl App {
    pub(super) fn select_human_request(&mut self, id: &str) {
        if self.inbox.selected != id {
            self.inbox.detail_tab = None;
        }
        if let Some(body) = self
            .records("human_requests")
            .iter()
            .find(|r| r["reference"]["id"] == id)
            .map(|r| r["body"].clone())
        {
            self.work = s(&body, "work").into();
            self.persona = s(&body, "requester").into();
            let state = s(&body, "state");
            if !self.inbox.tab.includes(state) {
                self.inbox.tab = if InboxTab::Closed.includes(state) {
                    InboxTab::Closed
                } else {
                    InboxTab::Active
                };
            }
        }
        self.inbox.selected = id.into();
    }

    pub(super) fn show_human_request(&mut self, id: &str) {
        self.select_human_request(id);
        self.tool = Some(Tool::Inbox);
    }

    pub(super) fn work_name(&self, work: &str) -> String {
        self.home_index
            .activity(work)
            .map(|a| a.title.clone())
            .unwrap_or_else(|| work.into())
    }

    pub(super) fn attachment_links(&mut self, ui: &mut Ui, references: &Value, edition: Option<&str>) {
        let palette = theme::palette(ui);
        let items: Vec<(String, String)> = references
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|reference| {
                let name = self
                    .snapshot
                    .assets
                    .iter()
                    .find(|a| a["reference"] == reference)
                    .map(|a| s(&a["body"], "path"))
                    .filter(|p| !p.is_empty())
                    .unwrap_or(reference)
                    .to_owned();
                (reference.to_owned(), name)
            })
            .collect();
        let mut open = None;
        for (reference, name) in items {
            ui.horizontal(|ui| {
                theme::glyph(ui, Icon::Files, palette.muted);
                let hover = if name == reference {
                    reference.clone()
                } else {
                    format!("{name}\n{reference}")
                };
                if truncated_link(ui, &name, palette.accent, theme::BODY_TEXT, false, &hover)
                    .clicked()
                {
                    open = Some(reference);
                }
            });
        }
        if let Some(reference) = open {
            if let Some(edition) = edition {
                self.open_package_file(ui.ctx(), edition, &reference);
            } else {
                self.open_resource(ui.ctx(), reference);
            }
        }
    }

    fn persona_primary_work(&self, persona_id: &str) -> Option<String> {
        let parts = self.records("participation");
        let indices = self.home_index.participations.get(persona_id)?;
        let active_work = indices.iter().find_map(|&idx| {
            let body = &parts.get(idx)?["body"];
            let work = body["work"].as_str()?;
            let ended = body["closed_by_activity"].is_string()
                || body["departure"].is_string()
                || body["declined"] == true
                || self
                    .home_index
                    .activity(work)
                    .is_some_and(|a| a.phase == "dissolved");
            (!ended).then(|| work.to_owned())
        });
        active_work.or_else(|| {
            indices
                .first()
                .and_then(|&idx| parts.get(idx))
                .and_then(|r| r["body"]["work"].as_str())
                .map(str::to_owned)
        })
    }

    fn inbox_persona_epoch(&self, id: &str) -> Option<u64> {
        if id.is_empty() {
            return None;
        }
        self.records("personas")
            .iter()
            .find(|r| s(&r["body"], "id") == id)
            .and_then(|r| r["body"]["epoch"].as_u64())
            .filter(|&e| e > 0)
    }

    fn inbox_delivery_check_badge(&self, href: &str) -> Option<(String, Color32, String)> {
        self.receiving_check_summary_badge(href, None, false)
    }

    fn resume_all_paused_controls(&mut self, ctx: &egui::Context, paused_controls: &[Value]) {
        if self.busy || paused_controls.is_empty() {
            return;
        }
        let scopes: Vec<String> = paused_controls
            .iter()
            .filter_map(|c| {
                let scope = s(c, "scope");
                (!scope.is_empty()).then(|| scope.to_owned())
            })
            .collect();
        if scopes.is_empty() {
            return;
        }
        if scopes.len() == 1 {
            let scope = scopes[0].clone();
            self.command(
                ctx,
                Command::Control {
                    reason: format!("Operator resumed scheduling for {scope} in Needs you"),
                    scope,
                    state: "running".into(),
                },
            );
            return;
        }
        let operator = self.operator.trim().to_owned();
        self.busy = true;
        self.error = None;
        let (root, tx, ctx) = (self.root.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut last = Ok(Value::Null);
            for scope in scopes {
                let cmd = Command::Control {
                    reason: format!("Operator resumed scheduling for {scope} in Needs you"),
                    scope,
                    state: "running".into(),
                };
                match operator_call(&root, &operator, cmd, None) {
                    Ok(v) => last = Ok(v),
                    Err(e) => {
                        last = Err(e);
                        break;
                    }
                }
            }
            let _ = tx.send(Update::Done {
                result: last,
                start_workspace: false,
            });
            ctx.request_repaint();
        });
    }

    pub(super) fn human_inbox(&mut self, ui: &mut Ui) {
        let tab = (ui.available_width() < 870.0_f32)
            .then_some(self.inbox.detail_tab)
            .flatten();
        egui::ScrollArea::vertical()
            .id_salt(("human-inbox", &self.inbox.selected, self.inbox.tab, tab))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let content_w = (ui.available_width() - 6.0_f32).max(240.0_f32);
                ui.set_width(content_w);
                ui.set_max_width(content_w);
                if !self.inbox.selected.is_empty() {
                    if ui
                        .add(
                            egui::Button::new("← Back to Needs you")
                                .small()
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .clicked()
                    {
                        self.inbox.list();
                    } else if let Some(r) = self
                        .records("human_requests")
                        .iter()
                        .find(|r| r["reference"]["id"] == self.inbox.selected)
                        .cloned()
                    {
                        self.request_detail(ui, &r);
                    } else {
                        ui.heading("Request unavailable");
                        if let Some(step) = self
                            .records("unavailable_human_requests")
                            .iter()
                            .find(|step| step["request_id"] == self.inbox.selected)
                            .cloned()
                        {
                            ui.add(
                                egui::Label::new(
                                    "The current status could not be verified. No response can be filed against this view.",
                                )
                                .wrap(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(s(&step, "unavailable"))
                                        .color(theme::palette(ui).muted),
                                )
                                .wrap(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "This workspace view has no retained request matching the selection.",
                                    )
                                    .color(theme::palette(ui).muted),
                                )
                                .wrap(),
                            );
                        }
                    }
                    return;
                }

                let palette = theme::palette(ui);
                let mut requests = self.records("human_requests").to_vec();
                requests.sort_by_key(|r| {
                    std::cmp::Reverse((
                        r["body"]["updated"].as_i64(),
                        r["reference"]["id"].as_str().unwrap_or("").to_owned(),
                    ))
                });
                let messages_count = self
                    .events
                    .iter()
                    .filter(|e| {
                        e["target"] == "user"
                            && e["invocation"].is_string()
                            && matches!(s(e, "kind"), "message" | "reply")
                    })
                    .count();
                let open = requests.iter().filter(|r| r["body"]["state"] == "open").count();
                let in_progress = requests
                    .iter()
                    .filter(|r| r["body"]["state"] == "in_progress")
                    .count();
                let closed = requests
                    .iter()
                    .filter(|r| InboxTab::Closed.includes(s(&r["body"], "state")))
                    .count();
                let active_count = open + in_progress;
                let deliveries = self.delivered_packages(|_| true);
                let total_deliveries = deliveries.len();
                let unreviewed_deliveries: Vec<Value> = deliveries
                    .into_iter()
                    .filter(|d| delivery_is_unreviewed(&self.snapshot.status, &handle(d)))
                    .collect();
                let mut paused_controls: Vec<Value> = self
                    .records("controls")
                    .iter()
                    .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
                    .cloned()
                    .collect();
                paused_controls.sort_by_key(|c| {
                    let scope = s(c, "scope");
                    let is_persona = scope.starts_with("persona:");
                    let is_runtime_error =
                        c["origin"]["kind"] == "runtime" || c["last_failed_call"].is_object();
                    let priority = match (is_persona, is_runtime_error) {
                        (true, true) => 0_u8,
                        (true, false) => 1_u8,
                        (false, true) => 2_u8,
                        (false, false) => 3_u8,
                    };
                    (
                        priority,
                        std::cmp::Reverse(c["updated"].as_i64().unwrap_or(0)),
                        scope.to_owned(),
                    )
                });
                let paused_persona_count = paused_controls
                    .iter()
                    .filter(|c| s(c, "scope").starts_with("persona:"))
                    .count();
                let runtime_error_count = paused_controls
                    .iter()
                    .filter(|c| {
                        c["origin"]["kind"] == "runtime" || c["last_failed_call"].is_object()
                    })
                    .count();
                let urgent_count = active_count + paused_controls.len();
                let mut resume_all_clicked = false;
                let command_accent = if runtime_error_count > 0 {
                    ALERT_RED
                } else if urgent_count > 0 {
                    theme::ACCENT
                } else if !unreviewed_deliveries.is_empty() {
                    PURPLE
                } else {
                    theme::GREEN
                };

                let bar_resp = egui::Frame::new()
                    .fill(palette.header)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 12,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        let inner_w = ui.available_width().max(120.0_f32);
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 5.0_f32);
                            ui.label(design::display("Needs you", 24.0_f32).color(palette.text));
                            ui.separator();
                            if urgent_count == 0 && unreviewed_deliveries.is_empty() {
                                pill_badge(
                                    ui,
                                    "✓ All clear",
                                    theme::GREEN,
                                    "No paused personas, open operator requests, or unreviewed deliveries",
                                );
                            } else {
                                if !paused_controls.is_empty() {
                                    let pause_lbl = if paused_persona_count == paused_controls.len() {
                                        counted(
                                            paused_persona_count as u64,
                                            "paused persona",
                                            "paused personas",
                                        )
                                    } else {
                                        counted(
                                            paused_controls.len() as u64,
                                            "paused hold",
                                            "paused holds",
                                        )
                                    };
                                    let pause_tint = if runtime_error_count > 0 {
                                        ALERT_RED
                                    } else {
                                        theme::ACCENT
                                    };
                                    if clickable_triage_pill(
                                        ui,
                                        &pause_lbl,
                                        pause_tint,
                                        self.inbox.tab == InboxTab::Paused,
                                        "View paused personas and scheduling holds",
                                    )
                                    .clicked()
                                    {
                                        self.inbox.tab = InboxTab::Paused;
                                    }
                                }
                                if active_count > 0 {
                                    let req_lbl = counted(
                                        active_count as u64,
                                        "operator request",
                                        "operator requests",
                                    );
                                    let req_target = if open == 0 && in_progress > 0 {
                                        InboxTab::InProgress
                                    } else {
                                        InboxTab::Open
                                    };
                                    if clickable_triage_pill(
                                        ui,
                                        &req_lbl,
                                        theme::ACCENT,
                                        matches!(
                                            self.inbox.tab,
                                            InboxTab::Open | InboxTab::InProgress
                                        ),
                                        &format!("{open} open · {in_progress} in progress"),
                                    )
                                    .clicked()
                                    {
                                        self.inbox.tab = req_target;
                                    }
                                }
                                if !unreviewed_deliveries.is_empty() {
                                    let deliv_lbl = counted(
                                        unreviewed_deliveries.len() as u64,
                                        "unreviewed delivery",
                                        "unreviewed deliveries",
                                    );
                                    if clickable_triage_pill(
                                        ui,
                                        &deliv_lbl,
                                        PURPLE,
                                        self.inbox.tab == InboxTab::Deliveries,
                                        "Issued deliveries awaiting an operator review verdict",
                                    )
                                    .clicked()
                                    {
                                        self.inbox.tab = InboxTab::Deliveries;
                                    }
                                }
                            }
                            if messages_count > 0 {
                                if clickable_triage_pill(
                                    ui,
                                    &format!("{messages_count} inbox"),
                                    TEAL,
                                    self.inbox.tab == InboxTab::Messages,
                                    "Messages addressed to the shared workspace inbox",
                                )
                                .clicked()
                                {
                                    self.inbox.tab = InboxTab::Messages;
                                }
                            }
                            if !paused_controls.is_empty() {
                                let resume_all_lbl = if paused_controls.len() == 1 {
                                    let first_scope = s(&paused_controls[0], "scope");
                                    if let Some(pid) = first_scope.strip_prefix("persona:") {
                                        format!("Resume {}", self.label(pid))
                                    } else {
                                        "Resume paused".to_owned()
                                    }
                                } else {
                                    format!("Resume all paused ({})", paused_controls.len())
                                };
                                if ui
                                    .add_enabled(!self.busy, theme::primary(&resume_all_lbl))
                                    .on_hover_text(
                                        "Set all paused personas and scheduling holds back to running",
                                    )
                                    .clicked()
                                {
                                    resume_all_clicked = true;
                                }
                            }
                            if total_deliveries > 0
                                && ui
                                    .add(
                                        egui::Button::new("Deliveries →")
                                            .small()
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    )
                                    .on_hover_text("Browse issued editions")
                                    .clicked()
                            {
                                self.tool = Some(Tool::Artifacts);
                                self.artifact_mode = ArtifactView::Editions;
                            }
                        });
                    });
                let bar_rect = bar_resp.response.rect.shrink(1.0_f32);
                if bar_rect.height() > 14.0_f32 {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(bar_rect.left() + 1.5_f32, bar_rect.top() + 6.0_f32),
                            egui::pos2(bar_rect.left() + 4.0_f32, bar_rect.bottom() - 6.0_f32),
                        ),
                        1.5_f32,
                        palette.ink(command_accent),
                    );
                }
                if resume_all_clicked {
                    self.resume_all_paused_controls(ui.ctx(), &paused_controls);
                }
                ui.add_space(7.0_f32);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 5.0_f32);
                    for (tab, label, count, tip) in [
                        (
                            InboxTab::Active,
                            "Action required",
                            urgent_count,
                            "Open requests, paused controls, and deliveries awaiting your review",
                        ),
                        (
                            InboxTab::Deliveries,
                            "Deliveries to review",
                            unreviewed_deliveries.len(),
                            "Issued delivery packages without a recorded operator verdict yet",
                        ),
                        (
                            InboxTab::Paused,
                            "Paused",
                            paused_controls.len(),
                            "Paused personas and scheduling holds",
                        ),
                        (InboxTab::Open, "Open", open, "Unclaimed operator requests"),
                        (
                            InboxTab::InProgress,
                            "In progress",
                            in_progress,
                            "Operator requests currently claimed and in progress",
                        ),
                        (
                            InboxTab::Closed,
                            "Closed",
                            closed,
                            "Completed, unable, or withdrawn requests",
                        ),
                        (
                            InboxTab::Messages,
                            "Workspace inbox",
                            messages_count,
                            "Messages personas addressed to the shared workspace inbox",
                        ),
                    ] {
                        ui.selectable_value(&mut self.inbox.tab, tab, format!("{label}  {count}"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tip);
                    }
                });
                ui.add_space(9.0_f32);

                if self.inbox.tab == InboxTab::Deliveries {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Issued delivery packages without a recorded operator review verdict yet.",
                                )
                                .color(palette.muted),
                            )
                            .wrap(),
                        );
                        if ui
                            .add(
                                egui::Button::new("Open issued editions →")
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                        {
                            self.tool = Some(Tool::Artifacts);
                            self.artifact_mode = ArtifactView::Editions;
                        }
                    });
                    ui.add_space(8.0_f32);
                    if unreviewed_deliveries.is_empty() {
                        let empty_accent = if total_deliveries == 0 {
                            palette.muted
                        } else {
                            theme::GREEN
                        };
                        triage_card(ui, empty_accent, |ui| {
                            if total_deliveries == 0 {
                                ui.strong("No deliveries have been issued yet.");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "Deliveries will appear here for operator review once personas issue packages.",
                                        )
                                        .color(palette.muted),
                                    )
                                    .wrap(),
                                );
                            } else {
                                ui.strong("All issued deliveries have been reviewed");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "Browse issued editions in Files or inspect deliveries directly on the Stage.",
                                        )
                                        .color(palette.muted),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(4.0_f32);
                                if ui
                                    .add(
                                        egui::Button::new("Open issued editions →")
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    )
                                    .clicked()
                                {
                                    self.tool = Some(Tool::Artifacts);
                                    self.artifact_mode = ArtifactView::Editions;
                                }
                            }
                        });
                    } else {
                        for d in &unreviewed_deliveries {
                            self.inbox_delivery_card(ui, d);
                            ui.add_space(8.0_f32);
                        }
                    }
                    return;
                }

                if self.inbox.tab == InboxTab::Paused {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Paused personas and scheduling holds do not take new turns until resumed. Explicitly stopped participations remain separate.",
                            )
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0_f32);
                    if paused_controls.is_empty() {
                        triage_card(ui, theme::GREEN, |ui| {
                            ui.strong("No paused personas or scheduling holds");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "All personas and workspace scopes are currently eligible for scheduling.",
                                    )
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                        });
                    } else {
                        for control in &paused_controls {
                            self.paused_control_card(ui, control);
                            ui.add_space(8.0_f32);
                        }
                    }
                    return;
                }

                if self.inbox.tab == InboxTab::Messages {
                    let messages: Vec<Value> = self
                        .events
                        .iter()
                        .rev()
                        .filter(|e| {
                            e["target"] == "user"
                                && e["invocation"].is_string()
                                && matches!(s(e, "kind"), "message" | "reply")
                        })
                        .cloned()
                        .collect();
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Messages addressed to the shared workspace inbox, not a private operator mailbox.",
                            )
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0_f32);
                    if messages.is_empty() {
                        triage_card(ui, palette.muted, |ui| {
                            ui.strong("No messages recorded here yet");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Messages personas send to the workspace inbox will appear here.",
                                    )
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                        });
                    }
                    for e in messages {
                        let b = &e["body"];
                        let work_id = s(&e, "work").to_owned();
                        let work_title = (!work_id.is_empty()).then(|| self.work_name(&work_id));
                        let event_id = e["event"].as_i64().unwrap_or(0);
                        let mut open_activity = false;
                        ui.push_id(("inbox-message", event_id), |ui| {
                            triage_card(ui, TEAL, |ui| {
                                self.message_heading(ui, &e);
                                if let Some(ref title_str) = work_title {
                                    if truncated_link(
                                        ui,
                                        &format!("Activity · {title_str}"),
                                        palette.accent,
                                        theme::SMALL_TEXT,
                                        false,
                                        title_str,
                                    )
                                    .clicked()
                                    {
                                        open_activity = true;
                                    }
                                }
                                ui.add_space(3.0_f32);
                                ui.add(egui::Label::new(excerpt(s(b, "text"), 260)).wrap());
                                self.attachment_links(ui, &b["references"], None);
                                ui.add_space(4.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new("Read message")
                                                .small()
                                                .wrap_mode(egui::TextWrapMode::Extend),
                                        )
                                        .clicked()
                                    {
                                        self.open_resource(
                                            ui.ctx(),
                                            format!("experience:event-{event_id}@1"),
                                        );
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new("Reply…")
                                                .small()
                                                .wrap_mode(egui::TextWrapMode::Extend),
                                        )
                                        .clicked()
                                    {
                                        self.dialog = Some(Dialog::Participation {
                                            work: work_id.clone(),
                                            title: self.work_name(&work_id),
                                            action: dialogs::Action::Message,
                                            person: s(&e, "actor").into(),
                                            text: String::new(),
                                            sources: Default::default(),
                                            reply_to: Some((
                                                format!("experience:event-{event_id}@1"),
                                                excerpt(s(b, "text"), 180),
                                            )),
                                        });
                                    }
                                    if !work_id.is_empty()
                                        && ui
                                            .add(
                                                egui::Button::new("Open activity →")
                                                    .small()
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                            )
                                            .clicked()
                                    {
                                        open_activity = true;
                                    }
                                });
                            });
                        });
                        if open_activity {
                            self.open_home_activity(&work_id);
                        }
                        ui.add_space(8.0_f32);
                    }
                    return;
                }

                let unknown: Vec<Value> = self.records("unavailable_human_requests").to_vec();
                if !unknown.is_empty() {
                    egui::CollapsingHeader::new(format!("Status unavailable · {}", unknown.len()))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "These requests are not counted as active or closed. Their current editions could not be verified.",
                                    )
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                            for step in &unknown {
                                ui.add(egui::Label::new(s(step, "unavailable")).wrap())
                                    .on_hover_text(s(step, "request_id"));
                            }
                        });
                    ui.add_space(8.0_f32);
                }

                let filter = self.inbox.tab;
                let visible: Vec<Value> = requests
                    .into_iter()
                    .filter(|r| filter.includes(s(&r["body"], "state")))
                    .collect();

                if filter == InboxTab::Active {
                    if !paused_controls.is_empty() {
                        let heading = if paused_persona_count == paused_controls.len() {
                            "Paused personas"
                        } else {
                            "Paused personas & scheduling holds"
                        };
                        let detail = if runtime_error_count > 0 {
                            format!(
                                "{} · {} after error",
                                paused_controls.len(),
                                runtime_error_count
                            )
                        } else {
                            format!("{} paused", paused_controls.len())
                        };
                        triage_section(
                            ui,
                            heading,
                            &detail,
                            if runtime_error_count > 0 {
                                ALERT_RED
                            } else {
                                theme::ACCENT
                            },
                        );
                        for control in paused_controls.iter().take(4) {
                            self.paused_control_card(ui, control);
                            ui.add_space(8.0_f32);
                        }
                        if paused_controls.len() > 4
                            && ui
                                .add(
                                    egui::Button::new(format!(
                                        "View all {} paused holds →",
                                        paused_controls.len()
                                    ))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .clicked()
                        {
                            self.inbox.tab = InboxTab::Paused;
                        }
                        ui.add_space(8.0_f32);
                    }

                    if !visible.is_empty() {
                        triage_section(
                            ui,
                            "Operator requests",
                            &format!("{open} open · {in_progress} in progress"),
                            theme::ACCENT,
                        );
                        for r in &visible {
                            self.request_card(ui, r);
                            ui.add_space(8.0_f32);
                        }
                        if !unreviewed_deliveries.is_empty() {
                            ui.add_space(6.0_f32);
                        }
                    }

                    if urgent_count == 0 && !unreviewed_deliveries.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            pill_badge(
                                ui,
                                "✓ No urgent blockers",
                                theme::GREEN,
                                "No paused personas or open operator requests right now",
                            );
                            ui.label(
                                RichText::new("No paused personas or open operator requests — deliveries awaiting review are listed below.")
                                    .size(theme::SMALL_TEXT)
                                    .color(palette.muted),
                            );
                        });
                        ui.add_space(8.0_f32);
                    }

                    if !unreviewed_deliveries.is_empty() {
                        triage_section(
                            ui,
                            "Deliveries awaiting your review",
                            &format!("{} awaiting review", unreviewed_deliveries.len()),
                            PURPLE,
                        );
                        for d in unreviewed_deliveries.iter().take(4) {
                            self.inbox_delivery_card(ui, d);
                            ui.add_space(8.0_f32);
                        }
                        if unreviewed_deliveries.len() > 4
                            && ui
                                .add(
                                    egui::Button::new(format!(
                                        "View all {} deliveries to review →",
                                        unreviewed_deliveries.len()
                                    ))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .clicked()
                        {
                            self.inbox.tab = InboxTab::Deliveries;
                        }
                    }

                    if paused_controls.is_empty()
                        && visible.is_empty()
                        && unreviewed_deliveries.is_empty()
                    {
                        triage_card(ui, theme::GREEN, |ui| {
                            ui.strong(if unknown.is_empty() {
                                "All caught up"
                            } else {
                                "No verified items waiting on you"
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "No paused personas, open operator requests, or unreviewed deliveries need attention right now.",
                                    )
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(6.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new("Open issued editions →")
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    )
                                    .clicked()
                                {
                                    self.tool = Some(Tool::Artifacts);
                                    self.artifact_mode = ArtifactView::Editions;
                                }
                                if closed > 0
                                    && ui
                                        .add(
                                            egui::Button::new(format!(
                                                "View {closed} closed {}",
                                                if closed == 1 { "request" } else { "requests" }
                                            ))
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                        )
                                        .clicked()
                                {
                                    self.inbox.tab = InboxTab::Closed;
                                }
                            });
                        });
                    }
                    return;
                }

                if visible.is_empty() {
                    let (label, detail) = match filter {
                        InboxTab::Open => (
                            "No open requests",
                            "When a persona asks for help, you can take the request and its files here.",
                        ),
                        InboxTab::InProgress => (
                            "No requests in progress",
                            "Requests someone has taken will appear here.",
                        ),
                        InboxTab::Closed => (
                            "No closed requests",
                            "Completed requests and reports of difficulties will appear here.",
                        ),
                        InboxTab::Active
                        | InboxTab::Deliveries
                        | InboxTab::Paused
                        | InboxTab::Messages => return,
                    };
                    triage_card(ui, palette.muted, |ui| {
                        ui.strong(if unknown.is_empty() {
                            label
                        } else {
                            "No verified requests in this view"
                        });
                        ui.add(
                            egui::Label::new(RichText::new(detail).color(palette.muted)).wrap(),
                        );
                    });
                } else {
                    for r in &visible {
                        self.request_card(ui, r);
                        ui.add_space(8.0_f32);
                    }
                }
                ui.add_space(14.0_f32);
            });
    }

    fn paused_control_card(&mut self, ui: &mut Ui, control: &Value) {
        let palette = theme::palette(ui);
        let scope = s(control, "scope");
        let state = s(control, "state");
        let reason = s(control, "reason").trim();
        let updated = control["updated"].as_i64().filter(|&ts| ts > 0);
        let record_ref = control["record"].as_str().map(str::to_owned);
        let origin_kind = s(&control["origin"], "kind");
        let origin_actor = s(&control["origin"], "actor");
        let last_call = &control["last_failed_call"];
        let last_summary = last_call["summary"]
            .as_str()
            .filter(|txt| !txt.trim().is_empty())
            .map(str::to_owned);
        let last_receipt = last_call["receipt"].as_str().map(str::to_owned);
        let is_quota = last_call["quota"] == true;
        let is_runtime_error = origin_kind == "runtime" || last_call.is_object();
        let persona_id = scope.strip_prefix("persona:");
        let work_scope_id = scope.strip_prefix("work:");

        let persona_name = persona_id.map(|id| self.label(id).to_owned());
        let persona_epoch = persona_id.and_then(|id| self.inbox_persona_epoch(id));
        let associated_work = work_scope_id
            .map(str::to_owned)
            .or_else(|| persona_id.and_then(|id| self.persona_primary_work(id)));
        let associated_work_title = associated_work.as_deref().map(|w| self.work_name(w));
        let open_outcomes = persona_id.map_or(0usize, |pid| {
            self.records("outcomes")
                .iter()
                .filter(|r| {
                    let b = &r["body"];
                    b["owner"].as_str() == Some(pid) && s(b, "state") != "claimed_complete"
                })
                .count()
        });
        let open_requests = persona_id.map_or(0usize, |pid| {
            self.records("human_requests")
                .iter()
                .filter(|r| {
                    let b = &r["body"];
                    s(b, "requester") == pid && matches!(s(b, "state"), "open" | "in_progress")
                })
                .count()
        });
        let top_drives_text = persona_id.and_then(|pid| {
            let (live_eval, _, _, _) =
                widgets::persona_live_eval(self, pid, associated_work.as_deref());
            let drives = widgets::top_drives(live_eval?, 2)
                .into_iter()
                .map(|(k, v)| format!("{} {:+.2}", title(&k), v))
                .collect::<Vec<_>>()
                .join(" · ");
            (!drives.is_empty()).then_some(drives)
        });
        let recovery_note = persona_id
            .and_then(|id| self.snapshot.inference_recovery.get(id))
            .map(|rec| {
                let seconds = rec["not_before_unix"]
                    .as_i64()
                    .unwrap_or(0)
                    .saturating_sub(ai_personas::neural::now());
                if rec["cause"] == "provider_overload" && seconds > 0 {
                    format!("Provider overload backoff · retry window in {seconds}s")
                } else if seconds > 0 {
                    format!("Inference recovery backoff · {seconds}s remaining")
                } else {
                    "Inference recovery eligible once resumed".to_owned()
                }
            });

        let accent = if is_runtime_error || is_quota || state == "canceled" {
            ALERT_RED
        } else {
            theme::ACCENT
        };
        let state_label = match state {
            "paused" => "Paused".to_owned(),
            "canceled" => "Canceled".to_owned(),
            other => title(other),
        };
        let scope_tag = format!("control:{scope}");
        let scope_hover = record_ref.clone().unwrap_or_else(|| scope_tag.clone());
        let resume_label = if state == "paused" {
            if persona_id.is_some() {
                "Resume persona"
            } else if scope == "global" {
                "Resume scheduling"
            } else if scope == "admission" {
                "Resume new calls"
            } else if work_scope_id.is_some() {
                "Resume activity"
            } else {
                "Resume"
            }
        } else if persona_id.is_some() {
            "Re-enable persona"
        } else if scope == "global" {
            "Re-enable scheduling"
        } else if scope == "admission" {
            "Re-enable new calls"
        } else if work_scope_id.is_some() {
            "Re-enable activity"
        } else {
            "Re-enable"
        };
        let busy = self.busy;
        let mut action: Option<PausedAction> = None;

        ui.push_id(("inbox-control", scope), |ui| {
            triage_card(ui, accent, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    if let (Some(pid), Some(ref pname)) = (persona_id, &persona_name) {
                        let hue = persona_color(pid);
                        let (mark, mark_resp) = ui.allocate_exact_size(
                            egui::Vec2::splat(28.0_f32),
                            egui::Sense::click(),
                        );
                        self.paint_persona_sigil(ui, mark, pid, associated_work.as_deref());
                        if mark_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {pname} profile ({pid})"))
                            .clicked()
                        {
                            action = Some(PausedAction::OpenPerson(pid.to_owned()));
                        }
                        if truncated_link(
                            ui,
                            pname,
                            palette.ink(hue),
                            theme::BODY_TEXT,
                            true,
                            pid,
                        )
                        .clicked()
                        {
                            action = Some(PausedAction::OpenPerson(pid.to_owned()));
                        }
                        if let Some(ep) = persona_epoch {
                            epoch_micro_badge(ui, ep, hue);
                        }
                    } else if let Some(ref wtitle) = associated_work_title {
                        theme::glyph(ui, Icon::Task, palette.ink(accent));
                        ui.label(
                            RichText::new(excerpt(wtitle, 64))
                                .strong()
                                .color(palette.text),
                        )
                        .on_hover_text(wtitle);
                    } else {
                        theme::glyph(ui, Icon::Activity, palette.ink(accent));
                        let heading = match scope {
                            "global" => "Workspace scheduling",
                            "admission" => "New model calls",
                            other => other,
                        };
                        ui.strong(heading);
                    }

                    pill_badge(
                        ui,
                        &state_label,
                        accent,
                        &format!("Scheduling state: {state}"),
                    );
                    if is_quota {
                        pill_badge(
                            ui,
                            "Quota limit",
                            ALERT_RED,
                            "Model provider reported insufficient quota on the failed call",
                        );
                    } else if is_runtime_error {
                        pill_badge(
                            ui,
                            "Paused after error",
                            ALERT_RED,
                            "Automatically paused by runtime after a failed or interrupted call",
                        );
                    } else if origin_kind == "operator" && !origin_actor.is_empty() {
                        pill_badge(
                            ui,
                            &format!("Operator · {origin_actor}"),
                            palette.muted,
                            "Paused by workspace operator",
                        );
                    } else if origin_kind == "persona" {
                        pill_badge(ui, "Persona hold", PURPLE, "Paused by persona");
                    }
                    pill_badge(ui, &scope_tag, palette.muted, &scope_hover);
                    if let Some(ts) = updated {
                        ui.label(
                            RichText::new(time_label(ts))
                                .size(11.5_f32)
                                .color(palette.muted),
                        );
                    }
                });

                let has_diagnosis = last_summary.is_some()
                    || (!reason.is_empty() && last_summary.as_deref() != Some(reason))
                    || recovery_note.is_some()
                    || open_outcomes > 0
                    || open_requests > 0
                    || top_drives_text.is_some();
                if has_diagnosis {
                    ui.add_space(4.0_f32);
                    context_strip(ui, accent, |ui| {
                        if let Some(ref summary) = last_summary {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Last failed call · {summary}"))
                                        .size(12.5_f32)
                                        .strong()
                                        .color(palette.ink(ALERT_RED)),
                                )
                                .wrap(),
                            );
                        }
                        if !reason.is_empty() && last_summary.as_deref() != Some(reason) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(reason)
                                        .size(12.5_f32)
                                        .color(palette.text),
                                )
                                .wrap(),
                            );
                        }
                        let has_meta = recovery_note.is_some()
                            || open_outcomes > 0
                            || open_requests > 0
                            || top_drives_text.is_some();
                        if has_meta {
                            if last_summary.is_some()
                                || (!reason.is_empty() && last_summary.as_deref() != Some(reason))
                            {
                                ui.add_space(3.0_f32);
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                if open_outcomes > 0 {
                                    pill_badge(
                                        ui,
                                        &counted(
                                            open_outcomes as u64,
                                            "open outcome",
                                            "open outcomes",
                                        ),
                                        theme::ACCENT,
                                        "Unfinished outcomes owned by this paused persona",
                                    );
                                }
                                if open_requests > 0 {
                                    pill_badge(
                                        ui,
                                        &counted(
                                            open_requests as u64,
                                            "active request",
                                            "active requests",
                                        ),
                                        PURPLE,
                                        "Active operator requests waiting on this persona",
                                    );
                                }
                                if let Some(ref note) = recovery_note {
                                    ui.label(
                                        RichText::new(note)
                                            .size(11.5_f32)
                                            .color(palette.muted),
                                    );
                                }
                                if let Some(ref drives) = top_drives_text {
                                    ui.label(
                                        RichText::new(format!("STANCE · {drives}"))
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(palette.muted),
                                    )
                                    .on_hover_text("Recorded dominant character drives");
                                }
                            });
                        }
                    });
                }
                if persona_id.is_some() {
                    if let (Some(ref wid), Some(ref wtitle)) =
                        (&associated_work, &associated_work_title)
                    {
                        ui.add_space(3.0_f32);
                        if truncated_link(
                            ui,
                            &format!("Activity · {wtitle}"),
                            palette.accent,
                            theme::SMALL_TEXT,
                            false,
                            wtitle,
                        )
                        .clicked()
                        {
                            action = Some(PausedAction::OpenActivity(wid.clone()));
                        }
                    }
                }

                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);
                    if state != "running"
                        && ui
                            .add_enabled(!busy, theme::primary(resume_label))
                            .on_hover_text(format!(
                                "Set {scope} scheduling back to running"
                            ))
                            .clicked()
                    {
                        action = Some(PausedAction::Enable {
                            scope: scope.to_owned(),
                            reason: format!("Operator enabled scheduling for {scope} in Studio"),
                        });
                    }
                    if let Some(ref wid) = associated_work {
                        if ui
                            .add(
                                egui::Button::new("Open activity →")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                        {
                            action = Some(PausedAction::OpenActivity(wid.clone()));
                        }
                    }
                    if let Some(pid) = persona_id {
                        if ui
                            .add(
                                egui::Button::new("Open persona →")
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                        {
                            action = Some(PausedAction::OpenPerson(pid.to_owned()));
                        }
                    }
                    if let Some(ref receipt) = last_receipt {
                        if ui
                            .add(
                                egui::Button::new("Inspect receipt")
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(receipt)
                            .clicked()
                        {
                            action = Some(PausedAction::OpenResource(receipt.clone()));
                        }
                    }
                    if let Some(ref rec) = record_ref {
                        if ui
                            .add(
                                egui::Button::new("Control record")
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(rec)
                            .clicked()
                        {
                            action = Some(PausedAction::OpenResource(rec.clone()));
                        }
                    }
                });
            });
        });

        match action {
            Some(PausedAction::Enable { scope, reason }) => {
                self.command(
                    ui.ctx(),
                    Command::Control {
                        scope,
                        state: "running".into(),
                        reason,
                    },
                );
            }
            Some(PausedAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(PausedAction::OpenPerson(person)) => self.show_person(&person),
            Some(PausedAction::OpenResource(reference)) => self.open_resource(ui.ctx(), reference),
            None => {}
        }
    }

    fn inbox_delivery_card(&mut self, ui: &mut Ui, d: &Value) {
        let palette = theme::palette(ui);
        let b = &d["body"];
        let href = handle(d);
        let rev = href.rsplit_once('@').map(|(_, r)| r.to_owned());
        let title_raw = s(b, "title").trim();
        let title_txt = if title_raw.is_empty() {
            "Untitled delivery"
        } else {
            title_raw
        };
        let owner = s(b, "owner");
        let owner_label = self.label(owner).to_owned();
        let owner_hue = persona_color(owner);
        let owner_epoch = self.inbox_persona_epoch(owner);
        let work = s(b, "work");
        let work_title = (!work.is_empty()).then(|| self.work_name(work));
        let work_ended = !work.is_empty()
            && self
                .home_index
                .activity(work)
                .is_some_and(|a| a.phase == "dissolved");
        let (scope_label, scope_color) = match s(b, "scope") {
            "partial" => ("Partial delivery", theme::ACCENT),
            "claimed_complete" => ("Claims complete", TEAL),
            _ => ("Delivered", TEAL),
        };
        let supported_use = s(b, "supported_use").trim();
        let gaps: Vec<&str> = b["remaining"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut format_counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        let file_items: Vec<(String, String)> = b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|f| {
                let path = self
                    .snapshot
                    .assets
                    .iter()
                    .find(|a| a["reference"] == f)
                    .map(|a| s(&a["body"], "path"))
                    .filter(|p| !p.is_empty())
                    .unwrap_or(f);
                let (tag, col) = widgets::format_pill(path);
                format_counts.entry(tag).or_insert((0, col)).0 += 1;
                (f.to_owned(), path.to_owned())
            })
            .collect();
        let file_count = file_items.len();
        let check_summary = self.delivery_check_summary(&href);
        let check_badge = self.inbox_delivery_check_badge(&href);
        let dark = ui.visuals().dark_mode;
        let brief_rev = self.snapshot.status["delivery_mandates"][&href]["delivered_under"]
            .as_str()
            .map(|r| brief_terms::revision(r).to_owned());
        let issued_time = self.home_index.delivery_issue(&href).and_then(|seq| {
            let idx = self
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
                .ok()?;
            let ev = &self.events[idx];
            if let Some(utc) = ev["created_utc"].as_str().filter(|u| !u.is_empty()) {
                Some((short_utc(utc), format!("Issued {utc}")))
            } else {
                ev["created"]
                    .as_i64()
                    .filter(|&ts| ts > 0)
                    .map(|ts| (time_label(ts), format!("Event #{seq}")))
            }
        });

        let mut action: Option<DeliveryAction> = None;

        ui.push_id(("inbox-delivery", &href), |ui| {
            triage_card(ui, PURPLE, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    let (mark, mark_resp) = ui.allocate_exact_size(
                        egui::Vec2::splat(28.0_f32),
                        if owner.is_empty() {
                            egui::Sense::hover()
                        } else {
                            egui::Sense::click()
                        },
                    );
                    if owner.is_empty() {
                        ui.painter().circle_filled(mark.center(), 14.0_f32, palette.header);
                        theme::paint_icon(ui.painter(), mark.shrink(5.5_f32), Icon::People, palette.muted);
                    } else {
                        self.paint_persona_sigil(
                            ui,
                            mark,
                            owner,
                            (!work.is_empty()).then_some(work),
                        );
                    }
                    if !owner.is_empty() {
                        if mark_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {owner_label} profile ({owner})"))
                            .clicked()
                        {
                            action = Some(DeliveryAction::OpenPerson(owner.to_owned()));
                        }
                        if truncated_link(
                            ui,
                            &owner_label,
                            palette.ink(owner_hue),
                            theme::BODY_TEXT,
                            true,
                            owner,
                        )
                        .clicked()
                        {
                            action = Some(DeliveryAction::OpenPerson(owner.to_owned()));
                        }
                        if let Some(ep) = owner_epoch {
                            epoch_micro_badge(ui, ep, owner_hue);
                        }
                    } else {
                        ui.strong(&owner_label);
                    }

                    pill_badge(
                        ui,
                        "Awaiting review",
                        PURPLE,
                        "No operator review verdict has been recorded for this delivery edition yet",
                    );
                    pill_badge(
                        ui,
                        scope_label,
                        scope_color,
                        "Issuer's declared scope for this delivery edition",
                    );
                    if let Some(ref summary) = check_summary {
                        if summary.all_passed() || summary.has_issues() {
                            let is_issue = summary.has_issues();
                            let seal_col = if is_issue { ALERT_RED } else { theme::GREEN };
                            let (seal_r, seal_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(18.0_f32),
                                egui::Sense::hover(),
                            );
                            widgets::paint_seal_medallion(
                                ui.painter(),
                                seal_r.center(),
                                17.0_f32,
                                seal_col,
                                palette,
                                dark,
                                is_issue,
                            );
                            seal_resp.on_hover_text(summary.hover_text());
                        }
                    }
                    if let Some((ref label, color, ref hover)) = check_badge {
                        pill_badge(ui, label, color, hover);
                    }
                    if !gaps.is_empty() {
                        pill_badge(
                            ui,
                            &format!("{} open at issue", gaps.len()),
                            theme::ACCENT,
                            gaps.first().copied().unwrap_or(""),
                        );
                    }
                    if let Some(ref r) = rev {
                        pill_badge(ui, &format!("v{r}"), palette.muted, &href);
                    }
                    if let Some(ref br) = brief_rev {
                        pill_badge(
                            ui,
                            &format!("brief {br}"),
                            palette.muted,
                            "Brief revision active when this delivery was issued",
                        );
                    }
                    if work_ended {
                        pill_badge(
                            ui,
                            "Activity ended",
                            palette.muted,
                            "The originating activity has ended",
                        );
                    }
                    if let Some((ref short, ref hover)) = issued_time {
                        ui.label(
                            RichText::new(short)
                                .size(11.5_f32)
                                .color(palette.muted),
                        )
                        .on_hover_text(hover);
                    }
                });

                ui.add_space(5.0_f32);
                if wrapped_title_link(ui, title_txt, 17.5_f32, &href).clicked() {
                    action = Some(DeliveryAction::InspectDelivery(
                        href.clone(),
                        work.to_owned(),
                    ));
                }
                if let Some(ref wtitle) = work_title {
                    if truncated_link(
                        ui,
                        &format!("Activity · {wtitle}"),
                        palette.accent,
                        theme::SMALL_TEXT,
                        false,
                        wtitle,
                    )
                    .clicked()
                    {
                        action = Some(DeliveryAction::OpenActivity(work.to_owned()));
                    }
                }

                if !supported_use.is_empty() || !gaps.is_empty() {
                    ui.add_space(4.0_f32);
                    context_strip(ui, scope_color, |ui| {
                        if !supported_use.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(
                                    RichText::new("SUPPORTED USE")
                                        .monospace()
                                        .size(10.0_f32)
                                        .strong()
                                        .color(palette.ink(scope_color)),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(supported_use, 210))
                                            .size(12.5_f32)
                                            .color(palette.text),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(supported_use);
                            });
                        }
                        if let Some(first_gap) = gaps.first() {
                            if !supported_use.is_empty() {
                                ui.add_space(2.0_f32);
                            }
                            let all_gaps_tip = gaps.join("\n• ");
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(
                                    RichText::new("OPEN AT ISSUE")
                                        .monospace()
                                        .size(10.0_f32)
                                        .strong()
                                        .color(palette.ink(theme::ACCENT)),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(first_gap, 175))
                                            .size(12.0_f32)
                                            .color(palette.muted),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(format!("• {all_gaps_tip}"));
                            });
                        }
                    });
                }

                if file_count > 0 || !format_counts.is_empty() {
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                        theme::glyph(ui, Icon::Files, palette.muted);
                        ui.label(
                            RichText::new(counted(file_count as u64, "file", "files"))
                                .size(theme::SMALL_TEXT)
                                .color(palette.muted),
                        );
                        paint_format_spectrum_bar(ui, &format_counts, file_count);
                        for (tag, (count, col)) in format_counts.iter().take(6) {
                            let label = if *count > 1 {
                                format!("{count} {tag}")
                            } else {
                                (*tag).to_owned()
                            };
                            pill_badge(ui, &label, *col, "Listed file format in this delivery");
                        }
                        if format_counts.len() > 6 {
                            pill_badge(
                                ui,
                                &format!("+{}", format_counts.len() - 6),
                                palette.muted,
                                "Additional file formats in this delivery",
                            );
                        }
                    });
                }

                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);
                    if ui
                        .add(theme::primary("Inspect delivery →"))
                        .on_hover_text(&href)
                        .clicked()
                    {
                        action = Some(DeliveryAction::InspectDelivery(
                            href.clone(),
                            work.to_owned(),
                        ));
                    }
                    if !work.is_empty()
                        && ui
                            .add(
                                egui::Button::new("Open activity →")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                    {
                        action = Some(DeliveryAction::OpenActivity(work.to_owned()));
                    }
                    if ui
                        .add(
                            egui::Button::new("Save handoff…")
                                .small()
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_text("Save the printable delivery sheet and its exact files")
                        .clicked()
                    {
                        action = Some(DeliveryAction::SaveHandoff(
                            href.clone(),
                            title_txt.to_owned(),
                            file_count,
                        ));
                    }
                    if file_count > 1
                        && ui
                            .add(
                                egui::Button::new("Save ZIP…")
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text("Save this edition’s files with their original paths")
                            .clicked()
                    {
                        action = Some(DeliveryAction::SaveZip(
                            href.clone(),
                            title_txt.to_owned(),
                        ));
                    }
                });

                let disclosure = match (file_count > 0, !gaps.is_empty()) {
                    (true, true) => Some("Inspect files & open items"),
                    (true, false) => Some("Inspect files"),
                    (false, true) => Some("Inspect open items"),
                    (false, false) => None,
                };
                if let Some(disclosure) = disclosure {
                    ui.add_space(4.0_f32);
                    egui::CollapsingHeader::new(disclosure)
                        .id_salt(("inbox-delivery-contents", &href))
                        .show(ui, |ui| {
                            for (file_ref, path) in &file_items {
                                ui.horizontal(|ui| {
                                    theme::glyph(ui, Icon::Files, palette.muted);
                                    let hover = if path == file_ref {
                                        file_ref.clone()
                                    } else {
                                        format!("{path}\n{file_ref}")
                                    };
                                    if truncated_link(
                                        ui,
                                        path,
                                        palette.accent,
                                        theme::SMALL_TEXT,
                                        false,
                                        &hover,
                                    )
                                    .clicked()
                                    {
                                        action = Some(DeliveryAction::OpenFile(
                                            href.clone(),
                                            file_ref.clone(),
                                        ));
                                    }
                                });
                            }
                            for gap in &gaps {
                                ui.add(egui::Label::new(format!("• {gap}")).wrap());
                            }
                        });
                }
            });
        });

        match action {
            Some(DeliveryAction::InspectDelivery(reference, work)) => {
                if work.is_empty() {
                    self.open_issued_package(ui.ctx(), &reference);
                } else {
                    self.open_home_delivery(&reference, &work);
                }
            }
            Some(DeliveryAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(DeliveryAction::OpenPerson(person)) => self.show_person(&person),
            Some(DeliveryAction::OpenFile(edition, file_ref)) => {
                self.open_package_file(ui.ctx(), &edition, &file_ref);
            }
            Some(DeliveryAction::SaveHandoff(reference, title, count)) => {
                self.save_delivery_handoff(&reference, &title, count);
            }
            Some(DeliveryAction::SaveZip(reference, title)) => {
                self.export_package(&reference, &title);
            }
            None => {}
        }
    }

    pub(super) fn request_card(&mut self, ui: &mut Ui, record: &Value) {
        let palette = theme::palette(ui);
        let body = &record["body"];
        let req_handle = handle(record);
        let req_id = s(&record["reference"], "id").to_owned();
        let rev = req_handle.rsplit_once('@').map(|(_, r)| r.to_owned());
        let state = s(body, "state");
        let (status, color) = phase(state);
        let active = matches!(state, "open" | "in_progress");
        let requester = s(body, "requester");
        let requester_name = self.label(requester).to_owned();
        let requester_hue = persona_color(requester);
        let requester_epoch = self.inbox_persona_epoch(requester);
        let requester_paused = !requester.is_empty()
            && self.records("controls").iter().any(|c| {
                c["state"] != "running" && s(c, "scope").strip_prefix("persona:") == Some(requester)
            });
        let work_id = s(body, "work");
        let work_ended = !work_id.is_empty()
            && self
                .home_index
                .activity(work_id)
                .is_some_and(|a| a.phase == "dissolved");
        let (requester_waiting, peers_following) = if active && !work_ended && !work_id.is_empty() {
            let mut waiting = false;
            let mut following = 0usize;
            for rec in self.records("participation") {
                let pb = &rec["body"];
                if pb["work"] != work_id {
                    continue;
                }
                let p_id = s(pb, "persona");
                if p_id == requester {
                    let cont = &pb["continuation"];
                    if matches!(s(cont, "kind"), "wait" | "waiting")
                        && cont["on_events"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .any(|ev| {
                                ev.strip_prefix("human_request:")
                                    .and_then(|h| h.rsplit_once('@'))
                                    .is_some_and(|(id, _)| id == req_id)
                            })
                    {
                        waiting = true;
                    }
                } else if pb["peer_request_cursors"][&req_id].is_i64() {
                    following += 1;
                }
            }
            (waiting, following)
        } else {
            (false, 0)
        };
        let work_title = (!work_id.is_empty()).then(|| self.work_name(work_id));
        let from_people = self.tool == Some(Tool::Profile);
        let linked_delivery = body["field_packet"]["delivery"]
            .as_str()
            .or_else(|| {
                body["deliveries"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_str)
            })
            .map(str::to_owned);
        let updated_label = body["updated"]
            .as_i64()
            .filter(|&ts| ts > 0)
            .map(time_label);
        let mut req_format_counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        let mut files_count = 0usize;
        for f in body["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            files_count += 1;
            let path = self
                .snapshot
                .assets
                .iter()
                .find(|a| a["reference"] == f)
                .map(|a| s(&a["body"], "path"))
                .filter(|p| !p.is_empty())
                .unwrap_or(f);
            let (tag, col) = widgets::format_pill(path);
            req_format_counts.entry(tag).or_insert((0, col)).0 += 1;
        }
        let claimed_by = body["claimed_by"].as_str().map(str::to_owned);
        let has_field_packet = body["field_packet"].is_object();
        let observation_by = (body["last_report"]["action"] == "contribute")
            .then(|| s(&body["last_report"], "human").to_owned())
            .filter(|n| !n.is_empty());
        let title_raw = s(body, "title").trim();
        let title_txt = if title_raw.is_empty() {
            "Untitled request"
        } else {
            title_raw
        };
        let action_txt = s(body, "action").trim();
        let return_requested = body["return_requested"]
            .as_str()
            .map(str::trim)
            .unwrap_or("");

        let mut action: Option<RequestCardAction> = None;

        ui.push_id(("inbox-request", &req_handle), |ui| {
            triage_card(ui, color, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    let clickable_person = !requester.is_empty() && !from_people;
                    let (mark, mark_resp) = ui.allocate_exact_size(
                        egui::Vec2::splat(28.0_f32),
                        if clickable_person {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    if requester.is_empty() {
                        ui.painter().circle_filled(mark.center(), 14.0_f32, palette.header);
                        theme::paint_icon(ui.painter(), mark.shrink(5.5_f32), Icon::People, palette.muted);
                    } else {
                        self.paint_persona_sigil(
                            ui,
                            mark,
                            requester,
                            (!work_id.is_empty()).then_some(work_id),
                        );
                    }
                    if clickable_person {
                        if mark_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {requester_name} profile ({requester})"))
                            .clicked()
                        {
                            action = Some(RequestCardAction::OpenPerson(requester.to_owned()));
                        }
                        if truncated_link(
                            ui,
                            &requester_name,
                            palette.ink(requester_hue),
                            theme::BODY_TEXT,
                            true,
                            requester,
                        )
                        .clicked()
                        {
                            action = Some(RequestCardAction::OpenPerson(requester.to_owned()));
                        }
                    } else {
                        ui.strong(&requester_name).on_hover_text(requester);
                    }
                    if let Some(ep) = requester_epoch {
                        epoch_micro_badge(ui, ep, requester_hue);
                    }

                    pill_badge(ui, status, color, &format!("Request state: {status}"));
                    if let Some(ref who) = claimed_by {
                        let verb = if state == "in_progress" {
                            "Taken by"
                        } else {
                            "Reported by"
                        };
                        pill_badge(
                            ui,
                            &format!("{verb} {who}"),
                            TEAL,
                            "Current holder or submitting operator",
                        );
                    } else if state == "open" {
                        pill_badge(
                            ui,
                            "Unclaimed",
                            theme::ACCENT,
                            "No operator has taken responsibility for this step yet",
                        );
                    }
                    if has_field_packet {
                        pill_badge(
                            ui,
                            "Field packet",
                            PURPLE,
                            "Includes a printable field packet and fillable return form",
                        );
                    }
                    if requester_waiting {
                        pill_badge(
                            ui,
                            "Requester waiting",
                            TEAL,
                            "Requesting persona is currently parked waiting for your return on this edition",
                        );
                    }
                    if peers_following > 0 {
                        pill_badge(
                            ui,
                            &counted(peers_following as u64, "peer following", "peers following"),
                            palette.muted,
                            "Peers tracking status changes on this outside step",
                        );
                    }
                    if let Some(ref human) = observation_by {
                        pill_badge(
                            ui,
                            &format!("Observation · {human}"),
                            TEAL,
                            "Recent observation filed without changing holder",
                        );
                    }
                    if requester_paused {
                        pill_badge(
                            ui,
                            "Requester paused",
                            ALERT_RED,
                            "Scheduling is currently paused for the requesting persona",
                        );
                    }
                    if work_ended {
                        pill_badge(
                            ui,
                            "Activity ended",
                            palette.muted,
                            "The originating activity has ended",
                        );
                    }
                    if let Some(ref r) = rev {
                        pill_badge(ui, &format!("v{r}"), palette.muted, &req_handle);
                    }
                    if let Some(ref ts) = updated_label {
                        ui.label(
                            RichText::new(ts)
                                .size(11.5_f32)
                                .color(palette.muted),
                        );
                    }
                });

                ui.add_space(5.0_f32);
                if wrapped_title_link(ui, title_txt, 17.5_f32, &req_handle).clicked() {
                    action = Some(RequestCardAction::OpenRequest(req_id.clone()));
                }
                if let Some(ref wtitle) = work_title {
                    if truncated_link(
                        ui,
                        &format!("Activity · {wtitle}"),
                        palette.accent,
                        theme::SMALL_TEXT,
                        false,
                        wtitle,
                    )
                    .clicked()
                    {
                        action = Some(RequestCardAction::OpenActivity(work_id.to_owned()));
                    }
                }
                let show_action = !action_txt.is_empty() && action_txt != title_txt;
                if show_action || !return_requested.is_empty() {
                    ui.add_space(4.0_f32);
                    context_strip(ui, color, |ui| {
                        if show_action {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt(action_txt, 195))
                                        .size(12.5_f32)
                                        .color(palette.text),
                                )
                                .wrap(),
                            )
                            .on_hover_text(action_txt);
                        }
                        if !return_requested.is_empty() {
                            if show_action {
                                ui.add_space(2.0_f32);
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(
                                    RichText::new("RETURN NEEDED")
                                        .monospace()
                                        .size(10.0_f32)
                                        .strong()
                                        .color(palette.ink(TEAL)),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(return_requested, 165))
                                            .size(12.0_f32)
                                            .color(palette.muted),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(return_requested);
                            });
                        }
                    });
                }

                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);
                    let open_btn = if active {
                        theme::primary("Open request →")
                    } else {
                        egui::Button::new("Open request →").wrap_mode(egui::TextWrapMode::Extend)
                    };
                    if ui.add(open_btn).clicked() {
                        action = Some(RequestCardAction::OpenRequest(req_id.clone()));
                    }
                    if let Some(ref deliv) = linked_delivery {
                        if ui
                            .add(
                                egui::Button::new("Inspect delivery →")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(deliv)
                            .clicked()
                        {
                            action = Some(RequestCardAction::InspectDelivery(deliv.clone()));
                        }
                    }
                    if !work_id.is_empty()
                        && ui
                            .add(
                                egui::Button::new("Open activity →")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                    {
                        action = Some(RequestCardAction::OpenActivity(work_id.to_owned()));
                    }
                    if files_count > 0 {
                        theme::glyph(ui, Icon::Files, palette.muted);
                        ui.label(
                            RichText::new(counted(
                                files_count as u64,
                                "attached file",
                                "attached files",
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(palette.muted),
                        );
                        paint_format_spectrum_bar(ui, &req_format_counts, files_count);
                    }
                });
            });
        });

        match action {
            Some(RequestCardAction::OpenRequest(id)) => self.show_human_request(&id),
            Some(RequestCardAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(RequestCardAction::InspectDelivery(deliv)) => {
                self.open_issued_package(ui.ctx(), &deliv);
            }
            Some(RequestCardAction::OpenPerson(person)) => self.show_person(&person),
            None => {}
        }
    }

    fn request_detail(&mut self, ui: &mut Ui, record: &Value) {
        let body = &record["body"];
        let reference = handle(record);
        let (key, revision) = reference.rsplit_once('@').unwrap_or((reference.as_str(), "?"));
        let requester = s(body, "requester");
        let work = s(body, "work");
        let state = s(body, "state");
        let (status, color) = phase(state);
        let active = matches!(state, "open" | "in_progress");
        let ended = self.home_index.activity(work).is_some_and(|a| a.phase == "dissolved");
        let requester_paused = !requester.is_empty()
            && self.records("controls").iter().any(|c| {
                c["state"] != "running" && s(c, "scope").strip_prefix("persona:") == Some(requester)
            });
        let has_draft = self.inbox.drafts.get(key).is_some_and(|d| {
            !d.note.is_empty()
                || !d.attachments.is_empty()
                || d.picker.busy()
                || d.field.busy()
                || d.field.report.is_some()
                || d.attempt.is_some()
        });
        let response_visible = active || has_draft;
        let files = body["artifacts"].as_array().map_or(0, Vec::len);
        let p = theme::palette(ui);
        ui.add_space(8.0_f32);
        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(14)
            .show(ui, |ui| {
                let inner_w = ui.available_width().max(120.0_f32);
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    pill_badge(ui, status, color, &format!("Request state: {status}"));
                    if requester_paused {
                        pill_badge(
                            ui,
                            "Requester paused",
                            ALERT_RED,
                            "Scheduling is currently paused for the requesting persona",
                        );
                    }
                    let mut context = Vec::new();
                    if !active {
                        context.push("Closed".to_owned());
                    }
                    if let Some(who) = body["claimed_by"].as_str() {
                        let verb = if active { "Taken by" } else { "Reported by" };
                        context.push(format!("{verb} {who}"));
                    }
                    context.push(format!("Revision {revision}"));
                    ui.small(context.join("  ·  ")).on_hover_text(&reference);
                });
                ui.add_space(3.0_f32);
                ui.add(egui::Label::new(safe_display(s(body, "title"), 27.0_f32, p.text)).wrap());
                self.requester_continuation(ui, &reference, requester, work);
                if ended {
                    ui.add(
                        egui::Label::new(
                            RichText::new(if active {
                                "Activity ended · The outside step is still active. A report changes the request, not the ended participation."
                            } else {
                                "Activity ended · The request’s own disposition is shown above."
                            })
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if ended {
                        if ui
                            .add(
                                egui::Button::new("Open activity →")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked()
                        {
                            self.open_home_activity(work);
                        }
                    } else {
                        let open_activity = if body["field_packet"].is_object() {
                            egui::Button::new("Open activity →")
                                .wrap_mode(egui::TextWrapMode::Extend)
                        } else {
                            theme::primary("Open activity →")
                        };
                        if ui
                            .add(open_activity)
                            .on_hover_text(format!(
                                "Open this activity with the composer addressed to {}",
                                self.label(requester)
                            ))
                            .clicked()
                        {
                            self.open_home_message(work, requester);
                        }
                    }
                    let handoff = "Save the printable request and its exact attachments. Active requests with a verified origin include a fillable field report.";
                    if !body["field_packet"].is_object()
                        && ui
                            .add(
                                egui::Button::new("Save handoff…")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(handoff)
                            .clicked()
                    {
                        self.save_current_request(record, true);
                    }
                    if files > 0
                        && ui
                            .add(
                                egui::Button::new("Save files as ZIP…")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text("Save the request files with their original paths")
                            .clicked()
                    {
                        self.save_current_request(record, false);
                    }
                });
            });
        ui.add_space(12.0_f32);
        if body["field_packet"].is_object() {
            self.field_packet(ui, record);
            ui.add_space(10.0_f32);
        }
        let wide = ui.available_width() >= 870.0_f32;
        if wide {
            let gap = 16.0_f32;
            let width = (ui.available_width() - gap).max(200.0_f32);
            let thread_width = (width * 0.56_f32).floor();
            let side_width = (width - thread_width).max(120.0_f32);
            let has_returns = body["last_report"].is_object();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    egui::vec2(thread_width, 0.0_f32),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(thread_width);
                        ui.set_max_width(thread_width);
                        if has_returns {
                            self.request_correspondence(ui, &reference, work, requester, true);
                        } else {
                            self.request_instructions(ui, body);
                            self.request_materials(ui, &reference, body);
                        }
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(side_width, 0.0_f32),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(side_width);
                        ui.set_max_width(side_width);
                        if response_visible {
                            self.request_response(ui, &reference, body, active);
                        }
                        if has_returns {
                            if response_visible {
                                ui.add_space(10.0_f32);
                            }
                            self.request_instructions(ui, body);
                            self.request_materials(ui, &reference, body);
                        } else {
                            ui.add_space(10.0_f32);
                            self.request_correspondence(ui, &reference, work, requester, true);
                        }
                    },
                );
            });
        } else {
            let default = if body["last_report"].is_object() {
                DetailTab::Conversation
            } else {
                DetailTab::Request
            };
            let mut tab = self.inbox.detail_tab.unwrap_or(default);
            if tab == DetailTab::Response && !response_visible {
                tab = default;
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut tab, DetailTab::Request, "Request & files");
                ui.selectable_value(&mut tab, DetailTab::Conversation, "Correspondence");
                if response_visible {
                    ui.selectable_value(&mut tab, DetailTab::Response, "Your response");
                }
            });
            self.inbox.detail_tab = Some(tab);
            ui.add_space(7.0_f32);
            match tab {
                DetailTab::Request => {
                    self.request_instructions(ui, body);
                    self.request_materials(ui, &reference, body);
                }
                DetailTab::Conversation => {
                    self.request_correspondence(ui, &reference, work, requester, false)
                }
                DetailTab::Response => self.request_response(ui, &reference, body, active),
            }
        }
    }

    fn request_instructions(&mut self, ui: &mut Ui, body: &Value) {
        card(ui).show(ui, |ui| {
            let inner_w = ui.available_width().max(120.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.label(RichText::new("Requested action").size(18.0_f32).strong());
            ui.add(egui::Label::new(s(body, "action")).wrap());
            if let Some(text) = body["return_requested"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            {
                ui.add_space(6.0_f32);
                ui.strong("What to send back");
                ui.add(egui::Label::new(text).wrap());
            }
            if let Some(reason) = body["withdrawal"]["reason"].as_str() {
                ui.add_space(6.0_f32);
                ui.strong("Reason for withdrawal");
                ui.add(egui::Label::new(reason).wrap());
            }
            if let Some(decision) = body["decision"].as_str() {
                if ui
                    .link("Requesting decision")
                    .on_hover_text(decision)
                    .clicked()
                {
                    self.open_resource(ui.ctx(), decision.to_owned());
                }
            }
        });
    }

    fn requester_continuation(&self, ui: &mut Ui, reference: &str, actor: &str, work: &str) {
        let next = self
            .records("participation")
            .iter()
            .map(|r| &r["body"])
            .find(|p| p["persona"] == actor && p["work"] == work)
            .map(|p| &p["continuation"]);
        let name = self.label(actor);
        let activity = self.work_name(work);
        let request_key = reference.rsplit_once('@').map(|pair| pair.0);
        let tracks_request = next
            .filter(|c| c["kind"] == "wait")
            .and_then(|c| c["on_events"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|t| {
                t.rsplit_once('@')
                    .is_some_and(|(key, _)| Some(key) == request_key)
            });
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            let (portrait, _) =
                ui.allocate_exact_size(egui::vec2(28.0_f32, 28.0_f32), egui::Sense::hover());
            self.paint_persona_sigil(ui, portrait, actor, Some(work));
            ui.strong(format!("Requested by {name}")).on_hover_text(actor);
            if tracks_request {
                ui.small("Following updates on this request");
            } else if next.is_some() {
                ui.small(self.persona_state_in(actor, work));
            }
        });
        let limit = if ui.available_width() < 520.0_f32 { 48 } else { 74 };
        ui.add(
            egui::Label::new(
                RichText::new(widgets::short_text(&activity, limit)).color(theme::palette(ui).muted),
            )
            .truncate(),
        )
        .on_hover_text(activity);
        if let Some(reason) = next.and_then(|c| c["purpose"].as_str().or_else(|| c["reason"].as_str()))
        {
            egui::CollapsingHeader::new(format!("{name}’s continuation"))
                .id_salt(("requester-continuation", reference))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(reason).wrap());
                });
        }
        let Some((key, revision)) = reference.rsplit_once('@') else {
            return;
        };
        let Some(id) = key.strip_prefix("human_request:") else {
            return;
        };
        let mut followers = Vec::new();
        for p in self.records("participation").iter().map(|r| &r["body"]) {
            let next = &p["continuation"];
            if p["work"] != work || p["persona"] == actor || next["kind"] != "wait" {
                continue;
            }
            if let Some(seen) = p["peer_request_cursors"][id].as_i64() {
                if next["on_events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|s| s.rsplit_once('@').is_some_and(|(k, _)| k == key))
                {
                    followers.push((s(p, "persona"), seen, s(next, "reason")));
                }
            }
        }
        if !followers.is_empty() {
            egui::CollapsingHeader::new(format!("Peers following this step · {}", followers.len()))
                .id_salt(("outside-step-followers", key))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "A newer edition can wake these peers. Following does not assign the outside step or forward the human’s report.",
                            )
                            .color(theme::palette(ui).muted),
                        )
                        .wrap(),
                    );
                    for (person, seen, reason) in followers {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(self.label(person));
                            ui.label(format!("Watching for changes since edition {seen}"));
                            if revision.parse::<i64>().is_ok_and(|n| n > seen) {
                                pill_badge(
                                    ui,
                                    "New edition available",
                                    TEAL,
                                    "A newer edition was recorded after this peer cursor",
                                );
                            }
                        });
                        ui.add(egui::Label::new(reason).wrap());
                    }
                });
        }
    }

    fn request_materials(&mut self, ui: &mut Ui, reference: &str, body: &Value) {
        let files = body["artifacts"].as_array().map_or(0, Vec::len);
        if files == 0 && !body["deliveries"].as_array().is_some_and(|d| !d.is_empty()) {
            return;
        }
        ui.add_space(10.0_f32);
        card(ui).show(ui, |ui| {
            let inner_w = ui.available_width().max(120.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            self.request_packages(ui, body);
            if files > 0 {
                if body["deliveries"].as_array().is_some_and(|d| !d.is_empty()) {
                    ui.separator();
                }
                ui.label(
                    RichText::new(format!("Attached files · {files}"))
                        .size(16.0_f32)
                        .strong(),
                );
                self.attachment_links(ui, &body["artifacts"], Some(reference));
            }
        });
    }

    fn request_response(&mut self, ui: &mut Ui, reference: &str, body: &Value, active: bool) {
        let mut retry = None;
        card(ui).show(ui, |ui| {
            let inner_w = ui.available_width().max(120.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            if active {
                self.human_response_form(ui, reference, body);
            } else {
                ui.strong("Your unsent response");
                if let Some(draft) = reference
                    .rsplit_once('@')
                    .and_then(|(key, _)| self.inbox.drafts.get_mut(key))
                {
                    draft.picker.poll(&mut draft.attachments);
                    if let Some(basis) = draft.field.poll() {
                        draft.basis = basis;
                    }
                    if let Some(report) = &draft.field.report {
                        ui.label(format!("Field report from {}", report.observer()));
                        ui.add(egui::Label::new(excerpt(report.observations(), 300)).wrap());
                    }
                    ui.add_enabled_ui(!self.busy, |ui| {
                        retry = retry_return(ui, draft, self.operator.trim());
                    });
                    if !draft.note.is_empty() {
                        ui.add(egui::Label::new(&draft.note).wrap().selectable(true));
                    }
                    for file in &draft.attachments {
                        ui.small(format!("{} · {}", file.name(), size(file.len() as u64)));
                    }
                    ui.weak("This request is closed.");
                }
            }
        });
        if let Some(attempt) = retry {
            self.submit_human_return(ui.ctx(), attempt);
        }
    }

    fn request_packages(&mut self, ui: &mut Ui, request: &Value) {
        let palette = theme::palette(ui);
        let references: Vec<_> = request["deliveries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if references.is_empty() {
            return;
        }
        let summaries: BTreeMap<_, _> = request["delivery_details"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|package| Some((package["reference"].as_str()?, package)))
            .collect();
        ui.label(
            RichText::new(format!("Included packages · {}", references.len()))
                .size(16.0_f32)
                .strong(),
        );
        for reference in references {
            let mut open_pkg = false;
            ui.push_id(reference, |ui| {
                let Some(&package) = summaries.get(reference) else {
                    if truncated_link(
                        ui,
                        reference,
                        palette.accent,
                        theme::BODY_TEXT,
                        false,
                        "Open this package revision",
                    )
                    .clicked()
                    {
                        open_pkg = true;
                    }
                    return;
                };
                ui.add_space(4.0_f32);
                if wrapped_title_link(ui, s(package, "title"), 15.5_f32, reference).clicked() {
                    open_pkg = true;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    let issuer = s(package, "owner");
                    ui.small(format!("Issued by {}", self.label(issuer)))
                        .on_hover_text(issuer);
                    let scope = s(package, "scope");
                    pill_badge(
                        ui,
                        ai_personas::neural::human_requests::declared_scope(scope),
                        if scope == "partial" {
                            theme::ACCENT
                        } else {
                            PURPLE
                        },
                        "Declared scope for this delivery package",
                    );
                    if let Some((_, n)) = reference.rsplit_once('@') {
                        pill_badge(ui, &format!("v{n}"), palette.muted, reference);
                    }
                    if ui
                        .add(
                            egui::Button::new("Inspect delivery →")
                                .small()
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_text(reference)
                        .clicked()
                    {
                        open_pkg = true;
                    }
                });
                ui.small("Supported use");
                ui.add(egui::Label::new(s(package, "supported_use")).wrap());
                if let Some(items) = package["remaining"]
                    .as_array()
                    .filter(|items| !items.is_empty())
                {
                    ui.small("Open at issue");
                    for item in items.iter().filter_map(Value::as_str) {
                        ui.add(egui::Label::new(format!("• {item}")).wrap());
                    }
                } else {
                    ui.small("Open at issue · None listed");
                }
            });
            if open_pkg {
                self.open_issued_package(ui.ctx(), reference);
            }
        }
    }

    fn human_response_form(&mut self, ui: &mut Ui, reference: &str, body: &Value) {
        let key = reference
            .rsplit_once('@')
            .map_or(reference, |(k, _)| k)
            .to_owned();
        let operator = self.operator.trim().to_owned();
        let draft = self
            .inbox
            .drafts
            .entry(key.clone())
            .or_insert_with(|| Draft {
                basis: reference.into(),
                ..Default::default()
            });
        draft.picker.poll(&mut draft.attachments);
        if let Some(basis) = draft.field.poll() {
            draft.basis = basis;
        }
        if draft.basis != reference
            && draft.note.is_empty()
            && !draft.picker.busy()
            && !draft.field.busy()
            && draft.field.report.is_none()
            && draft.attachments.is_empty()
            && draft.attempt.is_none()
        {
            draft.basis = reference.to_owned();
        }
        let holder = body["claimed_by"].as_str();
        let may_manage = holder.is_none() || holder == Some(operator.as_str());
        eyebrow(ui, "Field desk  /  Human return");
        ui.label(
            RichText::new(format!("Response from {operator}"))
                .size(18.0_f32)
                .strong(),
        );
        if let Some(name) = holder.filter(|_| !may_manage) {
            ui.label(format!("{name} holds this step. You can send evidence without changing who is responsible."));
        } else if holder.is_none() {
            ui.weak("Take responsibility for this step, or send an observation without taking it.");
        }
        let mut action = None;
        let mut retry = None;
        ui.add_enabled_ui(!self.busy, |ui| {
            retry = retry_return(ui, draft, &operator);
            draft.field.show(ui, &self.root, reference, &draft.attachments);
            if draft.basis != reference {
                let edition = draft.basis.rsplit_once('@').map_or("?", |v| v.1);
                ui.label(format!("This draft uses request edition {edition}. Review the displayed revision before sending.")).on_hover_text(&draft.basis);
                if ui.button("Use the displayed revision").clicked() {
                    draft.basis = reference.into();
                }
            }
            ui.add(
                egui::TextEdit::multiline(&mut draft.note)
                    .id(egui::Id::new(("human-return", &self.root, key)))
                    .hint_text(if draft.field.report.is_some() { "Add a note as the submitting operator (optional)…" }
                        else { "Describe what you did, observed or still need…" })
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            draft.picker.show(ui, &mut draft.attachments);
            ui.add_enabled_ui(
                draft.basis == reference && !operator.is_empty() && !draft.picker.busy() && !draft.field.busy()
                    && draft.field.report.as_ref().is_none_or(|report| report.missing_evidence(&draft.attachments).is_empty()),
                |ui| {
                    let imported = draft.field.report.is_some();
                    let written = imported || !draft.note.trim().is_empty();
                    ui.horizontal_wrapped(|ui| {
                        if body["state"] == "open"
                            && ui.add(theme::primary(if imported { "Take & send report" } else { "Take request" })).clicked()
                        {
                            action = Some(Response::Take);
                        }
                        if holder != Some(operator.as_str()) {
                            let send = if may_manage { egui::Button::new("Send observation") } else { theme::primary("Send observation") };
                            if ui.add_enabled(written || !draft.attachments.is_empty(), send)
                                .on_hover_text("Send your report to the requesting persona. Keep the current status and holder.").clicked() {
                                action = Some(Response::Contribute);
                            }
                        }
                        if !may_manage { return; }
                        if body["state"] == "in_progress"
                            && ui
                                .add_enabled(written, theme::primary("Send progress"))
                                .clicked()
                        {
                            action = Some(Response::Update);
                        }
                        if ui
                            .add_enabled(written, egui::Button::new("Report completion"))
                            .clicked()
                        {
                            action = Some(Response::Complete);
                        }
                        if ui
                            .add_enabled(written, egui::Button::new("Unable to complete"))
                            .clicked()
                        {
                            action = Some(Response::Unable);
                        }
                        if body["state"] == "in_progress" && ui.button(if imported { "Release & send report" } else { "Release request" }).clicked()
                        {
                            action = Some(Response::Release);
                        }
                    });
                },
            );
        });
        if let Some(action) = action {
            if let Some(attempt) = draft.attempt.as_ref().filter(|old| {
                old.operator == operator
                    && std::mem::discriminant(&old.action) == std::mem::discriminant(&action)
                    && old.same_draft(draft)
            }) {
                retry = Some(attempt.clone());
            } else {
                let id = match ai_personas::neural::id("studio-human-return") {
                    Ok(id) => id,
                    Err(e) => {
                        self.error = Some(e.to_string());
                        return;
                    }
                };
                let attempt = Attempt {
                    id,
                    basis: draft.basis.clone(),
                    operator,
                    action,
                    note: draft.note.clone(),
                    attachments: draft.attachments.clone(),
                    field: draft.field.report.clone(),
                };
                draft.attempt = Some(attempt.clone());
                retry = Some(attempt);
            }
        }
        if let Some(attempt) = retry {
            self.submit_human_return(ui.ctx(), attempt);
        }
    }

    fn submit_human_return(&mut self, ctx: &egui::Context, attempt: Attempt) {
        self.busy = true;
        self.error = None;
        let (root, tx, ctx) = (self.root.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let cmd = Command::HumanRespond {
                request: attempt.basis,
                response: attempt.action,
                note: attempt.note,
                files: attempt.attachments.into(),
                field_report: ReturnForm::from_report(attempt.field.as_deref()),
            };
            let result = operator_call(&root, &attempt.operator, cmd, Some(&attempt.id));
            let _ = tx.send(Update::Done { result, start_workspace: false });
            ctx.request_repaint();
        });
    }
}

fn retry_return(ui: &mut Ui, draft: &Draft, operator: &str) -> Option<Attempt> {
    let attempt = draft.attempt.as_ref()?;
    if !ui.is_enabled() {
        return None;
    }
    ui.small("Previous submission unconfirmed");
    if attempt.operator == operator
        && ui
            .small_button("Retry exact submission")
            .on_hover_text(format!(
                "Resend the same recorded operation for {}",
                attempt.basis
            ))
            .clicked()
    {
        Some(attempt.clone())
    } else {
        None
    }
}
