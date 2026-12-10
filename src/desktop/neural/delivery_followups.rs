//! Human feedback and attributable replies for the selected, immutable edition.
use super::*;
use ai_personas::neural::delivery_feedback;
use std::path::Path;

const PAGE: usize = 4;

fn hover_str(resp: egui::Response, text: &str) -> egui::Response {
    resp.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text));
    })
}

fn lazy_hover_text(resp: egui::Response, text: impl FnOnce() -> String) -> egui::Response {
    resp.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text()));
    })
}

fn compute_preview(text: &str) -> Option<String> {
    let long = text.chars().nth(360).is_some() || text.lines().nth(5).is_some();
    long.then(|| document::excerpt(text, 360))
}

fn message_preview(
    ui: &mut Ui,
    event: i64,
    text: &str,
    preview: Option<&str>,
    expanded_set: &BTreeSet<i64>,
    toggle_expand: &mut Option<i64>,
) {
    let Some(short) = preview else {
        ui.add(egui::Label::new(text).wrap().selectable(true));
        return;
    };
    let expanded = expanded_set.contains(&event);
    if expanded {
        ui.add(egui::Label::new(text).wrap().selectable(true));
    } else {
        ui.add(egui::Label::new(short).wrap().selectable(true));
    }
    let toggle = if expanded { "Show less" } else { "Read more" };
    if ui
        .link(RichText::new(toggle).size(theme::SMALL_TEXT))
        .clicked()
    {
        *toggle_expand = Some(event);
    }
}

struct CachedAttachment {
    name: String,
    reference: String,
    tag: &'static str,
    tag_color: Color32,
    size_label: Option<String>,
    bytes: Option<u64>,
    repeated_digest: Option<String>,
}

struct CachedReply {
    event: i64,
    sender: String,
    hue: Color32,
    utc: String,
    text: String,
    preview: Option<String>,
}

struct CachedMessage {
    event: i64,
    experience: String,
    sender: String,
    utc: String,
    text: String,
    preview: Option<String>,
    attachments: Vec<CachedAttachment>,
    replies: Vec<CachedReply>,
}

struct PageReport {
    work: String,
    recipient: String,
    total: usize,
    range_label: String,
    messages: Vec<CachedMessage>,
}

