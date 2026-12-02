//! Studio navigation and editorial surfaces shared by the launcher and workspace.
use super::theme::{self, Icon};
use eframe::egui::{self, Align, Color32, FontFamily, FontId, Pos2, Rect, RichText, Stroke, Ui};

pub const RAIL_WIDTH: f32 = 202.0;
pub const INK: Color32 = Color32::from_rgb(37, 36, 34);
const RAIL: Color32 = Color32::from_rgb(22, 23, 25);
const RAIL_TEXT: Color32 = Color32::from_rgb(242, 240, 231);
const RAIL_MUTED: Color32 = Color32::from_rgb(181, 182, 172);
const CORAL: Color32 = Color32::from_rgb(245, 149, 113);

pub fn display(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("Studio display".into())))
}

pub fn caption(text: &str, color: Color32) -> RichText {
    RichText::new(text.to_uppercase())
        .monospace()
        .size(11.0)
        .extra_letter_spacing(1.1)
        .color(color)
}

pub fn brand(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(30.0_f32, 30.0_f32), egui::Sense::hover());
        let painter = ui.painter();
        let center = r.center();
        let bezel_bg = Color32::from_rgb(31, 33, 37);
        let amber = Color32::from_rgb(232, 178, 94);
        painter.rect_filled(r, 7, bezel_bg);
        painter.rect_stroke(
            r,
            7,
            Stroke::new(1.0_f32, CORAL.gamma_multiply(0.55_f32)),
            egui::StrokeKind::Inside,
        );
        // Subtle top inner sheen
        painter.line_segment(
            [
                egui::pos2(r.left() + 5.0_f32, r.top() + 1.0_f32),
                egui::pos2(r.right() - 5.0_f32, r.top() + 1.0_f32),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 249, 238, 34)),
        );
        // Orbital astrolabe ring + growth arc
        let orbit_r = 10.8_f32;
        painter.circle_stroke(
            center,
            orbit_r,
            Stroke::new(0.85_f32, CORAL.gamma_multiply(0.40_f32)),
        );
        paint_arc(
            painter,
            center,
            orbit_r,
            -2.15_f32,
            -0.35_f32,
            14,
            Stroke::new(1.3_f32, amber),
        );
        // Faceted 8-point studio prism
        let mut pts = [center; 8];
        for (k, slot) in pts.iter_mut().enumerate() {
            let a = (k as f32) * std::f32::consts::FRAC_PI_4 - std::f32::consts::FRAC_PI_2;
            let rad = if k % 2 == 0 { 8.4_f32 } else { 4.2_f32 };
            *slot = center + egui::vec2(a.cos() * rad, a.sin() * rad);
        }
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, Color32::from_rgb(255, 238, 212));
        for (k, &pt) in pts.iter().enumerate() {
            let col = if k % 2 == 0 {
                if k == 0 || k == 2 {
                    Color32::from_rgb(252, 198, 152)
                } else {
                    CORAL
                }
            } else {
                Color32::from_rgb(174, 94, 68)
            };
            mesh.colored_vertex(pt, col);
        }
        for k in 0u32..8 {
            mesh.add_triangle(0, 1 + k, 1 + ((k + 1) % 8));
        }
        painter.add(mesh);
        painter.add(egui::Shape::closed_line(
            pts.to_vec(),
            Stroke::new(0.85_f32, Color32::from_rgb(255, 224, 194)),
        ));
        // Luminous nucleus + orbital pearl
        painter.circle_filled(center, 2.0_f32, Color32::from_rgb(255, 251, 244));
        let pearl = center + egui::vec2((-0.35_f32).cos() * orbit_r, (-0.35_f32).sin() * orbit_r);
        painter.circle_filled(pearl, 1.8_f32, amber);

        ui.add_space(3.0_f32);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            ui.label(
                RichText::new("Persona Studio")
                    .color(RAIL_TEXT)
                    .strong()
                    .size(16.5_f32),
            );
            ui.label(
                RichText::new("LIVING ENSEMBLE")
                    .monospace()
                    .color(RAIL_MUTED.gamma_multiply(0.85_f32))
                    .extra_letter_spacing(1.1_f32)
                    .size(8.8_f32),
            );
        });
    });
}

fn apply_rail_visuals(v: &mut egui::Visuals) {
    let p = theme::Palette::new(true);
    let surface_fill = Color32::from_rgb(38, 40, 42);
    let hover_fill = Color32::from_rgb(47, 49, 46);
    let active_fill = Color32::from_rgb(60, 61, 54);
    let divider = Color32::from_gray(68);
    *v = egui::Visuals::dark();
    v.panel_fill = RAIL;
    v.window_fill = RAIL;
    v.extreme_bg_color = Color32::from_rgb(19, 21, 23);
    v.text_edit_bg_color = Some(p.field);
    v.code_bg_color = p.field;
    v.faint_bg_color = CORAL.gamma_multiply(0.06);
    v.weak_text_color = Some(RAIL_MUTED);
    v.selection.bg_fill = active_fill;
    v.selection.stroke = Stroke::new(1.0_f32, RAIL_TEXT);
    v.hyperlink_color = CORAL;
    v.text_cursor.stroke = Stroke::new(2.0_f32, CORAL);
    v.warn_fg_color = p.ink(theme::ACCENT);
    v.error_fg_color = p.ink(Color32::from_rgb(237, 133, 130));
    v.window_corner_radius = egui::CornerRadius::same(9);
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.window_stroke = Stroke::new(1.0_f32, divider);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, divider);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, RAIL_TEXT);
    v.widgets.noninteractive.bg_fill = RAIL;
    v.widgets.noninteractive.weak_bg_fill = surface_fill;
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(5);
    v.widgets.inactive.weak_bg_fill = surface_fill;
    v.widgets.inactive.bg_fill = surface_fill;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, divider);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, RAIL_TEXT);
    v.widgets.hovered.weak_bg_fill = hover_fill;
    v.widgets.hovered.bg_fill = hover_fill;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, divider.lerp_to_gamma(RAIL_MUTED, 0.55));
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, RAIL_TEXT);
    v.widgets.active.weak_bg_fill = active_fill;
    v.widgets.active.bg_fill = active_fill;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, CORAL);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(250, 249, 243));
    for widget in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(5);
        widget.expansion = 0.0;
    }
    v.widgets.open.weak_bg_fill = active_fill;
    v.widgets.open.bg_fill = active_fill;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, CORAL);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, RAIL_TEXT);
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
}

