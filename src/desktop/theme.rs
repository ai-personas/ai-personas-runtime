//! Shared visual language for the desktop editors and their controls.
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};

pub const ACCENT: Color32 = Color32::from_rgb(225, 139, 94);
pub const BLUE: Color32 = Color32::from_rgb(46, 94, 163);
pub const GREEN: Color32 = Color32::from_rgb(120, 191, 153);
#[allow(dead_code)]
pub const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
pub const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
#[allow(dead_code)]
pub const PURPLE: Color32 = Color32::from_rgb(172, 150, 221);
pub const BODY_TEXT: f32 = 16.0;
pub const SMALL_TEXT: f32 = 13.0;
pub const MONO_TEXT: f32 = 14.0;
pub const MIN_ZOOM: f32 = 0.75;
pub const MAX_ZOOM: f32 = 3.0;

static ACTIVE_DARK_MODE: AtomicBool = AtomicBool::new(true);
const INK_CACHE_LIMIT: usize = 4096;
const WHITE_LUM: f32 = 0.2126_f32 + 0.7152_f32 + 0.0722_f32;
const BLACK_LUM: f32 = 0.0_f32;

thread_local! {
    static INK_CACHE: RefCell<[HashMap<u64, Color32>; 2]> =
        RefCell::new([HashMap::new(), HashMap::new()]);
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub canvas: Color32,
    pub panel: Color32,
    pub header: Color32,
    pub field: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub hover: Color32,
    pub selection: Color32,
    pub accent: Color32,
    /// Recessed optical aperture well inside persona sigils and instruments.
    pub plinth: Color32,
    /// 1px top inner bevel and lens catchlight sheen.
    pub specular: Color32,
    /// Ultra-fine Swiss grid and calibration dividers.
    pub hairline: Color32,
    /// Warm honey amber for evolution orbits and active highlights.
    pub amber: Color32,
    /// Theme-calibrated semantic tokens guaranteeing readable contrast on Studio surfaces.
    #[allow(dead_code)]
    pub teal: Color32,
    #[allow(dead_code)]
    pub coral: Color32,
    #[allow(dead_code)]
    pub green: Color32,
    #[allow(dead_code)]
    pub purple: Color32,
    #[allow(dead_code)]
    pub blue: Color32,
    tighter: Color32,
    text_lum: f32,
    alt_text: Color32,
    alt_text_lum: f32,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        static DARK: OnceLock<Palette> = OnceLock::new();
        static LIGHT: OnceLock<Palette> = OnceLock::new();
        if dark {
            *DARK.get_or_init(|| Self::build(true))
        } else {
            *LIGHT.get_or_init(|| Self::build(false))
        }
    }

    fn build(dark: bool) -> Self {
        let mut p = if dark {
            Self {
                dark: true,
                canvas: Color32::from_rgb(27, 29, 31),
                panel: Color32::from_rgb(38, 40, 43),
                header: Color32::from_rgb(47, 50, 54),
                field: Color32::from_rgb(29, 31, 34),
                border: Color32::from_rgb(64, 67, 72),
                text: Color32::from_rgb(243, 240, 232),
                muted: Color32::from_rgb(180, 182, 184),
                hover: Color32::from_rgb(55, 58, 62),
                selection: Color32::from_rgb(77, 59, 50),
                accent: Color32::from_rgb(244, 174, 139),
                plinth: Color32::from_rgb(23, 25, 28),
                specular: Color32::from_rgba_unmultiplied(255, 249, 238, 18),
                hairline: Color32::from_rgb(52, 55, 59),
                amber: Color32::from_rgb(232, 178, 94),
                teal: Color32::from_rgb(103, 198, 185),
                coral: Color32::from_rgb(244, 146, 142),
                green: Color32::from_rgb(120, 191, 153),
                purple: Color32::from_rgb(184, 162, 230),
                blue: Color32::from_rgb(130, 174, 236),
                tighter: Color32::TRANSPARENT,
                text_lum: 0.0_f32,
                alt_text: Color32::TRANSPARENT,
                alt_text_lum: 0.0_f32,
            }
        } else {
            Self {
                dark: false,
                canvas: Color32::from_rgb(245, 242, 235),
                panel: Color32::from_rgb(253, 252, 248),
                header: Color32::from_rgb(237, 234, 224),
                field: Color32::from_rgb(249, 247, 241),
                border: Color32::from_rgb(212, 208, 198),
                text: Color32::from_rgb(34, 35, 32),
                muted: Color32::from_rgb(90, 91, 83),
                hover: Color32::from_rgb(230, 227, 217),
                selection: Color32::from_rgb(241, 219, 203),
                accent: Color32::from_rgb(144, 63, 41),
                plinth: Color32::from_rgb(236, 231, 220),
                specular: Color32::from_rgba_unmultiplied(255, 255, 255, 195),
                hairline: Color32::from_rgb(225, 220, 209),
                amber: Color32::from_rgb(130, 82, 14),
                teal: Color32::from_rgb(22, 106, 98),
                coral: Color32::from_rgb(166, 52, 52),
                green: Color32::from_rgb(34, 110, 68),
                purple: Color32::from_rgb(96, 70, 158),
                blue: Color32::from_rgb(42, 86, 152),
                tighter: Color32::TRANSPARENT,
                text_lum: 0.0_f32,
                alt_text: Color32::TRANSPARENT,
                alt_text_lum: 0.0_f32,
            }
        };
        let text_lum = Self::relative_luminance(egui::Rgba::from(p.text));
        let header_contrast = Self::contrast_ratio(
            Self::relative_luminance(egui::Rgba::from(p.header)),
            text_lum,
        );
        let selection_contrast = Self::contrast_ratio(
            Self::relative_luminance(egui::Rgba::from(p.selection)),
            text_lum,
        );
        p.tighter = if selection_contrast < header_contrast {
            p.selection
        } else {
            p.header
        };
        p.text_lum = text_lum;
        p.alt_text = if text_lum > 0.5_f32 {
            Color32::from_rgb(34, 35, 32)
        } else {
            Color32::from_rgb(243, 240, 232)
        };
        p.alt_text_lum = Self::relative_luminance(egui::Rgba::from(p.alt_text));
        p
    }

    fn relative_luminance(rgb: egui::Rgba) -> f32 {
        0.2126_f32 * rgb.r() + 0.7152_f32 * rgb.g() + 0.0722_f32 * rgb.b()
    }

    fn contrast_ratio(a: f32, b: f32) -> f32 {
        (a.max(b) + 0.05_f32) / (a.min(b) + 0.05_f32)
    }

    /// Preserve each status or persona's hue while guaranteeing WCAG AA (`>= 4.5:1`)
    /// across `panel`, `field`, `canvas`, `header`, `hover`, and `selection` surfaces
    /// by targeting whichever of `self.header` and `self.selection` is tighter.
    pub fn ink(self, color: Color32) -> Color32 {
        self.ink_on(color, self.tighter)
    }

    /// Preserve a status or persona's hue while guaranteeing WCAG AA (`>= 4.5:1`,
    /// targeting `5.5:1` for anti-aliased glyph headroom) against an arbitrary
    /// background fill `bg` (opaque or semi-transparent tinted chip fill).
    pub fn ink_on(&self, color: Color32, bg: Color32) -> Color32 {
        let mode = usize::from(self.dark);
        let key = (u64::from(u32::from_ne_bytes(color.to_array())) << 32)
            | u64::from(u32::from_ne_bytes(bg.to_array()));
        if let Some(cached) = INK_CACHE.with(|cache| cache.borrow()[mode].get(&key).copied()) {
            return cached;
        }
        let computed = self.compute_ink_on(color, bg);
        INK_CACHE.with(|cache| {
            let mut tables = cache.borrow_mut();
            let table = &mut tables[mode];
            if table.len() >= INK_CACHE_LIMIT {
                table.clear();
            }
            table.insert(key, computed);
        });
        computed
    }

    fn compute_ink_on(&self, color: Color32, bg: Color32) -> Color32 {
        // Composite semi-transparent tinted fills over `self.header` (our tightest structural
        // surface in both Graphite Dark and Paper Light) so resolved ink stays legible on
        // `panel`, `field`, `canvas`, and `header` alike without washing out badge hues.
        let opaque_bg = if bg.a() == 255 {
            bg
        } else {
            self.header.blend(bg)
        };
        let surface = Self::relative_luminance(egui::Rgba::from(opaque_bg));
        let fg_opaque = if color.a() == 255 {
            color
        } else {
            color.to_opaque()
        };
        let foreground = egui::Rgba::from(fg_opaque);
        let value = Self::relative_luminance(foreground);
        let target_contrast = 5.5_f32;
        if Self::contrast_ratio(value, surface) >= target_contrast {
            return fg_opaque;
        }

        let ordered: [(Color32, f32); 4] = if self.text_lum > surface {
            [
                (self.text, self.text_lum),
                (Color32::WHITE, WHITE_LUM),
                (self.alt_text, self.alt_text_lum),
                (Color32::BLACK, BLACK_LUM),
            ]
        } else {
            [
                (self.text, self.text_lum),
                (Color32::BLACK, BLACK_LUM),
                (self.alt_text, self.alt_text_lum),
                (Color32::WHITE, WHITE_LUM),
            ]
        };
        let (anchor_c32, anchor_lum) = ordered
            .iter()
            .copied()
            .find(|&(_, lum)| Self::contrast_ratio(lum, surface) >= target_contrast)
            .unwrap_or_else(|| {
                ordered
                    .into_iter()
                    .max_by(|&(_, la), &(_, lb)| {
                        let ra = Self::contrast_ratio(la, surface);
                        let rb = Self::contrast_ratio(lb, surface);
                        ra.total_cmp(&rb)
                    })
                    .unwrap_or((self.text, self.text_lum))
            });

        let anchor = egui::Rgba::from(anchor_c32);
        let desired_lum = if anchor_lum > surface {
            (target_contrast * (surface + 0.05_f32) - 0.05_f32).min(anchor_lum)
        } else {
            ((surface + 0.05_f32) / target_contrast - 0.05_f32).max(anchor_lum)
        };
        let denom = anchor_lum - value;
        if denom.abs() <= 1e-6_f32 {
            return anchor_c32;
        }
        let mut mix = ((desired_lum - value) / denom).clamp(0.0_f32, 1.0_f32);
        let mix_with = |t: f32| -> Color32 {
            egui::Rgba::from_rgb(
                foreground.r() * (1.0_f32 - t) + anchor.r() * t,
                foreground.g() * (1.0_f32 - t) + anchor.g() * t,
                foreground.b() * (1.0_f32 - t) + anchor.b() * t,
            )
            .into()
        };
        let mut out = mix_with(mix);
        // Guard against 8-bit sRGB quantization dipping below WCAG AA on tight fills.
        while Self::contrast_ratio(Self::relative_luminance(egui::Rgba::from(out)), surface)
            < 4.55_f32
            && mix < 1.0_f32
        {
            mix = (mix + 0.04_f32).min(1.0_f32);
            out = mix_with(mix);
        }
        out
    }

    /// Subtle semantic tinted surface wash calibrated for Graphite Dark vs Paper Light.
    pub fn wash(&self, color: Color32) -> Color32 {
        self.panel
            .lerp_to_gamma(color, if self.dark { 0.16_f32 } else { 0.09_f32 })
    }

    /// Calibrated semantic border blending `self.border` toward WCAG-safe `self.ink(color)`.
    pub fn border_for(&self, color: Color32) -> Color32 {
        let ink = self.ink(color);
        self.border
            .lerp_to_gamma(ink, if self.dark { 0.42_f32 } else { 0.34_f32 })
    }

    /// Resting card / folio elevation shadow (flat on Dark, warm tactile lift on Light).
    pub fn shadow(&self) -> egui::Shadow {
        if self.dark {
            egui::Shadow::NONE
        } else {
            egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(28, 25, 22, 12),
            }
        }
    }

    /// Elevated floating shadow for windows, sheets, and overlays.
    pub fn elevated_shadow(&self) -> egui::Shadow {
        if self.dark {
            egui::Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(6, 7, 9, 132),
            }
        } else {
            egui::Shadow {
                offset: [0, 6],
                blur: 22,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(28, 25, 22, 34),
            }
        }
    }

    /// Modal / sheet backdrop veil calibrated for Graphite Dark and Paper Light.
    #[allow(dead_code)]
    pub fn backdrop_scrim(&self) -> Color32 {
        if self.dark {
            Color32::from_rgba_unmultiplied(10, 11, 13, 148)
        } else {
            Color32::from_rgba_unmultiplied(28, 25, 22, 64)
        }
    }
}
pub fn palette(ui: &Ui) -> Palette {
    Palette::new(ui.visuals().dark_mode)
}
/// `Window::max_size` bounds its content, not its title, margins or border.
pub fn titled_window_chrome(ctx: &egui::Context) -> egui::Vec2 {
    let style = ctx.style();
    let frame = egui::Frame::window(&style);
    let heading = egui::TextStyle::Heading.resolve(&style);
    let title_height = ctx.fonts_mut(|fonts| fonts.row_height(&heading)).max(style.spacing.interact_size.y);
    frame.total_margin().sum()
        + egui::vec2(0.0, title_height + frame.inner_margin.sum().y + frame.stroke.width)
}

