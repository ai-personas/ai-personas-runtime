//! Unified studio image canvas (`ImageCanvas`) and built-in raster & SVG renderers.

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{
    design,
    page_view::{self, Orientation},
    theme,
};
use eframe::egui::{self, Color32, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use std::{
    io::Cursor,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

const MAX_RASTER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SVG_BYTES: u64 = 32 * 1024 * 1024;
const DOWNSCALE_PIXELS_LIMIT: u64 = 24_000_000;
const HARD_DECODE_PIXELS_LIMIT: u64 = 256_000_000;
const MIN_ZOOM: f32 = 0.10;
const MAX_ZOOM: f32 = 16.0;
const PIXEL_GRID_ZOOM_THRESHOLD: f32 = 4.0;

static NEXT_TEXTURE_ID: AtomicU64 = AtomicU64::new(1);

fn next_texture_name(prefix: &str) -> String {
    let id = NEXT_TEXTURE_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{id}")
}

/// 3-way backdrop mat mode for the studio image canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageBackdrop {
    /// Neutral mid-tone transparency checkerboard legible for both dark and light strokes.
    #[default]
    Checker,
    /// Archival warm paper mat.
    Paper,
    /// Deep studio dark mat.
    Dark,
}

impl ImageBackdrop {
    pub fn label(self) -> &'static str {
        match self {
            Self::Checker => "Checker",
            Self::Paper => "Paper",
            Self::Dark => "Dark",
        }
    }
}

/// Interactive viewport state for [`show`].
#[derive(Clone, Debug)]
pub struct ImageCanvasState {
    /// When true, automatically fits the specimen inside the viewport on resize.
    pub fit_mode: bool,
    /// Current scale factor in native image pixels (`1.0` = 100%, range `0.10..=16.0`).
    pub zoom: f32,
    /// Pan offset in logical screen points relative to viewport center.
    pub pan: Vec2,
    /// Active backdrop mat (`Checker` | `Paper` | `Dark`).
    pub backdrop: ImageBackdrop,
    /// Pixel grid overlay toggle (renders 1px source-pixel grid at `>= 400%` zoom).
    pub show_grid: bool,
    orientation: Orientation,
}

impl Default for ImageCanvasState {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCanvasState {
    pub fn new() -> Self {
        Self {
            fit_mode: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
            backdrop: ImageBackdrop::Checker,
            show_grid: false,
            orientation: Orientation::Original,
        }
    }

    pub fn with_backdrop(backdrop: ImageBackdrop) -> Self {
        Self {
            backdrop,
            ..Self::new()
        }
    }

    pub fn reset(&mut self) {
        self.fit_mode = true;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    pub fn rotate_cw(&mut self) {
        self.orientation = self.orientation.rotate_cw();
        self.pan = Vec2::ZERO;
    }

    pub fn rotate_ccw(&mut self) {
        self.orientation = self.orientation.rotate_ccw();
        self.pan = Vec2::ZERO;
    }

    pub fn reset_orientation(&mut self) {
        self.orientation = Orientation::Original;
        self.pan = Vec2::ZERO;
    }

    pub fn rotation_degrees(&self) -> u16 {
        self.orientation.degrees()
    }

    #[allow(dead_code)]
    pub(in crate::desktop) fn orientation(&self) -> Orientation {
        self.orientation
    }

    #[allow(dead_code)]
    pub(in crate::desktop) fn set_orientation(&mut self, orientation: Orientation) {
        self.orientation = orientation;
    }
}

/// Render the reusable studio `ImageCanvas` widget with toolbar, pointer-anchored zoom,
/// clamped drag pan, 90° rotation, 3-way backdrop mat switcher, optional pixel grid at
/// `>= 400%` zoom, keyboard shortcuts, and floating bottom-right HUD pill.
pub fn show(
    ui: &mut Ui,
    texture: &egui::TextureHandle,
    state: &mut ImageCanvasState,
    source_dims: Option<(u32, u32)>,
) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);

    let tex_size = texture.size_vec2();
    let oriented_tex = state.orientation.size(tex_size);
    let est_avail = ui.available_size();
    let est_stage_w = (est_avail.x - 32.0_f32).max(40.0_f32);
    let est_stage_h = (est_avail.y - 72.0_f32).max(40.0_f32);
    let est_fit = (est_stage_w / oriented_tex.x.max(1.0_f32))
        .min(est_stage_h / oriented_tex.y.max(1.0_f32))
        .max(0.01_f32);

