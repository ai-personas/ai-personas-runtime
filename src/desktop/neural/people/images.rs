//! Contact sheet for one person's recorded visual inputs. Thumbnails are
//! display derivatives; opening a picture resolves the original byte object.
use super::*;
use ai_personas::neural::{
    store,
    visual_history::{self, Image, Page, Query, Source},
};
use std::path::Path;

const PER_PAGE: usize = 6;

struct PictureMeta {
    texture: egui::TextureHandle,
    orig_width: u32,
    orig_height: u32,
}

type Pictures = BTreeMap<String, Result<PictureMeta, String>>;
type Sheet = Result<(Page, Pictures), String>;

#[derive(Default)]
pub(in super::super) struct VisualHistory {
    owner: String,
    root: PathBuf,
    term: String,
    regex: bool,
    applied_term: String,
    applied_regex: bool,
    pending: Option<mpsc::Receiver<Sheet>>,
    result: Option<Sheet>,
}

fn thumbnail(
    db: &rusqlite::Connection,
    ctx: &egui::Context,
    item: &Image,
) -> Result<PictureMeta, String> {
    let digest = item
        .reference
        .strip_prefix("object:")
        .ok_or("Missing image object")?;
    let bytes = store::bytes(db, digest).map_err(|e| e.to_string())?;
    let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let (orig_width, orig_height) = (image.width(), image.height());
    let pixels = image.thumbnail(520, 340).to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    let preview = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
    let texture = ctx.load_texture(
        format!("visual-history-{digest}"),
        preview,
        egui::TextureOptions::LINEAR,
    );
    Ok(PictureMeta {
        texture,
        orig_width,
        orig_height,
    })
}

fn mime_format_pill(mime: &str) -> (&'static str, Color32) {
    let lower = mime.trim().to_ascii_lowercase();
    let sub = lower.split('/').nth(1).unwrap_or(lower.as_str());
    match sub {
        "png" => ("PNG", TEAL),
        "jpeg" | "jpg" => ("JPG", theme::ACCENT),
        "webp" => ("WEBP", theme::BLUE),
        "gif" => ("GIF", PURPLE),
        "svg+xml" | "svg" => ("SVG", theme::GREEN),
        "bmp" => ("BMP", theme::BLUE),
        "tiff" | "tif" => ("TIFF", PURPLE),
        _ => ("IMG", TEAL),
    }
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0_f64 * 1024.0_f64))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0_f64)
    } else {
        format!("{} B", number(bytes))
    }
}