pub fn install_fonts(ctx: &egui::Context) {
    let installed_id = egui::Id::new("studio/fonts-installed");
    if ctx
        .data(|d| d.get_temp::<bool>(installed_id))
        .unwrap_or(false)
    {
        return;
    }
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes, family) in [
        (
            "Inter",
            include_bytes!("fonts/Inter-Regular.ttf").as_slice(),
            egui::FontFamily::Proportional,
        ),
        (
            "DejaVu Sans Mono",
            include_bytes!("fonts/DejaVuSansMono.ttf").as_slice(),
            egui::FontFamily::Monospace,
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(bytes).into());
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, name.into());
    }
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(1, "DejaVu Sans Mono".into());
    let display = "Instrument Serif";
    fonts.font_data.insert(display.into(), egui::FontData::from_static(include_bytes!("fonts/InstrumentSerif-Regular.ttf")).into());
    let mut faces = fonts.families[&egui::FontFamily::Proportional].clone();
    faces.insert(0, display.into());
    fonts.families.insert(egui::FontFamily::Name("Studio display".into()), faces);
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(installed_id, true));
}
pub fn apply(ctx: &egui::Context, dark: bool, zoom: f32) {
    ACTIVE_DARK_MODE.store(dark, Ordering::Relaxed);
    let p = Palette::new(dark);
    let mut style = egui::Style::default();
    style.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.spacing.item_spacing = egui::vec2(7.0, 5.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(28.0, 28.0);
    style.spacing.window_margin = egui::Margin::same(14);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.tooltip_width = 360.0;
    style.spacing.combo_width = 160.0;
    style.spacing.indent = 16.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating_width = 4.0;
    style.spacing.scroll.bar_inner_margin = 3.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.scroll.handle_min_length = 28.0;
    for (text, size) in [
        (egui::TextStyle::Body, BODY_TEXT),
        (egui::TextStyle::Button, 15.0),
        (egui::TextStyle::Small, SMALL_TEXT),
    ] {
        style.text_styles.insert(text, FontId::proportional(size));
    }
    style.text_styles.insert(egui::TextStyle::Heading, FontId::new(28.0, egui::FontFamily::Name("Studio display".into())));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(MONO_TEXT));
    let v = &mut style.visuals;
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.code_bg_color = p.field;
    v.faint_bg_color = p.panel.lerp_to_gamma(p.header, if dark { 0.32 } else { 0.28 });
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0_f32, if dark { Color32::WHITE } else { p.text });
    v.hyperlink_color = p.accent;
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
    v.warn_fg_color = p.ink(ACCENT);
    v.error_fg_color = p.ink(CORAL);
    v.window_corner_radius = egui::CornerRadius::same(9);
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_shadow = p.elevated_shadow();
    v.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: if dark {
            Color32::from_rgba_unmultiplied(6, 7, 9, 112)
        } else {
            Color32::from_rgba_unmultiplied(28, 25, 22, 26)
        },
    };
    v.disabled_alpha = 0.62_f32;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.bg_fill = p.panel;
    v.widgets.noninteractive.weak_bg_fill = p.header;
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(5);
    v.widgets.inactive.weak_bg_fill = p.header;
    v.widgets.inactive.bg_fill = p.header;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.2_f32));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.55_f32));
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    let strong = if dark {
        Color32::from_rgb(250, 249, 243)
    } else {
        Color32::from_rgb(36, 36, 31)
    };
    v.widgets.active.weak_bg_fill = p.selection;
    v.widgets.active.bg_fill = p.selection;
    v.widgets.active.bg_stroke = Stroke::new(1.5_f32, strong);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, strong);
    for widget in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(5);
        widget.expansion = 0.0;
    }
    v.widgets.open.weak_bg_fill = p.header;
    v.widgets.open.bg_fill = p.hover;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.accent, 0.55_f32));
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
    ctx.set_style(style);
    ctx.set_zoom_factor(if zoom.is_finite() { zoom.clamp(MIN_ZOOM, MAX_ZOOM) } else { 1.0 });
}