    let preview_scale = if state.fit_mode {
        est_fit
    } else {
        state.zoom.clamp(MIN_ZOOM.min(est_fit), MAX_ZOOM)
    };
    let is_fit_now = state.fit_mode && state.pan.length_sq() < 4.0_f32;
    let is_actual_now = !state.fit_mode && (state.zoom - 1.0_f32).abs() < 0.015_f32;

    // Keyboard shortcuts (guarded against focused text boxes and open popups).
    if !ui.ctx().wants_keyboard_input() && !egui::Popup::is_any_open(ui.ctx()) {
        let zoom_in = ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Plus)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Plus)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Equals)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Equals)
        });
        let zoom_out = ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Minus)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Minus)
        });
        let fit_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Num0));
        let actual_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Num1));
        let grid_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::G));
        let rot_ccw = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::R));
        let rot_cw = if rot_ccw {
            false
        } else {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::R))
        };

        if fit_key {
            state.reset();
        } else if actual_key {
            state.fit_mode = false;
            state.zoom = 1.0_f32;
            state.pan = Vec2::ZERO;
        } else if zoom_in {
            let base = if state.fit_mode { preview_scale } else { state.zoom };
            state.fit_mode = false;
            state.zoom = (base * 1.25_f32).clamp(MIN_ZOOM, MAX_ZOOM);
        } else if zoom_out {
            let base = if state.fit_mode { preview_scale } else { state.zoom };
            state.fit_mode = false;
            state.zoom = (base / 1.25_f32).clamp(MIN_ZOOM, MAX_ZOOM);
        }
        if grid_key {
            state.show_grid = !state.show_grid;
        }
        if rot_ccw {
            state.rotate_ccw();
        } else if rot_cw {
            state.rotate_cw();
        }
    }

    // Studio canvas toolbar.
    let bar = egui::Frame::new()
        .fill(p.header)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Fit")
                                .size(theme::SMALL_TEXT)
                                .color(if is_fit_now { p.accent } else { p.text }),
                        )
                        .small()
                        .selected(is_fit_now),
                    )
                    .on_hover_text("Fit image inside viewport (0)")
                    .clicked()
                {
                    state.reset();
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("100%")
                                .monospace()
                                .size(12.0_f32)
                                .color(if is_actual_now { p.accent } else { p.text }),
                        )
                        .small()
                        .selected(is_actual_now),
                    )
                    .on_hover_text("Inspect at 1:1 pixel scale (1)")
                    .clicked()
                {
                    state.fit_mode = false;
                    state.zoom = 1.0_f32;
                    state.pan = Vec2::ZERO;
                }
                if ui
                    .small_button("−")
                    .on_hover_text("Zoom out (-)")
                    .clicked()
                {
                    let base = if state.fit_mode { preview_scale } else { state.zoom };
                    state.fit_mode = false;
                    state.zoom = (base / 1.25_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                }
                if ui
                    .small_button("+")
                    .on_hover_text("Zoom in (+)")
                    .clicked()
                {
                    let base = if state.fit_mode { preview_scale } else { state.zoom };
                    state.fit_mode = false;
                    state.zoom = (base * 1.25_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                }

                ui.separator();

                if ui
                    .add(egui::Button::new(RichText::new("⟲").size(theme::SMALL_TEXT)).small())
                    .on_hover_text("Rotate 90° counter-clockwise (Shift+R)")
                    .clicked()
                {
                    state.rotate_ccw();
                }
                if ui
                    .add(egui::Button::new(RichText::new("⟳").size(theme::SMALL_TEXT)).small())
                    .on_hover_text("Rotate 90° clockwise (R)")
                    .clicked()
                {
                    state.rotate_cw();
                }
                if state.rotation_degrees() != 0 {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("{}°", state.rotation_degrees()))
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.accent),
                            )
                            .small()
                            .selected(true),
                        )
                        .on_hover_text("Reset rotation to 0°")
                        .clicked()
                    {
                        state.reset_orientation();
                    }
                }

                ui.separator();

                // 3-way backdrop mat switcher: Checker | Paper | Dark.
                for mat in [ImageBackdrop::Checker, ImageBackdrop::Paper, ImageBackdrop::Dark] {
                    let active = state.backdrop == mat;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(mat.label())
                                    .size(theme::SMALL_TEXT)
                                    .color(if active { p.accent } else { p.text }),
                            )
                            .small()
                            .selected(active),
                        )
                        .on_hover_text(match mat {
                            ImageBackdrop::Checker => "Neutral checkerboard backdrop for transparency",
                            ImageBackdrop::Paper => "Archival warm paper backdrop",
                            ImageBackdrop::Dark => "Dark studio backdrop",
                        })
                        .clicked()
                    {
                        state.backdrop = mat;
                    }
                }

                ui.separator();

                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Grid")
                                .size(theme::SMALL_TEXT)
                                .color(if state.show_grid { p.accent } else { p.text }),
                        )
                        .small()
                        .selected(state.show_grid),
                    )
                    .on_hover_text("Toggle source pixel grid overlay at ≥ 400% zoom (G)")
                    .clicked()
                {
                    state.show_grid = !state.show_grid;
                }
            });
        });
    design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
    ui.add_space(5.0_f32);

    // Viewport canvas allocation.
    let (rect, mut response) = ui.allocate_exact_size(
        ui.available_size().max(egui::vec2(64.0_f32, 64.0_f32)),
        Sense::click_and_drag(),
    );
    if response.dragged() {
        response = response.on_hover_cursor(CursorIcon::Grabbing);
    } else if response.hovered() {
        response = response.on_hover_cursor(CursorIcon::Grab);
    }

    let oriented_size = state.orientation.size(tex_size);
    let pad = (rect.width().min(rect.height()) * 0.04_f32).clamp(12.0_f32, 24.0_f32);
    let stage = rect.shrink(pad);
    let fit_scale = (stage.width() / oriented_size.x.max(1.0_f32))
        .min(stage.height() / oriented_size.y.max(1.0_f32))
        .max(0.01_f32);
    let min_zoom = MIN_ZOOM.min(fit_scale);

    let mut scale = if state.fit_mode {
        fit_scale
    } else {
        state.zoom.clamp(min_zoom, MAX_ZOOM)
    };

    // Drag pan.
    if response.dragged() {
        state.pan += ui.input(|i| i.pointer.delta());
    }

    // Pointer-anchored Ctrl+scroll / wheel zoom (10%..1600%).
    if response.hovered() {
        let (zoom_delta, scroll_y) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
        let wheel_factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
            zoom_delta
        } else if scroll_y.abs() > 0.01_f32 {
            (scroll_y * 0.003_f32).exp()
        } else {
            1.0_f32
        };
        if (wheel_factor - 1.0_f32).abs() > 1e-4_f32 {
            let prev_scale = scale;
            let next_scale = (prev_scale * wheel_factor).clamp(MIN_ZOOM, MAX_ZOOM);
            if let Some(cursor) = response.hover_pos() {
                let anchor = cursor - rect.center();
                let ratio = next_scale / prev_scale.max(1e-4_f32);
                state.pan = anchor * (1.0_f32 - ratio) + state.pan * ratio;
            }
            state.fit_mode = false;
            scale = next_scale;
        }
    }

    // Double-click toggles Fit / 100%.
    if response.double_clicked() {
        let near_fit = state.fit_mode
            || ((scale - fit_scale).abs() < 0.025_f32 * fit_scale
                && state.pan.length_sq() < 16.0_f32);
        if near_fit {
            let prev_scale = scale;
            let next_scale = 1.0_f32;
            if let Some(cursor) = response.interact_pointer_pos() {
                let anchor = cursor - rect.center();
                let ratio = next_scale / prev_scale.max(1e-4_f32);
                state.pan = anchor * (1.0_f32 - ratio) + state.pan * ratio;
            } else {
                state.pan = Vec2::ZERO;
            }
            state.fit_mode = false;
            scale = next_scale;
        } else {
            state.fit_mode = true;
            scale = fit_scale;
            state.pan = Vec2::ZERO;
        }
    }

    // Clamp pan strictly so the image can never be lost off-screen.
    let img_w = oriented_size.x * scale;
    let img_h = oriented_size.y * scale;
    let overshoot_x = 24.0_f32.min(rect.width() * 0.2_f32);
    let overshoot_y = 24.0_f32.min(rect.height() * 0.2_f32);
    let max_pan_x = ((img_w - rect.width()) * 0.5_f32 + overshoot_x)
        .max(((rect.width() - img_w) * 0.5_f32).max(0.0_f32));
    let max_pan_y = ((img_h - rect.height()) * 0.5_f32 + overshoot_y)
        .max(((rect.height() - img_h) * 0.5_f32).max(0.0_f32));
    state.pan.x = state.pan.x.clamp(-max_pan_x, max_pan_x);
    state.pan.y = state.pan.y.clamp(-max_pan_y, max_pan_y);
    state.zoom = scale;

    // Paint viewport backdrop surround.
    let painter = ui.painter().with_clip_rect(rect);
    let stage_bg = match state.backdrop {
        ImageBackdrop::Checker => p.plinth,
        ImageBackdrop::Paper => Color32::from_rgb(233, 230, 222),
        ImageBackdrop::Dark => Color32::from_rgb(19, 21, 24),
    };
    painter.rect_filled(rect, 7, stage_bg);

    // Paint image backdrop mat behind the image bounds.
    let target = Rect::from_center_size(rect.center() + state.pan, oriented_size * scale);
    let visible_target = target.intersect(rect);
    if visible_target.width() > 0.0_f32 && visible_target.height() > 0.0_f32 {
        match state.backdrop {
            ImageBackdrop::Checker => paint_checkerboard(&painter, visible_target, target.min),
            ImageBackdrop::Paper => {
                painter.rect_filled(visible_target, 0, Color32::from_rgb(252, 250, 245));
            }
            ImageBackdrop::Dark => {
                painter.rect_filled(visible_target, 0, Color32::from_rgb(22, 24, 28));
            }
        }
    }

    // Paint texture with active orientation.
    state.orientation.paint(&painter, texture.id(), target);

    // Crisp outer border around the specimen.
    let specimen_border = match state.backdrop {
        ImageBackdrop::Paper => Color32::from_rgba_unmultiplied(112, 108, 100, 130),
        ImageBackdrop::Checker => Color32::from_rgba_unmultiplied(240, 238, 232, 80),
        ImageBackdrop::Dark => Color32::from_rgba_unmultiplied(240, 238, 232, 48),
    };
    painter.rect_stroke(
        target,
        0,
        Stroke::new(0.85_f32, specimen_border),
        egui::StrokeKind::Outside,
    );

    // Pixel grid overlay at >= 400% zoom when toggled on.
    if state.show_grid && scale >= PIXEL_GRID_ZOOM_THRESHOLD && visible_target.width() > 0.0_f32 {
        paint_pixel_grid(&painter, visible_target, target, scale, state.backdrop);
    }

    // Viewport frame stroke + subtle specular chrome.
    painter.rect_stroke(
        rect,
        7,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    design::specimen_card_chrome(&painter, rect, 7.0_f32, None, p, dark);

    // Optional live pixel coordinate readout on bottom-left when hovering inside image at high zoom or grid mode.
    if let Some(cursor) = response.hover_pos() {
        if target.contains(cursor) && scale > 1e-4_f32 && (state.show_grid || scale >= 2.0_f32) {
            let px = ((cursor.x - target.left()) / scale)
                .floor()
                .clamp(0.0_f32, (oriented_size.x - 1.0_f32).max(0.0_f32)) as u32;
            let py = ((cursor.y - target.top()) / scale)
                .floor()
                .clamp(0.0_f32, (oriented_size.y - 1.0_f32).max(0.0_f32)) as u32;
            paint_hud_pill(
                &painter,
                egui::pos2(rect.left() + 10.0_f32, rect.bottom() - 10.0_f32),
                egui::Align2::LEFT_BOTTOM,
                &format!("x: {px}  y: {py}"),
                state.backdrop == ImageBackdrop::Paper,
            );
        }
    }

    // Floating bottom-right HUD pill (`W × H px · 100%`).
    let (base_w, base_h) = source_dims.unwrap_or((
        tex_size.x.round().max(1.0_f32) as u32,
        tex_size.y.round().max(1.0_f32) as u32,
    ));
    let (hud_w, hud_h) = match state.orientation {
        Orientation::Right | Orientation::Left => (base_h, base_w),
        Orientation::Original | Orientation::Half => (base_w, base_h),
    };
    let zoom_pct = (scale * 100.0_f32).round().max(1.0_f32) as u32;
    let hud_text = if state.show_grid && scale < PIXEL_GRID_ZOOM_THRESHOLD {
        format!("{hud_w} × {hud_h} px · {zoom_pct}% · Grid ≥400%")
    } else {
        format!("{hud_w} × {hud_h} px · {zoom_pct}%")
    };
    paint_hud_pill(
        &painter,
        egui::pos2(rect.right() - 10.0_f32, rect.bottom() - 10.0_f32),
        egui::Align2::RIGHT_BOTTOM,
        &hud_text,
        state.backdrop == ImageBackdrop::Paper,
    );

    response
}

