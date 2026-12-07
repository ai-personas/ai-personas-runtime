//! In-place visual delta UI components for Persona Studio.
//!
//! Provides three theme-aware, zero-popup visual instruments calibrated for both
//! Graphite Dark and Paper Light:
//! 1. [`paint_delta_mini_thumb`] — crisp miniature visual delta preview from `38×24px`
//!    Stage persona cards up to `220×110px` Live Dock cards.
//! 2. [`paint_delta_card`] — clickable change specimen card for Live Dock & Focus Drawer.
//! 3. [`paint_delta_inspector`] — full interactive in-place before→after diff viewer
//!    for both compact (`326px`) Focus Drawers and wide (`720px+`) Expanded Stage Canvases.

use super::{
    service::DeltaService, ArchiveDeltaData, ChangeKind, CodeDeltaData, CodeHunkLine, DeltaResult,
    DeltaVisual, DocumentDeltaData, FileRevision, ImageDeltaData, MetricDeltaRow, MetricsDeltaData,
};
use crate::desktop::{
    design,
    renderers::kicad::diff::{
        paint_kicad_diff_interactive, paint_kicad_diff_thumbnail, KicadDiff, KicadDiffViewState,
    },
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect,
    RichText, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, Vec2, WidgetText,
};
use std::time::{SystemTime, UNIX_EPOCH};

const ROW_H_DIFF: f32 = 17.0_f32;
const ROW_H_ARCHIVE: f32 = 22.0_f32;
const IMAGE_MIN_ZOOM: f32 = 0.25_f32;
const IMAGE_MAX_ZOOM: f32 = 12.0_f32;
const UV_FULL: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

// ---------------------------------------------------------------------------
// Public Inspector State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageDiffMode {
    SideBySide,
    #[default]
    Wipe,
    Onion,
    Heatmap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterCacheKind {
    Kicad,
    Metrics,
    Code,
    Document,
    Archive,
}

#[derive(Clone, Copy)]
enum ArchiveVirtualRow {
    SectionHeader { group: u8, count: usize },
    Entry { group: u8, idx: usize },
    UnchangedFooter { count: usize },
}

#[derive(Default)]
struct FilteredListCache {
    key: Option<(u64, FilterCacheKind, usize, String)>,
    indices: Vec<usize>,
    archive_rows: Vec<ArchiveVirtualRow>,
}

impl FilteredListCache {
    fn clear(&mut self) {
        self.key = None;
        self.indices.clear();
        self.archive_rows.clear();
    }

    fn matches(&self, rev_id: u64, kind: FilterCacheKind, source_len: usize, query: &str) -> bool {
        self.key.as_ref().is_some_and(|(r, k, len, q)| {
            *r == rev_id && *k == kind && *len == source_len && q.as_str() == query
        })
    }
}

pub struct DeltaInspectorState {
    pub kicad: KicadDiffViewState,
    pub image_mode: ImageDiffMode,
    pub wipe_pos: f32,
    pub filter: String,
    onion_alpha: f32,
    image_zoom: f32,
    image_pan: Vec2,
    wipe_dragging: bool,
    prev_image_hud_rect: Option<Rect>,
    prev_image_hud_key: Option<(ImageDiffMode, bool)>,
    last_rev_id: Option<u64>,
    filter_cache: FilteredListCache,
}