pub fn panel(ctx: &egui::Context) -> egui::Frame {
    let p = Palette::new(ctx.style().visuals.dark_mode);
    egui::Frame::new()
        .fill(p.panel)
        .inner_margin(8)
        .stroke(Stroke::new(1.0_f32, p.border))
}
pub fn header(ui: &mut Ui, icon: Icon, title: &str, detail: &str) {
    let p = palette(ui);
    let resp = egui::Frame::new()
        .fill(p.header)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .corner_radius(5)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                glyph(ui, icon, p.muted);
                if detail.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(title).size(BODY_TEXT).strong()).truncate(),
                    );
                } else {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(detail).size(SMALL_TEXT).color(p.muted))
                                .truncate(),
                        );
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(title).size(BODY_TEXT).strong())
                                    .truncate(),
                            );
                        });
                    });
                }
            });
        })
        .response;
    let r = resp.rect;
    if r.width() > 8.0_f32 {
        ui.painter().line_segment(
            [
                Pos2::new(r.left() + 4.0_f32, r.bottom()),
                Pos2::new(r.right() - 4.0_f32, r.bottom()),
            ],
            Stroke::new(1.0_f32, p.hairline),
        );
    }
}
pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    let p = palette(ui);
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.10_f32);
    let ink = p.ink_on(color, fill);
    let rich = RichText::new(text).size(SMALL_TEXT).color(ink);
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.28_f32)))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(6);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let desired = galley.size() + frame.total_margin().sum();
    ui.allocate_ui_with_layout(
        desired,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            frame.show(ui, |ui| {
                ui.add(
                    egui::Label::new(galley)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                );
            });
        },
    );
}
fn primary_button_for(label: &str, dark: bool) -> egui::Button<'_> {
    let (fill, ink) = if dark {
        (
            Color32::from_rgb(235, 155, 111),
            Color32::from_rgb(35, 29, 26),
        )
    } else {
        (
            Color32::from_rgb(185, 83, 53),
            Color32::from_rgb(255, 253, 248),
        )
    };
    egui::Button::new(RichText::new(label).color(ink).strong())
        .fill(fill)
        .wrap_mode(egui::TextWrapMode::Extend)
}

