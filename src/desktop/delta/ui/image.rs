//! Pro image visual diff inspector (Split · Wipe · Onion · Heat),
//! single-revision image canvas, and floating glass HUD controls.

use super::primitives::{
    paint_checkerboard, paint_corner_pill_bl, paint_corner_pill_tc, paint_corner_pill_tl,
    paint_corner_pill_tr, UV_FULL,
};
use super::super::{service::DeltaService, ChangeKind, FileRevision, ImageDeltaData};
use super::{DeltaInspectorState, ImageDiffMode};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect,
    RichText, Sense, Stroke, StrokeKind, TextWrapMode, Ui, Vec2,
};

pub(super) const IMAGE_MIN_ZOOM: f32 = 0.25_f32;
const IMAGE_MAX_ZOOM: f32 = 12.0_f32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageBackingKind {
    Opaque,
    TransparentLightInk,
    TransparentDarkInk,
}

fn color_image_has_pixels(img: &egui::ColorImage) -> bool {
    img.size[0] > 0 && img.size[1] > 0 && !img.pixels.is_empty()
}

pub(super) fn image_has_both_revisions(img: &ImageDeltaData) -> bool {
    img.before_rgba
        .as_deref()
        .is_some_and(color_image_has_pixels)
        && color_image_has_pixels(&img.after_rgba)
}