impl Default for DeltaInspectorState {
    fn default() -> Self {
        Self {
            kicad: KicadDiffViewState::default(),
            image_mode: ImageDiffMode::default(),
            wipe_pos: 0.5_f32,
            filter: String::new(),
            onion_alpha: 0.5_f32,
            image_zoom: 1.0_f32,
            image_pan: Vec2::ZERO,
            wipe_dragging: false,
            prev_image_hud_rect: None,
            prev_image_hud_key: None,
            last_rev_id: None,
            filter_cache: FilteredListCache::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Component 1: Miniature Visual Delta Preview (`38×24px` → `220×110px+`)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn paint_delta_mini_thumb(
    ui: &mut Ui,
    rect: Rect,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    service: &mut DeltaService,
    accent: Color32,
    p: theme::Palette,
    dark: bool,
) {
    paint_delta_mini_thumb_opts(ui, rect, rev, delta, service, accent, p, dark, true);
}

#[allow(clippy::too_many_arguments)]
fn paint_delta_mini_thumb_opts(
    ui: &mut Ui,
    rect: Rect,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    service: &mut DeltaService,
    accent: Color32,
    p: theme::Palette,
    dark: bool,
    show_corner_stat: bool,
) {
    if rect.width() < 4.0_f32 || rect.height() < 4.0_f32 || !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter().with_clip_rect(rect);
    let corner = CornerRadius::same(4);
    let frame_border = if dark {
        p.hairline.lerp_to_gamma(p.border, 0.35_f32)
    } else {
        p.border.gamma_multiply(0.85_f32)
    };
    painter.rect(
        rect,
        corner,
        p.plinth,
        Stroke::new(0.8_f32, frame_border),
        StrokeKind::Inside,
    );

    match delta.map(|d| &d.visual) {
        Some(DeltaVisual::Kicad(kdiff)) => {
            paint_kicad_diff_thumbnail(&painter, rect.shrink(2.0_f32), kdiff, dark);
        }
        Some(DeltaVisual::Image(img)) => {
            paint_image_mini_thumb(
                ui,
                &painter,
                rect,
                rev,
                img,
                service,
                accent,
                p,
                dark,
                show_corner_stat,
            );
        }
        Some(DeltaVisual::Metrics(m)) => {
            paint_metrics_mini_thumb(&painter, rect, m, p, dark, show_corner_stat);
        }
        Some(DeltaVisual::Code(c)) => {
            paint_code_mini_thumb(&painter, rect, c, p, dark, show_corner_stat);
        }
        Some(DeltaVisual::Document(d)) => {
            paint_document_mini_thumb(&painter, rect, d, p, dark, show_corner_stat);
        }
        Some(DeltaVisual::Archive(a)) => {
            paint_archive_mini_thumb(&painter, rect, a, p, dark);
        }
        Some(DeltaVisual::SummaryOnly { .. }) | None => {
            paint_monogram_mini_thumb(&painter, rect, rev, accent, p, dark);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_image_mini_thumb(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    rev: &FileRevision,
    img: &ImageDeltaData,
    service: &mut DeltaService,
    accent: Color32,
    p: theme::Palette,
    dark: bool,
    show_corner_stat: bool,
) {
    let inner = rect.shrink(1.0_f32);
    if inner.width() < 2.0_f32 || inner.height() < 2.0_f32 {
        return;
    }

    let heat_img = if dark {
        img.heatmap_rgba.as_ref()
    } else {
        img.heatmap_light_rgba
            .as_ref()
            .or(img.heatmap_rgba.as_ref())
    };
    let (target_img, cache_id) = if let Some(heat) = heat_img {
        let prev_tag = rev
            .previous
            .as_ref()
            .map_or("none", |s| s.blob_digest.as_str());
        let theme_tag = if dark { "heat-dark" } else { "heat-light" };
        (
            heat,
            format!(
                "delta-img:{prev_tag}:{}:{theme_tag}",
                rev.current.blob_digest
            ),
        )
    } else {
        (
            &img.after_rgba,
            format!("delta-img:{}:after", rev.current.blob_digest),
        )
    };

    let Some(tex) = service.get_or_upload_texture(ui.ctx(), &cache_id, target_img) else {
        paint_monogram_mini_thumb(painter, rect, rev, accent, p, dark);
        return;
    };

    let tex_sz = tex.size_vec2();
    let fit = aspect_fit_rect(inner, tex_sz.x, tex_sz.y);
    if fit.width() >= 24.0_f32 && fit.height() >= 18.0_f32 {
        paint_checkerboard(painter, fit, dark, 5.0_f32);
    }
    painter.image(tex.id(), fit, UV_FULL, Color32::WHITE);

    if let Some([x0, y0, x1, y1]) = img.changed_bbox_norm {
        if fit.width() >= 40.0_f32 && fit.height() >= 26.0_f32 && x1 > x0 && y1 > y0 {
            let bx0 = fit.left() + fit.width() * x0.clamp(0.0_f32, 1.0_f32);
            let by0 = fit.top() + fit.height() * y0.clamp(0.0_f32, 1.0_f32);
            let bx1 = fit.left() + fit.width() * x1.clamp(0.0_f32, 1.0_f32);
            let by1 = fit.top() + fit.height() * y1.clamp(0.0_f32, 1.0_f32);
            let br = Rect::from_min_max(pos2(bx0, by0), pos2(bx1, by1)).expand(1.0_f32);
            let bbox_col = p.ink_on(p.amber, p.plinth);
            painter.rect_stroke(
                br.intersect(fit),
                CornerRadius::same(2),
                Stroke::new(1.0_f32, bbox_col.gamma_multiply(0.92_f32)),
                StrokeKind::Inside,
            );
        }
    }

    if show_corner_stat {
        if let Some(pct) = img.changed_pct {
            if rect.width() >= 34.0_f32 && rect.height() >= 20.0_f32 {
                let badge_txt = if rect.width() >= 76.0_f32 && rect.height() >= 34.0_f32 {
                    if pct >= 10.0_f32 {
                        format!("Δ {pct:.0}%")
                    } else {
                        format!("Δ {pct:.1}%")
                    }
                } else {
                    "Δ".to_owned()
                };
                let tone = if pct > 0.05_f32 { p.amber } else { p.muted };
                paint_corner_pill_br(painter, rect.shrink(3.0_f32), &badge_txt, tone, p, dark);
            }
        }
    }
}

fn paint_metrics_mini_thumb(
    painter: &egui::Painter,
    rect: Rect,
    m: &MetricsDeltaData,
    p: theme::Palette,
    dark: bool,
    show_corner_stat: bool,
) {
    let tiny = rect.height() < 34.0_f32 || rect.width() < 56.0_f32;
    let pad = if tiny {
        vec2(3.0_f32, 2.5_f32)
    } else {
        vec2(6.0_f32, 4.5_f32)
    };
    let inner = rect.shrink2(pad);
    if inner.width() < 6.0_f32 || inner.height() < 6.0_f32 {
        return;
    }

    let numeric_rows: Vec<&MetricDeltaRow> = m
        .rows
        .iter()
        .filter(|r| r.numeric_after.is_some() || r.numeric_before.is_some())
        .collect();

    let mut top_y = inner.top();
    if rect.height() >= 48.0_f32 && rect.width() >= 76.0_f32 {
        if let Some(hero) = numeric_rows.first().copied() {
            let hdr_h = 14.0_f32;
            let key_leaf = short_metric_leaf(&hero.key);
            let show_hero_val =
                show_corner_stat || hero.numeric_before.is_none() || hero.numeric_after.is_none();
            let key_avail = if show_hero_val {
                let before_s = hero
                    .numeric_before
                    .map(format_compact_number)
                    .unwrap_or_else(|| "∅".to_owned());
                let after_s = hero
                    .numeric_after
                    .map(format_compact_number)
                    .unwrap_or_else(|| "∅".to_owned());
                let val_txt = format!("{before_s}→{after_s}");
                let tone = metric_row_tone(hero, p);
                let val_col = p.ink_on(tone, p.plinth);

                let val_g = painter.layout_no_wrap(val_txt, FontId::monospace(10.0_f32), val_col);
                let val_w = val_g.size().x;
                let val_x = (inner.right() - val_w).max(inner.left());
                painter.galley(pos2(val_x, top_y), val_g, val_col);

                (val_x - inner.left() - 4.0_f32).max(0.0_f32)
            } else {
                inner.width()
            };

            if key_avail >= 22.0_f32 {
                let clipped_key = truncate_chars(key_leaf, (key_avail / 5.8_f32).floor() as usize);
                let key_g =
                    painter.layout_no_wrap(clipped_key, FontId::monospace(9.5_f32), p.muted);
                painter.galley(pos2(inner.left(), top_y + 0.5_f32), key_g, p.muted);
            }
            top_y += hdr_h + 2.0_f32;
        } else {
            let hdr_txt = format!(
                "+{} ~{} −{}",
                m.added_keys, m.modified_keys, m.removed_keys
            );
            let g = painter.layout_no_wrap(hdr_txt, FontId::monospace(9.5_f32), p.muted);
            painter.galley(pos2(inner.left(), top_y), g, p.muted);
            top_y += 14.0_f32;
        }
    }

    let bars_rect = Rect::from_min_max(pos2(inner.left(), top_y), inner.max);
    if bars_rect.height() < 6.0_f32 {
        return;
    }

    let max_bars: usize = if bars_rect.height() < 26.0_f32 {
        3
    } else if bars_rect.height() < 46.0_f32 {
        4
    } else {
        5
    };

    if !numeric_rows.is_empty() {
        let count = numeric_rows.len().min(max_bars);
        let slot_h = bars_rect.height() / count as f32;
        let track_fill = if dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
        } else {
            Color32::from_rgba_unmultiplied(28, 25, 22, 16)
        };
        let ghost_col = p.muted.gamma_multiply(if dark { 0.45_f32 } else { 0.38_f32 });

        for (i, row) in numeric_rows.iter().take(count).enumerate() {
            let y0 = bars_rect.top() + i as f32 * slot_h;
            let row_h = (slot_h - 2.0_f32).max(3.0_f32);
            let cy = y0 + slot_h * 0.5_f32;
            let bar_h = (row_h * 0.76_f32).clamp(2.5_f32, 9.0_f32);
            let bar_rect = Rect::from_min_size(
                pos2(bars_rect.left(), cy - bar_h * 0.5_f32),
                vec2(bars_rect.width(), bar_h),
            );
            painter.rect_filled(bar_rect, CornerRadius::same(2), track_fill);

            let bv = row.numeric_before.unwrap_or(0.0_f64).abs();
            let av = row.numeric_after.unwrap_or(0.0_f64).abs();
            let scale = bv.max(av).max(1e-9_f64);
            let bw = ((bv / scale) as f32).clamp(0.0_f32, 1.0_f32) * bar_rect.width();
            let aw = ((av / scale) as f32).clamp(0.0_f32, 1.0_f32) * bar_rect.width();

            let tone = metric_row_tone(row, p);
            let fill_col = p.ink_on(tone, p.plinth);

            // Top thin rail = before value, bottom thicker rail = after value
            let upper_h = (bar_h * 0.42_f32).max(1.2_f32);
            let lower_h = (bar_h - upper_h).max(1.5_f32);
            if bw > 1.0_f32 {
                let before_r = Rect::from_min_size(
                    bar_rect.min,
                    vec2(bw.max(2.0_f32), upper_h),
                );
                painter.rect_filled(before_r, CornerRadius::same(1), ghost_col);
            }
            if aw > 0.5_f32 {
                let after_r = Rect::from_min_size(
                    pos2(bar_rect.left(), bar_rect.top() + upper_h),
                    vec2(aw.max(2.5_f32), lower_h),
                );
                painter.rect_filled(after_r, CornerRadius::same(1), fill_col);
            }

            // Directional delta indicator pip when width permits
            if bars_rect.width() >= 52.0_f32 && (aw - bw).abs() >= 2.0_f32 {
                let tip_x = (bar_rect.left() + aw).clamp(bar_rect.left() + 2.0_f32, bar_rect.right() - 2.0_f32);
                painter.circle_filled(
                    pos2(tip_x, bar_rect.top() + upper_h + lower_h * 0.5_f32),
                    (lower_h * 0.48_f32).clamp(1.3_f32, 2.6_f32),
                    fill_col,
                );
            }
        }
    } else {
        // Key-count composition bars (+added / ~modified / -removed)
        let total = m
            .added_keys
            .saturating_add(m.modified_keys)
            .saturating_add(m.removed_keys)
            .max(1) as f32;
        let items = [
            (m.added_keys, theme::GREEN),
            (m.modified_keys, p.amber),
            (m.removed_keys, theme::CORAL),
        ];
        let slot_h = bars_rect.height() / 3.0_f32;
        for (i, (cnt, col)) in items.iter().enumerate() {
            let cy = bars_rect.top() + (i as f32 + 0.5_f32) * slot_h;
            let bar_h = (slot_h * 0.56_f32).clamp(2.2_f32, 7.0_f32);
            let frac = if *cnt == 0 {
                0.08_f32
            } else {
                ((*cnt as f32) / total).clamp(0.18_f32, 1.0_f32)
            };
            let fill = if *cnt == 0 {
                p.hairline.gamma_multiply(0.5_f32)
            } else {
                p.ink_on(*col, p.plinth)
            };
            let r = Rect::from_min_size(
                pos2(bars_rect.left(), cy - bar_h * 0.5_f32),
                vec2((bars_rect.width() * frac).max(3.0_f32), bar_h),
            );
            painter.rect_filled(r, CornerRadius::same(2), fill);
        }
    }
}

fn paint_code_mini_thumb(
    painter: &egui::Painter,
    rect: Rect,
    c: &CodeDeltaData,
    p: theme::Palette,
    dark: bool,
    show_corner_stat: bool,
) {
    let tiny = rect.height() < 34.0_f32 || rect.width() < 56.0_f32;
    let inner = rect.shrink2(if tiny {
        vec2(3.0_f32, 2.5_f32)
    } else {
        vec2(5.0_f32, 4.0_f32)
    });
    if inner.width() < 6.0_f32 || inner.height() < 6.0_f32 {
        return;
    }

    let line_slots: usize = if inner.height() < 26.0_f32 {
        5
    } else if inner.height() < 52.0_f32 {
        6
    } else {
        8
    };

    let green_ink = p.ink_on(theme::GREEN, p.plinth);
    let coral_ink = p.ink_on(theme::CORAL, p.plinth);
    let ctx_col = p.muted.gamma_multiply(if dark { 0.34_f32 } else { 0.28_f32 });

    // Build deterministic micro-heatmap lines from real hunks (or aggregate counts if empty).
    let mut specs: Vec<(i8, f32, f32)> = Vec::with_capacity(line_slots); // (kind, indent_frac, len_frac)
    if !c.hunks.is_empty() {
        let total = c.hunks.len();
        for slot in 0..line_slots {
            let start = (slot * total) / line_slots;
            let end = (((slot + 1) * total) / line_slots).max(start.saturating_add(1)).min(total);
            let slice = &c.hunks[start..end];
            // Pick most salient line in bucket (prefer changed lines over context)
            let chosen = slice
                .iter()
                .find(|l| l.kind != 0)
                .unwrap_or(&slice[0]);
            let leading_ws = chosen.text.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
            let indent = ((leading_ws as f32) / 28.0_f32).clamp(0.0_f32, 0.24_f32);
            let trimmed_len = chosen.text.trim().chars().count();
            let len_f = ((trimmed_len as f32) / 64.0_f32).clamp(0.24_f32, 0.96_f32);
            specs.push((chosen.kind, indent, len_f));
        }
    } else {
        let total = c.added_lines.saturating_add(c.removed_lines).max(1);
        let add_slots = ((c.added_lines * line_slots + total / 2) / total).min(line_slots);
        let del_slots = line_slots
            .saturating_sub(add_slots)
            .min(if c.removed_lines > 0 { line_slots } else { 0 });
        for i in 0..line_slots {
            let kind = if i < add_slots {
                1
            } else if i < add_slots.saturating_add(del_slots) {
                -1
            } else {
                0
            };
            let len_f = 0.44_f32 + (((i * 29 + 11) % 5) as f32) * 0.11_f32;
            specs.push((kind, 0.0_f32, len_f.min(0.92_f32)));
        }
    }

    let slot_h = inner.height() / line_slots as f32;
    let bar_h = (slot_h * 0.56_f32).clamp(1.8_f32, 4.8_f32);
    let gutter_w = if tiny { 2.0_f32 } else { 3.0_f32 };
    let gutter_gap = if tiny { 2.0_f32 } else { 3.5_f32 };
    let code_x = inner.left() + gutter_w + gutter_gap;
    let code_w = (inner.right() - code_x).max(4.0_f32);

    for (i, (kind, indent, len_f)) in specs.into_iter().enumerate() {
        let cy = inner.top() + (i as f32 + 0.5_f32) * slot_h;
        let (g_col, b_col, wash) = if kind > 0 {
            (
                green_ink,
                green_ink.gamma_multiply(0.88_f32),
                Some(p.wash(theme::GREEN).gamma_multiply(0.55_f32)),
            )
        } else if kind < 0 {
            (
                coral_ink,
                coral_ink.gamma_multiply(0.88_f32),
                Some(p.wash(theme::CORAL).gamma_multiply(0.55_f32)),
            )
        } else {
            (ctx_col.gamma_multiply(0.65_f32), ctx_col, None)
        };

        if let Some(bg) = wash {
            let row_bg = Rect::from_min_size(
                pos2(inner.left(), cy - slot_h * 0.44_f32),
                vec2(inner.width(), (slot_h * 0.88_f32).max(bar_h)),
            );
            painter.rect_filled(row_bg, CornerRadius::same(1), bg);
        }

        let gut_r = Rect::from_min_size(
            pos2(inner.left(), cy - bar_h * 0.5_f32),
            vec2(gutter_w, bar_h),
        );
        painter.rect_filled(gut_r, CornerRadius::same(1), g_col);

        let x0 = code_x + code_w * indent;
        let w = ((code_w - code_w * indent) * len_f).max(3.0_f32);
        let bar_r = Rect::from_min_size(pos2(x0, cy - bar_h * 0.5_f32), vec2(w, bar_h));
        painter.rect_filled(bar_r, CornerRadius::same(1), b_col);
    }

    if show_corner_stat && rect.width() >= 72.0_f32 && rect.height() >= 28.0_f32 {
        paint_code_counts_pill_br(
            painter,
            rect.shrink(3.0_f32),
            c.added_lines,
            c.removed_lines,
            p,
            dark,
        );
    }
}

fn paint_document_mini_thumb(
    painter: &egui::Painter,
    rect: Rect,
    d: &DocumentDeltaData,
    p: theme::Palette,
    dark: bool,
    show_corner_stat: bool,
) {
    let inset = if rect.height() < 34.0_f32 { 2.5_f32 } else { 4.5_f32 };
    let avail = rect.shrink(inset);
    if avail.width() < 8.0_f32 || avail.height() < 8.0_f32 {
        return;
    }

    // Editorial page silhouette centered inside aperture
    let page_w = (avail.width() * 0.84_f32).min(avail.height() * 1.45_f32).max(avail.width() * 0.60_f32);
    let page_rect = Rect::from_center_size(avail.center(), vec2(page_w, avail.height()));
    let page_fill = if dark {
        p.panel.lerp_to_gamma(p.header, 0.25_f32)
    } else {
        p.panel
    };
    painter.rect(
        page_rect,
        CornerRadius::same(2),
        page_fill,
        Stroke::new(0.8_f32, p.border),
        StrokeKind::Inside,
    );

    // Subtle folded page-corner crease when wide enough
    if page_rect.width() >= 30.0_f32 && page_rect.height() >= 22.0_f32 {
        let fold = (page_rect.height() * 0.16_f32).clamp(4.0_f32, 8.0_f32);
        let tr = pos2(page_rect.right(), page_rect.top());
        painter.line_segment(
            [pos2(tr.x - fold, tr.y), pos2(tr.x - fold, tr.y + fold)],
            Stroke::new(0.7_f32, p.hairline),
        );
        painter.line_segment(
            [pos2(tr.x - fold, tr.y + fold), pos2(tr.x, tr.y + fold)],
            Stroke::new(0.7_f32, p.hairline),
        );
    }

    // Spine accent marks for added / modified / removed sections
    let mut spine_colors: Vec<Color32> = Vec::new();
    for _ in 0..d.added_sections.len().min(3) {
        spine_colors.push(p.ink_on(theme::GREEN, page_fill));
    }
    for _ in 0..d.modified_sections.len().min(3) {
        spine_colors.push(p.ink_on(p.amber, page_fill));
    }
    for _ in 0..d.removed_sections.len().min(3) {
        spine_colors.push(p.ink_on(theme::CORAL, page_fill));
    }
    if spine_colors.is_empty() {
        if d.added_lines > 0 {
            spine_colors.push(p.ink_on(theme::GREEN, page_fill));
        }
        if d.removed_lines > 0 {
            spine_colors.push(p.ink_on(theme::CORAL, page_fill));
        }
        if spine_colors.is_empty() {
            spine_colors.push(p.ink_on(p.purple, page_fill));
        }
    }

    let body = page_rect.shrink2(vec2(3.5_f32, 3.0_f32));
    if body.width() < 4.0_f32 || body.height() < 4.0_f32 {
        return;
    }

    let rows = spine_colors.len().clamp(3, 6);
    let slot_h = body.height() / rows as f32;
    let spine_w = if page_rect.width() < 34.0_f32 { 2.0_f32 } else { 3.0_f32 };
    let text_x = body.left() + spine_w + 3.0_f32;
    let text_w = (body.right() - text_x).max(2.0_f32);
    let muted_line = p.muted.gamma_multiply(if dark { 0.36_f32 } else { 0.30_f32 });

    for i in 0..rows {
        let cy = body.top() + (i as f32 + 0.5_f32) * slot_h;
        let seg_h = (slot_h * 0.62_f32).clamp(1.8_f32, 5.5_f32);
        let accent_col = spine_colors.get(i).copied();
        if let Some(col) = accent_col {
            let sr = Rect::from_min_size(
                pos2(body.left(), cy - seg_h * 0.5_f32),
                vec2(spine_w, seg_h),
            );
            painter.rect_filled(sr, CornerRadius::same(1), col);
        }
        let line_h = (seg_h * 0.55_f32).clamp(1.4_f32, 3.0_f32);
        let width_frac = match i % 4 {
            0 => 0.72_f32,
            1 => 0.92_f32,
            2 => 0.60_f32,
            _ => 0.84_f32,
        };
        let line_col = accent_col
            .map(|c| c.gamma_multiply(0.55_f32))
            .unwrap_or(muted_line);
        let lr = Rect::from_min_size(
            pos2(text_x, cy - line_h * 0.5_f32),
            vec2((text_w * width_frac).max(2.0_f32), line_h),
        );
        painter.rect_filled(lr, CornerRadius::same(1), line_col);
    }

    if show_corner_stat && rect.width() >= 86.0_f32 && rect.height() >= 44.0_f32 {
        let sec_total = d
            .added_sections
            .len()
            .saturating_add(d.modified_sections.len())
            .saturating_add(d.removed_sections.len());
        if sec_total > 0 {
            let lbl = format!("§ {sec_total}");
            paint_corner_pill_br(painter, rect.shrink(3.0_f32), &lbl, p.purple, p, dark);
        } else if d.added_lines > 0 || d.removed_lines > 0 {
            paint_code_counts_pill_br(
                painter,
                rect.shrink(3.0_f32),
                d.added_lines,
                d.removed_lines,
                p,
                dark,
            );
        }
    }
}

fn paint_archive_mini_thumb(
    painter: &egui::Painter,
    rect: Rect,
    a: &ArchiveDeltaData,
    p: theme::Palette,
    dark: bool,
) {
    let inset = if rect.height() < 32.0_f32 { 3.0_f32 } else { 5.0_f32 };
    let avail = rect.shrink(inset);
    if avail.width() < 10.0_f32 || avail.height() < 8.0_f32 {
        return;
    }

    // 3 stacked archival package layers receding gently upward-right
    let step_x = (avail.width() * 0.06_f32).clamp(2.0_f32, 6.0_f32);
    let step_y = (avail.height() * 0.09_f32).clamp(1.5_f32, 4.5_f32);
    let plate_w = (avail.width() - step_x * 2.0_f32).max(8.0_f32);
    let plate_h = (avail.height() - step_y * 2.0_f32).max(6.0_f32);

    for layer in (0..3_usize).rev() {
        let lf = layer as f32;
        let plate = Rect::from_min_size(
            pos2(
                avail.left() + lf * step_x,
                avail.bottom() - plate_h - lf * step_y,
            ),
            vec2(plate_w, plate_h),
        );
        let fill = match layer {
            2 => p.plinth.lerp_to_gamma(p.header, 0.35_f32),
            1 => p.panel.lerp_to_gamma(p.header, 0.45_f32),
            _ => p.panel,
        };
        painter.rect(
            plate,
            CornerRadius::same(3),
            fill,
            Stroke::new(0.8_f32, p.border),
            StrokeKind::Inside,
        );
    }

    let front = Rect::from_min_size(
        pos2(avail.left(), avail.bottom() - plate_h),
        vec2(plate_w, plate_h),
    );
    let dots = [
        (a.added.len(), theme::GREEN, "+"),
        (a.modified.len(), p.amber, "~"),
        (a.removed.len(), theme::CORAL, "−"),
    ];

    let show_nums = front.width() >= 68.0_f32 && front.height() >= 26.0_f32;
    let cy = front.center().y;
    let dot_r = (front.height() * 0.14_f32).clamp(2.0_f32, 3.6_f32);

    if show_nums {
        let seg_w = front.width() / 3.0_f32;
        for (idx, (cnt, col, sym)) in dots.iter().enumerate() {
            let cx = front.left() + (idx as f32 + 0.5_f32) * seg_w;
            let ink = if *cnt > 0 {
                p.ink_on(*col, p.panel)
            } else {
                p.muted.gamma_multiply(0.45_f32)
            };
            let txt = format!("{sym}{cnt}");
            let g = painter.layout_no_wrap(txt, FontId::monospace(9.5_f32), ink);
            let total_w = dot_r * 2.0_f32 + 3.0_f32 + g.size().x;
            let sx = cx - total_w * 0.5_f32;
            painter.circle_filled(pos2(sx + dot_r, cy), dot_r, ink);
            painter.galley(
                pos2(sx + dot_r * 2.0_f32 + 3.0_f32, cy - g.size().y * 0.5_f32),
                g,
                ink,
            );
        }
    } else {
        let spacing = (dot_r * 3.0_f32).min(front.width() * 0.28_f32);
        let start_x = front.center().x - spacing;
        for (idx, (cnt, col, _)) in dots.iter().enumerate() {
            let cx = start_x + idx as f32 * spacing;
            let ink = if *cnt > 0 {
                p.ink_on(*col, p.panel)
            } else if dark {
                p.hairline
            } else {
                p.border
            };
            painter.circle_filled(pos2(cx, cy), dot_r, ink);
        }
    }
}

fn paint_monogram_mini_thumb(
    painter: &egui::Painter,
    rect: Rect,
    rev: &FileRevision,
    accent: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let tag = format_tag(rev);
    let tone = format_tone(tag, p);
    let font_sz = (rect.height() * 0.34_f32).clamp(8.5_f32, 13.0_f32);
    let ink = p.ink_on(tone, p.plinth).lerp_to_gamma(p.muted, 0.35_f32);
    let g = painter.layout_no_wrap(tag.to_owned(), FontId::monospace(font_sz), ink);
    let pos = pos2(
        rect.center().x - g.size().x * 0.5_f32,
        rect.center().y - g.size().y * 0.5_f32,
    );
    painter.galley(pos, g, ink);

    // Quiet Swiss corner registration ticks (zero animation)
    if rect.width() >= 48.0_f32 && rect.height() >= 28.0_f32 {
        let tick = 4.0_f32;
        let r = rect.shrink(4.0_f32);
        let tick_col = p
            .ink_on(accent, p.plinth)
            .gamma_multiply(if dark { 0.36_f32 } else { 0.32_f32 });
        let st = Stroke::new(0.85_f32, tick_col);
        painter.line_segment([r.min, pos2(r.left() + tick, r.top())], st);
        painter.line_segment([r.min, pos2(r.left(), r.top() + tick)], st);
        painter.line_segment([r.max, pos2(r.right() - tick, r.bottom())], st);
        painter.line_segment([r.max, pos2(r.right(), r.bottom() - tick)], st);
    }

    // Subtle lifecycle dot in top-right corner for newly created or retired files
    if rect.width() >= 28.0_f32 && rect.height() >= 18.0_f32 {
        let dot_tone = match rev.change_kind {
            ChangeKind::Created | ChangeKind::PathRecreated => Some(theme::GREEN),
            ChangeKind::Retired => Some(theme::CORAL),
            _ => None,
        };
        if let Some(c) = dot_tone {
            painter.circle_filled(
                pos2(rect.right() - 5.5_f32, rect.top() + 5.5_f32),
                2.2_f32,
                p.ink_on(c, p.plinth),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Component 2: Clickable Change Specimen Card (Live Dock & Focus Drawer)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn paint_delta_card(
    ui: &mut Ui,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    service: &mut DeltaService,
    persona_name: &str,
    persona_color: Color32,
    selected: bool,
    card_w: f32,
    card_h: f32,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let w = card_w.max(160.0_f32);
    let h = card_h.max(112.0_f32);
    let (alloc_id, slot_rect) = ui.allocate_space(vec2(w, h));
    if !ui.is_rect_visible(slot_rect) {
        return ui.interact(slot_rect, alloc_id, Sense::hover());
    }

    let corner = CornerRadius::same(9);
    let margin = Margin::symmetric(9, 7);
    let inner_w = (w - f32::from(margin.left + margin.right)).max(120.0_f32);
    let inner_h = (h - f32::from(margin.top + margin.bottom)).max(92.0_f32);
    let gap_y = 4.0_f32;
    let row1_h = 20.0_f32;
    let row3_h = 18.0_f32;
    let row4_h = 16.0_f32;
    let fixed_h = row1_h + row3_h + row4_h + gap_y * 3.0_f32;
    let thumb_h = (inner_h - fixed_h).clamp(32.0_f32, 96.0_f32);

    let hovered = ui.is_enabled() && ui.rect_contains_pointer(slot_rect);

    let fill = if selected {
        p.panel
            .lerp_to_gamma(persona_color, if dark { 0.12_f32 } else { 0.065_f32 })
    } else if hovered {
        p.panel
            .lerp_to_gamma(p.hover, if dark { 0.45_f32 } else { 0.55_f32 })
    } else {
        p.panel
    };
    let border_col = if selected {
        p.ink_on(persona_color, fill)
    } else if hovered {
        p.border_for(persona_color)
    } else {
        p.border
    };
    let stroke_w = if selected { 1.35_f32 } else { 0.9_f32 };

    let fmt_tag = format_tag(rev);
    let fmt_tone = format_tone(fmt_tag, p);
    let rev_badge = rev.rev_badge();
    let ts_label = format_timestamp(rev.created);
    let headline = card_headline(rev, delta);
    let key_chip = card_key_chip(rev, delta, p);

    // Explicitly switch from any parent horizontal gallery layout to top-down
    // inside the pre-allocated card slot BEFORE `egui::Frame::show`.
    let outer = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(slot_rect)
            .layout(egui::Layout::top_down(Align::Min)),
        |ui| {
            ui.set_width(w);
            ui.set_min_height(h);
            ui.set_max_height(h);

            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(stroke_w, border_col))
                .corner_radius(corner)
                .shadow(p.shadow())
                .inner_margin(margin)
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.spacing_mut().item_spacing.y = gap_y;

                    // Row 1 (20px): Persona dot + name + format pill + rev_badge | timestamp
                    egui::Sides::new()
                        .height(row1_h)
                        .spacing(6.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.5_f32;
                                let (dot_r, _) =
                                    ui.allocate_exact_size(vec2(8.0_f32, 8.0_f32), Sense::hover());
                                let dot_ink = p.ink_on(persona_color, fill);
                                ui.painter().circle_filled(
                                    dot_r.center(),
                                    4.0_f32,
                                    dot_ink.gamma_multiply(0.24_f32),
                                );
                                ui.painter().circle_filled(dot_r.center(), 2.3_f32, dot_ink);

                                let name_disp = if persona_name.trim().is_empty() {
                                    rev.persona_id.as_str()
                                } else {
                                    persona_name
                                };
                                let pills_reserve = measure_micro_pill_w(ui, fmt_tag, true)
                                    + measure_micro_pill_w(ui, &rev_badge, true)
                                    + 10.0_f32;
                                let name_cap = (ui.available_width() - pills_reserve).max(28.0_f32);
                                paint_bounded_label(
                                    ui,
                                    RichText::new(name_disp).size(11.0_f32).color(p.text),
                                    name_cap,
                                    row1_h,
                                );

                                paint_micro_inline_pill(ui, fmt_tag, fmt_tone, true, p);
                                paint_micro_inline_pill(ui, &rev_badge, p.muted, true, p);
                            },
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&ts_label)
                                            .monospace()
                                            .size(9.5_f32)
                                            .color(p.muted),
                                    )
                                    .extend()
                                    .selectable(false),
                                );
                            },
                        );

                    // Row 2 (flex visual preview): crisp miniature delta thumbnail
                    // Suppress duplicate corner stat overlay here because Row 3 renders the single
                    // authoritative key change chip right below the thumbnail.
                    let (thumb_rect, _) =
                        ui.allocate_exact_size(vec2(inner_w, thumb_h), Sense::hover());
                    paint_delta_mini_thumb_opts(
                        ui,
                        thumb_rect,
                        rev,
                        delta,
                        service,
                        persona_color,
                        p,
                        dark,
                        false,
                    );

                    // Row 3 (18px): Filename bold truncated | key change chip
                    egui::Sides::new()
                        .height(row3_h)
                        .spacing(6.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(rev.short_name())
                                            .size(12.2_f32)
                                            .strong()
                                            .color(p.text),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            },
                            |ui| {
                                if let Some((ref chip_txt, chip_col)) = key_chip {
                                    paint_micro_inline_pill(ui, chip_txt, chip_col, true, p);
                                }
                            },
                        );

                    // Row 4 (16px): Plain-English delta headline truncated cleanly
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, row4_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&headline)
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        },
                    );
                })
        },
    );

    let card_rect = outer.inner.response.rect;
    design::specimen_card_chrome(
        ui.painter(),
        card_rect,
        9.0_f32,
        selected.then_some(persona_color),
        p,
        dark,
    );

    let card_id = ui.id().with(("delta-card", rev.id, &rev.current.blob_digest));
    let mut resp = ui
        .interact(card_rect, card_id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);

    resp = resp.on_hover_ui(|ui| {
        let mut tip = format!("{} ({})", rev.current.path, rev_badge);
        let who = if persona_name.trim().is_empty() {
            rev.persona_id.as_str()
        } else {
            persona_name
        };
        if !who.is_empty() {
            tip.push_str(&format!("\nBy {who} · {ts_label}"));
        }
        if !headline.is_empty() {
            tip.push_str(&format!("\n{headline}"));
        }
        let desc_trimmed = rev.description.trim();
        if !desc_trimmed.is_empty() && desc_trimmed != headline {
            tip.push_str(&format!("\n\n{desc_trimmed}"));
        }
        if let Some(bd) = rev.byte_delta() {
            tip.push_str(&format!("\nSize delta: {}", format_byte_delta(bd)));
        }
        ui.label(tip);
    });
    resp
}