/// Paint a crisp neutral mid-tone transparency checkerboard in a single GPU mesh draw call.
fn paint_checkerboard(painter: &egui::Painter, visible: Rect, origin: Pos2) {
    // Mid-tone neutral grays ensure both #000 and #FFF transparent strokes stay legible.
    let light_tile = Color32::from_rgb(154, 158, 164);
    let dark_tile = Color32::from_rgb(116, 120, 126);
    painter.rect_filled(visible, 0, light_tile);

    let area = (visible.width() * visible.height()).max(1.0_f32);
    let tile = 12.0_f32.max((area / 5500.0_f32).sqrt());

    let col0 = ((visible.left() - origin.x) / tile).floor() as i32;
    let col1 = ((visible.right() - origin.x) / tile).ceil() as i32;
    let row0 = ((visible.top() - origin.y) / tile).floor() as i32;
    let row1 = ((visible.bottom() - origin.y) / tile).ceil() as i32;

    let mut mesh = egui::Mesh::default();
    for row in row0..row1 {
        let y0 = (origin.y + (row as f32) * tile).max(visible.top());
        let y1 = (origin.y + ((row + 1) as f32) * tile).min(visible.bottom());
        if y1 <= y0 {
            continue;
        }
        for col in col0..col1 {
            if (col + row).rem_euclid(2) != 1 {
                continue;
            }
            let x0 = (origin.x + (col as f32) * tile).max(visible.left());
            let x1 = (origin.x + ((col + 1) as f32) * tile).min(visible.right());
            if x1 <= x0 {
                continue;
            }
            let idx = mesh.vertices.len() as u32;
            mesh.colored_vertex(egui::pos2(x0, y0), dark_tile);
            mesh.colored_vertex(egui::pos2(x1, y0), dark_tile);
            mesh.colored_vertex(egui::pos2(x1, y1), dark_tile);
            mesh.colored_vertex(egui::pos2(x0, y1), dark_tile);
            mesh.add_triangle(idx, idx + 1, idx + 2);
            mesh.add_triangle(idx, idx + 2, idx + 3);
        }
    }
    if !mesh.vertices.is_empty() {
        painter.add(mesh);
    }
}