pub fn rail(
    ctx: &egui::Context,
    id: &'static str,
    footer: &str,
    foot_detail: &str,
    contents: impl FnOnce(&mut Ui),
) {
    egui::SidePanel::left(id)
        .exact_width(RAIL_WIDTH)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(RAIL)
                .inner_margin(egui::Margin::symmetric(11, 14)),
        )
        .show_separator_line(false)
        .show(ctx, |ui| {
            apply_rail_visuals(ui.visuals_mut());
            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 2.0_f32);
            brand(ui);
            ui.add_space(10.0_f32);
            egui::TopBottomPanel::bottom(egui::Id::new((id, "footer")))
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show_inside(ui, |ui| {
                    ui.add_space(8.0_f32);
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.cursor().min.y,
                        Stroke::new(1.0_f32, Color32::from_gray(58)),
                    );
                    ui.add_space(10.0_f32);
                    ui.horizontal(|ui| {
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(28.0_f32, 28.0_f32), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(r, 7, Color32::from_rgb(48, 51, 56));
                        ui.painter().rect_stroke(
                            r,
                            7,
                            Stroke::new(0.8_f32, Color32::from_gray(74)),
                            egui::StrokeKind::Inside,
                        );
                        theme::paint_icon(ui.painter(), r.shrink(6.5_f32), Icon::People, RAIL_TEXT);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0_f32;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(footer).color(RAIL_TEXT).size(13.5_f32),
                                )
                                .truncate(),
                            )
                            .on_hover_text(footer);
                            ui.label(RichText::new(foot_detail).color(RAIL_MUTED).size(10.5_f32));
                        });
                    });
                });
            egui::ScrollArea::vertical()
                .id_salt((id, "navigation"))
                .auto_shrink([false, true])
                .show(ui, contents);
        });
}

pub fn rail_group(ui: &mut Ui, name: &str) {
    ui.add_space(10.0_f32);
    ui.horizontal(|ui| {
        ui.add_space(7.0_f32);
        ui.label(caption(name, RAIL_MUTED));
    });
    ui.add_space(3.0_f32);
}

pub fn rail_link(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> egui::Response {
    let (r, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0_f32), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            r,
            6,
            if selected {
                Color32::from_rgb(56, 58, 56)
            } else {
                Color32::from_rgb(42, 44, 46)
            },
        );
    }
    if response.has_focus() {
        ui.painter()
            .rect_stroke(r, 6, Stroke::new(1.0_f32, CORAL), egui::StrokeKind::Inside);
    }
    if selected {
        ui.painter().rect_filled(
            Rect::from_center_size(
                egui::pos2(r.left() + 1.5_f32, r.center().y),
                egui::vec2(3.0_f32, 14.0_f32),
            ),
            2,
            CORAL,
        );
    }
    let center = egui::pos2(r.left() + 18.0_f32, r.center().y);
    theme::paint_icon(
        ui.painter(),
        Rect::from_center_size(center, egui::vec2(15.0_f32, 15.0_f32)),
        icon,
        if selected { CORAL } else { RAIL_MUTED },
    );

    let (title_text, badge_text) = match label.split_once("  ·  ") {
        Some((left, right)) if !right.trim().is_empty() => (left.trim(), Some(right.trim())),
        _ => (label, None),
    };

    let mut right_reserve = 6.0_f32;
    if let Some(count_str) = badge_text {
        let is_urgent = title_text.eq_ignore_ascii_case("Needs you");
        let badge_fg = if is_urgent {
            Color32::from_rgb(255, 186, 152)
        } else if selected {
            RAIL_TEXT
        } else {
            Color32::from_rgb(206, 206, 200)
        };
        let badge_bg = if is_urgent {
            CORAL.gamma_multiply(0.18_f32)
        } else {
            Color32::from_rgb(36, 38, 42)
        };
        let badge_stroke = if is_urgent {
            CORAL.gamma_multiply(0.55_f32)
        } else {
            Color32::from_gray(68)
        };
        let galley = ui.painter().layout_no_wrap(
            count_str.to_owned(),
            FontId::monospace(10.5_f32),
            badge_fg,
        );
        let pill_w = (galley.size().x + 11.0_f32).max(20.0_f32);
        let pill_h = 18.0_f32;
        let pill_rect = Rect::from_min_size(
            egui::pos2(r.right() - pill_w - 6.0_f32, r.center().y - pill_h * 0.5_f32),
            egui::vec2(pill_w, pill_h),
        );
        ui.painter().rect_filled(pill_rect, 9, badge_bg);
        ui.painter().rect_stroke(
            pill_rect,
            9,
            Stroke::new(0.8_f32, badge_stroke),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            egui::pos2(
                pill_rect.center().x - galley.size().x * 0.5_f32,
                pill_rect.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            badge_fg,
        );
        right_reserve = pill_w + 12.0_f32;
    }

    let text_color = if selected {
        RAIL_TEXT
    } else {
        Color32::from_rgb(214, 213, 206)
    };
    let max_text_w = (r.width() - 34.0_f32 - right_reserve).max(20.0_f32);
    let mut job = egui::text::LayoutJob::simple_singleline(
        title_text.to_owned(),
        FontId::proportional(13.5_f32),
        text_color,
    );
    job.wrap.max_width = max_text_w;
    job.wrap.max_rows = 1;
    let label_galley = ui.painter().layout_job(job);
    ui.painter().galley(
        egui::pos2(r.left() + 34.0_f32, center.y - label_galley.size().y * 0.5_f32),
        label_galley,
        text_color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn breadcrumb(ui: &mut Ui, parent: &str, page: &str) {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        theme::glyph(ui, Icon::Workspaces, p.muted);
        ui.label(RichText::new(parent).size(13.0).color(p.muted));
        ui.label(RichText::new("/").size(13.0).color(p.muted));
        ui.add(egui::Label::new(RichText::new(page).size(13.0).strong()).truncate())
            .on_hover_text(page);
    });
}

