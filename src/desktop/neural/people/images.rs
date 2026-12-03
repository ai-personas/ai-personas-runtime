//! Contact sheet for one person's recorded visual inputs. Thumbnails are
//! display derivatives; opening a picture resolves the original byte object.
use super::*;
use ai_personas::neural::{store, visual_history::{self, Image, Page, Query, Source}};
use std::path::Path;

const PER_PAGE: usize = 3;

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
    let pixels = image.thumbnail(300, 180).to_rgba8();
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

fn image_meta_pill(ui: &mut Ui, text: &str, color: Color32, mono: bool, hover: &str) {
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

fn picture(ui: &mut Ui, meta: &Result<PictureMeta, String>) -> bool {
    let p = theme::palette(ui);
    match meta {
        Ok(meta) => {
            let v = meta.texture.size_vec2();
            let max_w = ui.available_width().clamp(1.0_f32, 154.0_f32);
            let size = v * (max_w / v.x.max(1.0_f32)).min(94.0_f32 / v.y.max(1.0_f32));
            let frame_resp = egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::same(3))
                .show(ui, |ui| {
                    ui.add(
                        egui::Image::new(&meta.texture)
                            .fit_to_exact_size(size)
                            .corner_radius(4.0_f32)
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "Original resolution: {}×{} px\nClick to open original image",
                        meta.orig_width, meta.orig_height
                    ))
                    .clicked()
                });
            frame_resp.inner
        }
        Err(reason) => {
            ui.weak("No thumbnail").on_hover_text(reason);
            false
        }
    }
}

fn source_label(ui: &mut Ui, source: &Source) {
    let p = theme::palette(ui);
    let via = if source.via == "selection" {
        "Selected resource"
    } else {
        &source.via
    };
    let mut detail = String::new();
    if let Some(path) = &source.path {
        let name = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path);
        detail.push_str(name);
    } else if let Some(n) = source.page {
        detail.push_str(&format!("Page {n}"));
    } else if let Some(operation) = &source.operation {
        detail.push_str(operation);
    }
    let tip = [
        Some(&source.reference),
        source.path.as_ref(),
        source.rendered_from.as_ref(),
        source.operation.as_ref(),
        source.event.as_ref(),
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect::<Vec<_>>()
    .join("\n");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0_f32;
        image_meta_pill(ui, via, theme::BLUE, false, &tip);
        if !detail.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(widgets::short_text(&detail, 64))
                        .monospace()
                        .size(11.0_f32)
                        .color(p.muted),
                )
                .truncate(),
            )
            .on_hover_text(&tip);
        }
    });
}

fn appearance(
    ui: &mut Ui,
    item: &Image,
    pictures: &Pictures,
    activities: &home_index::Index,
) -> Option<String> {
    let p = theme::palette(ui);
    let meta = &pictures[&item.reference];
    let (fmt_tag, fmt_col) = mime_format_pill(&item.mime);
    let dims = meta
        .as_ref()
        .ok()
        .filter(|m| m.orig_width > 0 && m.orig_height > 0)
        .map(|m| (m.orig_width, m.orig_height));
    let heading = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 4.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0_f32;
            image_meta_pill(
                ui,
                &format!("Image {} of {}", item.position, item.image_count),
                TEAL,
                false,
                "Order in which this image appeared in the decision input",
            );
            image_meta_pill(ui, fmt_tag, fmt_col, true, &format!("MIME type: {}", item.mime));
            if let Some((w, h)) = dims {
                image_meta_pill(
                    ui,
                    &format!("{w}×{h} px"),
                    theme::BLUE,
                    true,
                    "Decoded original image dimensions",
                );
            }
            image_meta_pill(
                ui,
                &human_bytes(item.bytes),
                p.muted,
                true,
                &format!("{} bytes", number(item.bytes)),
            );
            if let Some(n) = item.observation_through {
                image_meta_pill(
                    ui,
                    &format!("Through #{n}"),
                    p.muted,
                    true,
                    &format!("Decision input observed through event #{n}"),
                );
            }
        });
        let activity = activities
            .activity(&item.work)
            .map_or(item.work.as_str(), |a| &a.title);
        ui.strong(widgets::short_text(activity, 76))
            .on_hover_text(activity);
    };
    let mut image = if ui.available_width() >= 370.0_f32 {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0_f32;
            let clicked = picture(ui, meta);
            ui.vertical(heading);
            clicked
        })
        .inner
    } else {
        let clicked = picture(ui, meta);
        heading(ui);
        clicked
    };
    if !item.sources_in_input.is_empty() {
        ui.add_space(3.0_f32);
        for source in &item.sources_in_input {
            source_label(ui, source);
        }
    }
    ui.add_space(3.0_f32);
    let mut decision = false;
    ui.horizontal_wrapped(|ui| {
        image |= ui.link("Open image ↗").on_hover_text(&item.reference).clicked();
        decision = ui
            .link("Receiving decision ↗")
            .on_hover_text(&item.decision)
            .clicked();
        if ui.small_button("Copy image reference").clicked() {
            ui.ctx().copy_text(item.reference.clone());
        }
    });
    if decision {
        Some(item.decision.clone())
    } else if image {
        Some(item.reference.clone())
    } else {
        None
    }
}