// ---------------------------------------------------------------------------
// Component 3: Full Interactive In-Place Visual Delta Inspector
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn paint_delta_inspector(
    ui: &mut Ui,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    service: &mut DeltaService,
    state: &mut DeltaInspectorState,
    avail_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    // Scope filter & image viewport cleanly per revision so users can never be stranded on
    // a stale filter from another file/revision.
    if state.last_rev_id != Some(rev.id) {
        state.last_rev_id = Some(rev.id);
        state.filter.clear();
        state.filter_cache.clear();
        state.image_zoom = 1.0_f32;
        state.image_pan = Vec2::ZERO;
        state.wipe_dragging = false;
        state.prev_image_hud_rect = None;
        state.prev_image_hud_key = None;
    }
    if !state.wipe_pos.is_finite() || state.wipe_pos <= 0.01_f32 {
        state.wipe_pos = 0.5_f32;
    }
    if !state.onion_alpha.is_finite() {
        state.onion_alpha = 0.5_f32;
    }
    if !state.image_zoom.is_finite() || state.image_zoom < IMAGE_MIN_ZOOM {
        state.image_zoom = 1.0_f32;
    }

    let total_h = avail_h.max(160.0_f32);
    let avail_w = ui.available_width().max(200.0_f32);
    let fmt_tag = format_tag(rev);
    let fmt_tone = format_tone(fmt_tag, p);
    let rev_badge = rev.rev_badge();

    ui.allocate_ui_with_layout(
        vec2(avail_w, total_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(avail_w);
            ui.set_min_height(total_h);
            ui.spacing_mut().item_spacing.y = 5.0_f32;
            let inspector_bottom = ui.cursor().min.y + total_h;

            // Header strip (24px, height-bounded `egui::Sides`)
            let header_h = 24.0_f32;
            egui::Sides::new()
                .height(header_h)
                .spacing(6.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        paint_micro_inline_pill(ui, fmt_tag, fmt_tone, true, p);
                        let path_text = if compact {
                            rev.short_name()
                        } else {
                            rev.current.path.as_str()
                        };
                        let badge_reserve = measure_micro_pill_w(ui, &rev_badge, true) + 6.0_f32;
                        let path_cap = (ui.available_width() - badge_reserve).max(40.0_f32);
                        let lbl = paint_bounded_label(
                            ui,
                            RichText::new(path_text)
                                .size(if compact { 12.2_f32 } else { 13.0_f32 })
                                .strong()
                                .color(p.text),
                            path_cap,
                            header_h,
                        );
                        if compact || rev.current.path.len() > 36 {
                            lbl.on_hover_text(&rev.current.path);
                        }
                        paint_micro_inline_pill(ui, &rev_badge, p.muted, true, p);
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if let Some(res) = delta {
                            let cap = if compact { 2 } else { 3 };
                            for (txt, col) in res.chips.iter().take(cap).rev() {
                                paint_micro_inline_pill(ui, txt, *col, true, p);
                            }
                        } else if let Some(bd) = rev.byte_delta() {
                            let tone = if bd > 0 {
                                theme::GREEN
                            } else if bd < 0 {
                                theme::CORAL
                            } else {
                                p.muted
                            };
                            paint_micro_inline_pill(ui, &format_byte_delta(bd), tone, true, p);
                        }
                    },
                );

            // Subtle human headline sub-line for rich visual types
            let show_sub_headline = delta.is_some_and(|d| {
                !d.headline.trim().is_empty()
                    && !matches!(d.visual, DeltaVisual::SummaryOnly { .. })
            });
            if show_sub_headline {
                if let Some(res) = delta {
                    let sub_h = 16.0_f32;
                    ui.allocate_ui_with_layout(
                        vec2(avail_w, sub_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(avail_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&res.headline)
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&res.headline);
                        },
                    );
                }
            }

            let body_h = (inspector_bottom - ui.cursor().min.y).max(110.0_f32);

            match delta.map(|d| &d.visual) {
                Some(DeltaVisual::Kicad(kdiff)) => {
                    paint_kicad_inspector_body(
                        ui,
                        rev,
                        kdiff,
                        &mut state.kicad,
                        &mut state.filter,
                        &mut state.filter_cache,
                        body_h,
                        compact,
                        p,
                        dark,
                    );
                }
                Some(DeltaVisual::Image(img)) => {
                    paint_image_inspector_body(
                        ui,
                        rev,
                        img,
                        service,
                        state,
                        body_h,
                        compact,
                        p,
                        dark,
                    );
                }
                Some(DeltaVisual::Metrics(m)) => {
                    paint_metrics_inspector_body(
                        ui,
                        rev,
                        m,
                        &mut state.filter,
                        &mut state.filter_cache,
                        body_h,
                        compact,
                        p,
                        dark,
                    );
                }
                Some(DeltaVisual::Code(c)) => {
                    paint_code_inspector_body(
                        ui,
                        rev,
                        c,
                        &mut state.filter,
                        &mut state.filter_cache,
                        body_h,
                        compact,
                        p,
                        dark,
                    );
                }
                Some(DeltaVisual::Document(d)) => {
                    paint_document_inspector_body(
                        ui,
                        rev,
                        d,
                        &mut state.filter,
                        &mut state.filter_cache,
                        body_h,
                        compact,
                        p,
                        dark,
                    );
                }
                Some(DeltaVisual::Archive(a)) => {
                    paint_archive_inspector_body(
                        ui,
                        rev,
                        a,
                        &mut state.filter,
                        &mut state.filter_cache,
                        body_h,
                        compact,
                        p,
                    );
                }
                Some(DeltaVisual::SummaryOnly { detail }) => {
                    paint_summary_only_body(ui, rev, delta, detail, body_h, p, dark);
                }
                None => {
                    paint_loading_body(ui, rev, body_h, p, dark);
                }
            }
        },
    );
}

// ---------------------------------------------------------------------------
// Inspector Body 1: KiCad PCB & Schematic Interactive Diff
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_kicad_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    kdiff: &KicadDiff,
    kicad_state: &mut KicadDiffViewState,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let items = kdiff.items();
    let show_list = !compact && body_h >= 340.0_f32 && !items.is_empty();
    if !show_list {
        paint_kicad_diff_interactive(ui, kdiff, kicad_state, body_h);
        return;
    }

    let body_bottom = ui.cursor().min.y + body_h;
    let avail_w = ui.available_width().max(140.0_f32);
    let row_h = 22.0_f32;
    let row_gap = 2.0_f32;
    let hdr_h = 22.0_f32;
    // Size the changed-elements tray to fit small change counts tightly so the
    // KiCad PCB/Schematic diff viewport claims all remaining vertical canvas height.
    let visible_rows = items.len().clamp(1, 5) as f32;
    let ideal_rows_h = visible_rows * row_h + (visible_rows - 1.0_f32).max(0.0_f32) * row_gap;
    let list_overhead = hdr_h + 5.0_f32 + 8.0_f32;
    let max_list_h = (body_h * 0.32_f32).clamp(84.0_f32, 164.0_f32);
    let list_block_h = (list_overhead + ideal_rows_h)
        .min(max_list_h)
        .min((body_h - 185.0_f32).max(84.0_f32));
    let canvas_h = (body_h - list_block_h - 5.0_f32).max(180.0_f32);
    paint_kicad_diff_interactive(ui, kdiff, kicad_state, canvas_h);

    egui::Sides::new()
        .height(hdr_h)
        .spacing(8.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.label(
                    RichText::new(format!("CHANGED ELEMENTS ({})", items.len()))
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted),
                );
            },
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if items.len() > 8 || !filter.is_empty() {
                    paint_compact_filter_input(
                        ui,
                        filter,
                        ("kicad-items-filter", rev.id),
                        140.0_f32,
                        "Filter parts/nets…",
                        p,
                    );
                }
                if kdiff.changed_bbox().valid {
                    if mode_pill_btn(ui, "Zoom to changes", false, theme::GREEN, p, dark)
                        .clicked()
                    {
                        kicad_state.zoom_to_changes(kdiff);
                    }
                }
            },
        );

    let scroll_h = (body_bottom - ui.cursor().min.y - 8.0_f32).max(40.0_f32);
    let query = filter.trim().to_ascii_lowercase();
    if !cache.matches(rev.id, FilterCacheKind::Kicad, items.len(), &query) {
        cache.indices.clear();
        if query.is_empty() {
            cache.indices.extend(0..items.len());
        } else {
            for (idx, it) in items.iter().enumerate() {
                if contains_ascii_ci(&it.label, &query)
                    || contains_ascii_ci(&it.category, &query)
                    || contains_ascii_ci(&it.detail, &query)
                {
                    cache.indices.push(idx);
                }
            }
        }
        cache.key = Some((rev.id, FilterCacheKind::Kicad, items.len(), query));
    }

    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width((avail_w - 14.0_f32).max(120.0_f32));
            if cache.indices.is_empty() {
                ui.set_min_height(scroll_h);
                ui.add_space(4.0_f32);
                paint_calm_filter_notice(
                    ui,
                    "No changed elements match the active filter.",
                    filter,
                    p,
                );
                return;
            }
            ui.spacing_mut().item_spacing.y = row_gap;
            egui::ScrollArea::vertical()
                .id_salt(("delta-kicad-items", rev.id))
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show_rows(ui, row_h, cache.indices.len(), |ui, range| {
                    let row_w = ui.available_width().max(120.0_f32);
                    for vis_idx in range {
                        let orig_idx = cache.indices[vis_idx];
                        let item = &items[orig_idx];
                        let selected = kicad_state.selected_item == Some(orig_idx);
                        let tone = item.status.color();
                        let row_fill = if selected {
                            p.wash(tone)
                        } else if vis_idx % 2 == 1 {
                            p.panel.gamma_multiply(0.45_f32)
                        } else {
                            Color32::TRANSPARENT
                        };
                        let (r, resp) =
                            ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        let painter = ui.painter().with_clip_rect(r);
                        if row_fill != Color32::TRANSPARENT || resp.hovered() {
                            painter.rect_filled(
                                r,
                                CornerRadius::same(4),
                                if resp.hovered() && !selected {
                                    p.hover.gamma_multiply(0.5_f32)
                                } else {
                                    row_fill
                                },
                            );
                        }
                        let ink = p.ink_on(tone, p.field);
                        let sym_g = painter.layout_no_wrap(
                            item.status.symbol().to_owned(),
                            FontId::monospace(11.5_f32),
                            ink,
                        );
                        painter.galley(
                            pos2(r.left() + 6.0_f32, r.center().y - sym_g.size().y * 0.5_f32),
                            sym_g,
                            ink,
                        );
                        let cat_g = painter.layout_no_wrap(
                            item.category.clone(),
                            FontId::monospace(10.0_f32),
                            p.muted,
                        );
                        let cat_x = r.left() + 20.0_f32;
                        painter.galley(
                            pos2(cat_x, r.center().y - cat_g.size().y * 0.5_f32),
                            cat_g,
                            p.muted,
                        );
                        let lbl_x = r.left() + 92.0_f32;
                        let lbl_g = painter.layout_no_wrap(
                            item.label.clone(),
                            FontId::monospace(11.0_f32),
                            p.text,
                        );
                        let lbl_w = lbl_g.size().x;
                        painter.galley(
                            pos2(lbl_x, r.center().y - lbl_g.size().y * 0.5_f32),
                            lbl_g,
                            p.text,
                        );
                        let det_x = lbl_x + lbl_w + 10.0_f32;
                        if det_x + 24.0_f32 < r.right() {
                            let det_g = painter.layout_no_wrap(
                                item.detail.clone(),
                                FontId::proportional(11.0_f32),
                                p.muted,
                            );
                            painter.galley(
                                pos2(det_x, r.center().y - det_g.size().y * 0.5_f32),
                                det_g,
                                p.muted,
                            );
                        }
                        if resp.clicked() {
                            kicad_state.selected_item = Some(orig_idx);
                            if item.bbox.valid {
                                kicad_state.pending_focus_bbox = Some(item.bbox.expand(2.5));
                            }
                        }
                    }
                });
        });
}

// ---------------------------------------------------------------------------
// Inspector Body 2: Pro Image Visual Diff (Split · Wipe · Onion · Heat)
// ---------------------------------------------------------------------------

struct SharedImageFrame {
    frame_rect: Rect,
    before_rect: Rect,
    after_rect: Rect,
}