/// The picture sits behind real, keyboard-accessible widgets. Measure the content
/// first so long workspace names and translated labels can grow the cover.
#[allow(dead_code)]
pub fn cover(ui: &mut Ui, label: &str, title: &str, detail: &str, actions: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let dark = ui.visuals().dark_mode;
    let heading = if dark {
        Color32::from_rgb(247, 240, 225)
    } else {
        INK
    };
    let muted = if dark {
        Color32::from_rgb(194, 192, 185)
    } else {
        Color32::from_rgb(71, 59, 47)
    };
    let small = width < 520.0;
    let full = !detail.is_empty() && !small;
    let inset = if small {
        16
    } else if full {
        32
    } else {
        24
    };
    let radius = 12;
    let mut frame = egui::Frame::new()
        .fill(if dark {
            Color32::from_rgb(34, 37, 39)
        } else {
            Color32::from_rgb(250, 226, 199)
        })
        .corner_radius(radius)
        .inner_margin(egui::Margin::symmetric(
            inset,
            if small {
                14
            } else if full {
                32
            } else {
                16
            },
        ))
        .begin(ui);
    let body = &mut frame.content_ui;
    let painter = body.painter().clone();
    let cover = painter.add(egui::Shape::Noop);
    body.set_min_width(body.available_width());
    if full {
        body.set_min_height(190.0);
    }
    let text_width = if small {
        body.available_width()
    } else {
        body.available_width() * 0.51
    };
    body.vertical(|ui| {
        ui.set_width(text_width);
        ui.visuals_mut().override_text_color = Some(heading);
        ui.visuals_mut().weak_text_color = Some(muted);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(caption(
            label,
            if dark {
                CORAL
            } else {
                Color32::from_rgb(109, 64, 47)
            },
        ));
        ui.add_space(if small { 2.0 } else { 7.0 });
        ui.add(
            egui::Label::new(
                display(
                    title,
                    if small {
                        36.0
                    } else if full {
                        61.0
                    } else {
                        50.0
                    },
                )
                .color(heading),
            )
            .wrap(),
        );
        if !detail.is_empty() {
            ui.add_space(3.0);
            ui.add(egui::Label::new(RichText::new(detail).size(15.0).color(muted)).wrap());
        }
        ui.add_space(if small { 10.0 } else { 15.0 });
        ui.scope(|ui| {
            ui.visuals_mut().override_text_color = None;
            let v = &mut ui.visuals_mut().widgets;
            if !dark {
                v.inactive.weak_bg_fill = Color32::from_rgb(255, 242, 224);
                v.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(180, 146, 118));
                v.inactive.fg_stroke.color = INK;
                v.hovered.weak_bg_fill = Color32::from_rgb(255, 248, 231);
                v.hovered.fg_stroke.color = INK;
                v.noninteractive.fg_stroke.color = INK;
            }
            ui.spacing_mut().button_padding = egui::vec2(13.0, 8.0);
            ui.horizontal_wrapped(actions);
        });
    });
    let rect = frame.end(ui).rect;
    if !small {
        let picture = if dark {
            egui::Image::new(egui::include_image!("art/studio-glass-graphite.jpg"))
        } else {
            egui::Image::new(egui::include_image!("art/studio-glass.jpg"))
        };
        if let Ok(egui::load::TexturePoll::Ready { texture }) =
            picture.load_for_size(ui.ctx(), rect.size())
        {
            // Stretch only the quiet half of the photograph; preserve the actual profiles' proportions.
            let split = 0.46_f32;
            let subject_width = (rect.height() * texture.size.x / texture.size.y * (1.0 - split))
                .min(rect.width() * 0.52);
            let x = rect.right() - subject_width;
            let left = Rect::from_min_max(rect.min, egui::pos2(x + 0.3, rect.bottom()));
            let right = Rect::from_min_max(egui::pos2(x, rect.top()), rect.max);
            let parts = [
                (
                    left,
                    egui::CornerRadius {
                        nw: radius,
                        sw: radius,
                        ..Default::default()
                    },
                    Rect::from_min_max(Pos2::ZERO, egui::pos2(split, 1.0)),
                ),
                (
                    right,
                    egui::CornerRadius {
                        ne: radius,
                        se: radius,
                        ..Default::default()
                    },
                    Rect::from_min_max(egui::pos2(split, 0.0), egui::pos2(1.0, 1.0)),
                ),
            ];
            painter.set(
                cover,
                egui::Shape::Vec(
                    parts
                        .into_iter()
                        .map(|(r, corners, uv)| {
                            egui::epaint::RectShape::filled(r, corners, Color32::WHITE)
                                .with_texture(texture.id, uv)
                                .into()
                        })
                        .collect(),
                ),
            );
        }
    }
}

pub fn page_frame(ctx: &egui::Context, margin: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(theme::Palette::new(ctx.style().visuals.dark_mode).canvas)
        .inner_margin(egui::Margin::same(margin))
}

pub fn action_at_right(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::right_to_left(Align::Center), add);
}

pub fn file_stamp(ui: &Ui, rect: Rect, extension: &str) {
    let p = theme::palette(ui);
    let hue = match extension {
        "png" | "jpg" | "jpeg" | "svg" | "webp" | "gif" => Color32::from_rgb(115, 105, 164),
        "csv" | "xlsx" | "ods" | "json" | "sqlite" => Color32::from_rgb(49, 135, 110),
        "zip" | "gz" | "tar" | "7z" | "rar" => Color32::from_rgb(177, 124, 54),
        "mid" | "midi" | "mp3" | "wav" | "mp4" => Color32::from_rgb(64, 132, 158),
        _ => Color32::from_rgb(180, 100, 75),
    };
    let color = p.ink(hue);
    ui.painter().rect_filled(
        rect,
        6,
        p.panel
            .lerp_to_gamma(hue, if ui.visuals().dark_mode { 0.30 } else { 0.17 }),
    );
    let center = rect.center();
    let mark: String = extension
        .chars()
        .take(4)
        .flat_map(char::to_uppercase)
        .collect();
    if mark.is_empty() {
        theme::paint_icon(
            ui.painter(),
            rect.shrink(rect.width() * 0.25),
            Icon::Files,
            color,
        );
    } else {
        let size = (rect.width() / (mark.len() as f32 * 0.7 + 1.0)).clamp(9.0, 13.0);
        ui.painter().text(
            center,
            egui::Align2::CENTER_CENTER,
            mark,
            FontId::monospace(size),
            color,
        );
    }
}

/// Canonical 12-axis behavioral inclination order matching `FeatureContract::standard()`.
pub const CANONICAL_AXES: [&str; 12] = [
    "exploration",
    "verification",
    "clarification",
    "collaboration",
    "challenge",
    "revision",
    "integration",
    "persistence",
    "initiative",
    "warmth",
    "assertiveness",
    "detail",
];

/// Generative optical-astrolabe specification for a persona sigil.
/// When `inclinations` is `None`, the sigil renders a deterministic
/// faceted geometric seed crystal (no monogram letters).
#[derive(Clone, Copy, Debug)]
pub struct PersonaSigilSpec {
    pub inclinations: Option<[f32; 12]>,
    pub baseline: Option<[f32; 12]>,
    pub epoch: u64,
    pub vad: Option<[f32; 3]>,
    pub contextual: bool,
    pub active: bool,
    pub seed: u32,
}

impl PersonaSigilSpec {
    pub fn seeded(label: &str) -> Self {
        Self {
            inclinations: None,
            baseline: None,
            epoch: 0,
            vad: None,
            contextual: false,
            active: false,
            seed: sigil_seed(label),
        }
    }
}

