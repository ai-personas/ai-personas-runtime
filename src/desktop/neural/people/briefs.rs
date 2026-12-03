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
    applied_term: String,
    applied_regex: bool,
    pending: Option<mpsc::Receiver<Result<Page, String>>>,
    result: Option<Result<Page, String>>,
}

impl ReceivedBriefs {
    fn read(&mut self, ctx: &egui::Context, offset: usize) {
        self.applied_term = self.term.clone();
        self.applied_regex = self.regex;
        let query = Query {
            query: self.term.clone(),
            regex: self.regex,
            offset,
            page_size: PER_PAGE,
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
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

        let p = theme::palette(ui);
        design::section_header(ui, "Received briefs", Some(name));
        ui.label(
            RichText::new(
                "Search the requests and amendments that reached this person’s decisions. Receiving a brief doesn’t mean agreeing to do the work.",
            )
            .size(12.0_f32)
            .color(p.muted),
        );
        ui.add_space(6.0_f32);

        let mut submit = false;
        let is_loading = self.pending.is_some();
        let has_result = self.result.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 5.0_f32);
            let input_w = (ui.available_width() - 185.0_f32).clamp(160.0_f32, 540.0_f32);
            let (changed, enter_pressed) = search_field_sized(
                ui,
                &mut self.term,
                "Words from a request or amendment…",
                ("received-briefs", self.owner.as_str()),
                input_w,
            );
            let _ = regex_pill_toggle(ui, &mut self.regex);
            submit |= enter_pressed;
            if changed && self.term.is_empty() && !self.applied_term.is_empty() {
                submit = true;
            }
            let dirty = self.term != self.applied_term || self.regex != self.applied_regex;
            if dirty && !is_loading {
                if theme::tinted_btn(ui, "Search", theme::ACCENT).clicked() {
                    submit = true;
                }
            } else {
                let caption = if dirty || !has_result {
                    "Search"
                } else {
                    "Refresh"
                };
                let mut btn = ui.add_enabled(
                    !is_loading,
                    egui::Button::new(caption).wrap_mode(egui::TextWrapMode::Extend),
                );
                if !is_loading {
                    btn = btn.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                submit |= btn.clicked();
            }
            if is_loading && has_result {
                ui.spinner();
                ui.label(RichText::new("Updating…").size(11.5_f32).color(p.muted));
            }
        });
        if submit {
            self.read(ui.ctx(), 0);
        }
        ui.add_space(6.0_f32);

        if self.result.is_none() {
            if self.pending.is_some() {
                design::state_card(
                    ui,
                    design::StateKind::Loading,
                    "Checking received briefs",
                    "Scanning request editions supplied to accepted decisions…",
                    |_| {},
                );
            }
            return None;
        }

        let mut next: Option<usize> = None;
        let mut retry = false;
        let mut clear_search = false;
        let mut open = None;