fn compute_shared_image_frame(
    stage: Rect,
    before_dims: Option<Vec2>,
    after_dims: Vec2,
    zoom: f32,
    pan: Vec2,
) -> SharedImageFrame {
    let aw = after_dims.x.max(1.0_f32);
    let ah = after_dims.y.max(1.0_f32);
    let (bw, bh) = before_dims.map_or((aw, ah), |d| (d.x.max(1.0_f32), d.y.max(1.0_f32)));
    let fw = bw.max(aw);
    let fh = bh.max(ah);
    let base_scale = (stage.width() / fw).min(stage.height() / fh).max(0.01_f32);
    let scale = base_scale * zoom.clamp(IMAGE_MIN_ZOOM, IMAGE_MAX_ZOOM);
    let center = stage.center() + pan;
    SharedImageFrame {
        frame_rect: Rect::from_center_size(center, vec2(fw * scale, fh * scale)),
        before_rect: Rect::from_center_size(center, vec2(bw * scale, bh * scale)),
        after_rect: Rect::from_center_size(center, vec2(aw * scale, ah * scale)),
    }
}

fn apply_image_scroll_zoom(
    ui: &Ui,
    hovered: bool,
    pointer_over_hud: bool,
    stage_center: egui::Pos2,
    zoom: &mut f32,
    pan: &mut Vec2,
) {
    if !hovered || pointer_over_hud {
        return;
    }
    let (zoom_delta, scroll_y, pointer_pos) =
        ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y, i.pointer.hover_pos()));
    let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
        zoom_delta
    } else if scroll_y.abs() > 0.01_f32 {
        (scroll_y * 0.003_f32).exp()
    } else {
        1.0_f32
    };
    if (factor - 1.0_f32).abs() <= 1e-4_f32 {
        return;
    }
    let old_zoom = zoom.clamp(IMAGE_MIN_ZOOM, IMAGE_MAX_ZOOM);
    let new_zoom = (old_zoom * factor).clamp(IMAGE_MIN_ZOOM, IMAGE_MAX_ZOOM);
    if (new_zoom - old_zoom).abs() <= 1e-5_f32 {
        return;
    }
    let ratio = new_zoom / old_zoom;
    let anchor = pointer_pos.map_or(Vec2::ZERO, |pos| pos - stage_center);
    *pan = anchor - (anchor - *pan) * ratio;
    *zoom = new_zoom;
}

#[allow(clippy::too_many_arguments)]
fn paint_image_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    img: &ImageDeltaData,
    service: &mut DeltaService,
    state: &mut DeltaInspectorState,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let canvas_h = body_h.max(110.0_f32);
    let avail_w = ui.available_width().max(140.0_f32);

    let after_id = format!("delta-img:{}:after", rev.current.blob_digest);
    let after_tex = service.get_or_upload_texture(ui.ctx(), &after_id, &img.after_rgba);

    let before_tex = img.before_rgba.as_ref().and_then(|b_img| {
        let prev_tag = rev
            .previous
            .as_ref()
            .map_or("prev", |s| s.blob_digest.as_str());
        let before_id = format!("delta-img:{prev_tag}:before");
        service.get_or_upload_texture(ui.ctx(), &before_id, b_img)
    });

    let after_dims = vec2(img.after_size[0].max(1) as f32, img.after_size[1].max(1) as f32);
    let before_dims = img
        .before_size
        .map(|bs| vec2(bs[0].max(1) as f32, bs[1].max(1) as f32))
        .or_else(|| before_tex.as_ref().map(|t| t.size_vec2()));
    let dims_changed = img.before_size.is_some_and(|bs| bs != img.after_size);
    let dims_callout = img.before_size.filter(|&bs| bs != img.after_size).map(|bs| {
        format!(
            "{}×{} → {}×{}",
            bs[0], bs[1], img.after_size[0], img.after_size[1]
        )
    });

    let popup_open = egui::Popup::is_any_open(ui.ctx());
    let (pointer_pos, press_origin, primary_down) = ui.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.press_origin(),
            i.pointer.primary_down(),
        )
    });
    if !primary_down {
        state.wipe_dragging = false;
    }
    let hud_contains = |pos: egui::Pos2| {
        state
            .prev_image_hud_rect
            .is_some_and(|r| r.expand(3.0_f32).contains(pos))
    };
    let pointer_over_hud = popup_open || pointer_pos.is_some_and(hud_contains);
    let press_in_hud = popup_open || press_origin.is_some_and(hud_contains);

    let outer_well: Rect;

    match state.image_mode {
        ImageDiffMode::SideBySide => {
            let gap = 6.0_f32;
            let half_w = ((avail_w - gap) * 0.5_f32).max(68.0_f32);
            let group_resp = ui.allocate_ui_with_layout(
                vec2(avail_w, canvas_h),
                egui::Layout::left_to_right(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let left_resp = paint_sync_split_well(
                        ui,
                        vec2(half_w, canvas_h),
                        before_tex.as_ref(),
                        before_dims,
                        after_dims,
                        true,
                        "BEFORE",
                        theme::CORAL,
                        "No prior revision",
                        state.image_zoom,
                        state.image_pan,
                        p,
                        dark,
                    );
                    let right_resp = paint_sync_split_well(
                        ui,
                        vec2(half_w, canvas_h),
                        after_tex.as_ref(),
                        before_dims,
                        after_dims,
                        false,
                        "AFTER",
                        theme::GREEN,
                        "Preparing preview…",
                        state.image_zoom,
                        state.image_pan,
                        p,
                        dark,
                    );
                    (left_resp, right_resp)
                },
            );
            outer_well = group_resp.response.rect;
            let (left_resp, right_resp) = group_resp.inner;
            let any_hovered = left_resp.hovered() || right_resp.hovered();
            let any_dragged = (left_resp.dragged() || right_resp.dragged()) && !press_in_hud;
            let any_dbl = (left_resp.double_clicked() || right_resp.double_clicked()) && !press_in_hud;

            if any_dbl {
                state.image_zoom = 1.0_f32;
                state.image_pan = Vec2::ZERO;
            }
            if any_dragged {
                state.image_pan += ui.input(|i| i.pointer.delta());
            }
            let active_stage_center = if left_resp.hovered() {
                left_resp.rect.shrink(6.0_f32).center()
            } else {
                right_resp.rect.shrink(6.0_f32).center()
            };
            apply_image_scroll_zoom(
                ui,
                any_hovered,
                pointer_over_hud,
                active_stage_center,
                &mut state.image_zoom,
                &mut state.image_pan,
            );
            if any_dragged {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if any_hovered && !pointer_over_hud {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
        }
        ImageDiffMode::Wipe => {
            let (well, resp) =
                ui.allocate_exact_size(vec2(avail_w, canvas_h), Sense::click_and_drag());
            outer_well = well;
            let painter = ui.painter().with_clip_rect(well);
            painter.rect(
                well,
                CornerRadius::same(6),
                p.plinth,
                Stroke::new(0.9_f32, p.border),
                StrokeKind::Inside,
            );

            let stage = well.shrink2(vec2(6.0_f32, 6.0_f32));
            if let Some(ref a_tex) = after_tex {
                let frame = compute_shared_image_frame(
                    stage,
                    before_dims,
                    after_dims,
                    state.image_zoom,
                    state.image_pan,
                );
                let wipe_bounds = {
                    let vis = frame.frame_rect.intersect(well.shrink(4.0_f32));
                    if vis.width() >= 28.0_f32 {
                        vis
                    } else {
                        well.shrink(8.0_f32)
                    }
                };
                let split_x_pre = wipe_bounds.left()
                    + wipe_bounds.width() * state.wipe_pos.clamp(0.03_f32, 0.97_f32);

                if let Some(ref b_tex) = before_tex {
                    let near_rail = |pos: egui::Pos2| {
                        (pos.x - split_x_pre).abs() <= 18.0_f32 && well.contains(pos)
                    };
                    if resp.double_clicked() && !press_in_hud {
                        state.wipe_pos = 0.5_f32;
                        state.image_zoom = 1.0_f32;
                        state.image_pan = Vec2::ZERO;
                        state.wipe_dragging = false;
                    }
                    if resp.drag_started() && !press_in_hud {
                        let start_pos = press_origin.or(pointer_pos);
                        state.wipe_dragging = start_pos.is_some_and(near_rail);
                    }
                    if !press_in_hud {
                        if state.wipe_dragging && resp.dragged() {
                            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                let ratio = (pos.x - wipe_bounds.left())
                                    / wipe_bounds.width().max(1.0_f32);
                                state.wipe_pos = ratio.clamp(0.03_f32, 0.97_f32);
                            }
                        } else if resp.dragged() {
                            state.image_pan += ui.input(|i| i.pointer.delta());
                        } else if resp.clicked() {
                            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                if !hud_contains(pos) {
                                    let ratio = (pos.x - wipe_bounds.left())
                                        / wipe_bounds.width().max(1.0_f32);
                                    state.wipe_pos = ratio.clamp(0.03_f32, 0.97_f32);
                                }
                            }
                        }
                    }
                    apply_image_scroll_zoom(
                        ui,
                        resp.hovered(),
                        pointer_over_hud,
                        stage.center(),
                        &mut state.image_zoom,
                        &mut state.image_pan,
                    );

                    let cursor = if state.wipe_dragging
                        || (resp.hovered()
                            && !pointer_over_hud
                            && pointer_pos.is_some_and(near_rail))
                    {
                        Some(CursorIcon::ResizeHorizontal)
                    } else if resp.dragged() && !press_in_hud {
                        Some(CursorIcon::Grabbing)
                    } else if resp.hovered() && !pointer_over_hud {
                        Some(CursorIcon::Grab)
                    } else {
                        None
                    };
                    if let Some(c) = cursor {
                        ui.ctx().set_cursor_icon(c);
                    }

                    // Recompute frame after zoom/pan/wipe updates for zero-lag painting.
                    let frame = compute_shared_image_frame(
                        stage,
                        before_dims,
                        after_dims,
                        state.image_zoom,
                        state.image_pan,
                    );
                    let wipe_bounds = {
                        let vis = frame.frame_rect.intersect(well.shrink(4.0_f32));
                        if vis.width() >= 28.0_f32 {
                            vis
                        } else {
                            well.shrink(8.0_f32)
                        }
                    };
                    let split_x = wipe_bounds.left()
                        + wipe_bounds.width() * state.wipe_pos.clamp(0.03_f32, 0.97_f32);
                    let left_clip = Rect::from_min_max(well.min, pos2(split_x, well.bottom()));
                    let right_clip = Rect::from_min_max(pos2(split_x, well.top()), well.max);

                    // Left side: BEFORE in its native aspect-preserving rect inside shared frame
                    {
                        let lp = painter.with_clip_rect(left_clip);
                        paint_checkerboard(&lp, frame.before_rect, dark, 8.0_f32);
                        lp.image(b_tex.id(), frame.before_rect, UV_FULL, Color32::WHITE);
                        lp.rect_stroke(
                            frame.before_rect,
                            CornerRadius::ZERO,
                            Stroke::new(0.75_f32, p.hairline),
                            StrokeKind::Outside,
                        );
                    }
                    // Right side: AFTER in its native aspect-preserving rect inside shared frame
                    {
                        let rp = painter.with_clip_rect(right_clip);
                        paint_checkerboard(&rp, frame.after_rect, dark, 8.0_f32);
                        rp.image(a_tex.id(), frame.after_rect, UV_FULL, Color32::WHITE);
                        rp.rect_stroke(
                            frame.after_rect,
                            CornerRadius::ZERO,
                            Stroke::new(0.75_f32, p.hairline),
                            StrokeKind::Outside,
                        );
                    }

                    // Crisp curtain divider rail with subtle shadow halo + tactile `◀▶` handle
                    let rail_top = pos2(split_x, well.top() + 3.0_f32);
                    let rail_bot = pos2(split_x, well.bottom() - 3.0_f32);
                    painter.line_segment(
                        [rail_top, rail_bot],
                        Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(10, 12, 14, 138)),
                    );
                    let rail_col = if dark {
                        Color32::from_rgb(245, 242, 234)
                    } else {
                        Color32::from_rgb(36, 35, 32)
                    };
                    let handle_accent = if state.wipe_dragging {
                        p.ink_on(p.accent, p.plinth)
                    } else {
                        rail_col
                    };
                    painter.line_segment([rail_top, rail_bot], Stroke::new(1.5_f32, handle_accent));

                    let handle_c = pos2(split_x, well.center().y);
                    let handle_r = Rect::from_center_size(handle_c, vec2(28.0_f32, 20.0_f32));
                    let handle_fill = if dark {
                        Color32::from_rgba_unmultiplied(22, 25, 29, 238)
                    } else {
                        Color32::from_rgba_unmultiplied(253, 251, 246, 244)
                    };
                    painter.rect(
                        handle_r,
                        CornerRadius::same(10),
                        handle_fill,
                        Stroke::new(1.15_f32, handle_accent),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        handle_c,
                        Align2::CENTER_CENTER,
                        "◀▶",
                        FontId::proportional(9.5_f32),
                        handle_accent,
                    );

                    // Top corner micro-tags (clear of bottom-center glass mode pill)
                    let chip_box = well.shrink(8.0_f32);
                    paint_corner_pill_tl(&painter, chip_box, "BEFORE", theme::CORAL, p, dark);
                    paint_corner_pill_tr(&painter, chip_box, "AFTER", theme::GREEN, p, dark);
                } else {
                    if resp.double_clicked() && !press_in_hud {
                        state.image_zoom = 1.0_f32;
                        state.image_pan = Vec2::ZERO;
                    }
                    if resp.dragged() && !press_in_hud {
                        state.image_pan += ui.input(|i| i.pointer.delta());
                    }
                    apply_image_scroll_zoom(
                        ui,
                        resp.hovered(),
                        pointer_over_hud,
                        stage.center(),
                        &mut state.image_zoom,
                        &mut state.image_pan,
                    );
                    let frame = compute_shared_image_frame(
                        stage,
                        None,
                        after_dims,
                        state.image_zoom,
                        state.image_pan,
                    );
                    paint_checkerboard(&painter, frame.after_rect, dark, 8.0_f32);
                    painter.image(a_tex.id(), frame.after_rect, UV_FULL, Color32::WHITE);
                    let chip_box = well.shrink(8.0_f32);
                    paint_corner_pill_tl(
                        &painter,
                        chip_box,
                        "No prior revision",
                        p.muted,
                        p,
                        dark,
                    );
                    paint_corner_pill_tr(&painter, chip_box, "NEW", theme::GREEN, p, dark);
                }
            } else {
                painter.text(
                    well.center(),
                    Align2::CENTER_CENTER,
                    "Preparing image preview…",
                    FontId::proportional(11.5_f32),
                    p.muted,
                );
            }
        }
        ImageDiffMode::Onion => {
            let (well, resp) =
                ui.allocate_exact_size(vec2(avail_w, canvas_h), Sense::click_and_drag());
            outer_well = well;
            let painter = ui.painter().with_clip_rect(well);
            painter.rect(
                well,
                CornerRadius::same(6),
                p.plinth,
                Stroke::new(0.9_f32, p.border),
                StrokeKind::Inside,
            );

            let stage = well.shrink(6.0_f32);
            if resp.double_clicked() && !press_in_hud {
                state.image_zoom = 1.0_f32;
                state.image_pan = Vec2::ZERO;
            }
            if resp.dragged() && !press_in_hud {
                state.image_pan += ui.input(|i| i.pointer.delta());
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if resp.hovered() && !pointer_over_hud {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            apply_image_scroll_zoom(
                ui,
                resp.hovered(),
                pointer_over_hud,
                stage.center(),
                &mut state.image_zoom,
                &mut state.image_pan,
            );

            if let Some(ref a_tex) = after_tex {
                let frame = compute_shared_image_frame(
                    stage,
                    before_dims,
                    after_dims,
                    state.image_zoom,
                    state.image_pan,
                );
                let union_rect = if before_tex.is_some() {
                    frame.before_rect.union(frame.after_rect)
                } else {
                    frame.after_rect
                };
                paint_checkerboard(&painter, union_rect, dark, 8.0_f32);

                if let Some(ref b_tex) = before_tex {
                    painter.image(b_tex.id(), frame.before_rect, UV_FULL, Color32::WHITE);
                    let alpha_u8 = (state.onion_alpha.clamp(0.0_f32, 1.0_f32) * 255.0_f32)
                        .round() as u8;
                    if alpha_u8 > 0 {
                        painter.image(
                            a_tex.id(),
                            frame.after_rect,
                            UV_FULL,
                            Color32::from_white_alpha(alpha_u8),
                        );
                    }
                    painter.rect_stroke(
                        union_rect,
                        CornerRadius::ZERO,
                        Stroke::new(0.75_f32, p.hairline),
                        StrokeKind::Outside,
                    );
                    let chip_box = well.shrink(8.0_f32);
                    let pct = (state.onion_alpha.clamp(0.0_f32, 1.0_f32) * 100.0_f32).round() as u8;
                    paint_corner_pill_tl(&painter, chip_box, "BEFORE", theme::CORAL, p, dark);
                    paint_corner_pill_tr(
                        &painter,
                        chip_box,
                        &format!("AFTER {pct}%"),
                        theme::GREEN,
                        p,
                        dark,
                    );
                } else {
                    painter.image(a_tex.id(), frame.after_rect, UV_FULL, Color32::WHITE);
                    let chip_box = well.shrink(8.0_f32);
                    paint_corner_pill_tl(
                        &painter,
                        chip_box,
                        "No prior revision",
                        p.muted,
                        p,
                        dark,
                    );
                    paint_corner_pill_tr(&painter, chip_box, "NEW", theme::GREEN, p, dark);
                }
            } else {
                painter.text(
                    well.center(),
                    Align2::CENTER_CENTER,
                    "Preparing onion-skin preview…",
                    FontId::proportional(11.5_f32),
                    p.muted,
                );
            }
        }
        ImageDiffMode::Heatmap => {
            let (well, resp) =
                ui.allocate_exact_size(vec2(avail_w, canvas_h), Sense::click_and_drag());
            outer_well = well;
            let painter = ui.painter().with_clip_rect(well);
            painter.rect(
                well,
                CornerRadius::same(6),
                p.plinth,
                Stroke::new(0.9_f32, p.border),
                StrokeKind::Inside,
            );

            let stage = well.shrink(6.0_f32);
            if resp.double_clicked() && !press_in_hud {
                state.image_zoom = 1.0_f32;
                state.image_pan = Vec2::ZERO;
            }
            if resp.dragged() && !press_in_hud {
                state.image_pan += ui.input(|i| i.pointer.delta());
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if resp.hovered() && !pointer_over_hud {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            apply_image_scroll_zoom(
                ui,
                resp.hovered(),
                pointer_over_hud,
                stage.center(),
                &mut state.image_zoom,
                &mut state.image_pan,
            );

            let heat_img = if dark {
                img.heatmap_rgba.as_ref()
            } else {
                img.heatmap_light_rgba
                    .as_ref()
                    .or(img.heatmap_rgba.as_ref())
            };
            let heat_tex = heat_img.and_then(|h_img| {
                let prev_tag = rev
                    .previous
                    .as_ref()
                    .map_or("none", |s| s.blob_digest.as_str());
                let theme_tag = if dark { "heat-dark" } else { "heat-light" };
                let heat_id = format!(
                    "delta-img:{prev_tag}:{}:{theme_tag}",
                    rev.current.blob_digest
                );
                service.get_or_upload_texture(ui.ctx(), &heat_id, h_img)
            });
            let display_tex = heat_tex.as_ref().or(after_tex.as_ref());

            if let Some(tex) = display_tex {
                let frame = compute_shared_image_frame(
                    stage,
                    None,
                    after_dims,
                    state.image_zoom,
                    state.image_pan,
                );
                let img_rect = frame.after_rect;
                paint_checkerboard(&painter, img_rect, dark, 8.0_f32);
                painter.image(tex.id(), img_rect, UV_FULL, Color32::WHITE);
                painter.rect_stroke(
                    img_rect,
                    CornerRadius::ZERO,
                    Stroke::new(0.75_f32, p.hairline),
                    StrokeKind::Outside,
                );

                // Theme-calibrated changed bounding box overlay using `p.ink_on(p.amber, fill)`
                if let Some([x0, y0, x1, y1]) = img.changed_bbox_norm {
                    if x1 > x0 && y1 > y0 {
                        let bx0 = img_rect.left() + img_rect.width() * x0.clamp(0.0_f32, 1.0_f32);
                        let by0 = img_rect.top() + img_rect.height() * y0.clamp(0.0_f32, 1.0_f32);
                        let bx1 = img_rect.left() + img_rect.width() * x1.clamp(0.0_f32, 1.0_f32);
                        let by1 = img_rect.top() + img_rect.height() * y1.clamp(0.0_f32, 1.0_f32);
                        let br = Rect::from_min_max(pos2(bx0, by0), pos2(bx1, by1)).expand(2.0_f32);
                        let bbox_col = p.ink_on(p.amber, p.plinth);
                        painter.rect_stroke(
                            br.expand(1.5_f32),
                            CornerRadius::same(4),
                            Stroke::new(3.0_f32, bbox_col.gamma_multiply(if dark { 0.30_f32 } else { 0.22_f32 })),
                            StrokeKind::Outside,
                        );
                        painter.rect_stroke(
                            br,
                            CornerRadius::same(3),
                            Stroke::new(1.5_f32, bbox_col),
                            StrokeKind::Inside,
                        );
                    }
                }

                let chip_box = well.shrink(8.0_f32);
                let badge = match img.changed_pct {
                    Some(pct) => format!("Δ {pct:.1}% changed"),
                    None => "Initial image · no prior diff".to_owned(),
                };
                paint_corner_pill_tl(&painter, chip_box, &badge, p.amber, p, dark);
                if !compact && heat_img.is_some() {
                    paint_corner_pill_tr(
                        &painter,
                        chip_box,
                        "Emerald + · Coral −",
                        theme::GREEN,
                        p,
                        dark,
                    );
                }
            } else {
                painter.text(
                    well.center(),
                    Align2::CENTER_CENTER,
                    "Preparing heatmap preview…",
                    FontId::proportional(11.5_f32),
                    p.muted,
                );
            }
        }
    }

    // Subtle dimension-change callout pill when before & after have different canvas sizes.
    if dims_changed {
        if let Some(ref callout) = dims_callout {
            let painter = ui.painter().with_clip_rect(outer_well);
            paint_corner_pill_tc(
                &painter,
                outer_well.shrink(8.0_f32),
                callout,
                p.amber,
                p,
                dark,
            );
        }
    }

    // Floating glass bottom-center mode pill (`Split · Wipe · Onion · Heat` + Onion slider + Zoom reset).
    paint_floating_image_mode_hud(ui, rev.id, outer_well, state, compact, p, dark);
}

#[allow(clippy::too_many_arguments)]
fn paint_sync_split_well(
    ui: &mut Ui,
    size: Vec2,
    tex: Option<&egui::TextureHandle>,
    before_dims: Option<Vec2>,
    after_dims: Vec2,
    is_before: bool,
    label: &str,
    tone: Color32,
    empty_msg: &str,
    zoom: f32,
    pan: Vec2,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let (well, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(well);
    painter.rect(
        well,
        CornerRadius::same(6),
        p.plinth,
        Stroke::new(0.9_f32, p.border),
        StrokeKind::Inside,
    );

    if let Some(t) = tex {
        let stage = well.shrink(5.0_f32);
        let frame = compute_shared_image_frame(stage, before_dims, after_dims, zoom, pan);
        let img_rect = if is_before {
            frame.before_rect
        } else {
            frame.after_rect
        };
        paint_checkerboard(&painter, img_rect, dark, 7.0_f32);
        painter.image(t.id(), img_rect, UV_FULL, Color32::WHITE);
        painter.rect_stroke(
            img_rect,
            CornerRadius::ZERO,
            Stroke::new(0.7_f32, p.hairline),
            StrokeKind::Outside,
        );
    } else {
        painter.text(
            well.center(),
            Align2::CENTER_CENTER,
            empty_msg,
            FontId::proportional(11.0_f32),
            p.muted,
        );
    }
    paint_corner_pill_tl(&painter, well.shrink(6.0_f32), label, tone, p, dark);
    resp
}

fn paint_floating_image_mode_hud(
    ui: &mut Ui,
    rev_id: u64,
    outer_well: Rect,
    state: &mut DeltaInspectorState,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    if outer_well.width() < 150.0_f32 || outer_well.height() < 64.0_f32 {
        state.prev_image_hud_rect = None;
        return;
    }

    let (glass_bg, glass_border, glass_text, glass_muted, glass_accent, glass_active_bg, glass_hover_bg) =
        if dark {
            (
                Color32::from_rgba_unmultiplied(18, 20, 24, 228),
                Color32::from_rgba_unmultiplied(92, 96, 106, 178),
                Color32::from_rgb(240, 237, 230),
                Color32::from_rgb(168, 170, 176),
                p.ink_on(p.accent, Color32::from_rgb(18, 20, 24)),
                Color32::from_rgba_unmultiplied(244, 174, 139, 36),
                Color32::from_rgba_unmultiplied(255, 252, 246, 22),
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(251, 249, 244, 238),
                Color32::from_rgba_unmultiplied(178, 173, 162, 205),
                Color32::from_rgb(32, 33, 30),
                Color32::from_rgb(92, 93, 86),
                p.ink_on(p.accent, Color32::from_rgb(251, 249, 244)),
                Color32::from_rgba_unmultiplied(144, 63, 41, 26),
                Color32::from_rgba_unmultiplied(32, 30, 26, 16),
            )
        };

    let show_onion = state.image_mode == ImageDiffMode::Onion;
    let is_transformed = (state.image_zoom - 1.0_f32).abs() > 0.02_f32
        || state.image_pan.length_sq() > 9.0_f32;
    let hud_key = (state.image_mode, is_transformed);
    let max_hud_w = (outer_well.width() - 12.0_f32).max(120.0_f32);
    let est_w = state
        .prev_image_hud_rect
        .filter(|_| state.prev_image_hud_key == Some(hud_key))
        .map(|r| r.width())
        .unwrap_or_else(|| {
            let base = if compact { 182.0_f32 } else { 196.0_f32 };
            base + if show_onion { 108.0_f32 } else { 0.0_f32 }
                + if is_transformed { 52.0_f32 } else { 0.0_f32 }
        })
        .min(max_hud_w);
    let hud_h = 28.0_f32;
    let left = (outer_well.center().x - est_w * 0.5_f32)
        .clamp(outer_well.left() + 6.0_f32, (outer_well.right() - 6.0_f32 - est_w).max(outer_well.left() + 6.0_f32));
    let bottom = (outer_well.bottom() - 8.0_f32).max(outer_well.top() + hud_h + 4.0_f32);
    let hud_max = Rect::from_min_max(
        pos2(left, bottom - hud_h),
        pos2((outer_well.right() - 6.0_f32).max(left + 120.0_f32), bottom),
    );

    let hud_resp = ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(("delta-img-glass-hud", rev_id))
            .max_rect(hud_max)
            .layout(egui::Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(outer_well.intersect(ui.clip_rect()));
            {
                let w = &mut ui.visuals_mut().widgets;
                w.hovered.weak_bg_fill = glass_hover_bg;
                w.hovered.bg_fill = glass_hover_bg;
                w.hovered.bg_stroke = Stroke::NONE;
                w.active.weak_bg_fill = glass_active_bg;
                w.active.bg_fill = glass_active_bg;
                w.active.bg_stroke = Stroke::NONE;
            }
            egui::Frame::new()
                .fill(glass_bg)
                .stroke(Stroke::new(0.95_f32, glass_border))
                .corner_radius(CornerRadius::same(13))
                .shadow(p.elevated_shadow())
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.set_height(20.0_f32);
                    ui.spacing_mut().item_spacing = vec2(2.0_f32, 0.0_f32);
                    ui.spacing_mut().button_padding = vec2(6.0_f32, 1.0_f32);

                    let modes = [
                        (ImageDiffMode::SideBySide, "Split", "Synchronized side-by-side comparison"),
                        (ImageDiffMode::Wipe, "Wipe", "Interactive curtain wipe (Before ↔ After)"),
                        (ImageDiffMode::Onion, "Onion", "Onion-skin opacity blend (0%–100%)"),
                        (ImageDiffMode::Heatmap, "Heat", "Theme-calibrated pixel delta heatmap"),
                    ];
                    for (mode, label, tip) in modes {
                        let active = state.image_mode == mode;
                        let fill = if active {
                            glass_active_bg
                        } else {
                            Color32::TRANSPARENT
                        };
                        let fg = if active { glass_accent } else { glass_muted };
                        let mut rt = RichText::new(label).monospace().size(10.0_f32).color(fg);
                        if active {
                            rt = rt.strong();
                        }
                        if ui
                            .add(
                                egui::Button::new(rt)
                                    .fill(fill)
                                    .stroke(if active {
                                        Stroke::new(0.8_f32, glass_accent.gamma_multiply(0.55_f32))
                                    } else {
                                        Stroke::NONE
                                    })
                                    .corner_radius(CornerRadius::same(9))
                                    .min_size(vec2(0.0_f32, 19.0_f32))
                                    .wrap_mode(TextWrapMode::Extend),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tip)
                            .clicked()
                        {
                            state.image_mode = mode;
                        }
                    }

                    if show_onion && outer_well.width() >= 250.0_f32 {
                        paint_glass_hud_divider(ui, glass_border);
                        let slider_w = if compact { 54.0_f32 } else { 76.0_f32 };
                        paint_onion_opacity_slider(
                            ui,
                            ("delta-onion-alpha", rev_id),
                            &mut state.onion_alpha,
                            slider_w,
                            glass_accent,
                            glass_border,
                            glass_bg,
                        );
                        let pct = (state.onion_alpha.clamp(0.0_f32, 1.0_f32) * 100.0_f32).round() as u8;
                        ui.label(
                            RichText::new(format!("{pct:>3}%"))
                                .monospace()
                                .size(9.5_f32)
                                .color(glass_text),
                        );
                    }

                    if is_transformed {
                        paint_glass_hud_divider(ui, glass_border);
                        let z_pct = (state.image_zoom * 100.0_f32).round() as i32;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{z_pct}%"))
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(glass_accent),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(vec2(0.0_f32, 19.0_f32))
                                .wrap_mode(TextWrapMode::Extend),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Reset zoom & pan to Fit (or double-click canvas)")
                            .clicked()
                        {
                            state.image_zoom = 1.0_f32;
                            state.image_pan = Vec2::ZERO;
                        }
                    }
                })
                .response
        },
    );

    let pill_rect = hud_resp.inner.rect;
    // Top specular glass catchlight
    if pill_rect.width() > 24.0_f32 {
        ui.painter().line_segment(
            [
                pos2(pill_rect.left() + 10.0_f32, pill_rect.top() + 1.0_f32),
                pos2(pill_rect.right() - 10.0_f32, pill_rect.top() + 1.0_f32),
            ],
            Stroke::new(0.8_f32, p.specular),
        );
    }
    state.prev_image_hud_rect = Some(pill_rect);
    state.prev_image_hud_key = Some(hud_key);
}