fn analyze_image_backing(img: &egui::ColorImage) -> ImageBackingKind {
    let w = img.size[0];
    let h = img.size[1];
    let total = w.saturating_mul(h);
    if total == 0 || img.pixels.len() < total {
        return ImageBackingKind::Opaque;
    }
    let step_x = (w / 128).max(1);
    let step_y = (h / 128).max(1);
    let mut sampled: usize = 0;
    let mut transparent: usize = 0;
    let mut visible: usize = 0;
    let mut dark_ink: usize = 0;
    let mut luma_sum: f64 = 0.0;

    let mut y = 0;
    while y < h {
        let row_off = y * w;
        let mut x = 0;
        while x < w {
            let px = img.pixels[row_off + x];
            sampled += 1;
            let a = px.a();
            if a < 250 {
                transparent += 1;
            }
            if a >= 24 {
                visible += 1;
                // `ColorImage` stores premultiplied RGBA in `Color32`; dividing by `a`
                // recovers unpremultiplied relative sRGB luminance in `[0.0, 1.0]`.
                let premul_lum = 0.2126_f64 * f64::from(px.r())
                    + 0.7152_f64 * f64::from(px.g())
                    + 0.0722_f64 * f64::from(px.b());
                let luma = (premul_lum / f64::from(a)).clamp(0.0, 1.0);
                luma_sum += luma;
                if luma < 0.42 {
                    dark_ink += 1;
                }
            }
            x += step_x;
        }
        y += step_y;
    }

    if sampled == 0 || transparent.saturating_mul(100) < sampled.saturating_mul(5) {
        return ImageBackingKind::Opaque;
    }
    if visible == 0 {
        return ImageBackingKind::TransparentLightInk;
    }
    let avg_luma = luma_sum / visible as f64;
    if avg_luma < 0.48
        || (dark_ink.saturating_mul(100) >= visible.saturating_mul(25) && avg_luma < 0.65)
    {
        ImageBackingKind::TransparentDarkInk
    } else {
        ImageBackingKind::TransparentLightInk
    }
}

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
pub(super) fn paint_image_inspector_body(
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
    let has_after = color_image_has_pixels(&img.after_rgba);
    let has_before = img
        .before_rgba
        .as_deref()
        .is_some_and(color_image_has_pixels);
    let has_both = has_before && has_after;

    if !has_both {
        paint_single_image_inspector_body(
            ui, rev, img, has_before, has_after, service, state, body_h, p, dark,
        );
        return;
    }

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
            let any_dbl =
                (left_resp.double_clicked() || right_resp.double_clicked()) && !press_in_hud;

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
                    let rail_halo = if dark {
                        Color32::from_rgba_unmultiplied(10, 12, 14, 138)
                    } else {
                        Color32::from_rgba_unmultiplied(253, 251, 246, 175)
                    };
                    painter.line_segment([rail_top, rail_bot], Stroke::new(3.5_f32, rail_halo));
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
                    painter.line_segment(
                        [rail_top, rail_bot],
                        Stroke::new(1.5_f32, handle_accent),
                    );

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
                    let pct =
                        (state.onion_alpha.clamp(0.0_f32, 1.0_f32) * 100.0_f32).round() as u8;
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
                        let bx0 =
                            img_rect.left() + img_rect.width() * x0.clamp(0.0_f32, 1.0_f32);
                        let by0 =
                            img_rect.top() + img_rect.height() * y0.clamp(0.0_f32, 1.0_f32);
                        let bx1 =
                            img_rect.left() + img_rect.width() * x1.clamp(0.0_f32, 1.0_f32);
                        let by1 =
                            img_rect.top() + img_rect.height() * y1.clamp(0.0_f32, 1.0_f32);
                        let br =
                            Rect::from_min_max(pos2(bx0, by0), pos2(bx1, by1)).expand(2.0_f32);
                        let bbox_col = p.ink_on(p.amber, p.plinth);
                        painter.rect_stroke(
                            br.expand(1.5_f32),
                            CornerRadius::same(4),
                            Stroke::new(
                                3.0_f32,
                                bbox_col.gamma_multiply(if dark { 0.30_f32 } else { 0.22_f32 }),
                            ),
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
fn paint_single_image_inspector_body(
    ui: &mut Ui,
    rev: &FileRevision,
    img: &ImageDeltaData,
    has_before: bool,
    has_after: bool,
    service: &mut DeltaService,
    state: &mut DeltaInspectorState,
    body_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let canvas_h = body_h.max(110.0_f32);
    let avail_w = ui.available_width().max(140.0_f32);
    state.wipe_dragging = false;

    let (is_deleted, single_img, single_dims, single_tex) = if has_after {
        let after_id = format!("delta-img:{}:after", rev.current.blob_digest);
        let tex = service.get_or_upload_texture(ui.ctx(), &after_id, &img.after_rgba);
        let dims = [img.after_size[0].max(1), img.after_size[1].max(1)];
        (
            rev.change_kind == ChangeKind::Retired,
            Some(img.after_rgba.as_ref()),
            dims,
            tex,
        )
    } else if has_before {
        let tex = img.before_rgba.as_ref().and_then(|b_img| {
            let prev_tag = rev
                .previous
                .as_ref()
                .map_or("prev", |s| s.blob_digest.as_str());
            let before_id = format!("delta-img:{prev_tag}:before");
            service.get_or_upload_texture(ui.ctx(), &before_id, b_img)
        });
        let raw_dims = img.before_size.unwrap_or(img.after_size);
        let dims = [raw_dims[0].max(1), raw_dims[1].max(1)];
        (true, img.before_rgba.as_deref(), dims, tex)
    } else {
        let dims = [img.after_size[0].max(1), img.after_size[1].max(1)];
        (rev.change_kind == ChangeKind::Retired, None, dims, None)
    };

    let popup_open = egui::Popup::is_any_open(ui.ctx());
    let (pointer_pos, press_origin) =
        ui.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
    let hud_contains = |pos: egui::Pos2| {
        state
            .prev_image_hud_rect
            .is_some_and(|r| r.expand(3.0_f32).contains(pos))
    };
    let pointer_over_hud = popup_open || pointer_pos.is_some_and(hud_contains);
    let press_in_hud = popup_open || press_origin.is_some_and(hud_contains);

    let (well, resp) = ui.allocate_exact_size(vec2(avail_w, canvas_h), Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(well);
    painter.rect(
        well,
        CornerRadius::same(6),
        p.plinth,
        Stroke::new(0.9_f32, p.border),
        StrokeKind::Inside,
    );

    let stage_inset = if canvas_h >= 160.0_f32 {
        10.0_f32
    } else {
        6.0_f32
    };
    let stage = well.shrink(stage_inset);
    if let Some(ref tex) = single_tex {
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

        let dims_vec = vec2(single_dims[0] as f32, single_dims[1] as f32);
        let frame = compute_shared_image_frame(
            stage,
            None,
            dims_vec,
            state.image_zoom,
            state.image_pan,
        );
        let img_rect = frame.after_rect;

        let backing = match state.single_image_backing {
            Some((cached_id, cached_after, kind))
                if cached_id == rev.id && cached_after == has_after =>
            {
                kind
            }
            _ => {
                let kind = single_img.map_or(ImageBackingKind::Opaque, analyze_image_backing);
                state.single_image_backing = Some((rev.id, has_after, kind));
                kind
            }
        };

        match backing {
            ImageBackingKind::TransparentDarkInk if dark => {
                // Warm archival ivory backing + subtle outer halo so dark transparent ink
                // remains crisp and legible against Graphite Dark.
                let halo_rect = img_rect.expand(5.0_f32);
                let plate_rect = img_rect.expand(2.0_f32);
                painter.rect_filled(
                    halo_rect,
                    CornerRadius::same(7),
                    Color32::from_rgba_unmultiplied(252, 250, 245, 22),
                );
                painter.rect(
                    plate_rect,
                    CornerRadius::same(4),
                    Color32::from_rgb(252, 250, 245),
                    Stroke::new(
                        0.9_f32,
                        Color32::from_rgba_unmultiplied(230, 224, 212, 200),
                    ),
                    StrokeKind::Outside,
                );
                painter.image(tex.id(), img_rect, UV_FULL, Color32::WHITE);
            }
            ImageBackingKind::TransparentDarkInk | ImageBackingKind::TransparentLightInk => {
                paint_checkerboard(&painter, img_rect, dark, 8.0_f32);
                painter.image(tex.id(), img_rect, UV_FULL, Color32::WHITE);
                painter.rect_stroke(
                    img_rect,
                    CornerRadius::ZERO,
                    Stroke::new(0.75_f32, p.hairline),
                    StrokeKind::Outside,
                );
            }
            ImageBackingKind::Opaque => {
                painter.image(tex.id(), img_rect, UV_FULL, Color32::WHITE);
                painter.rect_stroke(
                    img_rect,
                    CornerRadius::ZERO,
                    Stroke::new(0.75_f32, p.hairline),
                    StrokeKind::Outside,
                );
            }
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

    // Quiet single-revision metadata pills (no Before/After diff chrome).
    let chip_box = well.shrink(8.0_f32);
    if is_deleted {
        paint_corner_pill_tl(&painter, chip_box, "Removed", theme::CORAL, p, dark);
    } else {
        if well.width() >= 200.0_f32 {
            paint_corner_pill_tl(&painter, chip_box, "Initial revision", p.muted, p, dark);
        }
        paint_corner_pill_tr(&painter, chip_box, "Added", theme::GREEN, p, dark);
    }
    if single_tex.is_some() && well.width() >= 210.0_f32 && well.height() >= 84.0_f32 {
        let dims_label = format!("{}×{} px", single_dims[0], single_dims[1]);
        paint_corner_pill_bl(&painter, chip_box, &dims_label, p.muted, p, dark);
    }

    // Quiet bottom-right zoom/fit controls only — never `Split | Wipe | Onion | Heat`.
    if single_tex.is_some() {
        paint_single_image_zoom_hud(ui, rev.id, well, state, p, dark);
    } else {
        state.prev_image_hud_rect = None;
        state.prev_image_hud_key = None;
    }
}

fn paint_single_image_zoom_hud(
    ui: &mut Ui,
    rev_id: u64,
    well: Rect,
    state: &mut DeltaInspectorState,
    p: theme::Palette,
    dark: bool,
) {
    if well.width() < 150.0_f32 || well.height() < 64.0_f32 {
        state.prev_image_hud_rect = None;
        state.prev_image_hud_key = None;
        return;
    }

    let (
        glass_bg,
        glass_border,
        glass_text,
        glass_muted,
        glass_accent,
        glass_active_bg,
        glass_hover_bg,
    ) = if dark {
        (
            Color32::from_rgba_unmultiplied(18, 20, 24, 224),
            Color32::from_rgba_unmultiplied(92, 96, 106, 178),
            Color32::from_rgb(240, 237, 230),
            Color32::from_rgb(168, 170, 176),
            p.ink_on(p.accent, Color32::from_rgb(18, 20, 24)),
            Color32::from_rgba_unmultiplied(244, 174, 139, 36),
            Color32::from_rgba_unmultiplied(255, 252, 246, 22),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(251, 249, 244, 236),
            Color32::from_rgba_unmultiplied(178, 173, 162, 205),
            Color32::from_rgb(32, 33, 30),
            Color32::from_rgb(92, 93, 86),
            p.ink_on(p.accent, Color32::from_rgb(251, 249, 244)),
            Color32::from_rgba_unmultiplied(144, 63, 41, 26),
            Color32::from_rgba_unmultiplied(32, 30, 26, 16),
        )
    };

    let is_transformed = (state.image_zoom - 1.0_f32).abs() > 0.02_f32
        || state.image_pan.length_sq() > 9.0_f32;
    let hud_h = 26.0_f32;
    let max_w = (well.width() - 16.0_f32).clamp(80.0_f32, 160.0_f32);
    let right = well.right() - 8.0_f32;
    let bottom = (well.bottom() - 8.0_f32).max(well.top() + hud_h + 4.0_f32);
    let hud_max = Rect::from_min_max(
        pos2((right - max_w).max(well.left() + 8.0_f32), bottom - hud_h),
        pos2(right, bottom),
    );

    let hud_resp = ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(("delta-img-single-zoom-hud", rev_id))
            .max_rect(hud_max)
            .layout(egui::Layout::right_to_left(Align::Center)),
        |ui| {
            ui.set_clip_rect(well.intersect(ui.clip_rect()));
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
                .corner_radius(CornerRadius::same(12))
                .shadow(p.elevated_shadow())
                .inner_margin(Margin::symmetric(5, 2))
                .show(ui, |ui| {
                    ui.set_height(19.0_f32);
                    ui.spacing_mut().item_spacing = vec2(2.0_f32, 0.0_f32);
                    ui.spacing_mut().button_padding = vec2(5.0_f32, 1.0_f32);

                    // Right-to-left emission yields visual `[ − | Fit | + ]` flush bottom-right.
                    let can_zoom_in = state.image_zoom < IMAGE_MAX_ZOOM - 0.01_f32;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("+")
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(if can_zoom_in { glass_text } else { glass_muted }),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(vec2(18.0_f32, 18.0_f32))
                            .wrap_mode(TextWrapMode::Extend),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Zoom in")
                        .clicked()
                    {
                        state.image_zoom =
                            (state.image_zoom * 1.25_f32).clamp(IMAGE_MIN_ZOOM, IMAGE_MAX_ZOOM);
                    }

                    let z_pct = (state.image_zoom * 100.0_f32).round() as i32;
                    let (mid_label, mid_color, mid_tip) = if is_transformed {
                        (
                            format!("{z_pct}%"),
                            glass_accent,
                            "Reset zoom & pan to Fit (or double-click canvas)",
                        )
                    } else {
                        (
                            "Fit".to_owned(),
                            glass_muted,
                            "Fitted to canvas (scroll to zoom, drag to pan)",
                        )
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(mid_label)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(mid_color),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(vec2(26.0_f32, 18.0_f32))
                            .wrap_mode(TextWrapMode::Extend),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mid_tip)
                        .clicked()
                    {
                        state.image_zoom = 1.0_f32;
                        state.image_pan = Vec2::ZERO;
                    }

                    let can_zoom_out = state.image_zoom > IMAGE_MIN_ZOOM + 0.01_f32;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("−")
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(if can_zoom_out { glass_text } else { glass_muted }),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(vec2(18.0_f32, 18.0_f32))
                            .wrap_mode(TextWrapMode::Extend),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Zoom out")
                        .clicked()
                    {
                        state.image_zoom =
                            (state.image_zoom / 1.25_f32).clamp(IMAGE_MIN_ZOOM, IMAGE_MAX_ZOOM);
                    }
                })
                .response
        },
    );

    let pill_rect = hud_resp.inner.rect;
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
    state.prev_image_hud_key = None;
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
    if is_before {
        paint_corner_pill_tl(&painter, well.shrink(6.0_f32), label, tone, p, dark);
    } else {
        paint_corner_pill_tr(&painter, well.shrink(6.0_f32), label, tone, p, dark);
    }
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

    let (
        glass_bg,
        glass_border,
        glass_text,
        glass_muted,
        glass_accent,
        glass_active_bg,
        glass_hover_bg,
    ) = if dark {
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
    let left = (outer_well.center().x - est_w * 0.5_f32).clamp(
        outer_well.left() + 6.0_f32,
        (outer_well.right() - 6.0_f32 - est_w).max(outer_well.left() + 6.0_f32),
    );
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
                        (
                            ImageDiffMode::SideBySide,
                            "Split",
                            "Synchronized side-by-side comparison",
                        ),
                        (
                            ImageDiffMode::Wipe,
                            "Wipe",
                            "Interactive curtain wipe (Before ↔ After)",
                        ),
                        (
                            ImageDiffMode::Onion,
                            "Onion",
                            "Onion-skin opacity blend (0%–100%)",
                        ),
                        (
                            ImageDiffMode::Heatmap,
                            "Heat",
                            "Theme-calibrated pixel delta heatmap",
                        ),
                    ];
                    for (mode, label, tip) in modes {
                        let active = state.image_mode == mode;
                        let fill = if active {
                            glass_active_bg
                        } else {
                            Color32::TRANSPARENT
                        };
                        let fg = if active { glass_accent } else { glass_muted };
                        let rt = if active {
                            design::mono_bold(label, 10.0_f32).color(fg)
                        } else {
                            RichText::new(label).monospace().size(10.0_f32).color(fg)
                        };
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
                        let pct =
                            (state.onion_alpha.clamp(0.0_f32, 1.0_f32) * 100.0_f32).round() as u8;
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
        [
            pos2(r.center().x, r.top() + 1.0_f32),
            pos2(r.center().x, r.bottom() - 1.0_f32),
        ],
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
