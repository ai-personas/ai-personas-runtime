//! Shared micro-UI primitives, corner pills, checkerboard backing, and formatters
//! for the visual delta UI.

use super::metrics::{format_compact_number, metric_row_tone};
use super::super::{ChangeKind, DeltaResult, DeltaVisual, FileRevision};
use crate::desktop::{
    design, fmt,
    renderers::{probe_path, FormatPresentation},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText, Sense,
    Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const UV_FULL: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

const MICRO_PILL_PAD_X: f32 = 5.0_f32;
const MICRO_PILL_PAD_Y: f32 = 1.5_f32;

pub(super) fn measure_micro_pill_w(ui: &Ui, text: &str, mono: bool) -> f32 {
    let rich = if mono {
        RichText::new(text).monospace().size(9.5_f32)
    } else {
        RichText::new(text).size(10.0_f32)
    };
    let galley = WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    (galley.size().x + 10.0_f32).ceil()
}

pub(super) fn paint_bounded_label(
    ui: &mut Ui,
    rich: RichText,
    max_w: f32,
    row_h: f32,
) -> egui::Response {
    let cap_w = max_w.max(24.0_f32);
    let galley = WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        cap_w,
        TextStyle::Body,
    );
    let gsz = galley.size();
    let alloc_w = gsz.x.min(cap_w).ceil().max(1.0_f32);
    let (rect, resp) = ui.allocate_exact_size(vec2(alloc_w, row_h), Sense::hover());
    ui.painter().galley(
        pos2(rect.left(), rect.center().y - gsz.y * 0.5_f32),
        galley,
        Color32::WHITE,
    );
    resp
}

fn micro_inline_pill_galley(
    ui: &Ui,
    text: &str,
    ink: Color32,
    mono: bool,
) -> Arc<egui::Galley> {
    let rich = if mono {
        RichText::new(text).monospace().size(9.5_f32).color(ink)
    } else {
        RichText::new(text).size(10.0_f32).color(ink)
    };
    WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    )
}

pub(super) fn measure_micro_inline_pill_width(ui: &Ui, text: &str, mono: bool) -> f32 {
    let galley = micro_inline_pill_galley(ui, text, Color32::TRANSPARENT, mono);
    (galley.size().x + MICRO_PILL_PAD_X * 2.0_f32).ceil()
}

pub(super) fn paint_micro_inline_pill(
    ui: &mut Ui,
    text: &str,
    tone: Color32,
    mono: bool,
    p: theme::Palette,
) -> egui::Response {
    let fill = p.wash(tone);
    let ink = p.ink_on(tone, fill);
    let border = p.border_for(tone);
    let galley = micro_inline_pill_galley(ui, text, ink, mono);
    let desired = vec2(
        (galley.size().x + MICRO_PILL_PAD_X * 2.0_f32).ceil(),
        (galley.size().y + MICRO_PILL_PAD_Y * 2.0_f32)
            .ceil()
            .max(15.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        fill,
        Stroke::new(0.75_f32, border),
        StrokeKind::Inside,
    );
    let gsz = galley.size();
    painter.galley(
        pos2(
            rect.left() + MICRO_PILL_PAD_X,
            rect.center().y - gsz.y * 0.5_f32,
        ),
        galley,
        ink,
    );
    resp
}

pub(super) fn paint_clickable_micro_inline_pill(
    ui: &mut Ui,
    text: &str,
    tone: Color32,
    mono: bool,
    p: theme::Palette,
) -> egui::Response {
    let base_fill = p.wash(tone);
    let base_ink = p.ink_on(tone, base_fill);
    let mut galley = micro_inline_pill_galley(ui, text, base_ink, mono);
    let desired = vec2(
        (galley.size().x + MICRO_PILL_PAD_X * 2.0_f32).ceil(),
        (galley.size().y + MICRO_PILL_PAD_Y * 2.0_f32)
            .ceil()
            .max(15.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let fill = if hovered {
        base_fill.lerp_to_gamma(tone, if p.dark { 0.22_f32 } else { 0.14_f32 })
    } else {
        base_fill
    };
    let ink = if hovered {
        let hov_ink = p.ink_on(tone, fill);
        if hov_ink != base_ink {
            galley = micro_inline_pill_galley(ui, text, hov_ink, mono);
        }
        hov_ink
    } else {
        base_ink
    };
    let border = if hovered {
        ink.gamma_multiply(0.75_f32)
    } else {
        p.border_for(tone)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        fill,
        Stroke::new(0.75_f32, border),
        StrokeKind::Inside,
    );
    let gsz = galley.size();
    painter.galley(
        pos2(
            rect.left() + MICRO_PILL_PAD_X,
            rect.center().y - gsz.y * 0.5_f32,
        ),
        galley,
        ink,
    );
    resp
}

/// Zero-allocation ASCII case-insensitive substring check.
#[inline]
pub(super) fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    fmt::contains_ascii_ci(haystack, needle)
}

pub(super) fn paint_compact_filter_input(
    ui: &mut Ui,
    filter: &mut String,
    id_salt: impl std::hash::Hash,
    width: f32,
    hint: &str,
    p: theme::Palette,
) {
    let edit_id = ui.id().with(id_salt);
    let has_text = !filter.is_empty();
    let clear_w = if has_text { 20.0_f32 } else { 0.0_f32 };
    let input_w = (width - clear_w).max(64.0_f32);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0_f32;
        if has_text {
            let clear_fill = p.wash(p.accent);
            let clear_ink = p.ink_on(p.accent, clear_fill);
            if ui
                .add_sized(
                    vec2(18.0_f32, 20.0_f32),
                    egui::Button::new(design::semibold("×", 11.5_f32).color(clear_ink))
                        .fill(clear_fill)
                        .stroke(Stroke::new(0.75_f32, p.border_for(p.accent)))
                        .corner_radius(CornerRadius::same(4)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Clear active filter")
                .clicked()
            {
                filter.clear();
            }
        }
        ui.add_sized(
            vec2(input_w, 20.0_f32),
            egui::TextEdit::singleline(filter)
                .id(edit_id)
                .font(FontId::monospace(10.5_f32))
                .hint_text(RichText::new(hint).size(10.5_f32).color(p.muted))
                .margin(Margin::symmetric(6, 2)),
        );
    });
}

pub(super) fn paint_calm_notice(ui: &mut Ui, msg: &str, p: theme::Palette) {
    ui.horizontal(|ui| {
        ui.add_space(6.0_f32);
        ui.label(RichText::new(msg).size(11.5_f32).color(p.muted));
    });
}

pub(super) fn paint_calm_filter_notice(
    ui: &mut Ui,
    msg: &str,
    filter: &mut String,
    p: theme::Palette,
) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0_f32);
        ui.label(RichText::new(msg).size(11.5_f32).color(p.muted));
        if !filter.is_empty() {
            let fill = p.wash(p.accent);
            let ink = p.ink_on(p.accent, fill);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("× Clear filter")
                            .monospace()
                            .size(10.0_f32)
                            .color(ink),
                    )
                    .fill(fill)
                    .stroke(Stroke::new(0.8_f32, p.border_for(p.accent)))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(vec2(0.0_f32, 18.0_f32)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                filter.clear();
            }
        }
    });
}