impl PageReport {
    fn from_value(report: Value, offset: usize) -> Self {
        let total = report["total"].as_u64().unwrap_or(0) as usize;
        let range_label = if total > PAGE {
            format!("{}–{} of {total}", offset + 1, total.min(offset + PAGE))
        } else {
            String::new()
        };
        let work = s(&report, "work").to_owned();
        let recipient = s(&report, "recipient").to_owned();
        let raw_messages = report["messages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut messages = Vec::with_capacity(raw_messages.len());
        for message in raw_messages {
            let Some(event) = message["event"].as_i64() else {
                continue;
            };
            let text = s(message, "text").to_owned();
            let preview = if text.is_empty() {
                None
            } else {
                compute_preview(&text)
            };
            let raw_atts = message["attachments"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut attachments = Vec::with_capacity(raw_atts.len());
            if !raw_atts.is_empty() {
                let repeated = overview::repeated_file_names(raw_atts);
                for file in raw_atts {
                    let (Some(name), Some(att_ref)) =
                        (file["name"].as_str(), file["reference"].as_str())
                    else {
                        continue;
                    };
                    let (tag, tag_color) = widgets::format_pill(name);
                    let bytes = file["bytes"].as_u64();
                    let size_label = bytes.map(size);
                    let repeated_digest = if repeated.contains(name) {
                        att_ref
                            .strip_prefix("object:")
                            .and_then(|d| d.get(..10))
                            .map(str::to_owned)
                    } else {
                        None
                    };
                    attachments.push(CachedAttachment {
                        name: name.to_owned(),
                        reference: att_ref.to_owned(),
                        tag,
                        tag_color,
                        size_label,
                        bytes,
                        repeated_digest,
                    });
                }
            }
            let raw_replies = message["replies"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut replies = Vec::with_capacity(raw_replies.len());
            for reply in raw_replies {
                let Some(reply_event) = reply["event"].as_i64() else {
                    continue;
                };
                let sender = s(reply, "sender").to_owned();
                let hue = persona_color(&sender);
                let rtext = s(reply, "text").to_owned();
                let rpreview = if rtext.is_empty() {
                    None
                } else {
                    compute_preview(&rtext)
                };
                replies.push(CachedReply {
                    event: reply_event,
                    sender,
                    hue,
                    utc: s(reply, "utc").to_owned(),
                    text: rtext,
                    preview: rpreview,
                });
            }
            messages.push(CachedMessage {
                event,
                experience: s(message, "experience").to_owned(),
                sender: s(message, "sender").to_owned(),
                utc: s(message, "utc").to_owned(),
                text,
                preview,
                attachments,
                replies,
            });
        }
        Self {
            work,
            recipient,
            total,
            range_label,
            messages,
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    reference: String,
    offset: usize,
    sequence: Option<i64>,
    reader: Option<mpsc::Receiver<Result<PageReport, String>>>,
    report: Option<Result<PageReport, String>>,
    expanded: BTreeSet<i64>,
}

impl Panel {
    fn read(&mut self, ctx: &egui::Context, root: &Path, sequence: Option<i64>) {
        self.sequence = sequence;
        let (tx, rx) = mpsc::channel();
        self.reader = Some(rx);
        let (ctx, root, reference, offset) = (
            ctx.clone(),
            root.to_owned(),
            self.reference.clone(),
            self.offset,
        );
        std::thread::spawn(move || {
            let result = data::open(&root)
                .and_then(|db| delivery_feedback::history(&db, &reference, offset, PAGE))
                .map(|raw| PageReport::from_value(raw, offset));
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.reader {
            match rx.try_recv() {
                Ok(page) => {
                    self.report = Some(page);
                    self.reader = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.report = Some(Err("The feedback reader stopped.".into()));
                    self.reader = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }
}

impl App {
    fn followups_affected_since(
        &self,
        page: &PageReport,
        reference: &str,
        seen: Option<i64>,
        current: Option<i64>,
    ) -> bool {
        let (Some(prev), Some(next)) = (seen, current) else {
            return true;
        };
        if prev <= 0 || next < prev || page.work != self.work {
            return true;
        }
        let (Some(first), Some(last)) = (
            self.events.first().and_then(|e| e["event"].as_i64()),
            self.events.last().and_then(|e| e["event"].as_i64()),
        ) else {
            return true;
        };
        if first > prev + 1 || last < next {
            return true;
        }
        let start = self
            .events
            .partition_point(|e| e["event"].as_i64().unwrap_or_default() <= prev);
        for e in &self.events[start..] {
            let Some(seq) = e["event"].as_i64() else {
                continue;
            };
            if seq > next {
                break;
            }
            if s(e, "work") != page.work {
                continue;
            }
            let kind = s(e, "kind");
            if kind == "user_message"
                && e["invocation"].is_null()
                && s(e, "target") == page.recipient
                && e["body"]["delivery"].as_str() == Some(reference)
            {
                return true;
            }
            if matches!(kind, "reply" | "message")
                && s(e, "actor") == page.recipient
                && s(e, "target") == "user"
                && e["invocation"].is_string()
                && e["body"]["reply_to"]
                    .as_str()
                    .is_some_and(|parent| page.messages.iter().any(|m| m.experience == parent))
            {
                return true;
            }
        }
        false
    }

    pub(super) fn delivery_followup_summary(&mut self, ui: &mut Ui, reference: &str) {
        let sequence = self.home_index.latest_event(&self.work);
        if self.delivery_followups.reference != reference {
            self.delivery_followups = Panel {
                reference: reference.into(),
                ..Panel::default()
            };
        }
        self.delivery_followups.poll();
        if self.delivery_followups.reader.is_none() {
            let needs_read = match (&self.delivery_followups.report, self.delivery_followups.sequence) {
                (None, _) => true,
                (Some(Err(_)), seen) => seen != sequence,
                (Some(Ok(page)), seen) if seen != sequence => {
                    if self.followups_affected_since(page, reference, seen, sequence) {
                        true
                    } else {
                        self.delivery_followups.sequence = sequence;
                        false
                    }
                }
                _ => false,
            };
            if needs_read {
                self.delivery_followups.read(ui.ctx(), &self.root, sequence);
            }
        }
        let panel = &self.delivery_followups;
        let Some(result) = &panel.report else {
            ui.horizontal(|ui| {
                design::inline_calm_spinner(ui, 14.0_f32, theme::palette(ui).accent);
                ui.weak("Loading follow-ups…");
            });
            return;
        };
        let report = match result {
            Ok(report) => report,
            Err(problem) => {
                ui.colored_label(ui.visuals().error_fg_color, problem);
                if ui.button("Retry feedback").clicked() {
                    self.delivery_followups.read(ui.ctx(), &self.root, sequence);
                }
                return;
            }
        };
        let total = report.total;
        if total == 0 {
            ui.weak("No feedback messages to the issuer on this edition.");
            return;
        }
        let mut receipt = None;
        let mut open = None;
        let mut file = None;
        let mut toggle_expand = None;
        let p = theme::palette(ui);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let mut cached_sigil: Option<(&str, design::PersonaSigilSpec)> = None;
        for message in &report.messages {
            let event = message.event;
            ui.push_id(("delivery-feedback", event), |ui| {
                let msg_resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin {
                        left: 13,
                        right: 10,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        let inner_w = ui.available_width().max(120.0_f32);
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                            let (crest, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(20.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .circle_filled(crest.center(), 10.0_f32, p.header);
                            theme::paint_icon(
                                ui.painter(),
                                crest.shrink(4.5_f32),
                                Icon::People,
                                p.ink(theme::ACCENT),
                            );
                            ui.label(
                                design::semibold(&message.sender, 14.0_f32).color(p.text),
                            );
                            ui.small(RichText::new(&message.utc).color(p.muted));
                        });
                        if !message.text.is_empty() {
                            ui.add_space(3.0_f32);
                            message_preview(
                                ui,
                                event,
                                &message.text,
                                message.preview.as_deref(),
                                &panel.expanded,
                                &mut toggle_expand,
                            );
                        }
                        if !message.attachments.is_empty() {
                            for (index, att) in message.attachments.iter().enumerate() {
                                ui.push_id((&message.experience, index), |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        theme::glyph(ui, Icon::Files, p.ink(att.tag_color));
                                        theme::badge(ui, att.tag, att.tag_color);
                                        let prev_wrap = ui.style().wrap_mode;
                                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                        let link = lazy_hover_text(ui.link(&att.name), || {
                                            format!(
                                                "{}\n{}\n{}",
                                                att.name, att.reference, message.experience
                                            )
                                        });
                                        ui.style_mut().wrap_mode = prev_wrap;
                                        if let (Some(size_label), Some(bytes)) =
                                            (&att.size_label, att.bytes)
                                        {
                                            lazy_hover_text(ui.small(size_label), || {
                                                counted(bytes, "byte", "bytes")
                                            });
                                        }
                                        if let Some(digest) = &att.repeated_digest {
                                            hover_str(ui.weak(digest), &att.reference);
                                        }
                                        if link.clicked() {
                                            file = Some((
                                                att.reference.clone(),
                                                (message.experience.clone(), att.name.clone()),
                                            ));
                                        }
                                    });
                                });
                            }
                        }
                        ui.add_space(3.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if ui.link("Open message").clicked() {
                                open = Some(event);
                            }
                            if ui.link("Check receipt").clicked() {
                                receipt = Some(event);
                            }
                        });
                        for reply in &message.replies {
                            let reply_event = reply.event;
                            let reply_sender = reply.sender.as_str();
                            let reply_ink = p.ink(reply.hue);
                            ui.push_id(("delivery-reply", reply_event), |ui| {
                                ui.add_space(5.0_f32);
                                let reply_resp = egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(0.85_f32, p.border))
                                    .corner_radius(6)
                                    .outer_margin(egui::Margin {
                                        left: 10,
                                        right: 0,
                                        top: 0,
                                        bottom: 0,
                                    })
                                    .inner_margin(egui::Margin {
                                        left: 12,
                                        right: 10,
                                        top: 7,
                                        bottom: 7,
                                    })
                                    .show(ui, |ui| {
                                        let rw = ui.available_width().max(100.0_f32);
                                        ui.set_width(rw);
                                        ui.set_max_width(rw);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing =
                                                egui::vec2(6.0_f32, 3.0_f32);
                                            let reply_label = self.label(reply_sender);
                                            if !reply_sender.is_empty() {
                                                let (sig_rect, _) = ui.allocate_exact_size(
                                                    egui::Vec2::splat(20.0_f32),
                                                    egui::Sense::hover(),
                                                );
                                                if ui.is_rect_visible(sig_rect) {
                                                    let spec = match &cached_sigil {
                                                        Some((id, spec)) if *id == reply_sender => {
                                                            spec
                                                        }
                                                        _ => {
                                                            let spec = self.persona_sigil_spec(
                                                                reply_sender,
                                                                work_filter,
                                                            );
                                                            &cached_sigil
                                                                .insert((reply_sender, spec))
                                                                .1
                                                        }
                                                    };
                                                    design::persona_sigil(
                                                        ui,
                                                        sig_rect,
                                                        reply_label,
                                                        reply.hue,
                                                        spec,
                                                    );
                                                }
                                            }
                                            hover_str(
                                                ui.label(
                                                    design::semibold(reply_label, 14.0_f32)
                                                        .color(reply_ink),
                                                ),
                                                reply_sender,
                                            );
                                            ui.small(RichText::new(&reply.utc).color(p.muted));
                                        });
                                        if !reply.text.is_empty() {
                                            ui.add_space(3.0_f32);
                                            message_preview(
                                                ui,
                                                reply_event,
                                                &reply.text,
                                                reply.preview.as_deref(),
                                                &panel.expanded,
                                                &mut toggle_expand,
                                            );
                                        }
                                        ui.add_space(2.0_f32);
                                        if ui.link("Open reply").clicked() {
                                            open = Some(reply_event);
                                        }
                                    })
                                    .response;
                                let rr = reply_resp.rect;
                                if rr.height() > 12.0_f32 {
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(rr.left() + 1.5_f32, rr.top() + 5.0_f32),
                                            egui::pos2(rr.left() + 4.0_f32, rr.bottom() - 5.0_f32),
                                        ),
                                        1.5_f32,
                                        reply_ink,
                                    );
                                }
                            });
                        }
                    })
                    .response;
                let mr = msg_resp.rect;
                if mr.height() > 14.0_f32 {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(mr.left() + 2.0_f32, mr.top() + 6.0_f32),
                            egui::pos2(mr.left() + 5.0_f32, mr.bottom() - 6.0_f32),
                        ),
                        1.5_f32,
                        p.ink(theme::ACCENT),
                    );
                }
                ui.add_space(6.0_f32);
            });
        }
        let prev_offset = panel.offset;
        let mut offset = prev_offset;
        if total > PAGE {
            let (prev, next) = design::editorial_pager(
                ui,
                &report.range_label,
                offset > 0,
                prev_offset + PAGE < total,
            );
            if prev {
                offset = offset.saturating_sub(PAGE);
            }
            if next {
                offset = prev_offset + PAGE;
            }
        }
        if let Some(ev) = toggle_expand {
            if !self.delivery_followups.expanded.remove(&ev) {
                self.delivery_followups.expanded.insert(ev);
            }
        }
        if offset != prev_offset {
            self.delivery_followups.offset = offset;
            self.delivery_followups.report = None;
            self.delivery_followups.read(ui.ctx(), &self.root, sequence);
        }
        if let Some(event) = receipt {
            self.open_message_receipt(ui.ctx(), event);
        }
        if let Some(event) = open {
            self.open_home_event(&self.work.clone(), event);
        }
        if let Some((r, source)) = file {
            self.open_named_resource(ui.ctx(), r, Some(source));
        }
    }
}