/// Paint a 1×1 source-pixel grid overlay when zoomed to >= 400%.
fn paint_pixel_grid(
    painter: &egui::Painter,
    visible: Rect,
    target: Rect,
    scale: f32,
    backdrop: ImageBackdrop,
) {
    let (minor_col, major_col) = match backdrop {
        ImageBackdrop::Paper => (
            Color32::from_rgba_unmultiplied(36, 48, 64, 48),
            Color32::from_rgba_unmultiplied(36, 48, 64, 108),
        ),
        ImageBackdrop::Checker | ImageBackdrop::Dark => (
            Color32::from_rgba_unmultiplied(245, 244, 238, 42),
            Color32::from_rgba_unmultiplied(245, 244, 238, 96),
        ),
    };
    let minor = Stroke::new(0.6_f32, minor_col);
    let major = Stroke::new(0.95_f32, major_col);

    let x0 = ((visible.left() - target.left()) / scale).floor() as i32;
    let x1 = ((visible.right() - target.left()) / scale).ceil() as i32;
    if (x1 - x0).abs() <= 600 {
        for ix in x0..=x1 {
            let x = target.left() + (ix as f32) * scale;
            if x >= visible.left() && x <= visible.right() {
                let stroke = if ix.rem_euclid(8) == 0 { major } else { minor };
                painter.line_segment([egui::pos2(x, visible.top()), egui::pos2(x, visible.bottom())], stroke);
            }
        }
    }

    let y0 = ((visible.top() - target.top()) / scale).floor() as i32;
    let y1 = ((visible.bottom() - target.top()) / scale).ceil() as i32;
    if (y1 - y0).abs() <= 600 {
        for iy in y0..=y1 {
            let y = target.top() + (iy as f32) * scale;
            if y >= visible.top() && y <= visible.bottom() {
                let stroke = if iy.rem_euclid(8) == 0 { major } else { minor };
                painter.line_segment([egui::pos2(visible.left(), y), egui::pos2(visible.right(), y)], stroke);
            }
        }
    }
}

