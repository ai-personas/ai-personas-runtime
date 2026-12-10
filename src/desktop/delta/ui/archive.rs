//! Archive manifest diff, Code symbol/hunk pane, and SummaryOnly / Loading fallback bodies.

use super::hunks::{hunk_highlight_mode_for_rev, paint_virtualized_hunks};
use super::primitives::{
    contains_ascii_ci, format_byte_delta, paint_calm_filter_notice, paint_calm_notice,
    paint_micro_inline_pill,
};
use super::super::{ArchiveDeltaData, CodeDeltaData, DeltaResult, FileRevision};
use super::thumbs::paint_monogram_mini_thumb;
use super::{ArchiveVirtualRow, FilterCacheKind, FilteredListCache};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind,
    TextStyle, TextWrapMode, Ui, WidgetText,
};

const ROW_H_ARCHIVE: f32 = 22.0_f32;

// ---------------------------------------------------------------------------
// Code Diff (Symbol Pills + Virtualized Syntax-Tinted Hunks)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_code_inspector_body(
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
    if !c.changed_symbols.is_empty() {
        let strip_h = 22.0_f32;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width().max(120.0_f32), strip_h),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(("delta-code-syms", rev.id))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        for sym in c.changed_symbols.iter().take(16) {
                            paint_micro_inline_pill(ui, sym, p.blue, true, p);
                        }
                    });
            },
        );
    }

    let trunc_h = if c.truncated { 20.0_f32 } else { 0.0_f32 };
    let diff_h = (body_bottom - ui.cursor().min.y - trunc_h).max(80.0_f32);
    let hl_mode = hunk_highlight_mode_for_rev(rev, None);
    paint_virtualized_hunks(
        ui,
        ("delta-code-hunks", rev.id),
        rev.id,
        FilterCacheKind::Code,
        &c.hunks,
        hl_mode,
        filter,
        cache,
        diff_h,
        compact,
        p,
        dark,
    );

    if c.truncated {
        ui.label(
            design::italic(
                "Diff truncated to preview budget · full file retained in workspace",
                10.5_f32,
            )
            .color(p.muted),
        );
    }
}

// ---------------------------------------------------------------------------
// Archive Diff (Virtualized Added / Modified / Removed Rows)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_archive_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    a: &ArchiveDeltaData,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
) {
    let total_changed = a
        .added
        .len()
        .saturating_add(a.modified.len())
        .saturating_add(a.removed.len());

    let scroll_h = body_h.max(80.0_f32);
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
                                    FontId::new(9.8_f32, theme::font_mono_bold()),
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
                                    0 => (
                                        "+",
                                        theme::GREEN,
                                        a.added.get(idx).map(String::as_str).unwrap_or(""),
                                    ),
                                    1 => (
                                        "~",
                                        p.amber,
                                        a.modified.get(idx).map(String::as_str).unwrap_or(""),
                                    ),
                                    _ => (
                                        "−",
                                        theme::CORAL,
                                        a.removed.get(idx).map(String::as_str).unwrap_or(""),
                                    ),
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
                                    pos2(
                                        r.left() + 6.0_f32,
                                        r.center().y - sym_g.size().y * 0.5_f32,
                                    ),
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
// SummaryOnly & Loading Fallback (Zero 60Hz Spinner!)
// ---------------------------------------------------------------------------

pub(super) fn paint_summary_only_body(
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
                        egui::Label::new(design::semibold(title, 12.5_f32).color(p.text)).wrap(),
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

pub(super) fn paint_loading_body(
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
                        design::semibold("Computing visual delta…", 12.2_f32).color(p.text),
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
                        egui::Label::new(
                            RichText::new(meta)
                                .monospace()
                                .size(10.5_f32)
                                .color(p.muted),
                        )
                        .truncate(),
                    );
                });
            });
        });
}
