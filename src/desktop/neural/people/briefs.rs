//! Browse a person's received request editions without changing their work.
use super::*;
use ai_personas::neural::briefs::{self, Hit, Page, Query};
use std::path::Path;

const PER_PAGE: usize = 3;

#[derive(Default)]
pub(in super::super) struct ReceivedBriefs {
    owner: String,
    root: PathBuf,
    term: String,
    regex: bool,
    pending: Option<mpsc::Receiver<Result<Page, String>>>,
    result: Option<Result<Page, String>>,
}
impl ReceivedBriefs {
    fn read(&mut self, ctx: &egui::Context, offset: usize) {
        let query = Query {
            query: self.term.clone(),
            regex: self.regex,
            offset,
            page_size: PER_PAGE,
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.result = None;
        let (ctx, root, owner) = (ctx.clone(), self.root.clone(), self.owner.clone());
        std::thread::spawn(move || {
            let page = data::open(&root)
                .and_then(|db| briefs::search(&db, &owner, &query))
                .map_err(|e| e.to_string());
            let _ = tx.send(page);
            ctx.request_repaint();
        });
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        owner: &str,
        name: &str,
    ) -> Option<String> {
        if self.owner != owner || self.root != root {
            *self = Self {
                owner: owner.into(),
                root: root.into(),
                ..Self::default()
            };
            self.read(ui.ctx(), 0);
        }
        if let Some(rx) = &self.pending {
            let reply = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The brief reader stopped.".into()))
                }
            };
            if let Some(r) = reply {
                self.result = Some(r);
                self.pending = None;
            }
        }
        section(ui, "Received briefs", name);
        ui.small("Search the requests and amendments that reached this person’s decisions. Receiving a brief doesn’t mean agreeing to do the work.");
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            let input_w = (ui.available_width() - 210.0_f32).clamp(160.0_f32, 620.0_f32);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.term)
                    .desired_width(input_w)
                    .hint_text("Words from a request or amendment…"),
            );
            submit |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let changed = ui.checkbox(&mut self.regex, "Regex").changed();
            if changed || edit.changed() {
                self.result = None;
                self.pending = None;
            }
            let caption = if self.result.is_some() {
                "Refresh"
            } else {
                "Search"
            };
            submit |= ui
                .add_enabled(self.pending.is_none(), egui::Button::new(caption))
                .clicked();
        });
        if submit {
            self.read(ui.ctx(), 0);
        }
        if self.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Checking received editions…");
            });
        }
        let page = match self.result.as_ref()? {
            Ok(page) => page,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return None;
            }
        };
        if page.total == 0 {
            ui.weak(if self.term.is_empty() {
                "No brief edition found in this person’s accepted decisions."
            } else {
                "No received brief matches these words."
            });
            return None;
        }
        let mut next = None;
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{}–{} of {} · newest editions first",
                page.offset + 1,
                page.offset + page.items.len(),
                page.total
            ));
            if page.offset > 0 && ui.small_button("← Previous").clicked() {
                next = Some(page.offset.saturating_sub(PER_PAGE));
            }
            if let Some(offset) = page.next_offset {
                if ui.small_button("Next →").clicked() {
                    next = Some(offset);
                }
            }
        });
        let mut open = None;
        let p = theme::palette(ui);
        for hit in &page.items {
            ui.push_id((&self.owner, &hit.reference), |ui| {
                let is_social = hit.kind == "social";
                let kind_tint = if is_social { PURPLE } else { TEAL };
                let kind_label = if is_social { "Conversation" } else { "Task" };
                let resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 15,
                        right: 11,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            brief_pill(
                                ui,
                                kind_label,
                                kind_tint,
                                false,
                                "Activity type for this received brief edition",
                            );
                            if !hit.requester.trim().is_empty() {
                                brief_pill(
                                    ui,
                                    &format!("From {}", hit.requester.trim()),
                                    theme::BLUE,
                                    false,
                                    &format!("Source requester · {}", hit.requester.trim()),
                                );
                            }
                            brief_pill(
                                ui,
                                &format!("Rev {}", hit.revision),
                                p.muted,
                                true,
                                &hit.reference,
                            );
                            if hit.amendment_count > 0 {
                                brief_pill(
                                    ui,
                                    &format!(
                                        "+{}",
                                        counted(
                                            hit.amendment_count as u64,
                                            "amendment",
                                            "amendments"
                                        )
                                    ),
                                    theme::ACCENT,
                                    true,
                                    "Amendments included in this received edition",
                                );
                            }
                            if !hit.work.trim().is_empty() {
                                brief_pill(
                                    ui,
                                    &widgets::short_text(hit.work.trim(), 22),
                                    p.muted,
                                    true,
                                    &format!("Activity scope: {}", hit.work.trim()),
                                );
                            }
                            if !hit.binding.trim().is_empty() {
                                brief_pill(
                                    ui,
                                    &title(hit.binding),
                                    p.muted,
                                    false,
                                    "Receiving a brief does not imply commitment",
                                );
                            }
                        });
                        if !self.term.is_empty()
                            && (hit.preview_bytes[0] > 0 || hit.amendment_number.is_some())
                        {
                            ui.strong(widgets::short_text(s(&hit.record, "original_need"), 96));
                        }
                        if let Some(n) = hit.amendment_number {
                            brief_pill(
                                ui,
                                &format!("Match in amendment #{n}"),
                                theme::ACCENT,
                                true,
                                "Search match appears inside this amendment",
                            );
                        }
                        preview(ui, hit);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                            if ui
                                .link("Receiving decision ↗")
                                .on_hover_text(&hit.receiving_decision)
                                .clicked()
                            {
                                open = Some(hit.receiving_decision.clone());
                            }
                        });
                        ui.collapsing("Read this edition", |ui| full_brief(ui, hit));
                    })
                    .response;
                let r = resp.rect;
                if r.height() > 16.0_f32 {
                    let stripe = egui::Rect::from_min_max(
                        egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                        egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                    );
                    ui.painter().rect_filled(stripe, 2.0_f32, p.ink(kind_tint));
                }
                ui.add_space(5.0_f32);
            });
        }
        if let Some(offset) = next {
            self.read(ui.ctx(), offset);
        }
        open
    }
}
fn preview(ui: &mut Ui, hit: &Hit) {
    let [left, right] = hit.preview_bytes;
    let start = hit.match_bytes[0] - left;
    let end = hit.match_bytes[1].min(right) - left;
    let normal = egui::TextFormat::simple(
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let mut mark = normal.clone();
    mark.underline = egui::Stroke::new(1.0_f32, theme::ACCENT);
    let mut text = egui::text::LayoutJob::default();
    if left > 0 {
        text.append("…", 0.0_f32, normal.clone());
    }
    text.append(&hit.preview[..start], 0.0_f32, normal.clone());
    text.append(&hit.preview[start..end], 0.0_f32, mark);
    text.append(&hit.preview[end..], 0.0_f32, normal.clone());
    if right < hit.field_bytes {
        text.append("…", 0.0_f32, normal);
    }
    ui.add(egui::Label::new(text).wrap());
}

fn full_brief(ui: &mut Ui, hit: &Hit) {
    ui.strong("Original request");
    let need = s(&hit.record, "original_need");
    ui.add(
        egui::Label::new(if need.is_empty() {
            "No opening topic."
        } else {
            need
        })
        .wrap()
        .selectable(true),
    );
    for (index, item) in hit.record["amendments"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        ui.strong(format!("Amendment {} · {}", index + 1, s(item, "author")));
        ui.add(egui::Label::new(s(item, "text")).wrap().selectable(true));
    }
    if ui
        .small_button("Copy edition reference")
        .on_hover_text(&hit.reference)
        .clicked()
    {
        ui.ctx().copy_text(hit.reference.clone());
    }
}

fn brief_pill(ui: &mut Ui, text: &str, color: Color32, mono: bool, hover: &str) {
    let ink = theme::palette(ui).ink(color);
    let rt = if mono {
        RichText::new(text).monospace().strong().size(10.5_f32)
    } else {
        RichText::new(text).size(11.5_f32)
    };
    let max_text_w = (ui.max_rect().width() - 16.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.5_f32, 2.0_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(40.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5.0_f32,
        ink.gamma_multiply(0.11_f32),
        Stroke::new(0.8_f32, ink.gamma_multiply(0.34_f32)),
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