        if let Some(res) = self.result.as_ref() {
            match res {
                Err(error) => {
                    design::state_card(
                        ui,
                        design::StateKind::Error,
                        "Received briefs unavailable",
                        error,
                        |ui| {
                            if ui
                                .small_button("Retry")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                retry = true;
                            }
                        },
                    );
                }
                Ok(page) => {
                    if page.total == 0 {
                        let detail = if self.applied_term.is_empty() {
                            "No brief edition found in this person’s accepted decisions."
                        } else {
                            "No received brief matches these words."
                        };
                        design::state_card(
                            ui,
                            design::StateKind::Empty,
                            "No matching briefs",
                            detail,
                            |ui| {
                                if !self.term.is_empty()
                                    && ui
                                        .small_button("Clear search")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    clear_search = true;
                                }
                            },
                        );
                    } else {
                        let range_text = format!(
                            "{}–{} of {} · newest first",
                            page.offset + 1,
                            page.offset + page.items.len(),
                            page.total
                        );
                        let (prev_clicked, next_clicked) = design::editorial_pager(
                            ui,
                            &range_text,
                            page.offset > 0,
                            page.next_offset.is_some(),
                        );
                        if prev_clicked {
                            next = Some(page.offset.saturating_sub(PER_PAGE));
                        } else if next_clicked {
                            next = page.next_offset;
                        }
                        ui.add_space(4.0_f32);
                        design::divider_h(ui);
                        ui.add_space(8.0_f32);

                        for hit in &page.items {
                            ui.push_id((&self.owner, &hit.reference), |ui| {
                                let is_social = hit.kind == "social";
                                let kind_tint = if is_social { PURPLE } else { TEAL };
                                let kind_label = if is_social { "Conversation" } else { "Task" };
                                let resp = egui::Frame::new()
                                    .fill(p.panel)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .shadow(p.shadow())
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(14, 11))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 5.0_f32;

                                        // 1. Lead with request title / excerpt FIRST
                                        let original_need =
                                            s(&hit.record, "original_need").trim();
                                        let deep_excerpt = hit.amendment_number.is_some()
                                            || hit.preview_bytes[0] > 0;
                                        if deep_excerpt {
                                            if !original_need.is_empty() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(widgets::short_text(
                                                            original_need,
                                                            116,
                                                        ))
                                                        .size(14.5_f32)
                                                        .strong()
                                                        .color(p.text),
                                                    )
                                                    .wrap(),
                                                )
                                                .on_hover_text(original_need);
                                            }
                                            if let Some(n) = hit.amendment_number {
                                                ui.label(design::caption(
                                                    &format!("Match in amendment #{n}"),
                                                    p.ink(theme::ACCENT),
                                                ));
                                            }
                                            preview(ui, hit, false);
                                        } else {
                                            preview(ui, hit, true);
                                        }

                                        // 2. Quiet metadata footer (max 3 WCAG AA pills using p.ink_on) + action
                                        ui.add_space(2.0_f32);
                                        design::divider_h(ui);
                                        ui.add_space(2.0_f32);

                                        let draw_meta = |ui: &mut Ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(6.0_f32, 4.0_f32);
                                                // Pill 1: Kind
                                                design::pill_tag(
                                                    ui, kind_label, kind_tint, false, false,
                                                )
                                                .on_hover_text(
                                                    "Activity type for this received brief edition",
                                                );

                                                // Pill 2: Amendments (if any) or Requester
                                                let requester = hit.requester.trim();
                                                let mut quiet_notes: Vec<String> = Vec::new();
                                                if hit.amendment_count > 0 {
                                                    design::pill_tag(
                                                        ui,
                                                        &format!(
                                                            "+{}",
                                                            counted(
                                                                hit.amendment_count as u64,
                                                                "amendment",
                                                                "amendments",
                                                            )
                                                        ),
                                                        theme::ACCENT,
                                                        true,
                                                        false,
                                                    )
                                                    .on_hover_text(
                                                        "Amendments included in this received edition",
                                                    );
                                                    if !requester.is_empty() {
                                                        quiet_notes.push(format!("From {requester}"));
                                                    }
                                                } else if !requester.is_empty() {
                                                    design::pill_tag(
                                                        ui,
                                                        &format!("From {requester}"),
                                                        theme::BLUE,
                                                        false,
                                                        false,
                                                    )
                                                    .on_hover_text(format!(
                                                        "Source requester · {requester}"
                                                    ));
                                                }

                                                // Pill 3: Revision
                                                design::pill_tag(
                                                    ui,
                                                    &format!("Rev {}", hit.revision),
                                                    p.muted,
                                                    true,
                                                    false,
                                                )
                                                .on_hover_text(&hit.reference);

                                                // Remaining secondary metadata as quiet muted text
                                                if !hit.work.trim().is_empty() {
                                                    quiet_notes.push(widgets::short_text(
                                                        hit.work.trim(),
                                                        26,
                                                    ));
                                                }
                                                if !hit.binding.trim().is_empty() {
                                                    quiet_notes.push(title(hit.binding));
                                                }
                                                if !quiet_notes.is_empty() {
                                                    ui.label(
                                                        RichText::new(quiet_notes.join(" · "))
                                                            .size(11.5_f32)
                                                            .color(p.muted),
                                                    )
                                                    .on_hover_text(format!(
                                                        "Activity scope: {}\nReceiving a brief does not imply commitment",
                                                        hit.work.trim()
                                                    ));
                                                }
                                            });
                                        };

                                        if ui.available_width() >= 440.0_f32 {
                                            egui::Sides::new()
                                                .height(22.0_f32)
                                                .shrink_left()
                                                .spacing(8.0_f32)
                                                .show(
                                                    ui,
                                                    |ui| {
                                                        ui.spacing_mut().interact_size.y = 22.0_f32;
                                                        draw_meta(ui);
                                                    },
                                                    |ui| {
                                                        if ui
                                                            .link(
                                                                RichText::new(
                                                                    "Receiving decision ↗",
                                                                )
                                                                .size(12.0_f32),
                                                            )
                                                            .on_hover_cursor(
                                                                egui::CursorIcon::PointingHand,
                                                            )
                                                            .on_hover_text(&hit.receiving_decision)
                                                            .clicked()
                                                        {
                                                            open = Some(
                                                                hit.receiving_decision.clone(),
                                                            );
                                                        }
                                                    },
                                                );
                                        } else {
                                            draw_meta(ui);
                                            if ui
                                                .link(
                                                    RichText::new("Receiving decision ↗")
                                                        .size(12.0_f32),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(&hit.receiving_decision)
                                                .clicked()
                                            {
                                                open = Some(hit.receiving_decision.clone());
                                            }
                                        }

                                        ui.collapsing("Read this edition", |ui| {
                                            full_brief(ui, hit)
                                        });
                                    })
                                    .response;
                                design::specimen_card_chrome(
                                    ui.painter(),
                                    resp.rect,
                                    8.0_f32,
                                    Some(kind_tint),
                                    p,
                                    p.dark,
                                );
                                ui.add_space(7.0_f32);
                            });
                        }
                    }
                }
            }
        }

        if clear_search {
            self.term.clear();
            self.read(ui.ctx(), 0);
        } else if retry {
            self.read(ui.ctx(), 0);
        } else if let Some(offset) = next {
            self.read(ui.ctx(), offset);
        }
        open
    }
}

