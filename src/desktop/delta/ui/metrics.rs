//! Structured metrics visual delta cards (virtualized) and metric polarity helpers.

use super::primitives::{
    contains_ascii_ci, paint_calm_filter_notice, paint_calm_notice, paint_micro_inline_pill,
    truncate_chars,
};
use super::super::{ChangeKind, FileRevision, MetricDeltaRow, MetricsDeltaData};
use super::{FilterCacheKind, FilteredListCache};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, Margin, Rect, RichText, Sense, Stroke, Ui,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_metrics_inspector_body(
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
    if let Some((r0, r1)) = m.row_delta {
        if r0 != r1 || r1 > 0 {
            let strip_h = 20.0_f32;
            let (tone, delta_txt, tip) = match r1.cmp(&r0) {
                std::cmp::Ordering::Greater => (
                    theme::GREEN,
                    Some(format!("(+{})", r1 - r0)),
                    format!("Row count increased from {r0} to {r1}"),
                ),
                std::cmp::Ordering::Less => (
                    theme::CORAL,
                    Some(format!("(\u{2212}{})", r0 - r1)),
                    format!("Row count decreased from {r0} to {r1}"),
                ),
                std::cmp::Ordering::Equal => (
                    p.muted,
                    None,
                    format!("Row count unchanged ({r1} rows)"),
                ),
            };
            let pill_label = format!("{r0}\u{2192}{r1} rows");
            ui.allocate_ui_with_layout(
                vec2(ui.available_width().max(120.0_f32), strip_h),
                egui::Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    paint_micro_inline_pill(ui, &pill_label, tone, true, p).on_hover_text(tip);
                    if let Some(d_txt) = delta_txt {
                        ui.label(
                            RichText::new(d_txt)
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted),
                        );
                    }
                },
            );
        }
    }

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
                        ui.label(design::mono_bold(&after_s, 11.5_f32).color(ink));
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

pub(super) fn metric_row_tone(row: &MetricDeltaRow, p: theme::Palette) -> Color32 {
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

pub(super) fn short_metric_leaf(key: &str) -> &str {
    key.rsplit(['.', '/', '['])
        .next()
        .map(|s| s.trim_end_matches(']'))
        .filter(|s| !s.is_empty())
        .unwrap_or(key)
}

pub(super) fn format_compact_number(v: f64) -> String {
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