fn paint_hud_pill(
    painter: &egui::Painter,
    anchor: Pos2,
    align: egui::Align2,
    text: &str,
    light_mat: bool,
) {
    let (bg, border, fg) = if light_mat {
        (
            Color32::from_rgba_unmultiplied(248, 246, 240, 232),
            Color32::from_rgba_unmultiplied(154, 150, 140, 185),
            Color32::from_rgb(38, 37, 34),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(20, 22, 26, 226),
            Color32::from_rgba_unmultiplied(84, 88, 96, 185),
            Color32::from_rgb(236, 234, 228),
        )
    };
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::monospace(11.0_f32), fg);
    let size = galley.size() + egui::vec2(14.0_f32, 6.0_f32);
    let min = egui::pos2(
        match align.x() {
            egui::Align::Min => anchor.x,
            egui::Align::Center => anchor.x - size.x * 0.5_f32,
            egui::Align::Max => anchor.x - size.x,
        },
        match align.y() {
            egui::Align::Min => anchor.y,
            egui::Align::Center => anchor.y - size.y * 0.5_f32,
            egui::Align::Max => anchor.y - size.y,
        },
    );
    let pill = Rect::from_min_size(min, size);
    painter.rect_filled(pill, 5, bg);
    painter.rect_stroke(
        pill,
        5,
        Stroke::new(0.75_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(pill.left() + 7.0_f32, pill.center().y - galley.size().y * 0.5_f32),
        galley,
        fg,
    );
}