fn preview(ui: &mut Ui, hit: &Hit, lead: bool) {
    let p = theme::palette(ui);
    let [left, right] = hit.preview_bytes;
    let start = hit
        .match_bytes[0]
        .saturating_sub(left)
        .min(hit.preview.len());
    let end = hit
        .match_bytes[1]
        .min(right)
        .saturating_sub(left)
        .min(hit.preview.len());
    let font = if lead {
        FontId::proportional(14.5_f32)
    } else {
        egui::TextStyle::Body.resolve(ui.style())
    };
    let normal = egui::TextFormat::simple(font, p.text);
    let mut mark = normal.clone();
    let wash = p.wash(theme::ACCENT);
    mark.background = wash;
    mark.color = p.ink_on(p.text, wash);
    mark.expand_bg = 1.5_f32;
    mark.underline = egui::Stroke::new(1.5_f32, p.ink(theme::ACCENT));

    let mut text = egui::text::LayoutJob::default();
    if left > 0 {
        text.append("…", 0.0_f32, normal.clone());
    }
    if start < end
        && hit.preview.is_char_boundary(start)
        && hit.preview.is_char_boundary(end)
    {
        text.append(&hit.preview[..start], 0.0_f32, normal.clone());
        text.append(&hit.preview[start..end], 0.0_f32, mark);
        text.append(&hit.preview[end..], 0.0_f32, normal.clone());
    } else {
        text.append(&hit.preview, 0.0_f32, normal.clone());
    }
    if right < hit.field_bytes {
        text.append("…", 0.0_f32, normal);
    }
    ui.add(egui::Label::new(text).wrap());
}

fn full_brief(ui: &mut Ui, hit: &Hit) {
    let p = theme::palette(ui);
    let accent_ink = p.ink_on(theme::ACCENT, p.field);
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0_f32;
            ui.label(design::caption("Original request", p.muted));
            let need = s(&hit.record, "original_need");
            ui.add(
                egui::Label::new(
                    RichText::new(if need.is_empty() {
                        "No opening topic."
                    } else {
                        need
                    })
                    .size(13.5_f32)
                    .color(if need.is_empty() { p.muted } else { p.text }),
                )
                .wrap()
                .selectable(true),
            );
            for (index, item) in hit.record["amendments"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                ui.add_space(4.0_f32);
                design::divider_h(ui);
                ui.add_space(2.0_f32);
                ui.label(design::caption(
                    &format!("Amendment {} · {}", index + 1, s(item, "author")),
                    accent_ink,
                ));
                ui.add(
                    egui::Label::new(
                        RichText::new(s(item, "text"))
                            .size(13.5_f32)
                            .color(p.text),
                    )
                    .wrap()
                    .selectable(true),
                );
            }
            ui.add_space(4.0_f32);
            design::divider_h(ui);
            ui.add_space(3.0_f32);
            let copy_id = ui.id().with(("brief-edition-copy", &hit.reference));
            let now = ui.input(|i| i.time);
            let just_copied = ui
                .ctx()
                .data(|d| d.get_temp::<f64>(copy_id))
                .is_some_and(|t| now >= t && (now - t) < 1.5_f64);
            if just_copied {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
            let copy_label = if just_copied {
                "Copied reference"
            } else {
                "Copy edition reference"
            };
            if theme::ghost_btn(ui, copy_label)
                .on_hover_text(&hit.reference)
                .clicked()
            {
                ui.ctx().copy_text(hit.reference.clone());
                ui.ctx().data_mut(|d| d.insert_temp(copy_id, now));
            }
        });
}
