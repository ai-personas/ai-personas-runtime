//! Controls for reading a rendered page. The source and renderer never see the view transform.
use super::theme;
use eframe::egui::{self, Color32, Painter, Rect, RichText, TextureId, Ui, Vec2};

// Keep fine printed lines visible when a large raster shrinks to fit the desk.
pub(super) const SAMPLING: egui::TextureOptions = egui::TextureOptions {
    mipmap_mode: Some(egui::TextureFilter::Linear),
    ..egui::TextureOptions::LINEAR
};

/// One-based PDF page index (not the page label printed on the sheet).
pub(super) fn navigation(ui: &mut Ui, page: &mut usize, count: Option<usize>, jump: &mut String) {
    let p = theme::palette(ui);
    let Some(count) = count else {
        ui.label(
            RichText::new(format!("Page {}", format_count(*page)))
                .monospace()
                .size(theme::SMALL_TEXT)
                .color(p.muted),
        );
        return;
    };
    if count == 0 {
        ui.label(
            RichText::new("No pages")
                .size(theme::SMALL_TEXT)
                .color(p.muted),
        );
        return;
    }
    if count == 1 && *page == 1 {
        egui::Frame::new()
            .fill(p.plinth)
            .stroke(egui::Stroke::new(0.75_f32, p.hairline))
            .corner_radius(5)
            .inner_margin(egui::Margin::symmetric(7, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Page 1 / 1")
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .on_hover_text("Single-page document");
            });
        return;
    }
    if ui
        .add_enabled(
            *page > 1,
            egui::Button::new(RichText::new("Previous").size(theme::SMALL_TEXT)).small(),
        )
        .on_hover_text("Previous page")
        .clicked()
    {
        *page -= 1;
    }
    let choose = ui
        .add(
            egui::Button::new(
                RichText::new(format!(
                    "Page {} of {}…",
                    format_count(*page),
                    format_count(count)
                ))
                .monospace()
                .size(theme::SMALL_TEXT),
            )
            .small(),
        )
        .on_hover_text("Go to a PDF page. Count the first sheet as page 1.");
    if choose.clicked() {
        jump.clear();
    }
    let popup_width =
        188.0_f32.min((ui.ctx().content_rect().width() - 24.0_f32).max(120.0_f32));
    egui::Popup::from_toggle_button_response(&choose)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(popup_width)
        .show(|ui| {
            ui.vertical(|ui| {
                let label =
                    ui.label(RichText::new("Go to PDF page").size(theme::SMALL_TEXT).strong());
                ui.label(
                    RichText::new(format!("Pages 1–{}", format_count(count)))
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                );
                let entry = ui
                    .add(
                        egui::TextEdit::singleline(jump)
                            .hint_text(format!("1–{count}"))
                            .char_limit(24)
                            .desired_width(ui.available_width()),
                    )
                    .labelled_by(label.id);
                if choose.clicked() {
                    entry.request_focus();
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ui.close();
                    return;
                }
                let number = jump
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=count).contains(n));
                if number.is_none() && !jump.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Enter a whole page number from 1 to {}.",
                                format_count(count)
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(p.ink(theme::ACCENT)),
                        )
                        .wrap(),
                    );
                }
                let enter = entry.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            number.is_some(),
                            egui::Button::new(RichText::new("Open page").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .clicked()
                        || enter
                    {
                        if let Some(target) = number {
                            *page = target;
                            jump.clear();
                            ui.close();
                        } else {
                            entry.request_focus();
                        }
                    }
                    if ui
                        .add_enabled(
                            *page > 1,
                            egui::Button::new(RichText::new("First").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .on_hover_text("Jump to page 1")
                        .clicked()
                    {
                        *page = 1;
                        jump.clear();
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            *page < count,
                            egui::Button::new(RichText::new("Last").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .on_hover_text(format!("Jump to page {}", format_count(count)))
                        .clicked()
                    {
                        *page = count;
                        jump.clear();
                        ui.close();
                    }
                });
            })
        });
    if ui
        .add_enabled(
            *page < count,
            egui::Button::new(RichText::new("Next").size(theme::SMALL_TEXT)).small(),
        )
        .on_hover_text("Next page")
        .clicked()
    {
        *page += 1;
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) enum Orientation {
    #[default]
    Original,
    Right,
    Half,
    Left,
}

impl Orientation {
    fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Right => "90° right",
            Self::Half => "180°",
            Self::Left => "90° left",
        }
    }

    pub fn control(&mut self, ui: &mut Ui) -> bool {
        let before = *self;
        let p = theme::palette(ui);
        let combo_width = 132.0_f32.min(ui.max_rect().width().max(84.0_f32));
        let selected = RichText::new(format!("View: {}", self.label()))
            .size(theme::SMALL_TEXT)
            .color(if *self == Self::Original {
                p.text
            } else {
                p.accent
            });
        egui::ComboBox::from_id_salt("page-orientation")
            .width(combo_width)
            .truncate()
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for turn in [Self::Original, Self::Right, Self::Half, Self::Left] {
                    ui.selectable_value(
                        self,
                        turn,
                        RichText::new(turn.label()).size(theme::SMALL_TEXT),
                    );
                }
            })
            .response
            .on_hover_text("Turn the view, not the file. Applies while reading this document.");
        *self != before
    }

    pub fn size(self, pixels: Vec2) -> Vec2 {
        match self {
            Self::Right | Self::Left => egui::vec2(pixels.y, pixels.x),
            Self::Original | Self::Half => pixels,
        }
    }

    /// `bounds` is already fitted to the turned size. Map its four corners back
    /// to the source texture without resampling, copying pixels, or mirroring.
    pub fn paint(self, painter: &Painter, texture: TextureId, bounds: Rect) {
        if !bounds.width().is_finite()
            || !bounds.height().is_finite()
            || bounds.width() <= 0.0_f32
            || bounds.height() <= 0.0_f32
        {
            return;
        }
        let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0_f32, 1.0_f32));
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.add_rect_with_uv(bounds, uv, Color32::WHITE);
        for v in &mut mesh.vertices {
            let (x, y) = (v.uv.x, v.uv.y);
            v.uv = match self {
                Self::Original => v.uv,
                Self::Right => egui::pos2(y, 1.0_f32 - x),
                Self::Half => egui::pos2(1.0_f32 - x, 1.0_f32 - y),
                Self::Left => egui::pos2(1.0_f32 - y, x),
            };
        }
        painter.add(mesh);
    }
}

fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
