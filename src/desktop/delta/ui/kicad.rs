//! KiCad PCB & Schematic interactive visual diff inspector body.

use super::primitives::{
    contains_ascii_ci, paint_calm_filter_notice, paint_compact_filter_input,
};
use super::super::FileRevision;
use super::{FilterCacheKind, FilteredListCache};
use crate::desktop::{
    design,
    renderers::kicad::diff::{paint_kicad_diff_interactive, KicadDiff, KicadDiffViewState},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, CursorIcon, FontId, Margin, Sense, Stroke, Ui,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_kicad_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    kdiff: &KicadDiff,
    kicad_state: &mut KicadDiffViewState,
    filter: &mut String,
    cache: &mut FilteredListCache,
    body_h: f32,
    compact: bool,
    p: theme::Palette,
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
                design::quiet_section_label(ui, &format!("Changed elements ({})", items.len()));
            },
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if kdiff.changed_bbox().valid {
                    let fill = p.wash(p.accent);
                    let ink = p.ink_on(p.accent, fill);
                    if ui
                        .add(
                            egui::Button::new(
                                design::semibold("Zoom to changes", 10.5_f32).color(ink),
                            )
                            .fill(fill)
                            .stroke(Stroke::new(0.8_f32, p.border_for(p.accent)))
                            .corner_radius(CornerRadius::same(5))
                            .small()
                            .min_size(vec2(0.0_f32, 20.0_f32)),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Frame all added, removed, and moved elements")
                        .clicked()
                    {
                        kicad_state.selected_item = None;
                        kicad_state.zoom_to_changes(kdiff);
                        ui.ctx().request_repaint();
                    }
                }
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