// ---------------------------------------------------------------------------
// RasterImageRenderer & SvgVectorRenderer
// ---------------------------------------------------------------------------

const RASTER_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tiff", "tif", "ppm", "pgm", "pbm", "pnm",
    "qoi", "tga", "hdr", "dds", "ff",
];

struct RasterImageRenderer {
    desc: RendererDescriptor,
}

impl RasterImageRenderer {
    fn new() -> Self {
        Self {
            desc: RendererDescriptor::builtin(
                "builtin.image",
                "Image",
                RendererGroup::Visual,
                92,
                Some(MAX_RASTER_BYTES),
                true,
                "Raster image studio viewport with zoom, pan, rotation, backdrop mats, and pixel grid",
            ),
        }
    }
}

impl FileRenderer for RasterImageRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.desc
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if RASTER_EXTENSIONS.contains(&ext) || RASTER_EXTENSIONS.contains(&fmt) {
            return Some(92);
        }
        let mime = probe.declared_mime.to_ascii_lowercase();
        if mime.starts_with("image/") && !mime.contains("svg") {
            return Some(86);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (bytes, truncated) = input.read_bytes_capped(MAX_RASTER_BYTES)?;
        if truncated {
            return Err("Raster image exceeds the 128 MB decode limit.".into());
        }

        let make_reader = || -> image::ImageReader<Cursor<&[u8]>> {
            let mut reader = image::ImageReader::new(Cursor::new(bytes.as_slice()))
                .with_guessed_format()
                .unwrap_or_else(|_| image::ImageReader::new(Cursor::new(bytes.as_slice())));
            if reader.format().is_none() {
                if let Some(fmt) = image::ImageFormat::from_extension(&input.probe.ext) {
                    reader.set_format(fmt);
                }
            }
            reader
        };

        let probe_reader = make_reader();
        let detected_fmt = probe_reader.format();
        if let Ok((w, h)) = probe_reader.into_dimensions() {
            let pixels = u64::from(w).saturating_mul(u64::from(h));
            if pixels > HARD_DECODE_PIXELS_LIMIT {
                return Err(format!(
                    "Image dimensions {w} × {h} px exceed the safe 256 MP decode ceiling."
                ));
            }
        }

        let decoded = make_reader()
            .decode()
            .map_err(|e| format!("Could not decode raster image: {e}"))?;
        let orig_w = decoded.width().max(1);
        let orig_h = decoded.height().max(1);
        let color_type = decoded.color();
        let has_alpha = color_type.has_alpha();

        let total_pixels = u64::from(orig_w).saturating_mul(u64::from(orig_h));
        let (display_img, downscaled_to) = if total_pixels > DOWNSCALE_PIXELS_LIMIT {
            let factor = (DOWNSCALE_PIXELS_LIMIT as f64 / total_pixels as f64).sqrt();
            let target_w = ((orig_w as f64) * factor).floor().max(1.0) as u32;
            let target_h = ((orig_h as f64) * factor).floor().max(1.0) as u32;
            let resized =
                decoded.resize(target_w, target_h, image::imageops::FilterType::Triangle);
            let rw = resized.width().max(1);
            let rh = resized.height().max(1);
            (resized.into_rgba8(), Some((rw, rh)))
        } else {
            (decoded.into_rgba8(), None)
        };

        let color_image = egui::ColorImage::from_rgba_unmultiplied(
            [display_img.width() as usize, display_img.height() as usize],
            display_img.as_raw(),
        );

        let fmt_label = detected_fmt
            .map(image_format_label)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| input.probe.ext.to_ascii_uppercase());
        let color_label = color_type_label(color_type);
        let aspect = format_aspect_ratio(orig_w, orig_h);

        let mut chips = Vec::new();
        if !fmt_label.is_empty() {
            chips.push(MetadataChip::tinted(fmt_label.clone(), theme::BLUE));
        }
        chips.push(MetadataChip::plain(format!("{orig_w} × {orig_h} px")));
        chips.push(MetadataChip::plain(color_label));
        chips.push(MetadataChip::plain(format!("Ratio {aspect}")));
        if let Some((dw, dh)) = downscaled_to {
            chips.push(MetadataChip::tinted(
                format!("Scaled {dw}×{dh}"),
                theme::ACCENT,
            ));
        }

        let summary = format!(
            "{} · {} × {} px · {} · aspect {}",
            input.display_name, orig_w, orig_h, color_label, aspect
        );
        let backdrop = if has_alpha {
            ImageBackdrop::Checker
        } else {
            ImageBackdrop::Dark
        };

        Ok(Box::new(ImageCanvasView {
            renderer_id: "builtin.image",
            label: "Image",
            tex_name: next_texture_name("raster-view"),
            pending: Some(color_image),
            texture: None,
            canvas: ImageCanvasState::with_backdrop(backdrop),
            source_dims: (orig_w, orig_h),
            chips,
            copy_payload: summary,
        }))
    }
}

