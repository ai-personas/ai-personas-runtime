//! Markdown table cell metrics, column width layout, cell text formatting, and painting.
use super::inline_media::{
    load_data_uri_image_texture, record_local_image_uri, resolve_local_image_uri,
};
use super::markdown::{
    body_ink, math_colors, paint_vector_checkbox, InlineHtmlStyle, InlineParagraph,
};
use super::MarkdownStyle;
use crate::desktop::{design, theme};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Stroke, Ui,
};
use pulldown_cmark::Alignment;
use std::sync::Arc;

#[derive(Clone)]
struct CachedTableWidths {
    avail_half_px: u32,
    body_bits: u32,
    columns: usize,
    row_count: usize,
    sig: u64,
    widths: Arc<[f32]>,
}

fn table_metrics_signature(rows: &[Vec<TableCell<'_>>], columns: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    rows.len().hash(&mut hasher);
    columns.hash(&mut hasher);
    let n = rows.len();
    let step = (n / 12).max(1);
    let mut idx = 0_usize;
    while idx < n {
        for cell in rows[idx].iter().take(columns) {
            cell.plain_len.hash(&mut hasher);
            cell.max_word_len.hash(&mut hasher);
            cell.content_em.to_bits().hash(&mut hasher);
            cell.max_short_word_em.to_bits().hash(&mut hasher);
            cell.checkbox.is_some().hash(&mut hasher);
            cell.has_chip.hash(&mut hasher);
        }
        idx += step;
    }
    if n > 1 {
        if let Some(last) = rows.last() {
            for cell in last.iter().take(columns) {
                cell.plain_len.hash(&mut hasher);
                cell.max_word_len.hash(&mut hasher);
                cell.content_em.to_bits().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

pub(super) struct TableCellImage {
    pub(super) target: String,
    pub(super) alt: String,
}

fn table_char_width_em(c: char, is_mono: bool) -> f32 {
    if is_mono {
        return 0.62_f32;
    }
    match c {
        'W' | 'M' => 0.98_f32,
        'I' | 'J' | 'i' | 'l' | 'j' | 't' | 'f' | 'r' | '!' | '|' | '.' | ',' | ':' | ';'
        | '\'' => 0.40_f32,
        'A'..='Z' => 0.78_f32,
        'm' | 'w' => 0.85_f32,
        '0'..='9' => 0.64_f32,
        c if c.is_ascii() => 0.60_f32,
        _ => 1.00_f32,
    }
}

pub(super) struct TableCell<'a> {
    pub(super) content: InlineParagraph<'a>,
    pub(super) checkbox: Option<bool>,
    pub(super) images: Vec<TableCellImage>,
    pub(super) plain_len: usize,
    max_word_len: usize,
    content_em: f32,
    max_short_word_em: f32,
    cur_word_chars: usize,
    cur_word_em: f32,
    has_chip: bool,
    pub(super) is_header: bool,
}

impl TableCell<'_> {
    pub(super) fn new(is_header: bool) -> Self {
        Self {
            content: InlineParagraph::default(),
            checkbox: None,
            images: Vec::new(),
            plain_len: 0,
            max_word_len: 0,
            content_em: 0.0_f32,
            max_short_word_em: 0.0_f32,
            cur_word_chars: 0,
            cur_word_em: 0.0_f32,
            has_chip: false,
            is_header,
        }
    }

    pub(super) fn break_word(&mut self) {
        self.cur_word_chars = 0;
        self.cur_word_em = 0.0_f32;
    }

    pub(super) fn record_image_thumb(&mut self) {
        self.plain_len = self.plain_len.max(12);
        self.content_em = self.content_em.max(7.5_f32);
        self.max_short_word_em = self.max_short_word_em.max(6.0_f32);
    }

    pub(super) fn record_metrics(&mut self, text: &str, is_mono: bool, is_strong: bool) {
        let weight = if is_strong { 1.07_f32 } else { 1.0_f32 };
        if is_mono && !text.trim().is_empty() {
            self.has_chip = true;
        }
        for c in text.chars() {
            self.plain_len += 1;
            let cw = table_char_width_em(c, is_mono) * weight;
            self.content_em += cw;
            if c.is_whitespace() {
                self.cur_word_chars = 0;
                self.cur_word_em = 0.0_f32;
            } else {
                self.cur_word_chars += 1;
                if self.cur_word_chars <= 12 {
                    self.cur_word_em += cw;
                    self.max_short_word_em = self.max_short_word_em.max(self.cur_word_em);
                }
                self.max_word_len = self.max_word_len.max(self.cur_word_chars);
            }
        }
    }
}

pub(super) struct TableState<'a> {
    pub(super) alignments: &'a [Alignment],
    pub(super) rows: Vec<Vec<TableCell<'a>>>,
    pub(super) in_head: bool,
    pub(super) hit_active: bool,
}

fn compute_table_column_widths(
    rows: &[Vec<TableCell<'_>>],
    columns: usize,
    avail: f32,
    style: MarkdownStyle,
) -> Vec<f32> {
    #[derive(Clone, Copy)]
    struct ColMetric {
        max_chars: usize,
        max_word: usize,
        max_content_em: f32,
        max_short_word_em: f32,
        has_checkbox: bool,
        has_chip: bool,
    }

    let scale = style.scale();
    let body_px = style.table_body_size();
    let mut metrics = vec![
        ColMetric {
            max_chars: 3,
            max_word: 3,
            max_content_em: 1.8_f32,
            max_short_word_em: 1.8_f32,
            has_checkbox: false,
            has_chip: false,
        };
        columns
    ];
    for row in rows {
        for (c, cell) in row.iter().enumerate().take(columns) {
            let m = &mut metrics[c];
            m.max_chars = m.max_chars.max(cell.plain_len);
            m.max_word = m.max_word.max(cell.max_word_len);
            m.max_content_em = m.max_content_em.max(cell.content_em);
            m.max_short_word_em = m.max_short_word_em.max(cell.max_short_word_em);
            m.has_checkbox |= cell.checkbox.is_some();
            m.has_chip |= cell.has_chip;
        }
    }

    // Account for exact horizontal cell padding (`Margin::symmetric(8, 6)` -> 16px) plus
    // rounding/kerning headroom so short single-word cells (`TUNING`, `ACTIVE`, `PASSED`,
    // `Status`) stay unbroken on one line whenever total table width permits.
    let cell_pad = 16.0_f32 + 8.0_f32 * scale;
    let char_w = 7.4_f32 * scale;
    let min_word_widths: Vec<f32> = metrics
        .iter()
        .map(|m| {
            let extra = (if m.has_checkbox { 20.0_f32 * scale } else { 0.0_f32 })
                + (if m.has_chip { 4.0_f32 * scale } else { 0.0_f32 });
            (m.max_short_word_em * body_px + cell_pad + extra)
                .clamp(54.0_f32 * scale, 128.0_f32 * scale)
        })
        .collect();

    let mut natural: Vec<f32> = metrics
        .iter()
        .zip(&min_word_widths)
        .map(|(m, &min_word_w)| {
            let extra = (if m.has_checkbox { 20.0_f32 * scale } else { 0.0_f32 })
                + (if m.has_chip { 4.0_f32 * scale } else { 0.0_f32 });
            let content_w = (m.max_content_em.min(36.0_f32) * body_px)
                .max((m.max_chars.min(52) as f32) * char_w)
                + cell_pad
                + extra;
            let word_w = (m.max_word.min(18) as f32) * char_w + cell_pad + extra;
            content_w
                .max(word_w)
                .max(min_word_w)
                .clamp(56.0_f32 * scale, 340.0_f32 * scale)
        })
        .collect();

    let target_total = (avail - 2.0_f32).max(120.0_f32);
    let sum_nat: f32 = natural.iter().sum();
    if sum_nat < target_total && sum_nat > 0.0_f32 {
        let extra = target_total - sum_nat;
        let sum_w: f32 = metrics
            .iter()
            .map(|m| (m.max_chars.clamp(3, 64) as f32).powf(0.85_f32))
            .sum::<f32>()
            .max(1.0_f32);
        for (w, m) in natural.iter_mut().zip(&metrics) {
            let weight = (m.max_chars.clamp(3, 64) as f32).powf(0.85_f32);
            *w += extra * (weight / sum_w);
        }
    } else if sum_nat > target_total {
        let col_mins: Vec<f32> = min_word_widths
            .iter()
            .zip(&natural)
            .map(|(&min_word_w, &nat)| min_word_w.min(nat))
            .collect();
        let sum_min: f32 = col_mins.iter().sum();
        if sum_min <= target_total {
            let flex_total = (sum_nat - sum_min).max(1.0_f32);
            let budget = (target_total - sum_min).max(0.0_f32);
            for (w, &min_w) in natural.iter_mut().zip(&col_mins) {
                let flex = (*w - min_w).max(0.0_f32);
                *w = min_w + budget * (flex / flex_total);
            }
        } else {
            for (w, &min_w) in natural.iter_mut().zip(&col_mins) {
                *w = w.clamp(min_w.max(68.0_f32 * scale), 260.0_f32 * scale);
            }
        }
    }
    natural
}

#[allow(clippy::too_many_arguments)]
pub(super) fn table_cell_format(
    p: theme::Palette,
    dark: bool,
    style: MarkdownStyle,
    is_header: bool,
    mono: bool,
    math: bool,
    strong: usize,
    emphasis: usize,
    strike: usize,
    html: InlineHtmlStyle,
    is_link: bool,
    link_color: Color32,
) -> egui::TextFormat {
    let is_strong = is_header || strong > 0 || html.strong > 0;
    let is_em = emphasis > 0 || html.em > 0;
    let is_strike = strike > 0 || html.strike > 0;
    let is_kbd = html.kbd > 0;
    let is_mark = html.mark > 0;
    let is_mono = mono || html.code > 0;
    let is_sup = html.sup > 0;
    let is_sub = html.sub > 0 && !is_sup;

    let (mut font_id, synthetic_italics) = if is_kbd {
        (
            FontId::new(
                (style.table_mono_size() * 0.94_f32).clamp(8.5_f32, 26.0_f32),
                theme::font_mono_bold(),
            ),
            is_em,
        )
    } else if is_mono || math {
        let family = if is_strong {
            theme::font_mono_bold()
        } else {
            FontFamily::Monospace
        };
        (FontId::new(style.table_mono_size(), family), is_em)
    } else if is_strong {
        (
            FontId::new(style.table_body_size(), theme::font_semibold()),
            is_em,
        )
    } else if is_em {
        (
            FontId::new(style.table_body_size(), theme::font_italic()),
            false,
        )
    } else {
        (FontId::proportional(style.table_body_size()), false)
    };
    if is_sup || is_sub {
        font_id.size = (font_id.size * 0.72_f32).clamp(7.5_f32, 24.0_f32);
    }

    let (background, color, expand_bg) = if is_kbd {
        let bg = if dark {
            p.hover.lerp_to_gamma(p.border, 0.35_f32)
        } else {
            p.hover.lerp_to_gamma(p.border, 0.25_f32)
        };
        (
            bg,
            if is_link {
                link_color
            } else {
                p.ink_on(body_ink(p, dark, true), bg)
            },
            2.2_f32,
        )
    } else if is_mark {
        let bg = p
            .amber
            .gamma_multiply(if dark { 0.30_f32 } else { 0.28_f32 });
        (
            bg,
            if is_link {
                link_color
            } else {
                p.ink_on(p.text, bg)
            },
            0.5_f32,
        )
    } else if math {
        let (math_bg, math_fg, _) = math_colors(p, dark);
        (math_bg, if is_link { link_color } else { math_fg }, 1.5_f32)
    } else if is_mono {
        let bg = if dark { p.plinth } else { p.header };
        (
            bg,
            if is_link {
                link_color
            } else {
                p.ink_on(p.accent, bg)
            },
            1.5_f32,
        )
    } else {
        (
            Color32::TRANSPARENT,
            if is_link {
                link_color
            } else {
                body_ink(p, dark, is_strong)
            },
            0.0_f32,
        )
    };

    // In `epaint` `glyph.pos.y = font_impl_ascent + valign.to_factor() * (max_row_height - line_height)`.
    // Table cells use natural row height (`None`), so lowering `<sub>` below the baseline requires a
    // tighter `line_height` for the subscript section.
    let line_height = if is_sub {
        let factor = if is_mono || math || is_kbd {
            1.08_f32
        } else {
            1.0_f32
        };
        Some(font_id.size * factor)
    } else {
        None
    };

    let mut fmt = egui::TextFormat {
        font_id,
        extra_letter_spacing: if is_kbd { 0.22_f32 } else { 0.0_f32 },
        line_height,
        color,
        italics: synthetic_italics,
        underline: if is_link {
            Stroke::new(0.8_f32, link_color.gamma_multiply(0.55_f32))
        } else if html.underline > 0 {
            Stroke::new(0.9_f32, color.gamma_multiply(0.75_f32))
        } else {
            Stroke::NONE
        },
        strikethrough: if is_strike {
            Stroke::new(1.0_f32, p.muted)
        } else {
            Stroke::NONE
        },
        background,
        expand_bg,
        ..Default::default()
    };
    if is_sup {
        fmt.valign = Align::TOP;
    } else if is_sub {
        fmt.valign = Align::BOTTOM;
    } else if is_kbd || is_mono || math {
        fmt.valign = Align::Center;
    }
    fmt
}

#[allow(clippy::too_many_arguments)]
fn render_table_cell_images(
    ui: &mut Ui,
    images: &[TableCellImage],
    base: Option<&std::path::Path>,
    inner_w: f32,
    style: MarkdownStyle,
    p: theme::Palette,
    dark: bool,
) {
    let scale = style.scale();
    let max_w = inner_w.min(148.0_f32 * scale).max(24.0_f32);
    let max_h = (96.0_f32 * scale).max(24.0_f32);
    for img in images {
        if let Some(uri) = base.and_then(|b| resolve_local_image_uri(b, &img.target)) {
            record_local_image_uri(ui.ctx(), &uri);
            let resp = ui.add(
                egui::Image::new(uri)
                    .max_size(egui::vec2(max_w, max_h))
                    .corner_radius(3.0_f32)
                    .alt_text(img.alt.as_str()),
            );
            if !img.alt.is_empty() {
                resp.on_hover_text(img.alt.as_str());
            }
        } else if let Some((tex, natural_size, is_svg)) =
            load_data_uri_image_texture(ui.ctx(), &img.target)
        {
            let divisor = if is_svg { 2.0_f32 } else { 1.0_f32 };
            let nat_w = (natural_size[0] as f32 / divisor).max(1.0_f32);
            let nat_h = (natural_size[1] as f32 / divisor).max(1.0_f32);
            let fit = (max_w / nat_w).min(max_h / nat_h).min(1.0_f32);
            let size = egui::vec2((nat_w * fit).max(1.0_f32), (nat_h * fit).max(1.0_f32));
            let draw_thumb = |ui: &mut Ui| {
                let mut w = egui::Image::new(&tex)
                    .fit_to_exact_size(size)
                    .corner_radius(3.0_f32);
                if !img.alt.is_empty() {
                    w = w.alt_text(img.alt.as_str());
                }
                let resp = ui.add(w);
                if !img.alt.is_empty() {
                    resp.on_hover_text(img.alt.as_str());
                }
            };
            if is_svg {
                egui::Frame::new()
                    .fill(Color32::from_rgb(252, 250, 244))
                    .stroke(Stroke::new(0.75_f32, p.hairline))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::same(4))
                    .show(ui, draw_thumb);
            } else {
                draw_thumb(ui);
            }
        } else {
            let caption = if img.alt.trim().is_empty() {
                format!("[image: {}]", img.target)
            } else {
                format!("[image: {}]", img.alt.trim())
            };
            let bg = if dark { p.plinth } else { p.header };
            egui::Frame::new()
                .fill(bg)
                .corner_radius(3)
                .inner_margin(egui::Margin::symmetric(4, 1))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(caption)
                            .monospace()
                            .size(style.table_mono_size())
                            .color(p.muted),
                    );
                });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_table_block(
    ui: &mut Ui,
    alignments: &[Alignment],
    rows: Vec<Vec<TableCell<'_>>>,
    base: Option<&std::path::Path>,
    quote: usize,
    details_depth: usize,
    names: &[(String, String)],
    style: MarkdownStyle,
    p: theme::Palette,
    dark: bool,
) -> Option<usize> {
    let scale = style.scale();
    let follow = std::cell::Cell::new(None);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let left_indent = (quote as f32) * style.quote_indent_step()
        + (details_depth as f32) * 12.0_f32 * scale;
    let right_pad = (if quote > 0 {
        10.0_f32 * scale
    } else {
        0.0_f32
    }) + (if details_depth > 0 {
        12.0_f32 * scale
    } else {
        0.0_f32
    });
    let avail = (ui.available_width() - left_indent - right_pad).max(120.0_f32);
    let id = ui.next_auto_id();
    let width_cache_id = id.with("md-tbl-col-widths");
    let avail_half_px = (avail * 2.0_f32).round().max(0.0_f32) as u32;
    let body_bits = style.body_size.to_bits();
    let row_count = rows.len();
    let sig = table_metrics_signature(&rows, columns);
    let col_widths: Arc<[f32]> = if let Some(cached) = ui
        .ctx()
        .data(|d| d.get_temp::<CachedTableWidths>(width_cache_id))
        .filter(|c| {
            c.avail_half_px == avail_half_px
                && c.body_bits == body_bits
                && c.columns == columns
                && c.row_count == row_count
                && c.sig == sig
        })
    {
        cached.widths
    } else {
        let computed: Arc<[f32]> =
            compute_table_column_widths(&rows, columns, avail, style).into();
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                width_cache_id,
                CachedTableWidths {
                    avail_half_px,
                    body_bits,
                    columns,
                    row_count,
                    sig,
                    widths: Arc::clone(&computed),
                },
            );
        });
        computed
    };
    let total_w: f32 = col_widths.iter().sum();
    let zebra = if dark {
        p.panel.lerp_to_gamma(p.field, 0.50_f32)
    } else {
        p.panel.lerp_to_gamma(p.header, 0.36_f32)
    };
    let render_table = |ui: &mut Ui| {
        let plate = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(1)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                egui::ScrollArea::horizontal()
                    .id_salt(("markdown-table", id))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_min_width(total_w);
                        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                        let row_count = rows.len();
                        for (n, row) in rows.into_iter().enumerate() {
                            let bg_slot = ui.painter().add(egui::Shape::Noop);
                            let mut cells = row.into_iter();
                            let row_resp = ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                for col_i in 0..columns {
                                    let col_w = col_widths[col_i];
                                    let cell = cells
                                        .next()
                                        .unwrap_or_else(|| TableCell::new(n == 0));
                                    let inner_w = (col_w - 16.0_f32).max(24.0_f32);
                                    let col_align = match alignments
                                        .get(col_i)
                                        .copied()
                                        .unwrap_or(Alignment::None)
                                    {
                                        Alignment::Center => Align::Center,
                                        Alignment::Right => Align::Max,
                                        Alignment::Left | Alignment::None => {
                                            Align::Min
                                        }
                                    };
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(col_w, 0.0_f32),
                                        egui::Layout::top_down(col_align),
                                        |ui| {
                                            ui.set_width(col_w);
                                            egui::Frame::NONE
                                                .inner_margin(
                                                    egui::Margin::symmetric(8, 6),
                                                )
                                                .show(ui, |ui| {
                                                    ui.set_width(inner_w);
                                                    let has_text = !cell
                                                        .content
                                                        .segments_empty();
                                                    if let Some(checked) =
                                                        cell.checkbox
                                                    {
                                                        ui.horizontal_top(|ui| {
                                                            ui.spacing_mut()
                                                                .item_spacing
                                                                .x = 0.0_f32;
                                                            let box_side =
                                                                (12.5_f32 * scale)
                                                                    .clamp(
                                                                        9.5_f32,
                                                                        20.0_f32,
                                                                    );
                                                            let line_h =
                                                                (style.table_body_size()
                                                                    * 1.35_f32)
                                                                    .max(box_side);
                                                            let gutter_w = box_side
                                                                + 6.0_f32 * scale;
                                                            let (cb_rect, _) = ui
                                                                .allocate_exact_size(
                                                                    egui::vec2(
                                                                        gutter_w,
                                                                        line_h,
                                                                    ),
                                                                    egui::Sense::hover(),
                                                                );
                                                            let by = cb_rect.top()
                                                                + (line_h
                                                                    - box_side)
                                                                    * 0.5_f32;
                                                            let box_rect =
                                                                Rect::from_min_size(
                                                                    egui::pos2(
                                                                        cb_rect
                                                                            .left(),
                                                                        by,
                                                                    ),
                                                                    egui::vec2(
                                                                        box_side,
                                                                        box_side,
                                                                    ),
                                                                );
                                                            paint_vector_checkbox(
                                                                ui.painter(),
                                                                box_rect,
                                                                checked,
                                                                p,
                                                                dark,
                                                            );
                                                            if has_text {
                                                                let text_w =
                                                                    (inner_w
                                                                        - gutter_w)
                                                                        .max(
                                                                            20.0_f32,
                                                                        );
                                                                ui.vertical(|ui| {
                                                                    ui.set_max_width(
                                                                        text_w,
                                                                    );
                                                                    if let Some(i) =
                                                                        cell.content
                                                                            .show_cell(
                                                                                ui,
                                                                                text_w,
                                                                                col_align,
                                                                                names,
                                                                            )
                                                                    {
                                                                        follow.set(
                                                                            Some(i),
                                                                        );
                                                                    }
                                                                });
                                                            }
                                                        });
                                                    } else if has_text
                                                        || cell.images.is_empty()
                                                    {
                                                        if let Some(i) = cell
                                                            .content
                                                            .show_cell(
                                                                ui, inner_w,
                                                                col_align, names,
                                                            )
                                                        {
                                                            follow.set(Some(i));
                                                        }
                                                    }
                                                    if !cell.images.is_empty() {
                                                        if cell.checkbox.is_some()
                                                            || has_text
                                                        {
                                                            ui.add_space(
                                                                4.0_f32 * scale,
                                                            );
                                                        }
                                                        render_table_cell_images(
                                                            ui,
                                                            &cell.images,
                                                            base,
                                                            inner_w,
                                                            style,
                                                            p,
                                                            dark,
                                                        );
                                                    }
                                                });
                                        },
                                    );
                                }
                            });
                            let row_rect = Rect::from_min_max(
                                row_resp.response.rect.min,
                                egui::pos2(
                                    row_resp.response.rect.left() + total_w,
                                    row_resp.response.rect.bottom(),
                                ),
                            );
                            let fill = if n == 0 {
                                Some(p.header)
                            } else if n % 2 == 0 {
                                Some(zebra)
                            } else {
                                None
                            };
                            if let Some(bg) = fill {
                                let row_corners = if row_count == 1 {
                                    CornerRadius::same(5)
                                } else if n == 0 {
                                    CornerRadius {
                                        nw: 5,
                                        ne: 5,
                                        sw: 0,
                                        se: 0,
                                    }
                                } else if n + 1 == row_count {
                                    CornerRadius {
                                        nw: 0,
                                        ne: 0,
                                        sw: 5,
                                        se: 5,
                                    }
                                } else {
                                    CornerRadius::ZERO
                                };
                                ui.painter().set(
                                    bg_slot,
                                    egui::epaint::RectShape::filled(
                                        row_rect,
                                        row_corners,
                                        bg,
                                    ),
                                );
                            }
                            let mut vx = row_rect.left();
                            for &col_w in
                                col_widths.iter().take(columns.saturating_sub(1))
                            {
                                vx += col_w;
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(vx, row_rect.top()),
                                        egui::pos2(vx, row_rect.bottom()),
                                    ],
                                    Stroke::new(
                                        0.75_f32,
                                        p.hairline.gamma_multiply(0.80_f32),
                                    ),
                                );
                            }
                            if n + 1 < row_count {
                                let rule_stroke = if n == 0 {
                                    Stroke::new(1.0_f32, p.border)
                                } else {
                                    Stroke::new(
                                        0.75_f32,
                                        p.hairline.gamma_multiply(0.85_f32),
                                    )
                                };
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(
                                            row_rect.left(),
                                            row_rect.bottom(),
                                        ),
                                        egui::pos2(
                                            row_rect.right(),
                                            row_rect.bottom(),
                                        ),
                                    ],
                                    rule_stroke,
                                );
                            }
                        }
                    });
            });
        design::specimen_card_chrome(
            ui.painter(),
            plate.response.rect,
            6.0_f32,
            None,
            p,
            dark,
        );
    };
    if left_indent > 0.0_f32 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0_f32;
            ui.add_space(left_indent);
            ui.vertical(|ui| {
                ui.set_width(avail);
                render_table(ui);
            });
        });
    } else {
        render_table(ui);
    }
    ui.add_space(5.0_f32 * scale);
    follow.get()
}
