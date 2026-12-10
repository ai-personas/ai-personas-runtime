//! Nominal geometry from the DXF, not a measurement of the fitted SVG preview.
use super::{design, theme};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui, Vec2};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Register {
    Drawing {
        sha256: String,
        units: String,
        layers: Vec<Layer>,
    },
    Unavailable {
        error: String,
    },
}

#[derive(Deserialize)]
pub(super) struct Layer {
    name: String,
    state: String,
    kinds: BTreeMap<String, usize>,
    circles: Vec<Circle>,
}

impl Layer {
    fn count(&self) -> usize {
        self.kinds.values().sum()
    }
}

#[derive(Deserialize)]
struct Circle {
    handle: String,
    center: [f64; 3],
    normal: [f64; 3],
    radius: f64,
}

impl Circle {
    fn parallel(&self) -> bool {
        self.normal[0] == 0. && self.normal[1] == 0.
    }
    fn diameter(&self) -> f64 {
        2.0 * self.radius
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SortCol {
    #[default]
    Index,
    Handle,
    X,
    Y,
    Z,
    Diameter,
}

#[derive(Default)]
pub(super) struct View {
    pub open: bool,
    layer: Option<usize>,
    circle: usize,
    zoom: f32,
    pan: Vec2,
    grid_hidden: bool,
    hidden_layers: BTreeSet<usize>,
    search: String,
    sort_col: SortCol,
    sort_desc: bool,
    pending_center: Option<[f64; 2]>,
    last_sha: String,
}

fn format_coord(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let v = if v.abs() < 5e-7 { 0.0 } else { v };
    if v.abs() >= 1_000_000.0 || (v != 0.0 && v.abs() < 1e-4) {
        format!("{v:.3e}")
    } else {
        format!("{v:.3}")
    }
}

fn format_pitch(v: f64) -> String {
    if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 1.0 {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn nice_world_step(target: f64) -> f64 {
    if !target.is_finite() || target <= 0.0 {
        return 1.0;
    }
    let mag = 10.0_f64.powf(target.log10().floor());
    let norm = target / mag;
    let step = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    (step * mag).max(1e-9)
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

fn paint_hud_pill(
    painter: &egui::Painter,
    anchor: Pos2,
    align: egui::Align2,
    text: &str,
    p: theme::Palette,
    dark: bool,
) {
    let bg = Color32::from_rgba_unmultiplied(
        p.header.r(),
        p.header.g(),
        p.header.b(),
        if dark { 228 } else { 236 },
    );
    let border = Color32::from_rgba_unmultiplied(
        p.border.r(),
        p.border.g(),
        p.border.b(),
        if dark { 200 } else { 210 },
    );
    let fg = p.ink_on(p.text, bg);
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        FontId::new(11.0_f32, theme::font_mono_bold()),
        fg,
    );
    let size = galley.size() + egui::vec2(12.0_f32, 6.0_f32);
    let min = Pos2::new(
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
    painter.rect_filled(pill, 4.0_f32, bg);
    painter.rect_stroke(
        pill,
        4.0_f32,
        Stroke::new(0.75_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            pill.left() + 6.0_f32,
            pill.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
}

fn stat_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            let ink = p.ink_on(color, p.plinth);
            let rt = if color != p.muted {
                design::mono_bold(text, 11.5_f32).color(ink)
            } else {
                RichText::new(text).monospace().size(11.5_f32).color(ink)
            };
            ui.add(
                egui::Label::new(rt)
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
}

impl View {
    fn reset_view(&mut self) {
        self.zoom = 1.0_f32;
        self.pan = Vec2::ZERO;
    }

    pub fn show(&mut self, ui: &mut Ui, register: &Register, source: &str) {
        let (sha256, units, layers) = match register {
            Register::Drawing {
                sha256,
                units,
                layers,
            } => (sha256, units, layers),
            Register::Unavailable { error } => {
                let p = theme::palette(ui);
                ui.label(
                    design::semibold("Layer register unavailable", theme::BODY_TEXT).color(p.text),
                );
                ui.label(error);
                return;
            }
        };
        if self.last_sha != *sha256 {
            self.last_sha = sha256.clone();
            self.layer = None;
            self.circle = 0;
            self.zoom = 1.0_f32;
            self.pan = Vec2::ZERO;
            self.hidden_layers.clear();
            self.search.clear();
            self.pending_center = None;
        }
        if !(self.zoom.is_finite() && self.zoom > 0.0_f32) {
            self.zoom = 1.0_f32;
        }

        let mut index = self
            .layer
            .filter(|&i| i < layers.len())
            .unwrap_or_else(|| {
                layers
                    .iter()
                    .position(|l| !l.circles.is_empty())
                    .or_else(|| layers.iter().position(|l| l.count() > 0))
                    .unwrap_or(0)
            });
        let Some(current) = layers.get(index) else {
            ui.label("No modelspace layers listed.");
            return;
        };

        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let before = index;

        // Top summary & layer chips header
        let header = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        design::semibold("Modelspace layers", theme::BODY_TEXT).color(p.text),
                    );
                    stat_pill(ui, &format!("{} layers · {units}", layers.len()), p.muted, p);
                    ui.small(format!("SHA {}", sha256.get(..10).unwrap_or(sha256)))
                        .on_hover_text(format!("{source}\nSHA-256 {sha256}"));
                    if !self.hidden_layers.is_empty()
                        && ui
                            .small_button("Show all layers")
                            .on_hover_text("Restore visibility of all layers in the circle plan")
                            .clicked()
                    {
                        self.hidden_layers.clear();
                    }
                });
                ui.add_space(4.0_f32);
                // Layer selector + per-layer visibility chips
                if layers.len() <= 16 {
                    ui.horizontal_wrapped(|ui| {
                        for (i, l) in layers.iter().enumerate() {
                            let is_active = i == index;
                            let is_hidden = self.hidden_layers.contains(&i);
                            let chip_fill = if is_active {
                                p.selection
                            } else if is_hidden {
                                p.field
                            } else {
                                p.panel
                            };
                            let chip_border = if is_active { p.accent } else { p.border };
                            egui::Frame::new()
                                .fill(chip_fill)
                                .stroke(Stroke::new(if is_active { 1.2_f32 } else { 0.75_f32 }, chip_border))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                                        let vis_dot = if is_hidden { "○" } else { "●" };
                                        let vis_col = if is_hidden {
                                            p.muted
                                        } else if is_active {
                                            p.ink_on(Color32::from_rgb(52, 184, 160), chip_fill)
                                        } else {
                                            p.muted
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(vis_dot)
                                                        .size(10.5_f32)
                                                        .color(vis_col),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text(if is_hidden {
                                                "Show layer on plan"
                                            } else {
                                                "Hide layer on plan"
                                            })
                                            .clicked()
                                        {
                                            if is_hidden {
                                                self.hidden_layers.remove(&i);
                                            } else {
                                                self.hidden_layers.insert(i);
                                            }
                                        }
                                        let label_col = if is_hidden {
                                            p.muted
                                        } else if is_active {
                                            p.text
                                        } else {
                                            p.text.gamma_multiply(0.88_f32)
                                        };
                                        let chip_text = format!("{} · {}", l.name, l.count());
                                        let chip_rt = if is_active {
                                            design::semibold(chip_text, 12.0_f32).color(label_col)
                                        } else if !is_hidden {
                                            design::medium(chip_text, 12.0_f32).color(label_col)
                                        } else {
                                            RichText::new(chip_text)
                                                .size(12.0_f32)
                                                .color(label_col)
                                        };
                                        if ui
                                            .add(egui::Button::new(chip_rt).frame(false))
                                            .on_hover_text(format!(
                                                "{} ({}) · {} entities, {} circles",
                                                l.name,
                                                l.state,
                                                l.count(),
                                                l.circles.len()
                                            ))
                                            .clicked()
                                        {
                                            index = i;
                                            self.hidden_layers.remove(&i);
                                        }
                                    });
                                });
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt("drawing-layer")
                            .selected_text(format!("{} · {}", current.name, current.count()))
                            .truncate()
                            .width(220.0_f32)
                            .show_ui(ui, |ui| {
                                for (i, l) in layers.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut index,
                                        i,
                                        format!(
                                            "{} · {} ({} circles)",
                                            l.name,
                                            l.count(),
                                            l.circles.len()
                                        ),
                                    );
                                }
                            });
                        let active_hidden = self.hidden_layers.contains(&index);
                        if ui
                            .small_button(if active_hidden {
                                "Show layer"
                            } else {
                                "Hide layer"
                            })
                            .clicked()
                        {
                            if active_hidden {
                                self.hidden_layers.remove(&index);
                            } else {
                                self.hidden_layers.insert(index);
                            }
                        }
                    });
                }
            });
        design::specimen_card_chrome(ui.painter(), header.response.rect, 6.0_f32, None, p, dark);

        if before != index {
            self.circle = 0;
            self.search.clear();
        }
        self.layer = Some(index);
        let active = &layers[index];
        if self.circle >= active.circles.len() {
            self.circle = 0;
        }

        ui.add_space(4.0_f32);
        let kinds = active
            .kinds
            .iter()
            .map(|(k, n)| format!("{k} × {n}"))
            .collect::<Vec<_>>()
            .join("  ·  ");
        ui.horizontal_wrapped(|ui| {
            ui.label(design::semibold(&active.name, theme::BODY_TEXT).color(p.text));
            ui.weak(&active.state);
            if kinds.is_empty() {
                ui.label("No direct modelspace entities on this layer.");
            } else {
                ui.label(kinds);
            }
        });
        ui.small(
            RichText::new(
                "Direct entities only. Block inserts are not expanded; no depth or manufacturing intent is inferred.",
            )
            .color(p.muted),
        );
        ui.separator();

        let split = ui.available_width() >= 680.0_f32;
        if split {
            ui.columns(2, |cols| {
                self.plan(&mut cols[0], layers, index, units);
                self.schedule(&mut cols[1], active, units, source, sha256);
            });
        } else {
            self.plan(ui, layers, index, units);
            ui.add_space(10.0_f32);
            self.schedule(ui, active, units, source, sha256);
        }
    }

    fn plan(&mut self, ui: &mut Ui, layers: &[Layer], active: usize, units: &str) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        let mut count = 0usize;
        for (l_idx, layer) in layers.iter().enumerate() {
            if self.hidden_layers.contains(&l_idx) {
                continue;
            }
            for c in layer.circles.iter().filter(|c| c.parallel()) {
                for d in 0..2 {
                    lo[d] = lo[d].min(c.center[d] - c.radius);
                    hi[d] = hi[d].max(c.center[d] + c.radius);
                }
                count += 1;
            }
        }
        // If all layers with circles are hidden, compute bounds across all layers so Fit still works.
        if count == 0 {
            for c in layers
                .iter()
                .flat_map(|l| &l.circles)
                .filter(|c| c.parallel())
            {
                for d in 0..2 {
                    lo[d] = lo[d].min(c.center[d] - c.radius);
                    hi[d] = hi[d].max(c.center[d] + c.radius);
                }
                count += 1;
            }
        }

        // Vector plan toolbar
        ui.horizontal_wrapped(|ui| {
            ui.label(design::semibold("Circle plan", theme::BODY_TEXT).color(p.text));
            let is_fit = (self.zoom - 1.0_f32).abs() < 0.02_f32 && self.pan.length_sq() < 4.0_f32;
            let fit_rt = if is_fit {
                design::semibold("Fit", theme::SMALL_TEXT).color(p.accent)
            } else {
                design::medium("Fit", theme::SMALL_TEXT).color(p.text)
            };
            if ui
                .add(egui::Button::new(fit_rt).small().selected(is_fit))
                .on_hover_text("Reset zoom and pan to fit all rings")
                .clicked()
            {
                self.reset_view();
            }
            if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                self.zoom = (self.zoom / 1.3_f32).clamp(0.25_f32, 64.0_f32);
            }
            if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                self.zoom = (self.zoom * 1.3_f32).clamp(0.25_f32, 64.0_f32);
            }
            stat_pill(
                ui,
                &format!("{}%", (self.zoom * 100.0_f32).round() as i32),
                if is_fit { p.muted } else { p.accent },
                p,
            );
            let show_grid = !self.grid_hidden;
            let grid_rt = if show_grid {
                design::semibold("Grid", theme::SMALL_TEXT).color(p.accent)
            } else {
                design::medium("Grid", theme::SMALL_TEXT).color(p.text)
            };
            if ui
                .add(egui::Button::new(grid_rt).small().selected(show_grid))
                .on_hover_text("Toggle metric coordinate grid and origin axes")
                .clicked()
            {
                self.grid_hidden = !self.grid_hidden;
            }
        });
        ui.add_space(4.0_f32);

        if count == 0 {
            ui.weak("No XY-parallel circles to plot.");
            return;
        }

        let width = ui.available_width().max(120.0_f32);
        let height = (ui.available_height() - 56.0_f32).clamp(260.0_f32, 560.0_f32);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 8.0_f32, p.canvas);

        let field = rect.shrink(16.0_f32);
        let span_x = (hi[0] - lo[0]).max(1e-9);
        let span_y = (hi[1] - lo[1]).max(1e-9);
        let base_scale = (f64::from(field.width()) / span_x).min(f64::from(field.height()) / span_y);
        if !base_scale.is_finite() || base_scale <= 0.0 {
            ui.weak("Circle extents cannot be shown at this scale.");
            return;
        }
        let world_center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];

        // If user double-clicked a circle in the table, center the viewport on it.
        if let Some([tx, ty]) = self.pending_center.take() {
            let scale = base_scale * f64::from(self.zoom);
            self.pan = Vec2::new(
                -((tx - world_center[0]) * scale) as f32,
                ((ty - world_center[1]) * scale) as f32,
            );
        }

        // Handle drag pan, cursor-anchored wheel zoom, and double-click Fit.
        if response.dragged() {
            self.pan += ui.input(|i| i.pointer.delta());
        }
        if response.hovered() {
            let sy = ui.input(|i| i.smooth_scroll_delta.y);
            if sy.abs() > 0.01_f32 {
                let prev = self.zoom;
                let next = (prev * (sy * 0.003_f32).exp()).clamp(0.25_f32, 64.0_f32);
                if let Some(cursor) = response.hover_pos() {
                    let anchor = cursor - field.center();
                    let ratio = next / prev.max(1e-4_f32);
                    self.pan = anchor * (1.0_f32 - ratio) + self.pan * ratio;
                }
                self.zoom = next;
            }
        }
        if response.double_clicked() {
            self.reset_view();
        }

        let scale = base_scale * f64::from(self.zoom);
        let origin_screen = field.center() + self.pan;
        let to_screen = |wx: f64, wy: f64| -> Pos2 {
            Pos2::new(
                origin_screen.x + ((wx - world_center[0]) * scale) as f32,
                origin_screen.y - ((wy - world_center[1]) * scale) as f32,
            )
        };
        let to_world = |pos: Pos2| -> (f64, f64) {
            (
                world_center[0] + f64::from(pos.x - origin_screen.x) / scale,
                world_center[1] - f64::from(pos.y - origin_screen.y) / scale,
            )
        };

        // Subtle metric grid + origin axes
        let mut pitch_label: Option<String> = None;
        if !self.grid_hidden {
            let step = nice_world_step(68.0 / scale);
            pitch_label = Some(format!("Grid {}", format_pitch(step)));
            let (wx_min, wy_max) = to_world(rect.left_top());
            let (wx_max, wy_min) = to_world(rect.right_bottom());
            let grid_col = p.hairline.gamma_multiply(if dark { 0.85_f32 } else { 0.9_f32 });
            let grid_stroke = Stroke::new(0.8_f32, grid_col);

            let mut gx = (wx_min / step).floor() * step;
            let mut gx_guard = 0;
            while gx <= wx_max && gx_guard < 96 {
                let sx = to_screen(gx, 0.0).x;
                if sx >= rect.left() && sx <= rect.right() {
                    painter.vline(sx, rect.y_range(), grid_stroke);
                }
                gx += step;
                gx_guard += 1;
            }
            let mut gy = (wy_min / step).floor() * step;
            let mut gy_guard = 0;
            while gy <= wy_max && gy_guard < 96 {
                let sy = to_screen(0.0, gy).y;
                if sy >= rect.top() && sy <= rect.bottom() {
                    painter.hline(rect.x_range(), sy, grid_stroke);
                }
                gy += step;
                gy_guard += 1;
            }

            // Origin axes X=0 and Y=0
            let zero = to_screen(0.0, 0.0);
            let axis_x_ink = p.ink_on(Color32::from_rgb(206, 98, 92), p.canvas);
            let axis_y_ink = p.ink_on(Color32::from_rgb(92, 178, 108), p.canvas);
            let axis_x_col = axis_x_ink.gamma_multiply(0.45_f32);
            let axis_y_col = axis_y_ink.gamma_multiply(0.45_f32);
            if zero.y >= rect.top() && zero.y <= rect.bottom() {
                painter.hline(rect.x_range(), zero.y, Stroke::new(1.1_f32, axis_x_col));
                painter.text(
                    Pos2::new(rect.right() - 16.0_f32, (zero.y - 8.0_f32).clamp(rect.top() + 10.0_f32, rect.bottom() - 10.0_f32)),
                    egui::Align2::CENTER_CENTER,
                    "+X",
                    FontId::new(10.0_f32, theme::font_mono_bold()),
                    axis_x_ink,
                );
            }
            if zero.x >= rect.left() && zero.x <= rect.right() {
                painter.vline(zero.x, rect.y_range(), Stroke::new(1.1_f32, axis_y_col));
                painter.text(
                    Pos2::new((zero.x + 12.0_f32).clamp(rect.left() + 12.0_f32, rect.right() - 12.0_f32), rect.top() + 12.0_f32),
                    egui::Align2::CENTER_CENTER,
                    "+Y",
                    FontId::new(10.0_f32, theme::font_mono_bold()),
                    axis_y_ink,
                );
            }
            if rect.contains(zero) {
                painter.circle_stroke(zero, 3.5_f32, Stroke::new(1.0_f32, p.muted));
            }
        }

        let pointer = response
            .interact_pointer_pos()
            .filter(|_| response.clicked());
        let mut nearest: Option<(f32, usize)> = None;
        let active_teal = p.ink_on(Color32::from_rgb(52, 184, 160), p.canvas);
        let selected_accent = p.ink_on(p.accent, p.canvas);

        // Paint dimmed context layers first, then active layer on top.
        for l in (0..layers.len())
            .filter(|&i| i != active)
            .chain(std::iter::once(active))
        {
            if self.hidden_layers.contains(&l) {
                continue;
            }
            let is_active = l == active;
            let color = if is_active {
                active_teal
            } else {
                p.muted.gamma_multiply(0.45_f32)
            };
            let stroke = Stroke::new(if is_active { 1.5_f32 } else { 1.1_f32 }, color);
            for (i, c) in layers[l]
                .circles
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parallel())
            {
                let center = to_screen(c.center[0], c.center[1]);
                let r = (c.radius * scale) as f32;
                // Frustum cull rings completely outside the viewport.
                if center.x + r < rect.left() - 2.0_f32
                    || center.x - r > rect.right() + 2.0_f32
                    || center.y + r < rect.top() - 2.0_f32
                    || center.y - r > rect.bottom() + 2.0_f32
                {
                    continue;
                }
                painter.circle_stroke(center, r.max(1.2_f32), stroke);
                if let Some(pos) = pointer.filter(|_| is_active) {
                    let distance = (pos.distance(center) - r).abs().min(pos.distance(center));
                    if distance <= 9.0_f32 && nearest.is_none_or(|(d, _)| distance < d) {
                        nearest = Some((distance, i));
                    }
                }
            }
        }

        if let Some((_, i)) = nearest {
            self.circle = i;
        }

        // Highlight selected circle with accent stroke, center crosshair, and Ø readout.
        if !self.hidden_layers.contains(&active) {
            if let Some(c) = layers[active]
                .circles
                .get(self.circle)
                .filter(|c| c.parallel())
            {
                let center = to_screen(c.center[0], c.center[1]);
                let r = (c.radius * scale) as f32;
                painter.circle_filled(center, r.max(1.5_f32), selected_accent.gamma_multiply(0.08_f32));
                painter.circle_stroke(center, r.max(1.5_f32), Stroke::new(2.2_f32, selected_accent));
                let mark = Rect::from_center_size(center, egui::vec2(10.0_f32, 10.0_f32));
                painter.line_segment(
                    [mark.center_top(), mark.center_bottom()],
                    Stroke::new(1.1_f32, selected_accent),
                );
                painter.line_segment(
                    [mark.left_center(), mark.right_center()],
                    Stroke::new(1.1_f32, selected_accent),
                );
                if rect.contains(center) {
                    let tag = format!("#{} · Ø {}", c.handle, format_coord(c.diameter()));
                    let x_lo = (rect.left() + 68.0_f32).min(rect.center().x);
                    let x_hi = (rect.right() - 68.0_f32).max(rect.center().x);
                    let y_lo = (rect.top() + 26.0_f32).min(rect.center().y);
                    let y_hi = (rect.bottom() - 34.0_f32).max(rect.center().y);
                    let anchor = Pos2::new(
                        center.x.clamp(x_lo, x_hi),
                        (center.y - r - 6.0_f32).clamp(y_lo, y_hi),
                    );
                    paint_hud_pill(&painter, anchor, egui::Align2::CENTER_BOTTOM, &tag, p, dark);
                }
            }
        }

        painter.rect_stroke(
            rect,
            8.0_f32,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );

        // Top-right grid pitch pill
        if let Some(pitch) = pitch_label {
            paint_hud_pill(
                &painter,
                rect.right_top() + egui::vec2(-8.0_f32, 8.0_f32),
                egui::Align2::RIGHT_TOP,
                &pitch,
                p,
                dark,
            );
        }

        // Bottom-left hover (X, Y) HUD pill
        let short_unit = units.split(" · ").next().unwrap_or(units);
        let hud = if let Some(hpos) = response.hover_pos() {
            let (wx, wy) = to_world(hpos);
            format!("X {}  ·  Y {}  ({short_unit})", format_coord(wx), format_coord(wy))
        } else {
            "Scroll: zoom · Drag: pan · Click: select · Double-click: fit".into()
        };
        paint_hud_pill(
            &painter,
            rect.left_bottom() + egui::vec2(8.0_f32, -8.0_f32),
            egui::Align2::LEFT_BOTTOM,
            &hud,
            p,
            dark,
        );
    }

    fn schedule(&mut self, ui: &mut Ui, layer: &Layer, units: &str, source: &str, sha256: &str) {
        let p = theme::palette(ui);
        if layer.circles.is_empty() {
            ui.weak("No direct CIRCLE entities on this layer.");
            return;
        }

        // Schedule toolbar: Search + Copy layer CSV
        ui.horizontal_wrapped(|ui| {
            ui.label(design::semibold("Circle schedule", theme::BODY_TEXT).color(p.text));
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Filter handle, X, Y, Ø…")
                    .desired_width(145.0_f32),
            );
            if !self.search.is_empty() && ui.small_button("×").on_hover_text("Clear filter").clicked() {
                self.search.clear();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Copy layer CSV")
                    .on_hover_text("Copy all circles on this layer as RFC 4180 CSV")
                    .clicked()
                {
                    let mut csv = String::from(
                        "layer,handle,center_x,center_y,center_z,radius,diameter,normal_x,normal_y,normal_z,units\n",
                    );
                    let layer_col = csv_escape(&layer.name);
                    let units_col = csv_escape(units);
                    for c in &layer.circles {
                        csv.push_str(&format!(
                            "{layer_col},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{units_col}\n",
                            csv_escape(&c.handle),
                            c.center[0],
                            c.center[1],
                            c.center[2],
                            c.radius,
                            c.diameter(),
                            c.normal[0],
                            c.normal[1],
                            c.normal[2],
                        ));
                    }
                    ui.ctx().copy_text(csv);
                }
            });
        });
        ui.add_space(4.0_f32);

        // Filter & sort circle indices.
        let query = self.search.trim().to_ascii_lowercase();
        let mut rows: Vec<usize> = layer
            .circles
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                if query.is_empty() {
                    return true;
                }
                c.handle.to_ascii_lowercase().contains(&query)
                    || (i + 1).to_string().contains(&query)
                    || format_coord(c.center[0]).contains(&query)
                    || format_coord(c.center[1]).contains(&query)
                    || format_coord(c.diameter()).contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        rows.sort_by(|&a, &b| {
            let ca = &layer.circles[a];
            let cb = &layer.circles[b];
            let ord = match self.sort_col {
                SortCol::Index => a.cmp(&b),
                SortCol::Handle => ca.handle.cmp(&cb.handle),
                SortCol::X => ca.center[0].total_cmp(&cb.center[0]),
                SortCol::Y => ca.center[1].total_cmp(&cb.center[1]),
                SortCol::Z => ca.center[2].total_cmp(&cb.center[2]),
                SortCol::Diameter => ca.diameter().total_cmp(&cb.diameter()),
            };
            if self.sort_desc {
                ord.reverse()
            } else {
                ord
            }
        });

        // Sortable table header
        let avail_w = ui.available_width().max(200.0_f32);
        let col_handle = (avail_w * 0.22_f32).clamp(58.0_f32, 92.0_f32);
        let col_num = ((avail_w - col_handle - 20.0_f32) * 0.25_f32).max(46.0_f32);

        let mut sort_header = |ui: &mut Ui, w: f32, title: &str, col: SortCol| {
            let active = self.sort_col == col;
            let label = if active {
                if self.sort_desc {
                    format!("{title} ▼")
                } else {
                    format!("{title} ▲")
                }
            } else {
                title.to_owned()
            };
            let hdr_rt = if active {
                design::mono_bold(label, 11.0_f32).color(p.accent)
            } else {
                RichText::new(label)
                    .monospace()
                    .size(11.0_f32)
                    .color(p.muted)
            };
            let btn = egui::Button::new(hdr_rt).frame(false);
            if ui.add_sized([w, 18.0_f32], btn).clicked() {
                if self.sort_col == col {
                    self.sort_desc = !self.sort_desc;
                } else {
                    self.sort_col = col;
                    self.sort_desc = false;
                }
            }
        };

        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.set_width((avail_w - 14.0_f32).max(1.0_f32));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0_f32;
                    sort_header(ui, col_handle, "#Handle", SortCol::Handle);
                    sort_header(ui, col_num, "X", SortCol::X);
                    sort_header(ui, col_num, "Y", SortCol::Y);
                    sort_header(ui, col_num, "Z", SortCol::Z);
                    sort_header(ui, col_num, "Ø Dia", SortCol::Diameter);
                });
            });

        let row_h = 23.0_f32;
        let table_h = (ui.available_height() - 135.0_f32).clamp(150.0_f32, 420.0_f32);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 6,
                se: 6,
            })
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.add_space(8.0_f32);
                    ui.weak("No circles match this filter.");
                    ui.add_space(8.0_f32);
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt("drawing-circle-schedule")
                    .max_height(table_h)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, rows.len(), |ui, visible| {
                        for slot in visible {
                            let idx = rows[slot];
                            let c = &layer.circles[idx];
                            let is_sel = self.circle == idx;
                            let base_bg = if is_sel {
                                p.selection
                            } else if slot % 2 == 1 {
                                p.field
                            } else {
                                p.panel
                            };
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width().max(1.0_f32), row_h),
                                egui::Sense::click(),
                            );
                            let fill = if resp.hovered() && !is_sel { p.hover } else { base_bg };
                            let painter = ui.painter().with_clip_rect(rect);
                            painter.rect_filled(rect, 0.0_f32, fill);
                            if is_sel {
                                painter.rect_filled(
                                    Rect::from_min_size(rect.min, egui::vec2(3.0_f32, row_h)),
                                    0.0_f32,
                                    p.accent,
                                );
                            }
                            let cy = rect.center().y;
                            let x0 = rect.left() + 8.0_f32;
                            let handle_col = if is_sel { p.accent } else { p.muted };
                            painter.text(
                                Pos2::new(x0, cy),
                                egui::Align2::LEFT_CENTER,
                                format!("#{}", c.handle),
                                if is_sel {
                                    FontId::new(11.5_f32, theme::font_mono_bold())
                                } else {
                                    FontId::monospace(11.5_f32)
                                },
                                handle_col,
                            );
                            let vals = [
                                format_coord(c.center[0]),
                                format_coord(c.center[1]),
                                format_coord(c.center[2]),
                                format_coord(c.diameter()),
                            ];
                            for (k, val) in vals.iter().enumerate() {
                                let cx = x0 + col_handle + (k as f32 + 0.92_f32) * col_num;
                                let col = if k == 3 {
                                    p.ink_on(Color32::from_rgb(52, 184, 160), fill)
                                } else {
                                    p.text
                                };
                                painter.text(
                                    Pos2::new(cx, cy),
                                    egui::Align2::RIGHT_CENTER,
                                    val,
                                    FontId::monospace(11.5_f32),
                                    col,
                                );
                            }
                            if resp.clicked() {
                                self.circle = idx;
                            }
                            if resp.double_clicked() && c.parallel() {
                                self.circle = idx;
                                self.pending_center = Some([c.center[0], c.center[1]]);
                            }
                            resp.on_hover_text(format!(
                                "Circle {} of {} · handle #{}\nCentre ({}, {}, {})\nRadius {} · Diameter {}\nDouble-click to center in plan",
                                idx + 1,
                                layer.circles.len(),
                                c.handle,
                                c.center[0],
                                c.center[1],
                                c.center[2],
                                c.radius,
                                c.diameter()
                            ));
                        }
                    });
            });

        ui.add_space(6.0_f32);
        // Compact selected circle detail footer
        if let Some(c) = layer.circles.get(self.circle) {
            let [x, y, z] = c.center;
            let [nx, ny, nz] = c.normal;
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            design::semibold(
                                format!(
                                    "Selected #{} ({}/{})",
                                    c.handle,
                                    self.circle + 1,
                                    layer.circles.len()
                                ),
                                theme::BODY_TEXT,
                            )
                            .color(p.accent),
                        );
                        stat_pill(ui, &format!("R {}", format_coord(c.radius)), p.text, p);
                        stat_pill(ui, &format!("Ø {}", format_coord(c.diameter())), p.text, p);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Copy circle dimensions").clicked() {
                                ui.ctx().copy_text(format!(
                                    "{source}\nSHA-256 {sha256}\n{} · CIRCLE · decoded handle #{} · {units}\nWCS centre ({x}, {y}, {z}) · normal ({nx}, {ny}, {nz})\nRadius {} · diameter {}",
                                    layer.name,
                                    c.handle,
                                    c.radius,
                                    c.diameter()
                                ));
                            }
                        });
                    });
                    ui.small(
                        RichText::new(format!(
                            "WCS ({}, {}, {})  ·  normal ({}, {}, {})",
                            format_coord(x),
                            format_coord(y),
                            format_coord(z),
                            format_coord(nx),
                            format_coord(ny),
                            format_coord(nz),
                        ))
                        .monospace()
                        .color(p.muted),
                    );
                    if !c.parallel() {
                        ui.small(
                            RichText::new(
                                "Oblique circle: dimensions are in its own plane. Not drawn as an XY ring.",
                            )
                            .color(p.ink(theme::ACCENT)),
                        );
                    }
                });
        }
    }
}