struct SvgVectorRenderer {
    desc: RendererDescriptor,
}

impl SvgVectorRenderer {
    fn new() -> Self {
        Self {
            desc: RendererDescriptor::builtin(
                "builtin.svg",
                "Vector",
                RendererGroup::Visual,
                94,
                Some(MAX_SVG_BYTES),
                true,
                "HiDPI SVG vector rasterizer with transparency checkerboard mat and geometry metadata",
            ),
        }
    }
}

impl FileRenderer for SvgVectorRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.desc
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if probe.ext == "svg" || probe.format_id == "svg" {
            return Some(94);
        }
        if probe.declared_mime.to_ascii_lowercase().contains("svg") {
            return Some(92);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (bytes, truncated) = input.read_bytes_capped(MAX_SVG_BYTES)?;
        if truncated {
            return Err("SVG file exceeds the 32 MB decode limit.".into());
        }

        let resources = if input.allow_adjacent_resources {
            input.path.as_deref().and_then(Path::parent)
        } else {
            None
        };
        // Crisp HiDPI 3× upscale cap (bounded to 2400px longest side inside `vector_preview`).
        let (preview, tree) =
            ai_personas::vector_preview::render_with_tree(&bytes, 3.0_f32, resources)?;
        let pixmap = preview.pixels;
        let pw = pixmap.width().max(1);
        let ph = pixmap.height().max(1);
        let color_image = egui::ColorImage::from_rgba_premultiplied(
            [pw as usize, ph as usize],
            pixmap.data(),
        );

        let logical = tree.size();
        let lw = logical.width().max(1.0_f32);
        let lh = logical.height().max(1.0_f32);

        let svg_text = std::str::from_utf8(&bytes).ok().map(str::to_owned);
        let xml_meta = svg_text.as_deref().and_then(extract_svg_xml_meta);

        let mut chips = vec![MetadataChip::tinted("SVG", theme::GREEN)];
        if let Some(meta) = &xml_meta {
            if let Some(vb) = &meta.view_box {
                chips.push(MetadataChip::plain(format!("viewBox {vb}")));
            }
            if let (Some(w), Some(h)) = (&meta.width, &meta.height) {
                chips.push(MetadataChip::plain(format!("{w} × {h}")));
            }
        }
        if xml_meta
            .as_ref()
            .is_none_or(|m| m.width.is_none() || m.height.is_none())
        {
            chips.push(MetadataChip::plain(format!(
                "{} × {} u",
                format_svg_dim(lw),
                format_svg_dim(lh)
            )));
        }
        chips.push(MetadataChip::plain(format!("Raster {pw} × {ph} px")));
        chips.push(MetadataChip::plain(format!(
            "Ratio {}",
            format_aspect_ratio(lw.round().max(1.0) as u32, lh.round().max(1.0) as u32)
        )));
        if preview.omitted_external_images > 0 {
            chips.push(MetadataChip::tinted(
                format!(
                    "{} external {}",
                    preview.omitted_external_images,
                    if preview.omitted_external_images == 1 {
                        "image omitted"
                    } else {
                        "images omitted"
                    }
                ),
                theme::ACCENT,
            ));
        }

        let copy_payload = svg_text.unwrap_or_else(|| {
            format!(
                "{} · SVG {} × {} (raster {} × {} px)",
                input.display_name,
                format_svg_dim(lw),
                format_svg_dim(lh),
                pw,
                ph
            )
        });

        Ok(Box::new(ImageCanvasView {
            renderer_id: "builtin.svg",
            label: "Vector",
            tex_name: next_texture_name("svg-view"),
            pending: Some(color_image),
            texture: None,
            canvas: ImageCanvasState::with_backdrop(ImageBackdrop::Checker),
            source_dims: (pw, ph),
            chips,
            copy_payload,
        }))
    }
}