fn source_summary(sources: &[Source]) -> Option<(String, String)> {
    let first = sources.first()?;
    let via = if first.via == "selection" {
        "Selected resource"
    } else {
        first.via.as_str()
    };
    let detail = if let Some(path) = &first.path {
        Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path)
            .to_owned()
    } else if let Some(n) = first.page {
        format!("Page {n}")
    } else if let Some(operation) = &first.operation {
        operation.clone()
    } else {
        String::new()
    };
    let mut line = if detail.is_empty() {
        via.to_owned()
    } else {
        format!("{via} · {}", widgets::short_text(&detail, 42))
    };
    if sources.len() > 1 {
        line.push_str(&format!(" (+{})", sources.len() - 1));
    }
    let tip = sources
        .iter()
        .map(|source| {
            [
                Some(source.via.as_str()),
                Some(source.reference.as_str()),
                source.path.as_deref(),
                source.rendered_from.as_deref(),
                source.operation.as_deref(),
                source.event.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some((line, tip))
}

fn paint_corner_chip(
    ui: &Ui,
    painter: &egui::Painter,
    well_rect: egui::Rect,
    label: &str,
    tone: Color32,
    p: theme::Palette,
) {
    let max_text_w = (well_rect.width() - 28.0_f32).max(36.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .monospace()
            .strong()
            .size(10.0_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::FontSelection::Default,
    );
    let pad = egui::vec2(6.0_f32, 2.5_f32);
    let chip_size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).ceil(),
        (galley.size().y + pad.y * 2.0_f32).ceil(),
    );
    let chip_rect = egui::Rect::from_min_size(
        egui::pos2(
            well_rect.right() - 6.0_f32 - chip_size.x,
            well_rect.top() + 6.0_f32,
        ),
        chip_size,
    );
    let bg = p.wash(tone);
    let ink = p.ink_on(tone, bg);
    let border = p.border_for(tone);
    painter.rect(
        chip_rect,
        4.5_f32,
        bg,
        Stroke::new(0.85_f32, border),
        egui::StrokeKind::Inside,
    );
    let gh = galley.size().y;
    painter.galley(
        egui::pos2(chip_rect.left() + pad.x, chip_rect.center().y - gh * 0.5_f32),
        galley,
        ink,
    );
}

fn preview_well(
    ui: &mut Ui,
    well_w: f32,
    meta: Option<&Result<PictureMeta, String>>,
    fmt_tag: &str,
    fmt_col: Color32,
) -> bool {
    let p = theme::palette(ui);
    let well_h = (well_w * 10.0_f32 / 16.0_f32).round().clamp(112.0_f32, 224.0_f32);
    match meta {
        Some(Ok(meta)) => {
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(well_w, well_h), egui::Sense::click());
            let hovered = resp.hovered() || resp.has_focus();
            let painter = ui.painter_at(rect);
            let border = if hovered {
                p.border_for(fmt_col)
            } else {
                p.hairline
            };
            painter.rect(
                rect,
                6.0_f32,
                p.plinth,
                Stroke::new(1.0_f32, border),
                egui::StrokeKind::Inside,
            );
            let inner = rect.shrink(4.0_f32);
            let tex_sz = meta.texture.size_vec2();
            if tex_sz.x > 0.0_f32 && tex_sz.y > 0.0_f32 && inner.width() > 2.0_f32 && inner.height() > 2.0_f32 {
                let scale = (inner.width() / tex_sz.x).min(inner.height() / tex_sz.y);
                let img_rect = egui::Rect::from_center_size(inner.center(), tex_sz * scale);
                let uv = egui::Rect::from_min_max(
                    egui::pos2(0.0_f32, 0.0_f32),
                    egui::pos2(1.0_f32, 1.0_f32),
                );
                painter.image(meta.texture.id(), img_rect, uv, Color32::WHITE);
            }
            let chip_label = if meta.orig_width > 0 && meta.orig_height > 0 {
                format!("{fmt_tag} · {}×{}", meta.orig_width, meta.orig_height)
            } else {
                fmt_tag.to_owned()
            };
            paint_corner_chip(ui, &painter, rect, &chip_label, fmt_col, p);
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "Original resolution: {}×{} px\nClick to open original image",
                    meta.orig_width, meta.orig_height
                ))
                .clicked()
        }
        other => {
            let reason = match other {
                Some(Err(reason)) => reason.as_str(),
                _ => "Thumbnail unavailable",
            };
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(well_w, well_h), egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect(
                rect,
                6.0_f32,
                p.field,
                Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.center().y - 10.0_f32),
                egui::vec2(18.0_f32, 18.0_f32),
            );
            theme::paint_icon(&painter, icon_rect, Icon::Alert, p.muted);
            painter.text(
                egui::pos2(rect.center().x, rect.center().y + 12.0_f32),
                egui::Align2::CENTER_CENTER,
                "No thumbnail",
                FontId::proportional(12.0_f32),
                p.muted,
            );
            paint_corner_chip(ui, &painter, rect, fmt_tag, fmt_col, p);
            resp.on_hover_text(reason);
            false
        }
    }
}