fn paint_glass_hud_divider(ui: &mut Ui, border: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(5.0_f32, 14.0_f32), Sense::hover());
    ui.painter().line_segment(
        [pos2(r.center().x, r.top() + 1.0_f32), pos2(r.center().x, r.bottom() - 1.0_f32)],
        Stroke::new(0.85_f32, border.gamma_multiply(0.65_f32)),
    );
}

fn paint_onion_opacity_slider(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    alpha: &mut f32,
    width: f32,
    accent: Color32,
    border: Color32,
    knob_bg: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0_f32), Sense::hover());
    let resp = ui
        .interact(rect, ui.id().with(id_salt), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
        .on_hover_text("Drag to blend Before (0%) ↔ After (100%)");
    let pad = 5.0_f32;
    let x0 = rect.left() + pad;
    let x1 = (rect.right() - pad).max(x0 + 1.0_f32);
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            *alpha = ((pos.x - x0) / (x1 - x0)).clamp(0.0_f32, 1.0_f32);
        }
    }
    let t = alpha.clamp(0.0_f32, 1.0_f32);
    let cy = rect.center().y;
    let track = Rect::from_min_max(pos2(x0, cy - 2.0_f32), pos2(x1, cy + 2.0_f32));
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(2), border.gamma_multiply(0.45_f32));
    let fill_x = x0 + (x1 - x0) * t;
    let filled = Rect::from_min_max(pos2(x0, cy - 2.0_f32), pos2(fill_x, cy + 2.0_f32));
    painter.rect_filled(filled, CornerRadius::same(2), accent);
    let knob_r = if resp.dragged() { 5.2_f32 } else { 4.4_f32 };
    let knob_c = pos2(fill_x, cy);
    painter.circle_filled(knob_c, knob_r, knob_bg);
    painter.circle_stroke(knob_c, knob_r, Stroke::new(1.4_f32, accent));
}