struct ImageCanvasView {
    renderer_id: &'static str,
    label: &'static str,
    tex_name: String,
    pending: Option<egui::ColorImage>,
    texture: Option<egui::TextureHandle>,
    canvas: ImageCanvasState,
    source_dims: (u32, u32),
    chips: Vec<MetadataChip>,
    copy_payload: String,
}

impl RenderedView for ImageCanvasView {
    fn renderer_id(&self) -> &str {
        self.renderer_id
    }

    fn label(&self) -> &str {
        self.label
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: false,
            copyable: true,
            zoomable: true,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::ResetZoom => {
                self.canvas.reset();
                self.canvas.reset_orientation();
            }
            ViewCommand::Copy => {
                ctx.copy_text(self.copy_payload.clone());
            }
            ViewCommand::Find(_) | ViewCommand::ToggleWrap => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        if self.texture.is_none() {
            if let Some(img) = self.pending.take() {
                self.texture = Some(ui.ctx().load_texture(
                    self.tex_name.clone(),
                    img,
                    page_view::SAMPLING,
                ));
            }
        }
        if let Some(tex) = &self.texture {
            show(ui, tex, &mut self.canvas, Some(self.source_dims));
        } else {
            ui.weak("No image pixels available.");
        }
    }
}

struct SvgXmlMeta {
    view_box: Option<String>,
    width: Option<String>,
    height: Option<String>,
}

fn extract_svg_xml_meta(text: &str) -> Option<SvgXmlMeta> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg") {
        return None;
    }
    let clean = |attr: &str| -> Option<String> {
        root.attribute(attr)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    Some(SvgXmlMeta {
        view_box: clean("viewBox").or_else(|| clean("viewbox")),
        width: clean("width"),
        height: clean("height"),
    })
}

fn format_svg_dim(v: f32) -> String {
    if (v - v.round()).abs() < 0.05_f32 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

fn image_format_label(fmt: image::ImageFormat) -> &'static str {
    match fmt {
        image::ImageFormat::Png => "PNG",
        image::ImageFormat::Jpeg => "JPEG",
        image::ImageFormat::Gif => "GIF",
        image::ImageFormat::WebP => "WebP",
        image::ImageFormat::Pnm => "PNM",
        image::ImageFormat::Tiff => "TIFF",
        image::ImageFormat::Tga => "TGA",
        image::ImageFormat::Dds => "DDS",
        image::ImageFormat::Bmp => "BMP",
        image::ImageFormat::Ico => "ICO",
        image::ImageFormat::Hdr => "HDR",
        image::ImageFormat::Farbfeld => "Farbfeld",
        image::ImageFormat::Qoi => "QOI",
        _ => "Raster",
    }
}

fn color_type_label(ct: image::ColorType) -> &'static str {
    match ct {
        image::ColorType::L8 => "Gray8",
        image::ColorType::La8 => "GrayA8",
        image::ColorType::Rgb8 => "RGB8",
        image::ColorType::Rgba8 => "RGBA8",
        image::ColorType::L16 => "Gray16",
        image::ColorType::La16 => "GrayA16",
        image::ColorType::Rgb16 => "RGB16",
        image::ColorType::Rgba16 => "RGBA16",
        image::ColorType::Rgb32F => "RGB32F",
        image::ColorType::Rgba32F => "RGBA32F",
        _ => "Color",
    }
}

fn format_aspect_ratio(w: u32, h: u32) -> String {
    if w == 0 || h == 0 {
        return "—".into();
    }
    let g = gcd_u32(w, h).max(1);
    let rw = w / g;
    let rh = h / g;
    if rw <= 32 && rh <= 32 {
        return format!("{rw}:{rh}");
    }
    let ratio = (w as f64) / (h as f64);
    for (label, target) in [
        ("16:9", 16.0 / 9.0),
        ("16:10", 16.0 / 10.0),
        ("3:2", 1.5),
        ("4:3", 4.0 / 3.0),
        ("21:9", 21.0 / 9.0),
        ("9:16", 9.0 / 16.0),
        ("2:3", 2.0 / 3.0),
        ("3:4", 3.0 / 4.0),
    ] {
        if (ratio - target).abs() < 0.015 {
            return format!("≈{label}");
        }
    }
    if ratio >= 1.0 {
        format!("{ratio:.2}:1")
    } else {
        format!("1:{:.2}", 1.0 / ratio)
    }
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(RasterImageRenderer::new()));
    reg.register(Arc::new(SvgVectorRenderer::new()));
}