fn contact_sheet_card(
    ui: &mut Ui,
    inner_w: f32,
    item: &Image,
    pictures: &Pictures,
    activities: &home_index::Index,
) -> Option<String> {
    let p = theme::palette(ui);
    let (fmt_tag, fmt_col) = mime_format_pill(&item.mime);
    let meta = pictures.get(&item.reference);

    ui.spacing_mut().item_spacing.y = 5.0_f32;
    let mut open_image = preview_well(ui, inner_w, meta, fmt_tag, fmt_col);

    // Clean title
    let activity = activities
        .activity(&item.work)
        .map_or(item.work.as_str(), |a| a.title.as_str());
    ui.add(
        egui::Label::new(
            RichText::new(widgets::short_text(activity, 68))
                .size(13.5_f32)
                .strong()
                .color(p.text),
        )
        .truncate(),
    )
    .on_hover_text(activity);

    // Quiet optional source provenance line (no extra pills)
    if let Some((src_line, src_tip)) = source_summary(&item.sources_in_input) {
        ui.add(
            egui::Label::new(RichText::new(src_line).size(11.5_f32).color(p.muted)).truncate(),
        )
        .on_hover_text(src_tip);
    }

    // Quiet 1-line monospace metadata footer (#1/4 · 142 KB · Event #88)
    let mut footer_bits = vec![
        format!("#{}/{}", item.position, item.image_count),
        human_bytes(item.bytes),
    ];
    if let Some(n) = item.observation_through {
        footer_bits.push(format!("Event #{n}"));
    }
    let footer_text = footer_bits.join(" · ");
    let mut footer_tip = format!(
        "Image {} of {} · {} · {} bytes",
        item.position,
        item.image_count,
        item.mime,
        number(item.bytes)
    );
    if let Some(n) = item.observation_through {
        footer_tip.push_str(&format!("\nDecision input observed through event #{n}"));
    }
    ui.add(
        egui::Label::new(
            RichText::new(footer_text)
                .monospace()
                .size(11.0_f32)
                .color(p.muted),
        )
        .truncate(),
    )
    .on_hover_text(footer_tip);

    design::divider_h(ui);

    // Compact action row: Open, Decision ↗, Copy ref
    let mut open_decision = false;
    let copy_id = ui
        .id()
        .with(("visual-history-copy", &item.decision, item.position));
    let now = ui.input(|i| i.time);
    let just_copied = ui
        .ctx()
        .data(|d| d.get_temp::<f64>(copy_id))
        .is_some_and(|t| now >= t && (now - t) < 1.5_f64);
    if just_copied {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0_f32;
        if ui
            .small_button("Open")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&item.reference)
            .clicked()
        {
            open_image = true;
        }
        if ui
            .link(RichText::new("Decision ↗").size(12.0_f32))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&item.decision)
            .clicked()
        {
            open_decision = true;
        }
        let copy_label = if just_copied { "Copied" } else { "Copy ref" };
        if theme::ghost_btn(ui, copy_label)
            .on_hover_text(format!("Copy image reference\n{}", item.reference))
            .clicked()
        {
            ui.ctx().copy_text(item.reference.clone());
            ui.ctx().data_mut(|d| d.insert_temp(copy_id, now));
        }
    });

    if open_decision {
        Some(item.decision.clone())
    } else if open_image {
        Some(item.reference.clone())
    } else {
        None
    }
}

impl VisualHistory {
    pub(in super::super) fn open_decision(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        owner: &str,
        call: &str,
    ) {
        let decision = format!("experience:{call}@1");
        *self = Self {
            root: root.into(),
            owner: owner.into(),
            term: decision.clone(),
            ..Default::default()
        };
        self.load(ctx, 0, Some(decision));
    }