fn corner_pill_backdrop(p: theme::Palette, dark: bool) -> (Color32, Color32) {
    if dark {
        (
            Color32::from_rgba_unmultiplied(18, 20, 23, 224),
            p.border.gamma_multiply(0.85_f32),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(252, 250, 245, 232),
            p.border,
        )
    }
}

pub(super) fn paint_corner_pill_br(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.right() - sz.x, bounds.bottom() - sz.y), sz);
    painter.rect(
        r,
        CornerRadius::same(3),
        bg,
        Stroke::new(0.7_f32, border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
        g,
        ink,
    );
}

pub(super) fn paint_corner_pill_bl(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.left(), bounds.bottom() - sz.y), sz);
    painter.rect(
        r,
        CornerRadius::same(3),
        bg,
        Stroke::new(0.7_f32, border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
        g,
        ink,
    );
}

pub(super) fn paint_corner_pill_tl(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(bounds.min, sz);
    painter.rect(
        r,
        CornerRadius::same(3),
        bg,
        Stroke::new(0.7_f32, border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
        g,
        ink,
    );
}

pub(super) fn paint_corner_pill_tr(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.right() - sz.x, bounds.top()), sz);
    painter.rect(
        r,
        CornerRadius::same(3),
        bg,
        Stroke::new(0.7_f32, border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
        g,
        ink,
    );
}

pub(super) fn paint_corner_pill_tc(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.center().x - sz.x * 0.5_f32, bounds.top()), sz);
    painter.rect(
        r,
        CornerRadius::same(3),
        bg,
        Stroke::new(0.7_f32, border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
        g,
        ink,
    );
}