// ---------------------------------------------------------------------------
// Inspector Body 3: Structured Metrics Visual Delta Cards (Virtualized)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_metrics_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    m: &MetricsDeltaData,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let body_bottom = ui.cursor().min.y + body_h;
    let bar_h = 22.0_f32;
    egui::Sides::new()
        .height(bar_h)
        .spacing(6.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let mut meta = format!(
                    "{} · +{} ~{} −{}",
                    m.format_label, m.added_keys, m.modified_keys, m.removed_keys
                );
                if let Some((r0, r1)) = m.row_delta {
                    meta.push_str(&format!(" · {r0}→{r1} rows"));
                }
                ui.add(
                    egui::Label::new(RichText::new(meta).monospace().size(10.0_f32).color(p.muted))
                        .truncate(),
                );
            },
            |ui| {
                if m.rows.len() > 6 || !filter.is_empty() {
                    paint_compact_filter_input(
                        ui,
                        filter,
                        ("delta-metrics-filter", rev.id),
                        if compact { 104.0_f32 } else { 156.0_f32 },
                        "Filter keys…",
                        p,
                    );
                }
            },
        );

    let scroll_h = (body_bottom - ui.cursor().min.y).max(80.0_f32);
    let query = filter.trim().to_ascii_lowercase();
    if !cache.matches(rev.id, FilterCacheKind::Metrics, m.rows.len(), &query) {
        cache.indices.clear();
        if query.is_empty() {
            cache.indices.extend(0..m.rows.len());
        } else {
            for (idx, r) in m.rows.iter().enumerate() {
                if contains_ascii_ci(&r.key, &query)
                    || contains_ascii_ci(&r.before, &query)
                    || contains_ascii_ci(&r.after, &query)
                {
                    cache.indices.push(idx);
                }
            }
        }
        cache.key = Some((rev.id, FilterCacheKind::Metrics, m.rows.len(), query));
    }

    if cache.indices.is_empty() {
        let msg = if m.rows.is_empty() {
            "No structured key changes detected."
        } else {
            "No metrics match the active filter."
        };
        if m.rows.is_empty() {
            paint_calm_notice(ui, msg, p);
        } else {
            paint_calm_filter_notice(ui, msg, filter, p);
        }
        return;
    }

    let card_h = if compact { 66.0_f32 } else { 70.0_f32 };
    let row_gap = 5.0_f32;
    let row_pitch = card_h + row_gap;

    ui.spacing_mut().item_spacing.y = 0.0_f32;
    egui::ScrollArea::vertical()
        .id_salt(("delta-metrics-scroll", rev.id))
        .min_scrolled_height(scroll_h)
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show_rows(ui, row_pitch, cache.indices.len(), |ui, range| {
            let inner_w = ui.available_width().max(140.0_f32);
            ui.set_width(inner_w);
            ui.spacing_mut().item_spacing.y = 0.0_f32;

            for vis_idx in range {
                let orig_idx = cache.indices[vis_idx];
                let row = &m.rows[orig_idx];
                let (slot_rect, _) =
                    ui.allocate_exact_size(vec2(inner_w, row_pitch), Sense::hover());
                let card_rect = Rect::from_min_size(slot_rect.min, vec2(inner_w, card_h));
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("delta-metric-row", rev.id, orig_idx))
                        .max_rect(card_rect)
                        .layout(egui::Layout::top_down(Align::Min)),
                    |ui| {
                        ui.set_clip_rect(card_rect.intersect(ui.clip_rect()));
                        paint_metric_delta_row(ui, row, inner_w, card_h, compact, p, dark);
                    },
                );
            }
        });
}

fn paint_metric_delta_row(
    ui: &mut Ui,
    row: &MetricDeltaRow,
    avail_w: f32,
    card_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let is_numeric = row.numeric_before.is_some() || row.numeric_after.is_some();
    let tone = metric_row_tone(row, p);
    let inner_h = (card_h - 12.0_f32).max(40.0_f32);

    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.8_f32, p.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let w = (avail_w - 18.0_f32).max(120.0_f32);
            ui.set_width(w);
            ui.set_min_height(inner_h);
            ui.set_max_height(inner_h);
            ui.spacing_mut().item_spacing.y = 3.0_f32;

            if is_numeric {
                // Row 1: key path | delta badge
                let delta_badge = format_metric_delta_badge(row);
                egui::Sides::new()
                    .height(17.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&row.key)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&row.key);
                        },
                        |ui| {
                            paint_micro_inline_pill(ui, &delta_badge, tone, true, p);
                        },
                    );

                // Row 2: before → after numeric readout
                let before_s = row
                    .numeric_before
                    .map(format_compact_number)
                    .unwrap_or_else(|| "∅".to_owned());
                let after_s = row
                    .numeric_after
                    .map(format_compact_number)
                    .unwrap_or_else(|| "∅".to_owned());
                let ink = p.ink_on(tone, p.field);
                ui.allocate_ui_with_layout(
                    vec2(w, 15.0_f32),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        ui.label(
                            RichText::new(&before_s)
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        );
                        ui.label(RichText::new("→").size(11.0_f32).color(p.muted));
                        ui.label(
                            RichText::new(&after_s)
                                .monospace()
                                .size(11.5_f32)
                                .strong()
                                .color(ink),
                        );
                    },
                );

                // Row 3: Twin horizontal comparative bar visualizing the shift
                let bar_h = if compact { 12.5_f32 } else { 15.0_f32 };
                let (bar_area, _) =
                    ui.allocate_exact_size(vec2(w, bar_h), Sense::hover());
                let painter = ui.painter().with_clip_rect(bar_area);
                painter.rect_filled(bar_area, CornerRadius::same(3), p.plinth);

                let bv = row.numeric_before.unwrap_or(0.0_f64).abs();
                let av = row.numeric_after.unwrap_or(0.0_f64).abs();
                let scale = bv.max(av).max(1e-9_f64);
                let inner = bar_area.shrink2(vec2(2.0_f32, 1.5_f32));
                let bw = ((bv / scale) as f32).clamp(0.0_f32, 1.0_f32) * inner.width();
                let aw = ((av / scale) as f32).clamp(0.0_f32, 1.0_f32) * inner.width();

                let before_col = p.muted.gamma_multiply(if dark { 0.48_f32 } else { 0.40_f32 });
                let after_col = p.ink_on(tone, p.plinth);
                let upper_h = if compact { 3.8_f32 } else { 4.6_f32 };
                let lower_y = inner.top() + upper_h + if compact { 1.0_f32 } else { 1.5_f32 };
                let lower_h = (inner.bottom() - lower_y).max(3.5_f32);

                if bw > 0.5_f32 {
                    painter.rect_filled(
                        Rect::from_min_size(inner.min, vec2(bw.max(2.0_f32), upper_h)),
                        CornerRadius::same(1),
                        before_col,
                    );
                } else if row.numeric_before.is_some() {
                    painter.rect_filled(
                        Rect::from_min_size(inner.min, vec2(2.0_f32, upper_h)),
                        CornerRadius::same(1),
                        before_col,
                    );
                }
                if aw > 0.5_f32 {
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(inner.left(), lower_y),
                            vec2(aw.max(2.0_f32), lower_h),
                        ),
                        CornerRadius::same(1),
                        after_col,
                    );
                } else if row.numeric_after.is_some() {
                    // Anchor zero-resolved targets (e.g. DRC errors 4 → 0) with a crisp origin cap
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(inner.left(), lower_y),
                            vec2(3.0_f32, lower_h),
                        ),
                        CornerRadius::same(1),
                        after_col,
                    );
                }
                // Highlight span between before_x and after_x on the lower track
                if (aw - bw).abs() >= 2.5_f32 {
                    let x_min = inner.left() + bw.min(aw);
                    let x_max = inner.left() + bw.max(aw);
                    painter.rect_filled(
                        Rect::from_min_max(
                            pos2(x_min, inner.top()),
                            pos2(x_max, inner.bottom()),
                        ),
                        CornerRadius::same(1),
                        after_col.gamma_multiply(if dark { 0.16_f32 } else { 0.12_f32 }),
                    );
                    let marker_x = inner.left() + bw;
                    painter.line_segment(
                        [pos2(marker_x, inner.top()), pos2(marker_x, inner.bottom())],
                        Stroke::new(1.0_f32, p.muted.gamma_multiply(0.7_f32)),
                    );
                }
            } else {
                // Non-numeric key change: fixed-height crisp `old → new` diff pills
                let kind_lbl = match row.kind {
                    ChangeKind::Created | ChangeKind::PathRecreated => "ADDED",
                    ChangeKind::Retired => "REMOVED",
                    _ => "CHANGED",
                };
                let kind_tone = match row.kind {
                    ChangeKind::Created | ChangeKind::PathRecreated => theme::GREEN,
                    ChangeKind::Retired => theme::CORAL,
                    _ => p.amber,
                };
                egui::Sides::new()
                    .height(17.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&row.key)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&row.key);
                        },
                        |ui| {
                            paint_micro_inline_pill(ui, kind_lbl, kind_tone, true, p);
                        },
                    );

                let both = !row.before.is_empty() && !row.after.is_empty();
                let max_chars = if compact {
                    if both { 16 } else { 32 }
                } else if both {
                    32
                } else {
                    68
                };
                ui.allocate_ui_with_layout(
                    vec2(w, 22.0_f32),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if !row.before.is_empty() {
                            let b_clip = truncate_chars(&row.before, max_chars);
                            paint_micro_inline_pill(ui, &b_clip, theme::CORAL, true, p)
                                .on_hover_text(&row.before);
                        }
                        if both {
                            ui.label(RichText::new("→").size(11.0_f32).color(p.muted));
                        }
                        if !row.after.is_empty() {
                            let a_clip = truncate_chars(&row.after, max_chars);
                            paint_micro_inline_pill(ui, &a_clip, theme::GREEN, true, p)
                                .on_hover_text(&row.after);
                        }
                    },
                );
            }
        });
}

// ---------------------------------------------------------------------------
// Inspector Body 4: Code Diff (Symbol Pills + Virtualized Syntax-Tinted Hunks)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_code_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    c: &CodeDeltaData,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let body_bottom = ui.cursor().min.y + body_h;
    let has_symbols = !c.changed_symbols.is_empty();
    let show_filter = c.hunks.len() > 20 || !filter.is_empty();

    if has_symbols || show_filter {
        let strip_h = 24.0_f32;
        egui::Sides::new()
            .height(strip_h)
            .spacing(6.0_f32)
            .shrink_left()
            .show(
                ui,
                |ui| {
                    if has_symbols {
                        egui::ScrollArea::horizontal()
                            .id_salt(("delta-code-syms", rev.id))
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                for sym in c.changed_symbols.iter().take(16) {
                                    paint_micro_inline_pill(ui, sym, p.blue, true, p);
                                }
                            });
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "+{} −{} lines",
                                c.added_lines, c.removed_lines
                            ))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                        );
                    }
                },
                |ui| {
                    if show_filter {
                        paint_compact_filter_input(
                            ui,
                            filter,
                            ("delta-code-filter", rev.id),
                            if compact { 96.0_f32 } else { 150.0_f32 },
                            "Filter diff…",
                            p,
                        );
                    }
                },
            );
    }

    let trunc_h = if c.truncated { 21.0_f32 } else { 0.0_f32 };
    let diff_h = (body_bottom - ui.cursor().min.y - trunc_h).max(80.0_f32);
    paint_virtualized_hunks(
        ui,
        ("delta-code-hunks", rev.id),
        rev.id,
        FilterCacheKind::Code,
        &c.hunks,
        filter,
        cache,
        diff_h,
        compact,
        p,
        dark,
    );

    if c.truncated {
        ui.label(
            RichText::new("Diff truncated to preview budget · full file retained in workspace")
                .size(10.5_f32)
                .color(p.muted),
        );
    }
}

// ---------------------------------------------------------------------------
// Inspector Body 5: Document Diff (Section Pills + Compact Diff Hunks)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_document_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    d: &DocumentDeltaData,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let body_bottom = ui.cursor().min.y + body_h;
    let has_sections = !d.added_sections.is_empty()
        || !d.modified_sections.is_empty()
        || !d.removed_sections.is_empty();
    let show_filter = d.hunks.len() > 20 || !filter.is_empty();

    if has_sections || show_filter {
        let strip_h = 24.0_f32;
        egui::Sides::new()
            .height(strip_h)
            .spacing(6.0_f32)
            .shrink_left()
            .show(
                ui,
                |ui| {
                    if has_sections {
                        paint_document_section_strip(ui, d, compact, p);
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "{} · +{} −{} lines",
                                d.format_label, d.added_lines, d.removed_lines
                            ))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                        );
                    }
                },
                |ui| {
                    if show_filter {
                        paint_compact_filter_input(
                            ui,
                            filter,
                            ("delta-doc-filter", rev.id),
                            if compact { 96.0_f32 } else { 144.0_f32 },
                            "Filter…",
                            p,
                        );
                    }
                },
            );
    }

    let diff_h = (body_bottom - ui.cursor().min.y).max(80.0_f32);
    if d.hunks.is_empty() {
        let msg = format!(
            "{} · +{} added · −{} removed lines",
            d.format_label, d.added_lines, d.removed_lines
        );
        paint_calm_notice(ui, &msg, p);
    } else {
        paint_virtualized_hunks(
            ui,
            ("delta-doc-hunks", rev.id),
            rev.id,
            FilterCacheKind::Document,
            &d.hunks,
            filter,
            cache,
            diff_h,
            compact,
            p,
            dark,
        );
    }
}