/// Deterministic FNV-1a + Murmur3 avalanche seed so neighboring names disperse cleanly.
fn sigil_seed(label: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for byte in label.as_bytes() {
        h ^= u32::from(*byte);
        h = h.wrapping_mul(0x0100_0193);
    }
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SigilLod {
    Micro,
    Compact,
    Standard,
    Portrait,
}

impl SigilLod {
    fn from_size(size: f32) -> Self {
        if size < 22.0_f32 {
            Self::Micro
        } else if size < 34.0_f32 {
            Self::Compact
        } else if size < 52.0_f32 {
            Self::Standard
        } else {
            Self::Portrait
        }
    }
}

fn next_prng(state: &mut u32) -> f32 {
    let mut x = *state;
    if x == 0 {
        x = 0x9e37_79b9;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    ((x >> 8) as f32) / 16_777_216.0_f32
}

fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    segments: usize,
    stroke: Stroke,
) {
    let steps = segments.max(2);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let a = start_angle + (end_angle - start_angle) * t;
        pts.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

fn paint_dotted_ring(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    dashes: usize,
    fill_ratio: f32,
    stroke: Stroke,
) {
    let count = dashes.max(6);
    let step = std::f32::consts::TAU / (count as f32);
    let span = step * fill_ratio.clamp(0.15_f32, 0.75_f32);
    for i in 0..count {
        let a0 = (i as f32) * step - std::f32::consts::FRAC_PI_2;
        let a1 = a0 + span;
        let p0 = center + egui::vec2(a0.cos() * radius, a0.sin() * radius);
        let p1 = center + egui::vec2(a1.cos() * radius, a1.sin() * radius);
        painter.line_segment([p0, p1], stroke);
    }
}

fn paint_orbital_pearl(
    painter: &egui::Painter,
    pos: Pos2,
    radius: f32,
    fill: Color32,
    plinth: Color32,
    dark: bool,
    glint: bool,
) {
    painter.circle_filled(pos, radius + 0.85_f32, plinth.gamma_multiply(0.82_f32));
    painter.circle_filled(pos, radius, fill);
    if glint {
        let spec_pos = pos + egui::vec2(radius * 0.28_f32, -radius * 0.28_f32);
        painter.circle_filled(
            spec_pos,
            (radius * 0.38_f32).max(0.65_f32),
            if dark {
                Color32::from_rgb(255, 253, 247)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 225)
            },
        );
    }
}

fn crystal_facet_color(
    shadow: Color32,
    mid: Color32,
    highlight: Color32,
    shade: f32,
    alpha: f32,
) -> Color32 {
    let t = shade.clamp(0.0_f32, 1.0_f32);
    let base = if t < 0.5_f32 {
        shadow.lerp_to_gamma(mid, t * 2.0_f32)
    } else {
        mid.lerp_to_gamma(highlight, (t - 0.5_f32) * 2.0_f32)
    };
    base.gamma_multiply(alpha)
}

fn crystal_star_points(
    center: Pos2,
    crystal_r: f32,
    vals: &[f32; 12],
    valley_factor: f32,
) -> [Pos2; 24] {
    let mut apex_r = [0.0_f32; 12];
    for (k, slot) in apex_r.iter_mut().enumerate() {
        let v = if vals[k].is_finite() {
            vals[k].clamp(-1.0_f32, 1.0_f32)
        } else {
            0.0_f32
        };
        let norm = (v + 1.0_f32) * 0.5_f32;
        *slot = crystal_r * (0.24_f32 + 0.76_f32 * norm.powf(1.12_f32));
    }
    let mut pts = [center; 24];
    let step = std::f32::consts::TAU / 12.0_f32;
    let half_step = step * 0.5_f32;
    for k in 0..12 {
        let theta = (k as f32) * step - std::f32::consts::FRAC_PI_2;
        let r_a = apex_r[k];
        pts[k * 2] = center + egui::vec2(theta.cos() * r_a, theta.sin() * r_a);

        let theta_v = theta + half_step;
        let avg = 0.5_f32 * (apex_r[k] + apex_r[(k + 1) % 12]);
        let r_v = (avg * valley_factor).max(crystal_r * 0.18_f32);
        pts[k * 2 + 1] = center + egui::vec2(theta_v.cos() * r_v, theta_v.sin() * r_v);
    }
    pts
}

/// "The Optical Astrolabe" — a generative, trait-driven persona identity instrument.
/// Renders four automatic LOD tiers across micro badges through portrait studies:
/// 1. Recessed optical squircle housing & aperture plinth with studio catchlight
/// 2. 25-vertex studio-lit refractive character crystal (or deterministic seed constellation)
/// 3. Orbital epoch astrolabe bezel with swept growth arcs & constellation pearls
/// 4. Calm breathing activity halo when the persona has a live worker or active call
pub fn persona_sigil(ui: &Ui, rect: Rect, _label: &str, color: Color32, spec: &PersonaSigilSpec) {
    let size = rect.width().min(rect.height());
    if !(size.is_finite() && size > 1.0_f32) {
        return;
    }
    let clip = ui.painter().clip_rect().intersect(rect);
    if !(clip.width() > 0.0_f32 && clip.height() > 0.0_f32) {
        return;
    }

    let lod = SigilLod::from_size(size);
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let ink = p.ink(color);
    let center = rect.center();
    let radius = (size * 0.22_f32).round().clamp(3.0_f32, 16.0_f32) as u8;
    let painter = ui.painter().with_clip_rect(clip);

    // Layer 1: Squircle optical housing + recessed circular aperture well.
    let housing = p
        .panel
        .lerp_to_gamma(color, if dark { 0.12_f32 } else { 0.08_f32 });
    painter.rect_filled(rect, radius, housing);

    if size >= 28.0_f32 {
        let inset = (f32::from(radius) * 0.72_f32).max(2.0_f32);
        let x0 = rect.left() + inset;
        let x1 = rect.right() - inset;
        if x1 > x0 {
            painter.line_segment(
                [
                    egui::pos2(x0, rect.top() + 1.0_f32),
                    egui::pos2(x1, rect.top() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, p.specular),
            );
        }
    }

    if size >= 20.0_f32 {
        let bezel = if spec.active {
            ink.gamma_multiply(if dark { 0.72_f32 } else { 0.64_f32 })
        } else {
            housing.lerp_to_gamma(ink, if dark { 0.30_f32 } else { 0.24_f32 })
        };
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, bezel),
            egui::StrokeKind::Inside,
        );
    }

    let well_r = size
        * match lod {
            SigilLod::Micro => 0.43_f32,
            SigilLod::Compact => 0.41_f32,
            SigilLod::Standard => 0.405_f32,
            SigilLod::Portrait => 0.40_f32,
        };
    let plinth = p
        .plinth
        .lerp_to_gamma(color, if dark { 0.05_f32 } else { 0.04_f32 });
    painter.circle_filled(center, well_r, plinth);

    if size >= 22.0_f32 {
        let well_rim = if dark {
            Color32::from_rgba_unmultiplied(0, 0, 0, 105)
        } else {
            p.hairline.lerp_to_gamma(p.muted, 0.24_f32)
        };
        painter.circle_stroke(center, well_r, Stroke::new(0.75_f32, well_rim));
    }

    if size >= 34.0_f32 {
        let catchlight = if dark {
            Color32::from_rgba_unmultiplied(255, 250, 240, 44)
        } else {
            p.specular
        };
        paint_arc(
            &painter,
            center,
            (well_r - 0.75_f32).max(1.0_f32),
            -1.22_f32,
            -0.20_f32,
            10,
            Stroke::new(
                if lod == SigilLod::Portrait {
                    1.15_f32
                } else {
                    0.9_f32
                },
                catchlight,
            ),
        );
    }

    if lod == SigilLod::Portrait {
        let tick_stroke = Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.65_f32));
        for k in 0..4 {
            let a = (k as f32) * std::f32::consts::FRAC_PI_2;
            let (ca, sa) = (a.cos(), a.sin());
            let p0 = center + egui::vec2(ca * (well_r - 2.6_f32), sa * (well_r - 2.6_f32));
            let p1 = center + egui::vec2(ca * (well_r - 0.4_f32), sa * (well_r - 0.4_f32));
            painter.line_segment([p0, p1], tick_stroke);
        }
    }

    // Calm active breathing halo (2.2 rad/s, 50ms cadence).
    if spec.active {
        let t = ui.input(|i| i.time);
        let phase = ((t * 2.2_f64).sin() as f32) * 0.5_f32 + 0.5_f32;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
        let aura_alpha = (0.12_f32 + 0.16_f32 * phase) * if dark { 1.0_f32 } else { 0.80_f32 };
        let aura_r = well_r * (0.94_f32 + 0.05_f32 * phase);
        painter.circle_stroke(
            center,
            aura_r,
            Stroke::new(
                if size >= 34.0_f32 { 2.4_f32 } else { 1.45_f32 },
                ink.gamma_multiply(aura_alpha),
            ),
        );
        painter.circle_stroke(
            center,
            well_r,
            Stroke::new(
                if size >= 34.0_f32 { 1.15_f32 } else { 0.9_f32 },
                ink.gamma_multiply(0.28_f32 + 0.30_f32 * phase),
            ),
        );
    }

    // Dominant axis angle (drives epoch pearl alignment).
    let dom_idx = if let Some(vals) = spec.inclinations {
        let mut best_i = 0usize;
        let mut best_v = f32::NEG_INFINITY;
        for (i, &raw) in vals.iter().enumerate() {
            let v = if raw.is_finite() { raw } else { -2.0_f32 };
            if v > best_v {
                best_v = v;
                best_i = i;
            }
        }
        best_i
    } else {
        (spec.seed as usize) % 12
    };
    let dom_angle = std::f32::consts::TAU * (dom_idx as f32) / 12.0_f32 - std::f32::consts::FRAC_PI_2;

    // Layer 3 (under-track): Orbital Epoch Astrolabe tracks & swept growth arc (`size >= 22`).
    let orbit_r = well_r
        * match lod {
            SigilLod::Micro => 0.90_f32,
            SigilLod::Compact => 0.90_f32,
            SigilLod::Standard => 0.89_f32,
            SigilLod::Portrait => 0.885_f32,
        };
    let mut epoch_pearls: Vec<(Pos2, f32, Color32, bool)> = Vec::new();
    if size >= 22.0_f32 {
        let pearl_lead = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 248, 234), 0.50_f32)
        } else {
            ink
        };
        let growth_hue = p.amber.lerp_to_gamma(ink, 0.35_f32);
        let base_pearl_r = (size * 0.044_f32).clamp(1.35_f32, 3.1_f32);
        let inner_track_r = orbit_r - (size * 0.042_f32).clamp(1.4_f32, 3.1_f32);

        match spec.epoch {
            0 => {
                paint_dotted_ring(
                    &painter,
                    center,
                    orbit_r,
                    if size >= 34.0_f32 { 24 } else { 16 },
                    0.42_f32,
                    Stroke::new(
                        0.85_f32,
                        p.muted.gamma_multiply(if dark { 0.42_f32 } else { 0.48_f32 }),
                    ),
                );
            }
            1 => {
                painter.circle_stroke(
                    center,
                    orbit_r,
                    Stroke::new(
                        0.9_f32,
                        ink.gamma_multiply(if dark { 0.38_f32 } else { 0.34_f32 }),
                    ),
                );
                let pos = center + egui::vec2(dom_angle.cos() * orbit_r, dom_angle.sin() * orbit_r);
                epoch_pearls.push((pos, base_pearl_r, pearl_lead, size >= 34.0_f32));
            }
            2 => {
                painter.circle_stroke(
                    center,
                    orbit_r,
                    Stroke::new(
                        0.85_f32,
                        ink.gamma_multiply(if dark { 0.34_f32 } else { 0.30_f32 }),
                    ),
                );
                painter.circle_stroke(
                    center,
                    inner_track_r,
                    Stroke::new(0.65_f32, p.hairline.gamma_multiply(0.80_f32)),
                );
                let sweep = 1.85_f32;
                let a0 = dom_angle - sweep;
                paint_arc(
                    &painter,
                    center,
                    orbit_r,
                    a0,
                    dom_angle,
                    18,
                    Stroke::new(if size >= 34.0_f32 { 1.45_f32 } else { 1.1_f32 }, growth_hue),
                );
                let p_old = center + egui::vec2(a0.cos() * orbit_r, a0.sin() * orbit_r);
                let p_new =
                    center + egui::vec2(dom_angle.cos() * orbit_r, dom_angle.sin() * orbit_r);
                epoch_pearls.push((
                    p_old,
                    base_pearl_r * 0.78_f32,
                    p.amber.gamma_multiply(0.86_f32),
                    false,
                ));
                epoch_pearls.push((
                    p_new,
                    base_pearl_r * 1.08_f32,
                    p.amber.lerp_to_gamma(pearl_lead, 0.35_f32),
                    size >= 34.0_f32,
                ));
            }
            epochs => {
                painter.circle_stroke(
                    center,
                    orbit_r,
                    Stroke::new(
                        0.95_f32,
                        ink.gamma_multiply(if dark { 0.42_f32 } else { 0.36_f32 }),
                    ),
                );
                painter.circle_stroke(
                    center,
                    inner_track_r,
                    Stroke::new(0.7_f32, p.hairline.gamma_multiply(0.85_f32)),
                );
                if lod == SigilLod::Portrait {
                    let vernier_stroke = Stroke::new(0.65_f32, p.hairline.gamma_multiply(0.85_f32));
                    for k in 0..12 {
                        let a = (k as f32) * std::f32::consts::TAU / 12.0_f32
                            - std::f32::consts::FRAC_PI_2;
                        let (ca, sa) = (a.cos(), a.sin());
                        let q0 = center + egui::vec2(ca * inner_track_r, sa * inner_track_r);
                        let q1 = center + egui::vec2(ca * orbit_r, sa * orbit_r);
                        painter.line_segment([q0, q1], vernier_stroke);
                    }
                }
                let count = (epochs as usize).min(6);
                let sweep = (1.85_f32 + 0.42_f32 * ((count - 2) as f32)).min(3.75_f32);
                let start_a = dom_angle - sweep;
                paint_arc(
                    &painter,
                    center,
                    orbit_r,
                    start_a,
                    dom_angle,
                    24,
                    Stroke::new(
                        if size >= 34.0_f32 { 1.55_f32 } else { 1.15_f32 },
                        growth_hue,
                    ),
                );
                let denom = (count.saturating_sub(1)).max(1) as f32;
                for idx in 0..count {
                    let frac = (idx as f32) / denom;
                    let a = start_a + sweep * frac;
                    let pos = center + egui::vec2(a.cos() * orbit_r, a.sin() * orbit_r);
                    let newest = idx + 1 == count;
                    let pr = base_pearl_r * (0.64_f32 + 0.48_f32 * frac);
                    let col = if newest {
                        p.amber.lerp_to_gamma(pearl_lead, 0.35_f32)
                    } else {
                        ink.lerp_to_gamma(p.amber, 0.45_f32 + 0.45_f32 * frac)
                            .gamma_multiply(0.72_f32 + 0.25_f32 * frac)
                    };
                    epoch_pearls.push((pos, pr, col, newest && size >= 34.0_f32));
                }
            }
        }
    }

    // Studio upper-right sidelight direction matching `studio-glass*.jpg`.
    let light_x = 0.68_f32;
    let light_y = -0.73_f32;

    // Layer 2 (traits available) OR Layer 4 (fallback seed constellation).
    if let Some(vals) = spec.inclinations {
        let crystal_r = well_r
            * match lod {
                SigilLod::Micro => 0.88_f32,
                SigilLod::Compact => 0.78_f32,
                SigilLod::Standard => 0.76_f32,
                SigilLod::Portrait => 0.75_f32,
            };
        let (valence, arousal, dominance) = match spec.vad {
            Some([v, a, d]) => (
                if v.is_finite() { v.clamp(-1.0_f32, 1.0_f32) } else { 0.0_f32 },
                if a.is_finite() { a.clamp(-1.0_f32, 1.0_f32) } else { 0.0_f32 },
                if d.is_finite() { d.clamp(-1.0_f32, 1.0_f32) } else { 0.0_f32 },
            ),
            None => (0.0_f32, 0.0_f32, 0.0_f32),
        };
        let has_vad = spec.vad.is_some();

        // Baseline ghost silhouette beneath live crystal when viewing contextual state.
        if spec.contextual && size >= 34.0_f32 {
            if let Some(base_vals) = spec.baseline {
                let base_pts = crystal_star_points(center, crystal_r, &base_vals, 0.64_f32);
                let mut ghost = egui::Mesh::default();
                let ghost_fill = p.muted.gamma_multiply(if dark { 0.07_f32 } else { 0.08_f32 });
                ghost.colored_vertex(center, ghost_fill);
                for &pt in &base_pts {
                    ghost.colored_vertex(pt, ghost_fill);
                }
                for j in 0u32..24 {
                    ghost.add_triangle(0, 1 + j, 1 + ((j + 1) % 24));
                }
                painter.add(ghost);
                painter.add(egui::Shape::closed_line(
                    base_pts.to_vec(),
                    Stroke::new(
                        0.85_f32,
                        p.muted.gamma_multiply(if dark { 0.44_f32 } else { 0.52_f32 }),
                    ),
                ));
            }
        }

        // Single 25-vertex, 24-triangle studio-lit refractive character crystal mesh.
        let valley_factor = (0.64_f32 - 0.16_f32 * arousal).clamp(0.46_f32, 0.80_f32);
        let pts = crystal_star_points(center, crystal_r, &vals, valley_factor);

        let shadow = if dark {
            p.plinth.lerp_to_gamma(color, 0.46_f32)
        } else {
            ink.lerp_to_gamma(Color32::from_rgb(28, 28, 30), 0.22_f32)
        };
        let mid = if dark {
            color
        } else {
            ink.lerp_to_gamma(color, 0.42_f32)
        };
        let highlight = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 250, 240), 0.68_f32)
        } else {
            color.lerp_to_gamma(Color32::from_rgb(255, 252, 246), 0.54_f32)
        };

        let mut core_base = if dark {
            color.lerp_to_gamma(Color32::from_rgb(252, 249, 242), 0.48_f32)
        } else {
            color.lerp_to_gamma(Color32::from_rgb(255, 253, 248), 0.36_f32)
        };
        if has_vad {
            let vad_tint = if valence >= 0.0_f32 {
                Color32::from_rgb(248, 206, 134)
            } else {
                Color32::from_rgb(138, 178, 224)
            };
            core_base = core_base.lerp_to_gamma(vad_tint, valence.abs() * 0.38_f32);
        }

        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, core_base.gamma_multiply(0.94_f32));
        for (j, &pt) in pts.iter().enumerate() {
            let delta = pt - center;
            let len = delta.length().max(0.001_f32);
            let nx = delta.x / len;
            let ny = delta.y / len;
            let ndotl = (nx * light_x + ny * light_y).clamp(-1.0_f32, 1.0_f32);
            let lit = ndotl * 0.5_f32 + 0.5_f32;
            let is_apex = j % 2 == 0;
            let vertex_color = if is_apex {
                let raw = vals[j / 2];
                let norm = ((if raw.is_finite() {
                    raw.clamp(-1.0_f32, 1.0_f32)
                } else {
                    0.0_f32
                }) + 1.0_f32)
                    * 0.5_f32;
                let shade = (lit * 0.78_f32 + norm * 0.22_f32).clamp(0.0_f32, 1.0_f32);
                crystal_facet_color(shadow, mid, highlight, shade, 0.90_f32)
            } else {
                let shade = (lit * 0.56_f32).clamp(0.0_f32, 1.0_f32);
                crystal_facet_color(shadow, mid, highlight, shade, 0.78_f32)
            };
            mesh.colored_vertex(pt, vertex_color);
        }
        for j in 0u32..24 {
            mesh.add_triangle(0, 1 + j, 1 + ((j + 1) % 24));
        }
        painter.add(mesh);

        // Crisp refractive contour around the crystal perimeter.
        let rim_w = (size / 44.0_f32).clamp(0.75_f32, 1.45_f32);
        let rim_col = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 251, 242), 0.36_f32)
        } else {
            ink.gamma_multiply(0.92_f32)
        };
        painter.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(rim_w, rim_col)));

        // Internal facet ridge hairlines + top-2 dominant sparkle tips (`size >= 34`).
        if size >= 34.0_f32 {
            let mut ranked: [(usize, f32); 12] = std::array::from_fn(|k| {
                let v = if vals[k].is_finite() {
                    vals[k].clamp(-1.0_f32, 1.0_f32)
                } else {
                    -2.0_f32
                };
                (k, v)
            });
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

            let ridge_stroke = Stroke::new(
                0.7_f32,
                if dark {
                    Color32::from_rgba_unmultiplied(255, 250, 240, 48)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 130)
                },
            );
            for &(axis_idx, val) in ranked.iter().take(3) {
                if val > 0.05_f32 {
                    painter.line_segment([center, pts[axis_idx * 2]], ridge_stroke);
                }
            }

            for (rank, &(axis_idx, val)) in ranked.iter().take(2).enumerate() {
                if val <= 0.15_f32 {
                    continue;
                }
                let tip = pts[axis_idx * 2];
                let halo_r = if rank == 0 {
                    (size * 0.055_f32).clamp(2.0_f32, 4.0_f32)
                } else {
                    (size * 0.042_f32).clamp(1.6_f32, 3.0_f32)
                };
                let dot_r = if rank == 0 {
                    (size * 0.028_f32).clamp(1.1_f32, 2.0_f32)
                } else {
                    (size * 0.022_f32).clamp(0.9_f32, 1.6_f32)
                };
                painter.circle_filled(tip, halo_r, color.gamma_multiply(0.26_f32));
                painter.circle_filled(
                    tip,
                    dot_r,
                    if dark {
                        Color32::from_rgb(255, 252, 245)
                    } else {
                        ink
                    },
                );
                if rank == 0 && lod == SigilLod::Portrait {
                    let glint_span = (size * 0.045_f32).clamp(2.2_f32, 3.6_f32);
                    let glint_col = if dark {
                        Color32::from_rgba_unmultiplied(255, 252, 244, 195)
                    } else {
                        ink.gamma_multiply(0.65_f32)
                    };
                    let glint_stroke = Stroke::new(0.8_f32, glint_col);
                    painter.line_segment(
                        [
                            tip - egui::vec2(glint_span, 0.0_f32),
                            tip + egui::vec2(glint_span, 0.0_f32),
                        ],
                        glint_stroke,
                    );
                    painter.line_segment(
                        [
                            tip - egui::vec2(0.0_f32, glint_span),
                            tip + egui::vec2(0.0_f32, glint_span),
                        ],
                        glint_stroke,
                    );
                }
            }
        }

        // Luminous VAD nucleus (scaled by dominance; hollow pinhole when dominance < -0.2).
        let base_nuc = (crystal_r * 0.16_f32).clamp(1.4_f32, 5.2_f32);
        let nuc_r = (base_nuc * (1.0_f32 + 0.38_f32 * dominance)).clamp(1.25_f32, 6.8_f32);
        let neutral_nuc = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 251, 242), 0.72_f32)
        } else {
            ink.lerp_to_gamma(Color32::from_rgb(255, 253, 248), 0.45_f32)
        };
        let nuc_color = if has_vad {
            let shift = if valence >= 0.0_f32 {
                Color32::from_rgb(255, 224, 158)
            } else {
                Color32::from_rgb(168, 206, 246)
            };
            neutral_nuc.lerp_to_gamma(shift, valence.abs() * 0.68_f32)
        } else {
            neutral_nuc
        };
        if has_vad && dominance < -0.2_f32 {
            painter.circle_filled(center, nuc_r, nuc_color);
            painter.circle_filled(center, (nuc_r * 0.54_f32).max(0.85_f32), plinth);
        } else {
            painter.circle_filled(center, nuc_r, nuc_color);
            if size >= 34.0_f32 {
                painter.circle_filled(
                    center + egui::vec2(nuc_r * 0.28_f32, -nuc_r * 0.28_f32),
                    (nuc_r * 0.34_f32).max(0.65_f32),
                    if dark {
                        Color32::from_rgb(255, 253, 248)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 215)
                    },
                );
            }
        }
    } else {
        // Layer 4: Pure deterministic faceted geometric Seed Crystal (zero monogram letters).
        let mut rng = spec.seed | 1;
        let lobes = 6 + ((spec.seed as usize) % 3); // 6, 7, or 8 crystal apices
        let crystal_r = well_r
            * match lod {
                SigilLod::Micro => 0.86_f32,
                SigilLod::Compact => 0.79_f32,
                SigilLod::Standard => 0.77_f32,
                SigilLod::Portrait => 0.76_f32,
            };
        let base_rot = next_prng(&mut rng) * std::f32::consts::TAU;
        let sector = std::f32::consts::TAU / (lobes as f32);
        let half_sector = sector * 0.5_f32;
        let mut apex_radii = Vec::with_capacity(lobes);
        let mut pts = Vec::with_capacity(lobes * 2);
        for i in 0..lobes {
            let r_a = crystal_r * (0.56_f32 + 0.44_f32 * next_prng(&mut rng));
            apex_radii.push(r_a);
            let a = base_rot + (i as f32) * sector;
            pts.push(center + egui::vec2(a.cos() * r_a, a.sin() * r_a));
            pts.push(center); // valley placeholder filled after all apices are sampled
        }
        let valley_ratio = 0.52_f32 + 0.14_f32 * next_prng(&mut rng);
        for i in 0..lobes {
            let avg = 0.5_f32 * (apex_radii[i] + apex_radii[(i + 1) % lobes]);
            let r_v = (avg * valley_ratio).max(crystal_r * 0.24_f32);
            let a_v = base_rot + (i as f32) * sector + half_sector;
            pts[i * 2 + 1] = center + egui::vec2(a_v.cos() * r_v, a_v.sin() * r_v);
        }

        // Studio-lit faceted crystal mesh matching Layer 2 refractive grammar.
        let shadow = if dark {
            p.plinth.lerp_to_gamma(color, 0.44_f32)
        } else {
            ink.lerp_to_gamma(Color32::from_rgb(30, 30, 32), 0.22_f32)
        };
        let mid = if dark {
            color
        } else {
            ink.lerp_to_gamma(color, 0.42_f32)
        };
        let highlight = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 250, 240), 0.66_f32)
        } else {
            color.lerp_to_gamma(Color32::from_rgb(255, 252, 246), 0.52_f32)
        };
        let core_fill = if dark {
            color.lerp_to_gamma(Color32::from_rgb(252, 249, 242), 0.46_f32)
        } else {
            color.lerp_to_gamma(Color32::from_rgb(255, 253, 248), 0.34_f32)
        };
        let mut hull = egui::Mesh::default();
        hull.colored_vertex(center, core_fill.gamma_multiply(0.90_f32));
        for (j, &pt) in pts.iter().enumerate() {
            let delta = pt - center;
            let len = delta.length().max(0.001_f32);
            let ndotl =
                ((delta.x / len) * light_x + (delta.y / len) * light_y).clamp(-1.0_f32, 1.0_f32);
            let lit = ndotl * 0.5_f32 + 0.5_f32;
            let is_apex = j % 2 == 0;
            let shade = if is_apex {
                (lit * 0.80_f32 + 0.20_f32).clamp(0.0_f32, 1.0_f32)
            } else {
                (lit * 0.54_f32).clamp(0.0_f32, 1.0_f32)
            };
            let col = crystal_facet_color(
                shadow,
                mid,
                highlight,
                shade,
                if is_apex { 0.88_f32 } else { 0.72_f32 },
            );
            hull.colored_vertex(pt, col);
        }
        let n_u32 = pts.len() as u32;
        for j in 0..n_u32 {
            hull.add_triangle(0, 1 + j, 1 + ((j + 1) % n_u32));
        }
        painter.add(hull);

        // Refractive crystal perimeter + internal star ridges.
        let rim_w = (size / 46.0_f32).clamp(0.75_f32, 1.35_f32);
        let rim_col = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 251, 242), 0.34_f32)
        } else {
            ink.gamma_multiply(0.88_f32)
        };
        painter.add(egui::Shape::closed_line(pts.clone(), Stroke::new(rim_w, rim_col)));

        if size >= 24.0_f32 {
            let ridge_stroke = Stroke::new(
                0.7_f32,
                if dark {
                    Color32::from_rgba_unmultiplied(255, 250, 240, 44)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 120)
                },
            );
            for i in 0..lobes {
                painter.line_segment([center, pts[i * 2]], ridge_stroke);
            }
            // Inner rotated geometric astrolabe ring & diamond core
            let inner_r = crystal_r * 0.32_f32;
            painter.circle_stroke(
                center,
                inner_r,
                Stroke::new(
                    0.7_f32,
                    ink.gamma_multiply(if dark { 0.36_f32 } else { 0.32_f32 }),
                ),
            );
            // Dominant crystal tip sparkle
            let best_i = apex_radii
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let tip = pts[best_i * 2];
            let dot_r = (size * 0.030_f32).clamp(1.0_f32, 2.0_f32);
            painter.circle_filled(tip, dot_r * 1.9_f32, color.gamma_multiply(0.24_f32));
            painter.circle_filled(
                tip,
                dot_r,
                if dark {
                    Color32::from_rgb(255, 252, 245)
                } else {
                    ink
                },
            );
        }

        // Luminous geometric seed nucleus (never a monogram letter).
        let nuc_r = (crystal_r * 0.16_f32).clamp(1.4_f32, 4.6_f32);
        let nuc_col = if dark {
            color.lerp_to_gamma(Color32::from_rgb(255, 251, 242), 0.72_f32)
        } else {
            ink.lerp_to_gamma(Color32::from_rgb(255, 253, 248), 0.45_f32)
        };
        painter.circle_filled(center, nuc_r, nuc_col);
        if size >= 32.0_f32 {
            painter.circle_filled(
                center + egui::vec2(nuc_r * 0.28_f32, -nuc_r * 0.28_f32),
                (nuc_r * 0.34_f32).max(0.65_f32),
                if dark {
                    Color32::from_rgb(255, 253, 248)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 215)
                },
            );
        }
    }

    // Layer 3 (pearls): Paint luminous orbital epoch pearls above crystal tips.
    for (pos, pr, fill, glint) in epoch_pearls {
        paint_orbital_pearl(&painter, pos, pr, fill, plinth, dark, glint);
    }
}