fn checkerboard_texture(ctx: &egui::Context, dark: bool) -> egui::TextureHandle {
    let id = egui::Id::new(("delta-checkerboard-gpu-2x2-v1", dark));
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let (c0, c1) = if dark {
        (Color32::from_rgb(31, 34, 38), Color32::from_rgb(40, 43, 48))
    } else {
        (
            Color32::from_rgb(234, 230, 221),
            Color32::from_rgb(245, 242, 235),
        )
    };
    let img = egui::ColorImage {
        size: [2, 2],
        source_size: vec2(2.0_f32, 2.0_f32),
        pixels: vec![c0, c1, c1, c0],
    };
    let name = if dark {
        "delta-checkerboard-dark"
    } else {
        "delta-checkerboard-light"
    };
    let tex = ctx.load_texture(name, img, egui::TextureOptions::NEAREST_REPEAT);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

pub(super) fn paint_checkerboard(painter: &egui::Painter, rect: Rect, dark: bool, cell: f32) {
    if rect.width() <= 0.0_f32 || rect.height() <= 0.0_f32 {
        return;
    }
    let tex = checkerboard_texture(painter.ctx(), dark);
    let period = cell.max(4.0_f32) * 2.0_f32;
    let uv = Rect::from_min_max(
        pos2(0.0_f32, 0.0_f32),
        pos2(rect.width() / period, rect.height() / period),
    );
    painter.image(tex.id(), rect, uv, Color32::WHITE);
}

pub(super) fn aspect_fit_rect(bounds: Rect, w: f32, h: f32) -> Rect {
    let sw = w.max(1.0_f32);
    let sh = h.max(1.0_f32);
    let scale = (bounds.width() / sw).min(bounds.height() / sh).max(0.01_f32);
    Rect::from_center_size(bounds.center(), vec2(sw * scale, sh * scale))
}

pub(super) fn rev_format_presentation(rev: &FileRevision) -> FormatPresentation {
    let media = (!rev.current.media.trim().is_empty()).then_some(rev.current.media.as_str());
    probe_path(&rev.current.path, media)
}

pub(super) fn format_presentation_for(
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
) -> FormatPresentation {
    if let Some(payload) = delta.and_then(|res| DeltaVisual::preview(&res.visual)) {
        return payload.probe.presentation;
    }
    rev_format_presentation(rev)
}

pub(super) fn card_headline(rev: &FileRevision, delta: Option<&DeltaResult>) -> String {
    if let Some(d) = delta {
        let h = d.headline.trim();
        if !h.is_empty() {
            return h.to_owned();
        }
        if let DeltaVisual::RichPreview(r) = &d.visual {
            let det = r.detail.trim();
            if !det.is_empty() {
                return det.to_owned();
            }
        }
    }
    let desc = rev.description.trim();
    if !desc.is_empty() {
        return desc.to_owned();
    }
    match rev.change_kind {
        ChangeKind::Created => "Created file".to_owned(),
        ChangeKind::PathRecreated => "Recreated file".to_owned(),
        ChangeKind::Retired => "Retired file".to_owned(),
        ChangeKind::MetadataOnly => "Updated metadata".to_owned(),
        ChangeKind::Modified => "Updated file".to_owned(),
    }
}

pub(super) fn card_key_chip(
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    p: theme::Palette,
) -> Option<(String, Color32)> {
    if let Some(d) = delta {
        match &d.visual {
            DeltaVisual::Metrics(m) => {
                if let Some(hero) = m
                    .rows
                    .iter()
                    .find(|r| r.numeric_before.is_some() && r.numeric_after.is_some())
                {
                    let b = format_compact_number(hero.numeric_before.unwrap_or(0.0));
                    let a = format_compact_number(hero.numeric_after.unwrap_or(0.0));
                    return Some((format!("{b}→{a}"), metric_row_tone(hero, p)));
                }
            }
            DeltaVisual::Code(c) if c.added_lines > 0 || c.removed_lines > 0 => {
                let tone = if c.added_lines >= c.removed_lines {
                    theme::GREEN
                } else {
                    theme::CORAL
                };
                return Some((format!("+{} −{}", c.added_lines, c.removed_lines), tone));
            }
            DeltaVisual::RichPreview(r) => {
                if let Some((txt, col)) = d.chips.first() {
                    return Some((txt.clone(), *col));
                }
                if let Some(c) = &r.secondary_hunks {
                    if c.added_lines > 0 || c.removed_lines > 0 {
                        let tone = if c.added_lines >= c.removed_lines {
                            theme::GREEN
                        } else {
                            theme::CORAL
                        };
                        return Some((format!("+{} −{}", c.added_lines, c.removed_lines), tone));
                    }
                }
                if let Some(a) = &r.secondary_archive {
                    let changed = a.added.len() + a.modified.len() + a.removed.len();
                    if changed > 0 {
                        return Some((
                            format!("+{} ~{} −{}", a.added.len(), a.modified.len(), a.removed.len()),
                            p.amber,
                        ));
                    }
                }
            }
            _ => {}
        }
        if let Some((txt, col)) = d.chips.first() {
            return Some((txt.clone(), *col));
        }
    }
    if let Some(bd) = rev.byte_delta() {
        let tone = if bd > 0 {
            theme::GREEN
        } else if bd < 0 {
            theme::CORAL
        } else {
            p.muted
        };
        return Some((format_byte_delta(bd), tone));
    }
    None
}

#[inline]
pub(super) fn format_byte_size(bytes: u64) -> String {
    fmt::format_bytes(bytes)
}

pub(super) fn format_byte_delta(delta: i64) -> String {
    let sign = if delta > 0 {
        "+"
    } else if delta < 0 {
        "−"
    } else {
        ""
    };
    format!("{sign}{}", format_byte_size(delta.unsigned_abs()))
}

pub(super) fn format_timestamp(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "—".to_owned();
    }
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if now_secs >= unix_secs {
        let elapsed = now_secs - unix_secs;
        if elapsed < 45 {
            return "just now".to_owned();
        }
        if elapsed < 3600 {
            return format!("{}m ago", elapsed / 60);
        }
        if elapsed < 86_400 {
            return format!("{}h ago", elapsed / 3600);
        }
    }
    let day_secs = unix_secs.rem_euclid(86_400);
    let hh = day_secs / 3600;
    let mm = (day_secs % 3600) / 60;
    format!("{hh:02}:{mm:02} UTC")
}

#[inline]
pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
    fmt::truncate_chars(s, max_chars)
}