fn paint_document_section_strip(
    ui: &mut Ui,
    d: &DocumentDeltaData,
    compact: bool,
    p: theme::Palette,
) {
    const CHIP_GAP: f32 = 4.0_f32;
    const MAX_VISIBLE_CHIPS: usize = 30;
    let max_chars: usize = if compact { 20 } else { 28 };
    let max_w = (ui.available_width() - 1.0_f32).max(0.0_f32);
    if max_w < 16.0_f32 {
        return;
    }

    struct SectionChip<'a> {
        label: String,
        hover_prefix: &'static str,
        full_name: &'a str,
        tone: Color32,
        width: f32,
    }

    let total_sections = d
        .added_sections
        .len()
        .saturating_add(d.modified_sections.len())
        .saturating_add(d.removed_sections.len());
    if total_sections == 0 {
        return;
    }

    let all_sections = d
        .added_sections
        .iter()
        .map(|s| ("+", "Added section", s.as_str(), theme::GREEN))
        .chain(
            d.modified_sections
                .iter()
                .map(|s| ("~", "Updated section", s.as_str(), p.amber)),
        )
        .chain(
            d.removed_sections
                .iter()
                .map(|s| ("−", "Removed section", s.as_str(), theme::CORAL)),
        );

    let mut visible: Vec<SectionChip<'_>> = Vec::new();
    let mut used_w = 0.0_f32;

    for (sym, hover_prefix, sec, tone) in all_sections.take(MAX_VISIBLE_CHIPS) {
        let label = format!("{sym}{}", truncate_chars(sec, max_chars));
        let width = measure_micro_inline_pill_width(ui, &label, false);
        let next_w = if visible.is_empty() {
            width
        } else {
            used_w + CHIP_GAP + width
        };
        if next_w <= max_w {
            visible.push(SectionChip {
                label,
                hover_prefix,
                full_name: sec,
                tone,
                width,
            });
            used_w = next_w;
        } else {
            break;
        }
    }

    let mut hidden_count = total_sections.saturating_sub(visible.len());
    if hidden_count > 0 {
        while !visible.is_empty() {
            let badge_label = format!("+{hidden_count}");
            let badge_w = measure_micro_inline_pill_width(ui, &badge_label, true);
            if used_w + CHIP_GAP + badge_w <= max_w {
                break;
            }
            if let Some(popped) = visible.pop() {
                used_w = if visible.is_empty() {
                    0.0_f32
                } else {
                    (used_w - popped.width - CHIP_GAP).max(0.0_f32)
                };
                hidden_count = total_sections.saturating_sub(visible.len());
            }
        }
    }

    ui.spacing_mut().item_spacing.x = CHIP_GAP;
    for chip in &visible {
        paint_micro_inline_pill(ui, &chip.label, chip.tone, false, p)
            .on_hover_text(format!("{}: {}", chip.hover_prefix, chip.full_name));
    }

    if hidden_count > 0 {
        let badge_label = if visible.is_empty() {
            format!("§ {hidden_count}")
        } else {
            format!("+{hidden_count}")
        };
        let badge_w = measure_micro_inline_pill_width(ui, &badge_label, true);
        let needed_w = if visible.is_empty() {
            badge_w
        } else {
            used_w + CHIP_GAP + badge_w
        };
        if needed_w <= max_w {
            let shown_count = visible.len();
            paint_micro_inline_pill(ui, &badge_label, p.muted, true, p).on_hover_ui(|ui| {
                let mut lines: Vec<String> = Vec::with_capacity(hidden_count.min(12) + 2);
                lines.push(if shown_count == 0 {
                    format!(
                        "{hidden_count} changed {}:",
                        if hidden_count == 1 {
                            "section"
                        } else {
                            "sections"
                        }
                    )
                } else {
                    format!(
                        "{hidden_count} more changed {}:",
                        if hidden_count == 1 {
                            "section"
                        } else {
                            "sections"
                        }
                    )
                });
                let hidden_iter = d
                    .added_sections
                    .iter()
                    .map(|s| ("+", s.as_str()))
                    .chain(d.modified_sections.iter().map(|s| ("~", s.as_str())))
                    .chain(d.removed_sections.iter().map(|s| ("−", s.as_str())))
                    .skip(shown_count);
                for (sym, sec) in hidden_iter.take(12) {
                    lines.push(format!("{sym} {sec}"));
                }
                if hidden_count > 12 {
                    lines.push(format!("… and {} more", hidden_count - 12));
                }
                ui.label(lines.join("\n"));
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Inspector Body 6: Archive Diff (Virtualized Added / Modified / Removed Rows)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_archive_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    a: &ArchiveDeltaData,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
) {
    let body_bottom = ui.cursor().min.y + body_h;
    let total_changed = a
        .added
        .len()
        .saturating_add(a.modified.len())
        .saturating_add(a.removed.len());

    let bar_h = 22.0_f32;
    egui::Sides::new()
        .height(bar_h)
        .spacing(6.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                paint_micro_inline_pill(ui, &format!("+{} added", a.added.len()), theme::GREEN, true, p);
                paint_micro_inline_pill(
                    ui,
                    &format!("~{} modified", a.modified.len()),
                    p.amber,
                    true,
                    p,
                );
                paint_micro_inline_pill(
                    ui,
                    &format!("−{} removed", a.removed.len()),
                    theme::CORAL,
                    true,
                    p,
                );
            },
            |ui| {
                if total_changed > 8 || !filter.is_empty() {
                    paint_compact_filter_input(
                        ui,
                        filter,
                        ("delta-archive-filter", rev.id),
                        if compact { 96.0_f32 } else { 150.0_f32 },
                        "Filter entries…",
                        p,
                    );
                }
            },
        );

    let scroll_h = (body_bottom - ui.cursor().min.y).max(80.0_f32);
    let query = filter.trim().to_ascii_lowercase();
    let source_sig = total_changed.saturating_add(a.unchanged);
    if !cache.matches(rev.id, FilterCacheKind::Archive, source_sig, &query) {
        cache.archive_rows.clear();
        let groups: [(u8, &[String]); 3] = [(0, &a.added), (1, &a.modified), (2, &a.removed)];
        for (group_id, entries) in groups {
            let header_pos = cache.archive_rows.len();
            let mut matched_count = 0usize;
            for (idx, path) in entries.iter().enumerate() {
                if query.is_empty() || contains_ascii_ci(path, &query) {
                    if matched_count == 0 {
                        cache.archive_rows.push(ArchiveVirtualRow::SectionHeader {
                            group: group_id,
                            count: 0,
                        });
                    }
                    cache.archive_rows.push(ArchiveVirtualRow::Entry {
                        group: group_id,
                        idx,
                    });
                    matched_count += 1;
                }
            }
            if matched_count > 0 {
                cache.archive_rows[header_pos] = ArchiveVirtualRow::SectionHeader {
                    group: group_id,
                    count: matched_count,
                };
            }
        }
        if a.unchanged > 0 {
            cache
                .archive_rows
                .push(ArchiveVirtualRow::UnchangedFooter { count: a.unchanged });
        }
        cache.key = Some((rev.id, FilterCacheKind::Archive, source_sig, query));
    }

    let has_any_entries = cache
        .archive_rows
        .iter()
        .any(|r| matches!(r, ArchiveVirtualRow::Entry { .. }));

    let avail_w = ui.available_width().max(140.0_f32);
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            let inner_w = (avail_w - 14.0_f32).max(120.0_f32);
            ui.set_width(inner_w);
            if !has_any_entries {
                ui.set_min_height((scroll_h - 10.0_f32).max(48.0_f32));
                ui.add_space(4.0_f32);
                if total_changed == 0 {
                    paint_calm_notice(ui, "No file entries changed inside archive.", p);
                } else {
                    paint_calm_filter_notice(
                        ui,
                        "No archive entries match the active filter.",
                        filter,
                        p,
                    );
                }
                if a.unchanged > 0 {
                    ui.add_space(4.0_f32);
                    let noun = if a.unchanged == 1 { "file" } else { "files" };
                    ui.label(
                        RichText::new(format!("{} unchanged {noun} in archive", a.unchanged))
                            .size(11.0_f32)
                            .color(p.muted),
                    );
                }
                return;
            }

            ui.spacing_mut().item_spacing.y = 0.0_f32;
            egui::ScrollArea::vertical()
                .id_salt(("delta-archive-scroll", rev.id))
                .min_scrolled_height((scroll_h - 10.0_f32).max(60.0_f32))
                .max_height((scroll_h - 10.0_f32).max(60.0_f32))
                .auto_shrink([false, false])
                .show_rows(ui, ROW_H_ARCHIVE, cache.archive_rows.len(), |ui, range| {
                    let row_w = ui.available_width().max(120.0_f32);
                    for vis_idx in range {
                        let vrow = cache.archive_rows[vis_idx];
                        let (r, resp) =
                            ui.allocate_exact_size(vec2(row_w, ROW_H_ARCHIVE), Sense::hover());
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let painter = ui.painter().with_clip_rect(r);
                        match vrow {
                            ArchiveVirtualRow::SectionHeader { group, count } => {
                                let (heading, tone) = match group {
                                    0 => ("ADDED FILES", theme::GREEN),
                                    1 => ("MODIFIED FILES", p.amber),
                                    _ => ("REMOVED FILES", theme::CORAL),
                                };
                                let ink = p.ink_on(tone, p.field);
                                let g = painter.layout_no_wrap(
                                    format!("{heading} ({count})"),
                                    FontId::monospace(9.8_f32),
                                    ink,
                                );
                                painter.galley(
                                    pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
                                    g,
                                    ink,
                                );
                            }
                            ArchiveVirtualRow::Entry { group, idx } => {
                                let (sym, tone, path) = match group {
                                    0 => ("+", theme::GREEN, a.added.get(idx).map(String::as_str).unwrap_or("")),
                                    1 => ("~", p.amber, a.modified.get(idx).map(String::as_str).unwrap_or("")),
                                    _ => ("−", theme::CORAL, a.removed.get(idx).map(String::as_str).unwrap_or("")),
                                };
                                if vis_idx % 2 == 1 {
                                    painter.rect_filled(
                                        r,
                                        CornerRadius::same(3),
                                        p.panel.gamma_multiply(0.45_f32),
                                    );
                                }
                                let ink = p.ink_on(tone, p.field);
                                let sym_g = painter.layout_no_wrap(
                                    sym.to_owned(),
                                    FontId::monospace(11.0_f32),
                                    ink,
                                );
                                painter.galley(
                                    pos2(r.left() + 6.0_f32, r.center().y - sym_g.size().y * 0.5_f32),
                                    sym_g,
                                    ink,
                                );
                                let path_x = r.left() + 20.0_f32;
                                let max_path_w = (r.right() - path_x - 6.0_f32).max(24.0_f32);
                                let path_g = WidgetText::from(
                                    RichText::new(path).monospace().size(10.8_f32).color(p.text),
                                )
                                .into_galley(
                                    ui,
                                    Some(TextWrapMode::Truncate),
                                    max_path_w,
                                    TextStyle::Small,
                                );
                                let clipped = path_g.size().x >= max_path_w - 1.0_f32;
                                painter.galley(
                                    pos2(path_x, r.center().y - path_g.size().y * 0.5_f32),
                                    path_g,
                                    p.text,
                                );
                                if clipped || compact {
                                    resp.on_hover_text(path);
                                }
                            }
                            ArchiveVirtualRow::UnchangedFooter { count } => {
                                let noun = if count == 1 { "file" } else { "files" };
                                let g = painter.layout_no_wrap(
                                    format!("{count} unchanged {noun} in archive"),
                                    FontId::proportional(10.8_f32),
                                    p.muted,
                                );
                                painter.galley(
                                    pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32),
                                    g,
                                    p.muted,
                                );
                            }
                        }
                    }
                });
        });
}

// ---------------------------------------------------------------------------
// Inspector Body 7: SummaryOnly & Loading Fallback (Zero 60Hz Spinner!)
// ---------------------------------------------------------------------------

fn paint_summary_only_body(
    ui: &mut Ui,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    detail: &str,
    body_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let avail_w = ui.available_width().max(140.0_f32);
    let headline = delta.map(|d| d.headline.as_str()).unwrap_or("");
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width((avail_w - 24.0_f32).max(120.0_f32));
            ui.set_min_height((body_h - 22.0_f32).min(110.0_f32).max(68.0_f32));
            ui.spacing_mut().item_spacing.y = 6.0_f32;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let (mono_rect, _) =
                    ui.allocate_exact_size(vec2(44.0_f32, 30.0_f32), Sense::hover());
                let painter = ui.painter().with_clip_rect(mono_rect);
                painter.rect(
                    mono_rect,
                    CornerRadius::same(4),
                    p.plinth,
                    Stroke::new(0.8_f32, p.border),
                    StrokeKind::Inside,
                );
                paint_monogram_mini_thumb(&painter, mono_rect, rev, p.accent, p, dark);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    let title = if !headline.trim().is_empty() {
                        headline
                    } else {
                        rev.short_name()
                    };
                    ui.add(
                        egui::Label::new(RichText::new(title).size(12.5_f32).strong().color(p.text))
                            .wrap(),
                    );
                    if let Some(bd) = rev.byte_delta() {
                        ui.label(
                            RichText::new(format!("Size delta {}", format_byte_delta(bd)))
                                .monospace()
                                .size(10.5_f32)
                                .color(p.muted),
                        );
                    }
                });
            });

            if !detail.trim().is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(detail).size(12.0_f32).color(p.text)).wrap(),
                );
            }
            let desc = rev.description.trim();
            if !desc.is_empty() && desc != detail.trim() && desc != headline.trim() {
                ui.add(
                    egui::Label::new(RichText::new(desc).size(11.5_f32).color(p.muted)).wrap(),
                );
            }
        });
}

fn paint_loading_body(
    ui: &mut Ui,
    rev: &FileRevision,
    body_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let avail_w = ui.available_width().max(140.0_f32);
    let card_h = body_h.min(132.0_f32).max(84.0_f32);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width((avail_w - 24.0_f32).max(120.0_f32));
            ui.set_min_height((card_h - 20.0_f32).max(56.0_f32));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0_f32;
                let (mono_rect, _) =
                    ui.allocate_exact_size(vec2(48.0_f32, 32.0_f32), Sense::hover());
                let painter = ui.painter().with_clip_rect(mono_rect);
                painter.rect(
                    mono_rect,
                    CornerRadius::same(4),
                    p.panel,
                    Stroke::new(0.8_f32, p.border),
                    StrokeKind::Inside,
                );
                paint_monogram_mini_thumb(&painter, mono_rect, rev, p.accent, p, dark);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                    ui.label(
                        RichText::new("Computing visual delta…")
                            .size(12.2_f32)
                            .strong()
                            .color(p.text),
                    );
                    let meta = match rev.byte_delta() {
                        Some(bd) => format!(
                            "{} · {} · {}",
                            rev.short_name(),
                            rev.rev_badge(),
                            format_byte_delta(bd)
                        ),
                        None => format!("{} · {}", rev.short_name(), rev.rev_badge()),
                    };
                    ui.add(
                        egui::Label::new(RichText::new(meta).monospace().size(10.5_f32).color(p.muted))
                            .truncate(),
                    );
                });
            });
        });
}

// ---------------------------------------------------------------------------
// Virtualized Unified Diff Hunk Viewer (Shared by Code & Document)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn paint_virtualized_hunks(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    rev_id: u64,
    cache_kind: FilterCacheKind,
    hunks: &[CodeHunkLine],
    filter: &mut String,
    cache: &mut FilteredListCache,
    max_h: f32,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) {
    let query = filter.trim().to_ascii_lowercase();
    if !cache.matches(rev_id, cache_kind, hunks.len(), &query) {
        cache.indices.clear();
        if query.is_empty() {
            cache.indices.extend(0..hunks.len());
        } else {
            for (i, line) in hunks.iter().enumerate() {
                if contains_ascii_ci(&line.text, &query) {
                    cache.indices.push(i);
                }
            }
        }
        cache.key = Some((rev_id, cache_kind, hunks.len(), query));
    }

    let add_bg = p.wash(theme::GREEN);
    let del_bg = p.wash(theme::CORAL);
    let add_ink = p.ink_on(theme::GREEN, add_bg);
    let del_ink = p.ink_on(theme::CORAL, del_bg);
    let num_w = if compact { 26.0_f32 } else { 34.0_f32 };
    let gutter_total = 3.0_f32 + num_w * 2.0_f32 + 16.0_f32;

    let scroll_h = (max_h - 6.0_f32).max(60.0_f32);
    let avail_w = ui.available_width().max(140.0_f32);
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width((avail_w - 2.0_f32).max(140.0_f32));
            if cache.indices.is_empty() {
                ui.set_min_height(scroll_h);
                ui.add_space(6.0_f32);
                if hunks.is_empty() {
                    paint_calm_notice(ui, "No textual diff hunks.", p);
                } else {
                    paint_calm_filter_notice(ui, "No diff lines match the active filter.", filter, p);
                }
                return;
            }

            // Set zero row spacing before `show_rows` so its row-pitch math matches `ROW_H_DIFF`.
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            egui::ScrollArea::vertical()
                .id_salt(id_salt)
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show_rows(ui, ROW_H_DIFF, cache.indices.len(), |ui, range| {
                    let row_w = ui.available_width().max(140.0_f32);

                    for vis_idx in range {
                        let line = &hunks[cache.indices[vis_idx]];
                        let (row_rect, row_resp) =
                            ui.allocate_exact_size(vec2(row_w, ROW_H_DIFF), Sense::hover());
                        if !ui.is_rect_visible(row_rect) {
                            continue;
                        }
                        let painter = ui.painter().with_clip_rect(row_rect);

                        let (bg, bar_col, sign, sign_col) = if line.kind > 0 {
                            (Some(add_bg), Some(add_ink), "+", add_ink)
                        } else if line.kind < 0 {
                            (Some(del_bg), Some(del_ink), "−", del_ink)
                        } else {
                            (None, None, " ", p.muted)
                        };

                        if let Some(fill) = bg {
                            painter.rect_filled(row_rect, CornerRadius::ZERO, fill);
                        }
                        if let Some(bc) = bar_col {
                            let stripe = Rect::from_min_size(
                                row_rect.min,
                                vec2(2.5_f32, row_rect.height()),
                            );
                            painter.rect_filled(stripe, CornerRadius::ZERO, bc);
                        }

                        // Dual line numbers (old | new)
                        let old_s = line
                            .old_line
                            .map(|n| n.to_string())
                            .unwrap_or_default();
                        let new_s = line
                            .new_line
                            .map(|n| n.to_string())
                            .unwrap_or_default();

                        let num_col = p.muted.gamma_multiply(if dark { 0.80_f32 } else { 0.78_f32 });
                        let cy = row_rect.center().y;
                        let old_x_right = row_rect.left() + 3.0_f32 + num_w - 3.0_f32;
                        let new_x_right = row_rect.left() + 3.0_f32 + num_w * 2.0_f32 - 3.0_f32;

                        if !old_s.is_empty() {
                            let g = painter.layout_no_wrap(old_s, FontId::monospace(9.8_f32), num_col);
                            painter.galley(
                                pos2(old_x_right - g.size().x, cy - g.size().y * 0.5_f32),
                                g,
                                num_col,
                            );
                        }
                        if !new_s.is_empty() {
                            let g = painter.layout_no_wrap(new_s, FontId::monospace(9.8_f32), num_col);
                            painter.galley(
                                pos2(new_x_right - g.size().x, cy - g.size().y * 0.5_f32),
                                g,
                                num_col,
                            );
                        }

                        // Hairline divider between line numbers and code
                        let div_x = row_rect.left() + 3.0_f32 + num_w * 2.0_f32 + 1.5_f32;
                        painter.line_segment(
                            [pos2(div_x, row_rect.top()), pos2(div_x, row_rect.bottom())],
                            Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.65_f32)),
                        );

                        // Sign (+ / − / space)
                        let sign_g =
                            painter.layout_no_wrap(sign.to_owned(), FontId::monospace(11.0_f32), sign_col);
                        painter.galley(
                            pos2(div_x + 4.0_f32, cy - sign_g.size().y * 0.5_f32),
                            sign_g,
                            sign_col,
                        );

                        // Syntax-tinted monospace code text (11px)
                        let code_x = row_rect.left() + gutter_total;
                        let code_w = (row_rect.right() - code_x - 6.0_f32).max(16.0_f32);
                        let code_clip = Rect::from_min_max(
                            pos2(code_x, row_rect.top()),
                            pos2(row_rect.right() - 4.0_f32, row_rect.bottom()),
                        );
                        let line_bg = bg.unwrap_or(p.field);
                        let job = syntax_tinted_job(&line.text, line_bg, p);
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        let overflowed = galley.size().x > code_w;
                        let gy = cy - galley.size().y * 0.5_f32;
                        painter
                            .with_clip_rect(code_clip)
                            .galley(pos2(code_x, gy), galley, p.text);

                        if overflowed {
                            row_resp.on_hover_text(&line.text);
                        }
                    }
                });
        });
}