/// Deterministic fallback persona mark delegating to the Optical Astrolabe engine.
pub fn persona_mark(ui: &Ui, rect: Rect, label: &str, color: Color32) {
    persona_sigil(ui, rect, label, color, &PersonaSigilSpec::seeded(label));
}

/// Paint delicate physical-instrument specimen card chrome: a 1px top inner specular sheen
/// (`p.specular`) and an optional refined top accent hairline cleanly inside the card corners.
pub fn specimen_card_chrome(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    accent: Option<egui::Color32>,
    p: theme::Palette,
    dark: bool,
) {
    if !(rect.width() > 4.0_f32 && rect.height() > 4.0_f32) {
        return;
    }
    let clip = painter.clip_rect().intersect(rect);
    if !(clip.width() > 0.0_f32 && clip.height() > 0.0_f32) {
        return;
    }
    let draw = painter.with_clip_rect(clip);
    let safe_radius = if radius.is_finite() {
        radius.max(0.0_f32)
    } else {
        0.0_f32
    };
    let max_inset = (rect.width() * 0.25_f32).max(2.0_f32);
    let inset = (safe_radius * 0.65_f32).clamp(2.0_f32, max_inset);
    let x0 = rect.left() + inset;
    let x1 = rect.right() - inset;
    if x1 <= x0 {
        return;
    }
    if let Some(col) = accent {
        let ink = p.ink(col);
        let accent_alpha = if dark { 0.76_f32 } else { 0.70_f32 };
        draw.line_segment(
            [
                egui::pos2(x0, rect.top() + 0.9_f32),
                egui::pos2(x1, rect.top() + 0.9_f32),
            ],
            Stroke::new(1.75_f32, ink.gamma_multiply(accent_alpha)),
        );
        draw.line_segment(
            [
                egui::pos2(x0, rect.top() + 2.35_f32),
                egui::pos2(x1, rect.top() + 2.35_f32),
            ],
            Stroke::new(1.0_f32, p.specular.gamma_multiply(0.65_f32)),
        );
    } else {
        draw.line_segment(
            [
                egui::pos2(x0, rect.top() + 1.0_f32),
                egui::pos2(x1, rect.top() + 1.0_f32),
            ],
            Stroke::new(1.0_f32, p.specular),
        );
    }
}

#[allow(dead_code)]
pub fn workspace_heading(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let wide = ui.available_width() >= 700.0_f32;
    let title_block = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 1.0_f32;
        ui.label(caption("Workspace", p.accent));
        ui.add(egui::Label::new(display(title, if wide { 32.0_f32 } else { 26.0_f32 })).wrap());
    };
    let width = ui.available_width();
    if wide {
        ui.horizontal(|ui| {
            let (emblem_rect, _) =
                ui.allocate_exact_size(egui::vec2(46.0_f32, 46.0_f32), egui::Sense::hover());
            let spec = PersonaSigilSpec::seeded(title);
            persona_sigil(ui, emblem_rect, title, theme::ACCENT, &spec);
            ui.add_space(6.0_f32);
            ui.vertical(|ui| {
                ui.set_width((width - 360.0_f32).max(140.0_f32));
                title_block(ui);
            });
            action_at_right(ui, |ui| {
                ui.horizontal_wrapped(actions);
            });
        });
    } else {
        title_block(ui);
        ui.horizontal_wrapped(actions);
    }
}
