//! Shared visual language for the desktop editors and their controls.
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};

pub const ACCENT: Color32 = Color32::from_rgb(225, 139, 94);
pub const BLUE: Color32 = Color32::from_rgb(46, 94, 163);
pub const GREEN: Color32 = Color32::from_rgb(120, 191, 153);
pub const BODY_TEXT: f32 = 16.0;
pub const SMALL_TEXT: f32 = 13.0;
pub const MONO_TEXT: f32 = 14.0;
pub const MIN_ZOOM: f32 = 0.75;
pub const MAX_ZOOM: f32 = 3.0;

#[derive(Clone, Copy)]
pub struct Palette {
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
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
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
            }
        } else {
            Self {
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
            }
        }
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
        let text_lum = Self::relative_luminance(egui::Rgba::from(self.text));
        let header_contrast = Self::contrast_ratio(
            Self::relative_luminance(egui::Rgba::from(self.header)),
            text_lum,
        );
        let selection_contrast = Self::contrast_ratio(
            Self::relative_luminance(egui::Rgba::from(self.selection)),
            text_lum,
        );
        let tighter = if selection_contrast < header_contrast {
            self.selection
        } else {
            self.header
        };
        self.ink_on(color, tighter)
    }

    /// Preserve a status or persona's hue while guaranteeing WCAG AA (`>= 4.5:1`,
    /// targeting `5.5:1` for anti-aliased glyph headroom) against an arbitrary
    /// background fill `bg` (opaque or semi-transparent tinted chip fill).
    pub fn ink_on(&self, color: Color32, bg: Color32) -> Color32 {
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

        let text_lum = Self::relative_luminance(egui::Rgba::from(self.text));
        let alt_text = if text_lum > 0.5_f32 {
            Color32::from_rgb(34, 35, 32)
        } else {
            Color32::from_rgb(243, 240, 232)
        };
        let ordered = if text_lum > surface {
            [self.text, Color32::WHITE, alt_text, Color32::BLACK]
        } else {
            [self.text, Color32::BLACK, alt_text, Color32::WHITE]
        };
        let anchor_c32 = ordered
            .iter()
            .copied()
            .find(|&cand| {
                Self::contrast_ratio(Self::relative_luminance(egui::Rgba::from(cand)), surface)
                    >= target_contrast
            })
            .unwrap_or_else(|| {
                ordered
                    .into_iter()
                    .max_by(|&a, &b| {
                        let ra = Self::contrast_ratio(
                            Self::relative_luminance(egui::Rgba::from(a)),
                            surface,
                        );
                        let rb = Self::contrast_ratio(
                            Self::relative_luminance(egui::Rgba::from(b)),
                            surface,
                        );
                        ra.total_cmp(&rb)
                    })
                    .unwrap_or(self.text)
            });

        let anchor = egui::Rgba::from(anchor_c32);
        let anchor_lum = Self::relative_luminance(anchor);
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
}
pub fn apply(ctx: &egui::Context, dark: bool, zoom: f32) {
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
    style.spacing.indent = 16.0;
    style.spacing.scroll.bar_width = 7.0;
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
    v.faint_bg_color = p.accent.gamma_multiply(0.05);
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0_f32, if dark { Color32::WHITE } else { p.text });
    v.hyperlink_color = p.accent;
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
    v.warn_fg_color = p.ink(ACCENT);
    v.error_fg_color = p.ink(Color32::from_rgb(237, 133, 130));
    v.window_corner_radius = egui::CornerRadius::same(9);
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.window_stroke = Stroke::new(1.0_f32, p.border);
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
    egui::Frame::new()
        .fill(p.header)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .corner_radius(5)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                glyph(ui, icon, p.muted);
                ui.label(RichText::new(title).size(BODY_TEXT).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(detail).size(SMALL_TEXT).color(p.muted));
                });
            });
        });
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
    let text_size = egui::WidgetText::from(rich.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size();
    let desired = text_size + frame.total_margin().sum();
    ui.allocate_ui_with_layout(
        desired,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            frame.show(ui, |ui| {
                ui.add(
                    egui::Label::new(rich)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                );
            });
        },
    );
}
/// High-emphasis primary action button.
///
/// Deliberately omits an explicit `.stroke(...)` so `egui::Button` inherits
/// `visuals.bg_stroke` for hover, active, and keyboard Tab focus rings.
pub fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(Color32::from_rgb(35, 29, 26)).strong())
        .fill(Color32::from_rgb(235, 155, 111))
        .wrap_mode(egui::TextWrapMode::Extend)
}
pub fn property(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [100.0_f32, 24.0_f32],
            egui::Label::new(RichText::new(label).small().weak()),
        );
        ui.add(egui::Label::new(value).wrap());
    });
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
        Icon::Task | Icon::Files => {
            line(&[
                (0.22, 0.9),
                (0.22, 0.1),
                (0.65, 0.1),
                (0.82, 0.3),
                (0.82, 0.9),
                (0.22, 0.9),
            ]);
            line(&[(0.36, 0.48), (0.68, 0.48)]);
            line(&[(0.36, 0.66), (0.68, 0.66)]);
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
        Icon::Conversation | Icon::Questions => {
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
    response.on_hover_text(label)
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