fn syntax_tinted_job(line: &str, bg: Color32, p: theme::Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = FontId::monospace(11.0_f32);
    let base_col = p.ink_on(p.text, bg);
    let trimmed = line.trim_start();

    // Whole-line comment detection (`//`, `#`, `--`, `/*`)
    if trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with("--")
        || trimmed.starts_with("/*")
    {
        job.append(
            line,
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: p.ink_on(p.muted, bg),
                ..Default::default()
            },
        );
        return job;
    }

    // Lightweight zero-allocation-heavy token tinting for keywords, strings, and numbers
    let kw_col = p.ink_on(p.purple, bg);
    let str_col = p.ink_on(p.teal, bg);
    let num_col = p.ink_on(p.amber, bg);
    let cmt_col = p.ink_on(p.muted, bg);

    // Cap tokenized line length to stay instant even on minified lines
    let capped = if line.len() > 320 {
        let mut end = 320;
        while end > 0 && !line.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        &line[..end]
    } else {
        line
    };

    let bytes = capped.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |job: &mut egui::text::LayoutJob, text: &str| {
        if !text.is_empty() {
            job.append(
                text,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: base_col,
                    ..Default::default()
                },
            );
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        // Trailing inline comment `//`
        if b == b'/' && i.saturating_add(1) < bytes.len() && bytes[i.saturating_add(1)] == b'/' {
            flush_plain(&mut job, &capped[plain_start..i]);
            job.append(
                &capped[i..],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: cmt_col,
                    ..Default::default()
                },
            );
            return job;
        }

        // Quoted string literal (`"..."` or `'...'`)
        if b == b'"' || b == b'\'' {
            flush_plain(&mut job, &capped[plain_start..i]);
            let quote = b;
            let start = i;
            i = i.saturating_add(1);
            while i < bytes.len() {
                if bytes[i] == b'\\' && i.saturating_add(1) < bytes.len() {
                    i = i.saturating_add(2);
                    continue;
                }
                if bytes[i] == quote {
                    i = i.saturating_add(1);
                    break;
                }
                i = i.saturating_add(1);
            }
            let safe_end = clamp_char_boundary(capped, i);
            job.append(
                &capped[start..safe_end],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: str_col,
                    ..Default::default()
                },
            );
            i = safe_end;
            plain_start = i;
            continue;
        }

        // Identifier / keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i = i.saturating_add(1);
            }
            let word = &capped[start..i];
            if is_code_keyword(word) {
                flush_plain(&mut job, &capped[plain_start..start]);
                job.append(
                    word,
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: kw_col,
                        ..Default::default()
                    },
                );
                plain_start = i;
            }
            continue;
        }

        // Numeric literal
        if b.is_ascii_digit()
            && (i == 0 || !(bytes[i.saturating_sub(1)].is_ascii_alphanumeric() || bytes[i.saturating_sub(1)] == b'_'))
        {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i = i.saturating_add(1);
            }
            flush_plain(&mut job, &capped[plain_start..start]);
            job.append(
                &capped[start..i],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: num_col,
                    ..Default::default()
                },
            );
            plain_start = i;
            continue;
        }

        i = i.saturating_add(1);
    }

    let safe_plain = clamp_char_boundary(capped, plain_start);
    flush_plain(&mut job, &capped[safe_plain..]);
    if line.len() > capped.len() {
        job.append(
            "…",
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: cmt_col,
                ..Default::default()
            },
        );
    }
    job
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx = idx.saturating_add(1);
    }
    idx
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "let"
            | "mut"
            | "const"
            | "static"
            | "mod"
            | "use"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "return"
            | "async"
            | "await"
            | "def"
            | "class"
            | "import"
            | "from"
            | "function"
            | "export"
            | "type"
            | "interface"
            | "true"
            | "false"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "null"
            | "module"
    )
}

// ---------------------------------------------------------------------------
// Shared Micro-UI Primitives & Formatting Helpers
// ---------------------------------------------------------------------------

fn measure_micro_pill_w(ui: &Ui, text: &str, mono: bool) -> f32 {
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

fn paint_bounded_label(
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

const MICRO_PILL_PAD_X: f32 = 5.0_f32;
const MICRO_PILL_PAD_Y: f32 = 1.5_f32;

fn micro_inline_pill_galley(
    ui: &Ui,
    text: &str,
    ink: Color32,
    mono: bool,
) -> std::sync::Arc<egui::Galley> {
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

fn measure_micro_inline_pill_width(ui: &Ui, text: &str, mono: bool) -> f32 {
    let galley = micro_inline_pill_galley(ui, text, Color32::TRANSPARENT, mono);
    (galley.size().x + MICRO_PILL_PAD_X * 2.0_f32).ceil()
}

fn paint_micro_inline_pill(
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

fn mode_pill_btn(
    ui: &mut Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let fill = if active {
        p.panel
            .lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.13_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let ink = if active {
        p.ink_on(tone, fill)
    } else {
        p.muted
    };
    let stroke = if active {
        Stroke::new(0.95_f32, p.border_for(tone))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };
    let mut rt = RichText::new(label).monospace().size(10.0_f32).color(ink);
    if active {
        rt = rt.strong();
    }
    ui.add(
        egui::Button::new(rt)
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6))
            .min_size(vec2(0.0_f32, 20.0_f32))
            .wrap_mode(TextWrapMode::Extend),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

/// Zero-allocation ASCII case-insensitive substring check.
/// `needle_lower` must already be ASCII-lowercased.
#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    let first = n[0];
    let last_start = h.len() - n.len();
    let mut i = 0usize;
    while i <= last_start {
        if h[i].to_ascii_lowercase() == first {
            let mut matched = true;
            let mut j = 1usize;
            while j < n.len() {
                if h[i + j].to_ascii_lowercase() != n[j] {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn paint_compact_filter_input(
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
                    egui::Button::new(RichText::new("×").size(11.5_f32).strong().color(clear_ink))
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

fn paint_calm_notice(ui: &mut Ui, msg: &str, p: theme::Palette) {
    ui.horizontal(|ui| {
        ui.add_space(6.0_f32);
        ui.label(RichText::new(msg).size(11.5_f32).color(p.muted));
    });
}

fn paint_calm_filter_notice(ui: &mut Ui, msg: &str, filter: &mut String, p: theme::Palette) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0_f32);
        ui.label(RichText::new(msg).size(11.5_f32).color(p.muted));
        if !filter.is_empty() {
            let fill = p.wash(p.accent);
            let ink = p.ink_on(p.accent, fill);
            if ui
                .add(
                    egui::Button::new(RichText::new("× Clear filter").monospace().size(10.0_f32).color(ink))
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

fn paint_corner_pill_br(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.right() - sz.x, bounds.bottom() - sz.y), sz);
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    painter.galley(pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32), g, ink);
}

fn paint_corner_pill_bl(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.left(), bounds.bottom() - sz.y), sz);
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    painter.galley(pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32), g, ink);
}

fn paint_corner_pill_tl(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(bounds.min, sz);
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    painter.galley(pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32), g, ink);
}

fn paint_corner_pill_tr(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.right() - sz.x, bounds.top()), sz);
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    painter.galley(pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32), g, ink);
}

fn paint_corner_pill_tc(
    painter: &egui::Painter,
    bounds: Rect,
    text: &str,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let ink = p.ink_on(tone, bg);
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.0_f32), ink);
    let sz = vec2(g.size().x + 8.0_f32, g.size().y + 3.0_f32);
    let r = Rect::from_min_size(pos2(bounds.center().x - sz.x * 0.5_f32, bounds.top()), sz);
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    painter.galley(pos2(r.left() + 4.0_f32, r.center().y - g.size().y * 0.5_f32), g, ink);
}

fn paint_code_counts_pill_br(
    painter: &egui::Painter,
    bounds: Rect,
    added: usize,
    removed: usize,
    p: theme::Palette,
    dark: bool,
) {
    let (bg, border) = corner_pill_backdrop(p, dark);
    let add_ink = p.ink_on(theme::GREEN, bg);
    let del_ink = p.ink_on(theme::CORAL, bg);
    let add_g = painter.layout_no_wrap(format!("+{added}"), FontId::monospace(9.0_f32), add_ink);
    let del_g = painter.layout_no_wrap(format!("−{removed}"), FontId::monospace(9.0_f32), del_ink);
    let gap = 4.0_f32;
    let w = add_g.size().x + gap + del_g.size().x + 8.0_f32;
    let h = add_g.size().y.max(del_g.size().y) + 3.0_f32;
    let r = Rect::from_min_size(pos2(bounds.right() - w, bounds.bottom() - h), vec2(w, h));
    painter.rect(r, CornerRadius::same(3), bg, Stroke::new(0.7_f32, border), StrokeKind::Inside);
    let ax = r.left() + 4.0_f32;
    let aw = add_g.size().x;
    painter.galley(pos2(ax, r.center().y - add_g.size().y * 0.5_f32), add_g, add_ink);
    painter.galley(
        pos2(ax + aw + gap, r.center().y - del_g.size().y * 0.5_f32),
        del_g,
        del_ink,
    );
}

fn checkerboard_texture(ctx: &egui::Context, dark: bool) -> egui::TextureHandle {
    let id = egui::Id::new(("delta-checkerboard-gpu-2x2-v1", dark));
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(id, || {
            let (c0, c1) = if dark {
                (Color32::from_rgb(31, 34, 38), Color32::from_rgb(40, 43, 48))
            } else {
                (Color32::from_rgb(234, 230, 221), Color32::from_rgb(245, 242, 235))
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
            ctx.load_texture(name, img, egui::TextureOptions::NEAREST_REPEAT)
        })
        .clone()
    })
}

fn paint_checkerboard(painter: &egui::Painter, rect: Rect, dark: bool, cell: f32) {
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

fn aspect_fit_rect(bounds: Rect, w: f32, h: f32) -> Rect {
    let sw = w.max(1.0_f32);
    let sh = h.max(1.0_f32);
    let scale = (bounds.width() / sw).min(bounds.height() / sh).max(0.01_f32);
    Rect::from_center_size(bounds.center(), vec2(sw * scale, sh * scale))
}

fn format_tag(rev: &FileRevision) -> &'static str {
    match rev.ext().as_str() {
        "kicad_pcb" => "PCB",
        "kicad_sch" => "SCH",
        "kicad_mod" => "MOD",
        "kicad_sym" => "SYM",
        "kicad_pro" => "PRO",
        "json" => "JSON",
        "jsonl" | "ndjson" => "JSONL",
        "csv" => "CSV",
        "tsv" => "TSV",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "xml" => "XML",
        "rpt" => "RPT",
        "py" | "pyi" => "PY",
        "rs" => "RS",
        "ts" | "tsx" => "TS",
        "js" | "jsx" | "mjs" => "JS",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" => "CPP",
        "go" => "GO",
        "sh" | "bash" | "zsh" => "SH",
        "sql" => "SQL",
        "html" | "htm" => "HTML",
        "css" | "scss" => "CSS",
        "md" | "markdown" => "MD",
        "txt" | "log" => "TXT",
        "ipynb" => "NB",
        "svg" => "SVG",
        "png" => "PNG",
        "jpg" | "jpeg" => "JPG",
        "webp" => "WEBP",
        "gif" => "GIF",
        "bmp" => "BMP",
        "zip" => "ZIP",
        "tar" | "tgz" | "gz" => "TAR",
        "pdf" => "PDF",
        "stl" | "obj" | "glb" | "gltf" => "3D",
        "wav" | "mp3" | "mid" | "midi" => "AUD",
        "spice" | "cir" | "net" => "NET",
        _ => {
            let media = rev.current.media.to_ascii_lowercase();
            if media.contains("json") {
                "JSON"
            } else if media.contains("svg") {
                "SVG"
            } else if media.starts_with("image/") {
                "IMG"
            } else if media.contains("markdown") {
                "MD"
            } else if media.contains("zip") {
                "ZIP"
            } else if media.starts_with("text/") {
                "TXT"
            } else {
                "FILE"
            }
        }
    }
}

fn format_tone(tag: &str, p: theme::Palette) -> Color32 {
    match tag {
        "PCB" | "SCH" | "MOD" | "SYM" | "PRO" | "NET" => p.teal,
        "JSON" | "JSONL" | "CSV" | "TSV" | "YAML" | "TOML" | "XML" | "RPT" => p.amber,
        "PY" | "RS" | "TS" | "JS" | "C" | "CPP" | "GO" | "SH" | "SQL" | "HTML" | "CSS" => p.blue,
        "MD" | "TXT" | "NB" | "PDF" => p.purple,
        "SVG" | "PNG" | "JPG" | "WEBP" | "GIF" | "BMP" | "IMG" | "3D" => p.accent,
        _ => p.muted,
    }
}

fn card_headline(rev: &FileRevision, delta: Option<&DeltaResult>) -> String {
    if let Some(d) = delta {
        let h = d.headline.trim();
        if !h.is_empty() {
            return h.to_owned();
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

fn card_key_chip(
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

fn metric_key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            cur.push(ch.to_ascii_lowercase());
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn is_lower_better_metric(key: &str) -> bool {
    let words = metric_key_words(key);
    for (idx, word) in words.iter().enumerate() {
        let w = word.as_str();
        let next = words.get(idx + 1).map(String::as_str);
        if matches!(
            w,
            "err"
                | "errs"
                | "error"
                | "errors"
                | "warn"
                | "warns"
                | "warning"
                | "warnings"
                | "drc"
                | "erc"
                | "bug"
                | "bugs"
                | "fail"
                | "fails"
                | "failed"
                | "failure"
                | "failures"
                | "loss"
                | "losses"
                | "cost"
                | "costs"
                | "delay"
                | "delays"
                | "temp"
                | "temperature"
                | "noise"
                | "ripple"
                | "thd"
                | "drop"
                | "drops"
                | "dropped"
                | "miss"
                | "misses"
                | "missed"
                | "missing"
                | "issue"
                | "issues"
                | "defect"
                | "defects"
                | "fault"
                | "faults"
                | "shorts"
                | "shorted"
                | "shorting"
                | "unconnected"
                | "unrouted"
                | "power"
                | "jitter"
        ) || w.starts_with("violat")
            || w.starts_with("unrout")
            || w.starts_with("unconnect")
            || w.starts_with("latenc")
        {
            return true;
        }
        // Match electrical "short" on word boundary, excluding non-electrical identifiers
        // like "short_name", "short_desc", "short_label", "shortcut".
        if w == "short"
            && !matches!(
                next,
                Some(
                    "name"
                        | "names"
                        | "label"
                        | "labels"
                        | "title"
                        | "desc"
                        | "description"
                        | "text"
                        | "id"
                        | "key"
                        | "hash"
                        | "form"
                        | "code"
                        | "summary"
                        | "cut"
                        | "cuts"
                )
            )
        {
            return true;
        }
    }
    false
}

fn metric_row_tone(row: &MetricDeltaRow, p: theme::Palette) -> Color32 {
    if let Some(delta) = row.numeric_delta {
        if delta.abs() <= 1e-12_f64 {
            return p.muted;
        }
        let lower_better = is_lower_better_metric(&row.key);
        let improved = if lower_better {
            delta < 0.0_f64
        } else {
            delta > 0.0_f64
        };
        return if improved { theme::GREEN } else { theme::CORAL };
    }
    match row.kind {
        ChangeKind::Created | ChangeKind::PathRecreated => theme::GREEN,
        ChangeKind::Retired => theme::CORAL,
        _ => p.amber,
    }
}

fn format_metric_delta_badge(row: &MetricDeltaRow) -> String {
    if let Some(delta) = row.numeric_delta {
        let sign = if delta > 0.0_f64 {
            "+"
        } else if delta < 0.0_f64 {
            "−"
        } else {
            ""
        };
        let mag = format_compact_number(delta.abs());
        if let Some(pct) = row.pct_delta.filter(|v| v.is_finite() && v.abs() < 9999.0) {
            let psign = if pct > 0.0_f64 {
                "+"
            } else if pct < 0.0_f64 {
                "−"
            } else {
                ""
            };
            return format!("{sign}{mag} ({psign}{:.1}%)", pct.abs());
        }
        return format!("{sign}{mag}");
    }
    match row.kind {
        ChangeKind::Created | ChangeKind::PathRecreated => "NEW".to_owned(),
        ChangeKind::Retired => "DEL".to_owned(),
        _ => "MOD".to_owned(),
    }
}

fn short_metric_leaf(key: &str) -> &str {
    key.rsplit(['.', '/', '['])
        .next()
        .map(|s| s.trim_end_matches(']'))
        .filter(|s| !s.is_empty())
        .unwrap_or(key)
}

fn format_compact_number(v: f64) -> String {
    if !v.is_finite() {
        return "—".to_owned();
    }
    let abs = v.abs();
    let sign = if v < 0.0_f64 { "−" } else { "" };
    if abs >= 1_000_000.0_f64 {
        format!("{sign}{:.1}M", abs / 1_000_000.0_f64)
    } else if abs >= 10_000.0_f64 {
        format!("{sign}{:.1}k", abs / 1_000.0_f64)
    } else if (abs - abs.round()).abs() < 1e-6_f64 {
        format!("{sign}{:.0}", abs.round())
    } else if abs >= 100.0_f64 {
        format!("{sign}{abs:.1}")
    } else if abs >= 1.0_f64 {
        format!("{sign}{abs:.2}")
    } else {
        format!("{sign}{abs:.3}")
    }
}

fn format_byte_delta(delta: i64) -> String {
    let sign = if delta > 0 {
        "+"
    } else if delta < 0 {
        "−"
    } else {
        ""
    };
    let mag = delta.unsigned_abs();
    if mag >= 1_048_576 {
        format!("{sign}{:.1} MB", mag as f64 / 1_048_576.0_f64)
    } else if mag >= 1024 {
        format!("{sign}{:.1} KB", mag as f64 / 1024.0_f64)
    } else {
        format!("{sign}{mag} B")
    }
}

fn format_timestamp(unix_secs: i64) -> String {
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

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut iter = s.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        match iter.next() {
            Some(ch) => out.push(ch),
            None => return out,
        }
    }
    if iter.next().is_some() {
        out.pop();
        out.push('…');
    }
    out
}