/// High-emphasis primary action button.
///
/// Deliberately omits an explicit `.stroke(...)` so `egui::Button` inherits
/// `visuals.bg_stroke` for hover, active, and keyboard Tab focus rings.
pub fn primary(label: &str) -> egui::Button<'_> {
    primary_button_for(label, ACTIVE_DARK_MODE.load(Ordering::Relaxed))
}

/// Palette-aware high-emphasis primary action button with WCAG-AA contrast and pointing-hand cursor.
#[allow(dead_code)]
pub fn primary_btn(ui: &mut Ui, label: &str) -> egui::Response {
    let p = palette(ui);
    if !ui.is_enabled() {
        let fill = if p.dark { p.field } else { p.header };
        let stroke = Stroke::new(1.0_f32, p.border);
        let ink = p.muted;
        return ui
            .scope(|ui| {
                // Keep interaction/AccessKit disabled while painting the calibrated neutral
                // disabled palette at full opacity so ink meets >= 4.5:1 WCAG AA in both
                // Paper Light and Graphite Dark instead of washing out under `disabled_alpha`.
                if ui.is_visible() {
                    ui.set_opacity(1.0_f32);
                }
                let w = &mut ui.visuals_mut().widgets;
                for widget in [
                    &mut w.noninteractive,
                    &mut w.inactive,
                    &mut w.hovered,
                    &mut w.active,
                ] {
                    widget.weak_bg_fill = fill;
                    widget.bg_fill = fill;
                    widget.bg_stroke = stroke;
                    widget.fg_stroke = Stroke::new(1.0_f32, ink);
                }
                ui.add(
                    egui::Button::new(RichText::new(label).color(ink).strong())
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
            })
            .inner;
    }
    let (fill, hover_fill, active_fill, ink) = if p.dark {
        (
            Color32::from_rgb(235, 155, 111),
            Color32::from_rgb(244, 170, 128),
            Color32::from_rgb(220, 139, 95),
            Color32::from_rgb(35, 29, 26),
        )
    } else {
        (
            Color32::from_rgb(185, 83, 53),
            Color32::from_rgb(166, 72, 44),
            Color32::from_rgb(146, 61, 36),
            Color32::from_rgb(255, 253, 248),
        )
    };
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = fill;
        w.inactive.bg_fill = fill;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, fill);
        w.inactive.fg_stroke = Stroke::new(1.0_f32, ink);
        w.hovered.weak_bg_fill = hover_fill;
        w.hovered.bg_fill = hover_fill;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, p.text);
        w.hovered.fg_stroke = Stroke::new(1.0_f32, ink);
        w.active.weak_bg_fill = active_fill;
        w.active.bg_fill = active_fill;
        w.active.bg_stroke = Stroke::new(1.5_f32, p.text);
        w.active.fg_stroke = Stroke::new(1.0_f32, ink);
        ui.add(
            egui::Button::new(RichText::new(label).color(ink).strong())
                .wrap_mode(egui::TextWrapMode::Extend),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// Palette-aware destructive action button with WCAG-AA contrast and pointing-hand cursor.
#[allow(dead_code)]
pub fn danger_btn(ui: &mut Ui, label: &str) -> egui::Response {
    let p = palette(ui);
    let (fill, hover_fill, active_fill, ink) = if p.dark {
        (
            Color32::from_rgb(232, 126, 122),
            Color32::from_rgb(242, 144, 140),
            Color32::from_rgb(214, 108, 104),
            Color32::from_rgb(35, 29, 26),
        )
    } else {
        (
            Color32::from_rgb(176, 54, 54),
            Color32::from_rgb(156, 44, 44),
            Color32::from_rgb(136, 36, 36),
            Color32::from_rgb(255, 253, 248),
        )
    };
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = fill;
        w.inactive.bg_fill = fill;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, fill);
        w.inactive.fg_stroke = Stroke::new(1.0_f32, ink);
        w.hovered.weak_bg_fill = hover_fill;
        w.hovered.bg_fill = hover_fill;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, p.text);
        w.hovered.fg_stroke = Stroke::new(1.0_f32, ink);
        w.active.weak_bg_fill = active_fill;
        w.active.bg_fill = active_fill;
        w.active.bg_stroke = Stroke::new(1.5_f32, p.text);
        w.active.fg_stroke = Stroke::new(1.0_f32, ink);
        ui.add(
            egui::Button::new(RichText::new(label).color(ink).strong())
                .wrap_mode(egui::TextWrapMode::Extend),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// Subtle semantic-wash action button with WCAG-AA ink on its fill and pointing-hand cursor.
#[allow(dead_code)]
pub fn tinted_btn(ui: &mut Ui, label: &str, tone: Color32) -> egui::Response {
    let p = palette(ui);
    let fill = p.wash(tone);
    let ink = p.ink_on(tone, fill);
    let border = p.border_for(tone);
    let hover_fill = p
        .panel
        .lerp_to_gamma(tone, if p.dark { 0.24_f32 } else { 0.15_f32 });
    let hover_ink = p.ink_on(tone, hover_fill);
    let active_fill = p
        .panel
        .lerp_to_gamma(tone, if p.dark { 0.30_f32 } else { 0.21_f32 });
    let active_ink = p.ink_on(tone, active_fill);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = fill;
        w.inactive.bg_fill = fill;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, border);
        w.inactive.fg_stroke = Stroke::new(1.0_f32, ink);
        w.hovered.weak_bg_fill = hover_fill;
        w.hovered.bg_fill = hover_fill;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, hover_ink.gamma_multiply(0.75_f32));
        w.hovered.fg_stroke = Stroke::new(1.0_f32, hover_ink);
        w.active.weak_bg_fill = active_fill;
        w.active.bg_fill = active_fill;
        w.active.bg_stroke = Stroke::new(1.25_f32, active_ink);
        w.active.fg_stroke = Stroke::new(1.0_f32, active_ink);
        ui.add(
            egui::Button::new(RichText::new(label).strong()).wrap_mode(egui::TextWrapMode::Extend),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// Quiet borderless-at-rest Studio button that reveals a surface on hover/focus.
#[allow(dead_code)]
pub fn ghost_btn(ui: &mut Ui, label: &str) -> egui::Response {
    let p = palette(ui);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.fg_stroke = Stroke::new(1.0_f32, p.muted);
        w.hovered.weak_bg_fill = p.hover;
        w.hovered.bg_fill = p.hover;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, p.hairline);
        w.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
        w.active.weak_bg_fill = p.selection;
        w.active.bg_fill = p.selection;
        w.active.bg_stroke = Stroke::new(1.0_f32, p.border);
        w.active.fg_stroke = Stroke::new(1.0_f32, p.text);
        ui.add(
            egui::Button::new(RichText::new(label))
                .frame_when_inactive(false)
                .wrap_mode(egui::TextWrapMode::Extend),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

pub fn property(ui: &mut Ui, label: &str, value: &str) {
    if ui.available_width() < 240.0_f32 {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0_f32;
            ui.add(egui::Label::new(RichText::new(label).small().weak()).wrap());
            ui.add(egui::Label::new(value).wrap());
        });
    } else {
        ui.horizontal_top(|ui| {
            ui.add_sized(
                [100.0_f32, 20.0_f32],
                egui::Label::new(RichText::new(label).small().weak()).wrap(),
            );
            ui.add(egui::Label::new(value).wrap());
        });
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Search,
    Workspaces,
    Folder,
    Task,
    People,
    Conversation,
    Files,
    Questions,
    Activity,
    Sessions,
    Refresh,
    Settings,
    #[allow(dead_code)]
    Close,
    #[allow(dead_code)]
    ChevronDown,
    ChevronRight,
    #[allow(dead_code)]
    ExternalLink,
    #[allow(dead_code)]
    Check,
    #[allow(dead_code)]
    Alert,
    #[allow(dead_code)]
    Play,
    #[allow(dead_code)]
    Pause,
    #[allow(dead_code)]
    Plus,
    #[allow(dead_code)]
    Copy,
    #[allow(dead_code)]
    Eye,
    #[allow(dead_code)]
    Tool,
    #[allow(dead_code)]
    Maximize,
}
pub fn glyph(ui: &mut Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
}
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let at = |x: f32, y: f32| {
        Pos2::new(
            rect.left() + x * rect.width(),
            rect.top() + y * rect.height(),
        )
    };
    let stroke = Stroke::new(1.4_f32, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let box_at = |x: f32, y: f32, w: f32, h: f32| {
        painter.rect_stroke(
            Rect::from_min_max(at(x, y), at(x + w, y + h)),
            1,
            stroke,
            egui::StrokeKind::Inside,
        );
    };
    match icon {
        Icon::Search => {
            painter.circle_stroke(at(0.43, 0.42), rect.width() * 0.28, stroke);
            line(&[(0.63, 0.63), (0.91, 0.91)]);
        }
        Icon::Workspaces => {
            for (x, y) in [(0.1, 0.1), (0.57, 0.1), (0.1, 0.57), (0.57, 0.57)] {
                box_at(x, y, 0.33, 0.33);
            }
        }
        Icon::Folder => {
            line(&[
                (0.1, 0.8),
                (0.1, 0.22),
                (0.4, 0.22),
                (0.5, 0.35),
                (0.9, 0.35),
                (0.9, 0.8),
                (0.1, 0.8),
            ]);
        }
        Icon::Task => {
            line(&[
                (0.35, 0.17),
                (0.18, 0.17),
                (0.18, 0.88),
                (0.82, 0.88),
                (0.82, 0.17),
                (0.65, 0.17),
            ]);
            box_at(0.35, 0.10, 0.30, 0.14);
            line(&[(0.29, 0.46), (0.37, 0.54), (0.50, 0.39)]);
            line(&[(0.57, 0.47), (0.71, 0.47)]);
            line(&[(0.31, 0.69), (0.71, 0.69)]);
        }
        Icon::Files => {
            line(&[
                (0.22, 0.9),
                (0.22, 0.1),
                (0.65, 0.1),
                (0.82, 0.3),
                (0.82, 0.9),
                (0.22, 0.9),
            ]);
            line(&[(0.65, 0.1), (0.65, 0.3), (0.82, 0.3)]);
            line(&[(0.36, 0.50), (0.68, 0.50)]);
            line(&[(0.36, 0.68), (0.68, 0.68)]);
        }
        Icon::People => {
            painter.circle_stroke(at(0.5, 0.3), rect.width() * 0.17, stroke);
            line(&[
                (0.16, 0.88),
                (0.21, 0.67),
                (0.38, 0.57),
                (0.62, 0.57),
                (0.79, 0.67),
                (0.84, 0.88),
            ]);
        }
        Icon::Conversation => {
            line(&[
                (0.1, 0.17),
                (0.9, 0.17),
                (0.9, 0.7),
                (0.45, 0.7),
                (0.24, 0.9),
                (0.24, 0.7),
                (0.1, 0.7),
                (0.1, 0.17),
            ]);
            line(&[(0.28, 0.38), (0.72, 0.38)]);
            line(&[(0.28, 0.52), (0.56, 0.52)]);
        }
        Icon::Questions => {
            let unit = rect.width().min(rect.height());
            painter.circle_stroke(at(0.5, 0.5), unit * 0.40, stroke);
            line(&[
                (0.38, 0.37),
                (0.42, 0.29),
                (0.51, 0.27),
                (0.60, 0.31),
                (0.61, 0.40),
                (0.50, 0.50),
                (0.50, 0.58),
            ]);
            painter.circle_filled(at(0.50, 0.71), (unit * 0.065).max(1.0_f32), color);
        }
        Icon::Activity => {
            line(&[
                (0.05, 0.55),
                (0.28, 0.55),
                (0.4, 0.16),
                (0.57, 0.88),
                (0.7, 0.4),
                (0.8, 0.55),
                (0.95, 0.55),
            ]);
        }
        Icon::Sessions => {
            painter.circle_stroke(at(0.5, 0.5), rect.width() * 0.37, stroke);
            line(&[(0.5, 0.23), (0.5, 0.5), (0.7, 0.62)]);
        }
        Icon::Refresh => {
            line(&[
                (0.83, 0.38),
                (0.7, 0.2),
                (0.4, 0.14),
                (0.16, 0.33),
                (0.13, 0.64),
                (0.37, 0.85),
                (0.68, 0.8),
                (0.83, 0.64),
            ]);
            line(&[(0.84, 0.13), (0.84, 0.39), (0.58, 0.39)]);
        }
        Icon::Settings => {
            for y in [0.25, 0.5, 0.75] {
                line(&[(0.1, y), (0.9, y)]);
            }
            for (x, y) in [(0.34, 0.25), (0.65, 0.5), (0.43, 0.75)] {
                painter.circle_filled(at(x, y), rect.width() * 0.08, color);
            }
        }
        Icon::Close => {
            line(&[(0.22, 0.22), (0.78, 0.78)]);
            line(&[(0.78, 0.22), (0.22, 0.78)]);
        }
        Icon::ChevronDown => {
            line(&[(0.20, 0.36), (0.50, 0.66), (0.80, 0.36)]);
        }
        Icon::ChevronRight => {
            line(&[(0.36, 0.20), (0.66, 0.50), (0.36, 0.80)]);
        }
        Icon::ExternalLink => {
            line(&[(0.46, 0.18), (0.18, 0.18), (0.18, 0.82), (0.82, 0.82), (0.82, 0.54)]);
            line(&[(0.56, 0.18), (0.82, 0.18), (0.82, 0.44)]);
            line(&[(0.44, 0.56), (0.82, 0.18)]);
        }
        Icon::Check => {
            line(&[(0.18, 0.54), (0.42, 0.78), (0.84, 0.26)]);
        }
        Icon::Alert => {
            let unit = rect.width().min(rect.height());
            line(&[(0.50, 0.14), (0.88, 0.84), (0.12, 0.84), (0.50, 0.14)]);
            line(&[(0.50, 0.38), (0.50, 0.58)]);
            painter.circle_filled(at(0.50, 0.72), (unit * 0.065).max(1.0_f32), color);
        }
        Icon::Play => {
            line(&[(0.26, 0.18), (0.82, 0.50), (0.26, 0.82), (0.26, 0.18)]);
        }
        Icon::Pause => {
            box_at(0.24, 0.18, 0.18, 0.64);
            box_at(0.58, 0.18, 0.18, 0.64);
        }
        Icon::Plus => {
            line(&[(0.50, 0.18), (0.50, 0.82)]);
            line(&[(0.18, 0.50), (0.82, 0.50)]);
        }
        Icon::Copy => {
            box_at(0.34, 0.34, 0.50, 0.52);
            line(&[(0.16, 0.66), (0.16, 0.16), (0.66, 0.16)]);
        }
        Icon::Eye => {
            let unit = rect.width().min(rect.height());
            line(&[
                (0.10, 0.50),
                (0.26, 0.30),
                (0.50, 0.24),
                (0.74, 0.30),
                (0.90, 0.50),
                (0.74, 0.70),
                (0.50, 0.76),
                (0.26, 0.70),
                (0.10, 0.50),
            ]);
            painter.circle_stroke(at(0.50, 0.50), unit * 0.14, stroke);
        }
        Icon::Tool => {
            line(&[
                (0.62, 0.16),
                (0.52, 0.26),
                (0.54, 0.42),
                (0.18, 0.78),
                (0.24, 0.84),
                (0.60, 0.48),
                (0.76, 0.50),
                (0.86, 0.40),
            ]);
            line(&[(0.62, 0.16), (0.68, 0.32), (0.86, 0.40)]);
        }
        Icon::Maximize => {
            line(&[(0.58, 0.16), (0.84, 0.16), (0.84, 0.42)]);
            line(&[(0.56, 0.44), (0.84, 0.16)]);
            line(&[(0.42, 0.84), (0.16, 0.84), (0.16, 0.58)]);
            line(&[(0.44, 0.56), (0.16, 0.84)]);
        }
    }
}
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5, visuals.weak_bg_fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            5,
            Stroke::new(1.0_f32, palette(ui).accent),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(
        ui.painter(),
        rect.shrink(5.0),
        icon,
        visuals.fg_stroke.color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// Shared document formatting preserves the retained source text.
pub fn message_body(ui: &mut Ui, text: &str) {
    super::document::markdown(ui, text);
}

pub fn continuation_label(value: &str) -> &str {
    match value {
        "persona_stop" => "Stopped on this task",
        "persona_pause" => "Paused",
        "immediate" => "Continuing",
        "wait" => "Waiting",
        "reconsider_at" => "Scheduled",
        "absent" => "No choice yet",
        _ => value,
    }
}