impl VisualHistory {
    pub(in super::super) fn open_decision(&mut self, ctx: &egui::Context, root: &Path, owner: &str, call: &str) {
        let decision = format!("experience:{call}@1");
        *self = Self { root: root.into(), owner: owner.into(), term: decision.clone(), ..Default::default() };
        self.load(ctx, 0, Some(decision));
    }

    fn load(&mut self, ctx: &egui::Context, offset: usize, through_decision: Option<String>) {
        let q = Query { query: self.term.clone(), regex: self.regex, work: None, offset, through_decision, page_size: PER_PAGE };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.result = None;
        let (ctx, root, owner) = (ctx.clone(), self.root.clone(), self.owner.clone());
        std::thread::spawn(move || {
            let result = data::open(&root).and_then(|db| {
                let page = visual_history::search(&db, &owner, &q)?;
                let mut pictures = Pictures::new();
                for item in &page.items {
                    pictures.entry(item.reference.clone()).or_insert_with(|| thumbnail(&db, &ctx, item));
                }
                Ok((page, pictures))
            });
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    pub(super) fn show(&mut self, ui: &mut Ui, root: &Path, owner: &str, label: &str, activities: &home_index::Index) -> Option<String> {
        if self.owner != owner || self.root != root {
            *self = Self { owner: owner.into(), root: root.into(), ..Default::default() };
            self.load(ui.ctx(), 0, None);
        }
        if let Some(rx) = &self.pending {
            let answer = match rx.try_recv() {
                Ok(page) => Some(page),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("The image reader stopped.".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(answer) = answer { self.result = Some(answer); self.pending = None; }
        }
        section(ui, "Visual history", label);
        ui.small(format!("Images supplied to {label}’s accepted decisions, in their original input order. Open a decision to read the judgment separately."));
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            let input_w = (ui.available_width() - 210.0_f32).clamp(160.0_f32, 620.0_f32);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.term)
                    .desired_width(input_w)
                    .hint_text("Filename, page, tool or exact reference…"),
            );
            submit |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.checkbox(&mut self.regex, "Regex").changed() || field.changed() {
                self.result = None;
                self.pending = None;
            }
            let action = if self.result.is_some() { "Refresh" } else { "Search" };
            submit |= ui.add_enabled(self.pending.is_none(), egui::Button::new(action)).clicked();
        });
        if submit { self.load(ui.ctx(), 0, None); }
        if self.pending.is_some() {
            ui.horizontal(|ui| { ui.spinner(); ui.weak("Checking image inputs…"); });
        }
        let (page, pictures) = match self.result.as_ref()? {
            Ok(result) => result,
            Err(error) => {
                ui.strong("Visual history unavailable");
                ui.colored_label(ui.visuals().error_fg_color, error);
                ui.weak("Edit the search or use Refresh to check again.");
                return None;
            }
        };
        if page.items.is_empty() {
            ui.weak("No matching images in this person’s accepted decisions.");
            return None;
        }
        let mut offset = None;
        ui.horizontal_wrapped(|ui| {
            ui.small(format!("Appearances {}–{} · newest decision first", page.offset + 1, page.offset + page.items.len()));
            if ui.add_enabled(page.offset > 0, egui::Button::new("← Previous")).clicked() {
                offset = Some(page.offset.saturating_sub(PER_PAGE));
            }
            if ui.add_enabled(page.next_offset.is_some(), egui::Button::new("Next →")).clicked() { offset = page.next_offset; }
        });
        let mut open = None;
        let p = theme::palette(ui);
        for item in &page.items {
            ui.push_id((&item.decision, item.position), |ui| {
                let (_, fmt_col) = mime_format_pill(&item.mime);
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
                        if let Some(link) = appearance(ui, item, pictures, activities) {
                            open = Some(link);
                        }
                    })
                    .response;
                let r = resp.rect;
                if r.height() > 16.0_f32 {
                    let stripe = egui::Rect::from_min_max(
                        egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                        egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                    );
                    ui.painter().rect_filled(stripe, 2.0_f32, p.ink(fmt_col));
                }
            });
            ui.add_space(4.0_f32);
        }
        if let Some(n) = offset { self.load(ui.ctx(), n, page.through_decision.clone()); }
        open
    }
}