    fn load(&mut self, ctx: &egui::Context, offset: usize, through_decision: Option<String>) {
        self.applied_term = self.term.clone();
        self.applied_regex = self.regex;
        let q = Query {
            query: self.term.clone(),
            regex: self.regex,
            work: None,
            offset,
            through_decision,
            page_size: PER_PAGE,
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let (ctx, root, owner) = (ctx.clone(), self.root.clone(), self.owner.clone());
        std::thread::spawn(move || {
            let result = data::open(&root).and_then(|db| {
                let page = visual_history::search(&db, &owner, &q)?;
                let mut pictures = Pictures::new();
                for item in &page.items {
                    pictures
                        .entry(item.reference.clone())
                        .or_insert_with(|| thumbnail(&db, &ctx, item));
                }
                Ok((page, pictures))
            });
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        owner: &str,
        label: &str,
        activities: &home_index::Index,
    ) -> Option<String> {
        if self.owner != owner || self.root != root {
            *self = Self {
                owner: owner.into(),
                root: root.into(),
                ..Default::default()
            };
            self.load(ui.ctx(), 0, None);
        }
        if let Some(rx) = &self.pending {
            let answer = match rx.try_recv() {
                Ok(page) => Some(page),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The image reader stopped.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(answer) = answer {
                self.result = Some(answer);
                self.pending = None;
            }
        }

        let p = theme::palette(ui);
        design::section_header(ui, "Visual history", Some(label));
        ui.label(
            RichText::new(format!(
                "Images supplied to {label}’s accepted decisions, in their original input order. Open a decision to read the judgment separately."
            ))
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
                "Filename, page, tool or exact reference…",
                ("visual-history", self.owner.as_str()),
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
                let action_label = if dirty || !has_result {
                    "Search"
                } else {
                    "Refresh"
                };
                let mut btn = ui.add_enabled(
                    !is_loading,
                    egui::Button::new(action_label).wrap_mode(egui::TextWrapMode::Extend),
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
            self.load(ui.ctx(), 0, None);
        }
        ui.add_space(6.0_f32);

        if self.result.is_none() {
            if self.pending.is_some() {
                design::state_card(
                    ui,
                    design::StateKind::Loading,
                    "Checking visual history",
                    "Reading recorded image inputs from accepted decisions…",
                    |_| {},
                );
            }
            return None;
        }

        let mut offset: Option<usize> = None;
        let mut through: Option<String> = None;
        let mut retry = false;
        let mut clear_search = false;
        let mut open = None;

        if let Some(result) = self.result.as_ref() {
            match result {
                Err(error) => {
                    design::state_card(
                        ui,
                        design::StateKind::Error,
                        "Visual history unavailable",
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
                Ok((page, pictures)) => {
                    if page.items.is_empty() {
                        let detail = if self.applied_term.is_empty() {
                            "No images recorded in this person’s accepted decisions."
                        } else {
                            "No matching images in this person’s accepted decisions."
                        };
                        design::state_card(
                            ui,
                            design::StateKind::Empty,
                            "No visual inputs found",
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
                        through = page.through_decision.clone();
                        let range_text = format!(
                            "Appearances {}–{} · newest first",
                            page.offset + 1,
                            page.offset + page.items.len()
                        );
                        let (prev_clicked, next_clicked) = design::editorial_pager(
                            ui,
                            &range_text,
                            page.offset > 0,
                            page.next_offset.is_some(),
                        );
                        if prev_clicked {
                            offset = Some(page.offset.saturating_sub(PER_PAGE));
                        } else if next_clicked {
                            offset = page.next_offset;
                        }
                        ui.add_space(4.0_f32);
                        design::divider_h(ui);
                        ui.add_space(8.0_f32);

                        // Responsive 2-to-3 column editorial contact sheet grid
                        let avail = ui.available_width().floor().max(200.0_f32);
                        let cols = if avail >= 860.0_f32 {
                            3
                        } else if avail >= 540.0_f32 {
                            2
                        } else {
                            1
                        };
                        let gap = 10.0_f32;
                        let usable = (avail - gap * (cols - 1) as f32).max(160.0_f32);
                        let base_card_w = (usable / cols as f32).floor().max(160.0_f32);
                        let remainder = if base_card_w * cols as f32 <= usable {
                            (usable - base_card_w * cols as f32).floor() as usize
                        } else {
                            0
                        };
                        let pad = 10_i8;
                        let base_spacing_x = ui.spacing().item_spacing.x;

                        for row in page.items.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (col_idx, item) in row.iter().enumerate() {
                                    let card_w = base_card_w
                                        + if col_idx < remainder { 1.0_f32 } else { 0.0_f32 };
                                    let inner_w =
                                        (card_w - 2.0_f32 * f32::from(pad)).max(120.0_f32);
                                    ui.vertical(|ui| {
                                        ui.set_width(card_w);
                                        ui.set_max_width(card_w);
                                        ui.spacing_mut().item_spacing.x = base_spacing_x;
                                        ui.push_id((&item.decision, item.position), |ui| {
                                            let (_, fmt_col) = mime_format_pill(&item.mime);
                                            let resp = egui::Frame::new()
                                                .fill(p.panel)
                                                .stroke(Stroke::new(1.0_f32, p.border))
                                                .shadow(p.shadow())
                                                .corner_radius(8)
                                                .inner_margin(egui::Margin::same(pad))
                                                .show(ui, |ui| {
                                                    ui.set_width(inner_w);
                                                    ui.set_max_width(inner_w);
                                                    if let Some(link) = contact_sheet_card(
                                                        ui, inner_w, item, pictures, activities,
                                                    ) {
                                                        open = Some(link);
                                                    }
                                                })
                                                .response;
                                            design::specimen_card_chrome(
                                                ui.painter(),
                                                resp.rect,
                                                8.0_f32,
                                                Some(fmt_col),
                                                p,
                                                p.dark,
                                            );
                                        });
                                    });
                                }
                            });
                            ui.add_space(10.0_f32);
                        }
                    }
                }
            }
        }

        if clear_search {
            self.term.clear();
            self.load(ui.ctx(), 0, None);
        } else if retry {
            self.load(ui.ctx(), 0, None);
        } else if let Some(n) = offset {
            self.load(ui.ctx(), n, through);
        }
        open
    }
}
