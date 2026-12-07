//! Pure-Rust interactive RS-274X Gerber & Excellon Drill parser and vector canvas renderer.
//!
//! Claims `format_id == "gerber"` and `"excellon"` in `RendererRegistry::standard()` so
//! File Desk, File History, Delta Stage, and any registry-driven preview render CAM layers
//! visually with role-aware PCB coloring instead of falling back to raw text.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Margin, Pos2, Rect, RichText, Sense,
    Shape, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2,
};

use super::kicad::geom::{triangulate_polygon, BBox};
use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::theme;

const MAX_GERBER_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PRIMITIVES: usize = 50_000;
const MAX_TOTAL_POINTS: usize = 150_000;
const MAX_REGION_VERTS: usize = 4_096;

const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 64.0;
const FIT_PAD_PX: f64 = 28.0;
const HUD_INSET: f32 = 10.0;

// Role-aware PCB badge fallback tokens (used for metadata chips)
const COLOR_TOP_COPPER: Color32 = Color32::from_rgb(0xC8, 0x75, 0x33);
const COLOR_BOT_COPPER: Color32 = Color32::from_rgb(0x3B, 0x82, 0xC4);
const COLOR_INNER_COPPER: Color32 = Color32::from_rgb(0xD4, 0xA3, 0x4A);
const COLOR_MASK_BADGE: Color32 = Color32::from_rgb(0x22, 0x8B, 0x5B);
const COLOR_SILK: Color32 = Color32::from_rgb(0xE8, 0xE6, 0xDF);
const COLOR_PASTE: Color32 = Color32::from_rgb(0xB8, 0xC0, 0xC8);
const COLOR_EDGE: Color32 = Color32::from_rgb(0xE6, 0xA8, 0x35);
const COLOR_DRILL_PTH: Color32 = Color32::from_rgb(0xD9, 0x53, 0x4F);
const COLOR_DRILL_NPTH: Color32 = Color32::from_rgb(0xE8, 0x9B, 0x3C);

/// Theme-native Gerber/Excellon palette calibrated for both Graphite Dark
/// (matte boardroom slate + luminous copper) and Paper Light (warm drafting
/// vellum + crisp etched copper/ink, WCAG AA contrast).
#[derive(Clone, Copy)]
struct GerberTheme {
    dark: bool,
    substrate: Color32,
    drill_core: Color32,
    grid_minor: Color32,
    grid_major: Color32,
    bounds_guide: Color32,
    hud_bg: Color32,
    hud_border: Color32,
    hud_text: Color32,
    hud_muted: Color32,
    hud_accent: Color32,
    hud_active_bg: Color32,
    hud_hover_bg: Color32,
    scale_fill_a: Color32,
    scale_fill_b: Color32,
}

impl GerberTheme {
    fn from_palette(p: theme::Palette) -> Self {
        if p.dark {
            Self {
                dark: true,
                substrate: Color32::from_rgb(20, 22, 26),
                drill_core: Color32::from_rgb(12, 14, 17),
                grid_minor: Color32::from_rgba_unmultiplied(154, 162, 172, 18),
                grid_major: Color32::from_rgba_unmultiplied(182, 190, 202, 38),
                bounds_guide: Color32::from_rgba_unmultiplied(212, 216, 222, 58),
                hud_bg: Color32::from_rgba_unmultiplied(22, 24, 28, 220),
                hud_border: Color32::from_rgba_unmultiplied(92, 96, 106, 180),
                hud_text: Color32::from_rgb(238, 236, 230),
                hud_muted: Color32::from_rgb(172, 174, 180),
                hud_accent: p.accent,
                hud_active_bg: Color32::from_rgba_unmultiplied(244, 174, 139, 36),
                hud_hover_bg: Color32::from_rgba_unmultiplied(255, 252, 246, 24),
                scale_fill_a: p.accent,
                scale_fill_b: Color32::from_rgb(56, 60, 68),
            }
        } else {
            Self {
                dark: false,
                substrate: Color32::from_rgb(246, 243, 236),
                drill_core: Color32::from_rgb(232, 228, 218),
                grid_minor: Color32::from_rgba_unmultiplied(108, 104, 96, 28),
                grid_major: Color32::from_rgba_unmultiplied(88, 84, 76, 56),
                bounds_guide: Color32::from_rgba_unmultiplied(74, 70, 62, 96),
                hud_bg: Color32::from_rgba_unmultiplied(250, 248, 242, 236),
                hud_border: Color32::from_rgba_unmultiplied(166, 162, 152, 195),
                hud_text: Color32::from_rgb(34, 35, 32),
                hud_muted: Color32::from_rgb(92, 93, 86),
                hud_accent: p.accent,
                hud_active_bg: Color32::from_rgba_unmultiplied(144, 63, 41, 28),
                hud_hover_bg: Color32::from_rgba_unmultiplied(34, 32, 28, 18),
                scale_fill_a: p.accent,
                scale_fill_b: Color32::from_rgb(212, 207, 196),
            }
        }
    }

    fn layer_color(self, role: LayerRole) -> Color32 {
        if self.dark {
            match role {
                LayerRole::TopCopper | LayerRole::GenericGerber => {
                    Color32::from_rgb(218, 128, 62)
                }
                LayerRole::BottomCopper => Color32::from_rgb(82, 156, 224),
                LayerRole::InnerCopper => Color32::from_rgb(226, 178, 86),
                LayerRole::TopMask | LayerRole::BottomMask => {
                    Color32::from_rgba_unmultiplied(46, 164, 114, 200)
                }
                LayerRole::TopSilk | LayerRole::BottomSilk => Color32::from_rgb(236, 234, 226),
                LayerRole::TopPaste | LayerRole::BottomPaste => Color32::from_rgb(184, 194, 204),
                LayerRole::EdgeOutline => Color32::from_rgb(238, 178, 68),
                LayerRole::DrillPth => Color32::from_rgb(232, 98, 94),
                LayerRole::DrillNpth => Color32::from_rgb(238, 162, 74),
            }
        } else {
            match role {
                LayerRole::TopCopper | LayerRole::GenericGerber => Color32::from_rgb(168, 78, 26),
                LayerRole::BottomCopper => Color32::from_rgb(32, 96, 168),
                LayerRole::InnerCopper => Color32::from_rgb(152, 104, 18),
                LayerRole::TopMask | LayerRole::BottomMask => {
                    Color32::from_rgba_unmultiplied(24, 118, 78, 195)
                }
                LayerRole::TopSilk | LayerRole::BottomSilk => Color32::from_rgb(36, 38, 35),
                LayerRole::TopPaste | LayerRole::BottomPaste => Color32::from_rgb(86, 94, 102),
                LayerRole::EdgeOutline => Color32::from_rgb(164, 96, 14),
                LayerRole::DrillPth => Color32::from_rgb(176, 46, 44),
                LayerRole::DrillNpth => Color32::from_rgb(168, 92, 18),
            }
        }
    }
}

/// Built-in visual renderer for RS-274X Gerber artwork and Excellon CNC drill files.
pub struct GerberCanvasRenderer {
    descriptor: RendererDescriptor,
}

impl GerberCanvasRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.gerber_canvas",
                "Gerber Canvas",
                RendererGroup::Visual,
                90,
                Some(MAX_GERBER_BYTES),
                true,
                "Interactive pure-Rust vector canvas for RS-274X Gerber and Excellon drill layers",
            ),
        }
    }
}

impl Default for GerberCanvasRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for GerberCanvasRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        if probe.size > MAX_GERBER_BYTES {
            return None;
        }
        if let Some(limit) = profile.max_bytes() {
            if probe.size > limit {
                return None;
            }
        }
        let fmt = probe.format_id.as_str();
        let ext = probe.ext.as_str();
        if matches!(fmt, "gerber" | "excellon") || is_cam_ext(ext) {
            return Some(90);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, read_truncated) = input.read_text_capped(MAX_GERBER_BYTES)?;
        let doc = parse_cam_document(&text, &input.display_name, &input.probe, read_truncated)?;
        Ok(Box::new(GerberCanvasView::new(doc)))
    }
}

/// Register `GerberCanvasRenderer` into the given `RendererRegistry`.
pub fn register(registry: &mut RendererRegistry) {
    registry.register(Arc::new(GerberCanvasRenderer::new()));
}

fn is_cam_ext(ext: &str) -> bool {
    matches!(
        ext,
        "gbr"
            | "ger"
            | "gerber"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gtp"
            | "gbp"
            | "gko"
            | "gml"
            | "gm1"
            | "gm2"
            | "gm3"
            | "drl"
            | "xln"
            | "exc"
    ) || super::probe::is_numbered_gerber_ext(ext)
}

// ============================================================================
// Data Model
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CamKind {
    Gerber,
    Excellon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Units {
    Millimeters,
    Inches,
}

impl Units {
    fn short_label(self) -> &'static str {
        match self {
            Self::Millimeters => "mm",
            Self::Inches => "in",
        }
    }

    fn to_mm_scale(self) -> f64 {
        match self {
            Self::Millimeters => 1.0,
            Self::Inches => 25.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Polarity {
    Dark,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerRole {
    TopCopper,
    BottomCopper,
    InnerCopper,
    TopMask,
    BottomMask,
    TopSilk,
    BottomSilk,
    TopPaste,
    BottomPaste,
    EdgeOutline,
    DrillPth,
    DrillNpth,
    GenericGerber,
}

impl LayerRole {
    fn label(self) -> &'static str {
        match self {
            Self::TopCopper => "Top Copper",
            Self::BottomCopper => "Bottom Copper",
            Self::InnerCopper => "Inner Copper",
            Self::TopMask => "Top Mask",
            Self::BottomMask => "Bottom Mask",
            Self::TopSilk => "Top Silk",
            Self::BottomSilk => "Bottom Silk",
            Self::TopPaste => "Top Paste",
            Self::BottomPaste => "Bottom Paste",
            Self::EdgeOutline => "Board Outline",
            Self::DrillPth => "PTH Drill",
            Self::DrillNpth => "NPTH Drill",
            Self::GenericGerber => "Gerber Layer",
        }
    }

    fn badge_color(self) -> Color32 {
        match self {
            Self::TopCopper | Self::GenericGerber => COLOR_TOP_COPPER,
            Self::BottomCopper => COLOR_BOT_COPPER,
            Self::InnerCopper => COLOR_INNER_COPPER,
            Self::TopMask | Self::BottomMask => COLOR_MASK_BADGE,
            Self::TopSilk | Self::BottomSilk => COLOR_SILK,
            Self::TopPaste | Self::BottomPaste => COLOR_PASTE,
            Self::EdgeOutline => COLOR_EDGE,
            Self::DrillPth => COLOR_DRILL_PTH,
            Self::DrillNpth => COLOR_DRILL_NPTH,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Aperture {
    Circle {
        diameter: f64,
        hole: f64,
    },
    Rect {
        width: f64,
        height: f64,
        hole: f64,
    },
    Obround {
        width: f64,
        height: f64,
        hole: f64,
    },
    Polygon {
        outer_diam: f64,
        vertices: usize,
        rotation_deg: f64,
        hole: f64,
    },
}

impl Aperture {
    fn stroke_width(self) -> f64 {
        match self {
            Self::Circle { diameter, .. } => diameter,
            Self::Rect { width, height, .. } | Self::Obround { width, height, .. } => {
                width.max(height)
            }
            Self::Polygon { outer_diam, .. } => outer_diam,
        }
    }

    fn half_extents(self) -> [f64; 2] {
        match self {
            Self::Circle { diameter, .. } => {
                let r = (diameter * 0.5).max(0.0);
                [r, r]
            }
            Self::Rect { width, height, .. } | Self::Obround { width, height, .. } => {
                [(width * 0.5).max(0.0), (height * 0.5).max(0.0)]
            }
            Self::Polygon { outer_diam, .. } => {
                let r = (outer_diam * 0.5).max(0.0);
                [r, r]
            }
        }
    }

    fn round_cap(self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Obround { .. })
    }
}

#[derive(Clone, Debug)]
enum GerberPrim {
    Stroke {
        pts: Vec<[f64; 2]>,
        width: f64,
        polarity: Polarity,
        round_cap: bool,
        bbox: BBox,
    },
    Flash {
        pos: [f64; 2],
        aperture: Aperture,
        polarity: Polarity,
        bbox: BBox,
    },
    Region {
        verts: Vec<[f64; 2]>,
        tris: Vec<[u32; 3]>,
        polarity: Polarity,
        bbox: BBox,
    },
}

#[derive(Clone, Copy, Debug)]
struct DrillHit {
    pos: [f64; 2],
    diameter: f64,
}

#[derive(Clone, Copy, Debug)]
struct DrillSlot {
    start: [f64; 2],
    end: [f64; 2],
    diameter: f64,
    bbox: BBox,
}

struct CamDoc {
    filename: String,
    kind: CamKind,
    role: LayerRole,
    units: Units,
    bounds: BBox,
    aperture_or_tool_count: usize,
    draw_count: usize,
    flash_count: usize,
    region_count: usize,
    hit_count: usize,
    slot_count: usize,
    capped: bool,
    gerber_prims: Vec<GerberPrim>,
    drill_hits: Vec<DrillHit>,
    drill_slots: Vec<DrillSlot>,
}

// ============================================================================
// Format Dispatch & Layer Role Classification
// ============================================================================

fn parse_cam_document(
    src: &str,
    display_name: &str,
    probe: &FileProbe,
    read_truncated: bool,
) -> Result<CamDoc, String> {
    let text = src.strip_prefix('\u{feff}').unwrap_or(src);
    let use_excellon = decide_excellon(text, probe);
    if use_excellon {
        parse_excellon(text, display_name, &probe.ext, read_truncated)
    } else {
        parse_gerber(text, display_name, &probe.ext, read_truncated)
    }
}

fn decide_excellon(text: &str, probe: &FileProbe) -> bool {
    let mut has_gerber_marker = false;
    let mut has_excellon_marker = false;
    for line in text.lines().take(48) {
        let t = line.trim();
        if t.starts_with("%FS")
            || t.starts_with("%MOMM")
            || t.starts_with("%MOIN")
            || t.starts_with("%ADD")
            || t.starts_with("%LPD")
            || t.starts_with("%LPC")
            || t.starts_with("%TF.")
        {
            has_gerber_marker = true;
            break;
        }
        if t == "M48"
            || t.starts_with("METRIC")
            || t.starts_with("INCH")
            || t.starts_with("FMAT")
        {
            has_excellon_marker = true;
        }
    }
    if has_gerber_marker {
        return false;
    }
    if has_excellon_marker {
        return true;
    }
    probe.format_id == "excellon" || matches!(probe.ext.as_str(), "drl" | "xln" | "exc")
}

fn detect_layer_role(
    display_name: &str,
    ext: &str,
    kind: CamKind,
    file_function: Option<&str>,
    plated_hint: Option<bool>,
) -> LayerRole {
    let lower_name = display_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(display_name)
        .to_ascii_lowercase();
    let lower_ext = ext.to_ascii_lowercase();
    let stem = lower_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(lower_name.as_str());

    if kind == CamKind::Excellon {
        if let Some(ff) = file_function {
            let ffl = ff.to_ascii_lowercase();
            if ffl.contains("nonplated") || ffl.contains("non_plated") || ffl.contains("npth") {
                return LayerRole::DrillNpth;
            }
            if ffl.contains("plated") || ffl.contains("pth") {
                return LayerRole::DrillPth;
            }
        }
        if lower_name.contains("npth")
            || lower_name.contains("nonplated")
            || lower_name.contains("non_plated")
            || lower_name.contains("non-plated")
            || plated_hint == Some(false)
        {
            return LayerRole::DrillNpth;
        }
        return LayerRole::DrillPth;
    }

    // 1. Canonical Gerber extension mapping
    match lower_ext.as_str() {
        "gtl" => return LayerRole::TopCopper,
        "gbl" => return LayerRole::BottomCopper,
        "gts" => return LayerRole::TopMask,
        "gbs" => return LayerRole::BottomMask,
        "gto" => return LayerRole::TopSilk,
        "gbo" => return LayerRole::BottomSilk,
        "gtp" => return LayerRole::TopPaste,
        "gbp" => return LayerRole::BottomPaste,
        "gko" | "gml" | "gm1" | "gm2" | "gm3" => return LayerRole::EdgeOutline,
        "drl" | "xln" | "exc" => {
            return if lower_name.contains("npth") || plated_hint == Some(false) {
                LayerRole::DrillNpth
            } else {
                LayerRole::DrillPth
            };
        }
        _ if super::probe::is_numbered_gerber_ext(&lower_ext) => return LayerRole::InnerCopper,
        _ => {}
    }

    // 2. Gerber X2 `%TF.FileFunction,...*%` metadata
    if let Some(ff) = file_function {
        let ffl = ff.to_ascii_lowercase();
        let is_bot = ffl.contains(",bot") || ffl.contains("bottom");
        let is_inr = ffl.contains(",inr") || ffl.contains("inner");
        if ffl.starts_with("copper") {
            return if is_bot {
                LayerRole::BottomCopper
            } else if is_inr {
                LayerRole::InnerCopper
            } else {
                LayerRole::TopCopper
            };
        }
        if ffl.starts_with("soldermask") {
            return if is_bot {
                LayerRole::BottomMask
            } else {
                LayerRole::TopMask
            };
        }
        if ffl.starts_with("legend") || ffl.starts_with("silk") {
            return if is_bot {
                LayerRole::BottomSilk
            } else {
                LayerRole::TopSilk
            };
        }
        if ffl.starts_with("paste") {
            return if is_bot {
                LayerRole::BottomPaste
            } else {
                LayerRole::TopPaste
            };
        }
        if ffl.starts_with("profile") || ffl.starts_with("mechanical") {
            return LayerRole::EdgeOutline;
        }
        if ffl.starts_with("nonplated") {
            return LayerRole::DrillNpth;
        }
        if ffl.starts_with("plated") {
            return LayerRole::DrillPth;
        }
    }

    // 3. Filename stem heuristic for `.gbr` / `.ger` / `.gerber`
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_tok = |list: &[&str]| tokens.iter().any(|t| list.contains(t));

    if has_tok(&["npth", "nonplated"]) || stem.contains("npth") {
        return LayerRole::DrillNpth;
    }
    if has_tok(&["pth", "drill", "drl"]) || stem.contains("drill") {
        return LayerRole::DrillPth;
    }
    if has_tok(&[
        "edge",
        "cuts",
        "edgecuts",
        "outline",
        "profile",
        "keepout",
        "border",
        "mech",
        "mechanical",
        "gm1",
        "gm2",
        "gm3",
        "gko",
        "gml",
    ]) || stem.contains("edge")
        || stem.contains("outline")
        || stem.contains("profile")
        || stem.contains("keepout")
    {
        return LayerRole::EdgeOutline;
    }

    let is_bottom = has_tok(&["b", "bot", "bottom", "back", "bstop", "bcream", "bplace"])
        || stem.contains("b_cu")
        || stem.contains("b_mask")
        || stem.contains("b_silk")
        || stem.contains("b_paste")
        || stem.contains("bottom");
    let is_inner = tokens.iter().any(|t| {
        *t == "inner"
            || *t == "inr"
            || t.strip_prefix("in")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    });

    if has_tok(&["mask", "soldermask", "tstop", "bstop", "gts", "gbs"]) || stem.contains("mask") {
        return if is_bottom {
            LayerRole::BottomMask
        } else {
            LayerRole::TopMask
        };
    }
    if has_tok(&["silk", "silks", "silkscreen", "legend", "overlay", "gto", "gbo"])
        || stem.contains("silk")
        || stem.contains("legend")
    {
        return if is_bottom {
            LayerRole::BottomSilk
        } else {
            LayerRole::TopSilk
        };
    }
    if has_tok(&["paste", "solderpaste", "tcream", "bcream", "gtp", "gbp"])
        || stem.contains("paste")
    {
        return if is_bottom {
            LayerRole::BottomPaste
        } else {
            LayerRole::TopPaste
        };
    }
    if has_tok(&["cu", "copper", "gtl", "gbl"])
        || stem.contains("copper")
        || stem.contains("_cu")
        || stem.ends_with("cu")
    {
        return if is_bottom {
            LayerRole::BottomCopper
        } else if is_inner {
            LayerRole::InnerCopper
        } else {
            LayerRole::TopCopper
        };
    }

    LayerRole::GenericGerber
}

// ============================================================================
// Pure-Rust RS-274X Gerber Parser
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZeroOmission {
    Leading,
    Trailing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoordMode {
    Absolute,
    Incremental,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InterpMode {
    Linear,
    ArcCw,
    ArcCcw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuadrantMode {
    Single,
    Multi,
}

struct GerberParserState {
    zero_omission: ZeroOmission,
    coord_mode: CoordMode,
    x_int: u8,
    x_dec: u8,
    y_int: u8,
    y_dec: u8,
    fs_explicit: bool,
    units: Units,
    polarity: Polarity,
    interp: InterpMode,
    quadrant: QuadrantMode,
    apertures: HashMap<u32, Aperture>,
    current_aperture: Option<u32>,
    cur_x: f64,
    cur_y: f64,
    modal_d_op: u32,
    in_region: bool,
    region_has_start: bool,
    region_contour: Vec<[f64; 2]>,
    file_function: Option<String>,
    recognized: bool,
    draw_count: usize,
    flash_count: usize,
    region_count: usize,
    total_points: usize,
    capped: bool,
    prims: Vec<GerberPrim>,
    bounds: BBox,
}

impl GerberParserState {
    fn new(read_truncated: bool) -> Self {
        Self {
            zero_omission: ZeroOmission::Leading,
            coord_mode: CoordMode::Absolute,
            x_int: 4,
            x_dec: 6,
            y_int: 4,
            y_dec: 6,
            fs_explicit: false,
            units: Units::Millimeters,
            polarity: Polarity::Dark,
            interp: InterpMode::Linear,
            quadrant: QuadrantMode::Multi,
            apertures: HashMap::new(),
            current_aperture: None,
            cur_x: 0.0,
            cur_y: 0.0,
            modal_d_op: 2,
            in_region: false,
            region_has_start: false,
            region_contour: Vec::new(),
            file_function: None,
            recognized: false,
            draw_count: 0,
            flash_count: 0,
            region_count: 0,
            total_points: 0,
            capped: read_truncated,
            prims: Vec::new(),
            bounds: BBox::empty(),
        }
    }

    fn at_cap(&self) -> bool {
        self.prims.len() >= MAX_PRIMITIVES || self.total_points >= MAX_TOTAL_POINTS
    }

    fn active_aperture(&self) -> Aperture {
        self.current_aperture
            .and_then(|code| self.apertures.get(&code).copied())
            .unwrap_or(Aperture::Circle {
                diameter: 0.15,
                hole: 0.0,
            })
    }

    fn flush_region(&mut self) {
        if self.region_contour.len() < 3 {
            self.region_contour.clear();
            self.region_has_start = false;
            return;
        }
        if self.at_cap() {
            self.capped = true;
            self.region_contour.clear();
            self.region_has_start = false;
            return;
        }
        let verts = std::mem::take(&mut self.region_contour);
        self.region_has_start = false;
        let mut bbox = BBox::empty();
        for pt in &verts {
            bbox.include(*pt);
        }
        let tris = triangulate_polygon(&verts);
        self.bounds.include_bbox(bbox);
        self.total_points = self.total_points.saturating_add(verts.len());
        self.region_count += 1;
        self.prims.push(GerberPrim::Region {
            verts,
            tris,
            polarity: self.polarity,
            bbox,
        });
    }

    fn push_stroke(&mut self, pts: Vec<[f64; 2]>) {
        if pts.is_empty() {
            return;
        }
        if self.at_cap() {
            self.capped = true;
            return;
        }
        let ap = self.active_aperture();
        let width = ap.stroke_width().max(0.0);
        let half = width * 0.5;
        let mut bbox = BBox::empty();
        for pt in &pts {
            bbox.include(*pt);
        }
        let bbox = bbox.expand(half);
        self.bounds.include_bbox(bbox);
        self.total_points = self.total_points.saturating_add(pts.len());
        self.draw_count += 1;
        self.prims.push(GerberPrim::Stroke {
            pts,
            width,
            polarity: self.polarity,
            round_cap: ap.round_cap(),
            bbox,
        });
    }

    fn push_flash(&mut self, pos: [f64; 2]) {
        if self.at_cap() {
            self.capped = true;
            return;
        }
        let ap = self.active_aperture();
        let [hx, hy] = ap.half_extents();
        let mut bbox = BBox::empty();
        bbox.include([pos[0] - hx, pos[1] - hy]);
        bbox.include([pos[0] + hx, pos[1] + hy]);
        self.bounds.include_bbox(bbox);
        self.total_points = self.total_points.saturating_add(1);
        self.flash_count += 1;
        self.prims.push(GerberPrim::Flash {
            pos,
            aperture: ap,
            polarity: self.polarity,
            bbox,
        });
    }

    fn handle_extended_block(&mut self, block: &str) {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            return;
        }
        // Aperture macro `%AM<name>*...*%` — skip gracefully without failing.
        if trimmed.starts_with("AM") || trimmed.starts_with("am") {
            self.recognized = true;
            return;
        }
        for raw_dir in trimmed.split('*') {
            let dir = raw_dir.trim();
            if dir.is_empty() {
                continue;
            }
            self.handle_extended_directive(dir);
        }
    }

    fn handle_extended_directive(&mut self, dir: &str) {
        let bytes = dir.as_bytes();
        if bytes.len() < 2 || !bytes[0].is_ascii() || !bytes[1].is_ascii() {
            return;
        }
        let tag = [
            bytes[0].to_ascii_uppercase(),
            bytes[1].to_ascii_uppercase(),
        ];
        match &tag {
            b"FS" => {
                self.recognized = true;
                self.parse_format_spec(&dir[2..]);
            }
            b"MO" => {
                self.recognized = true;
                let rest = dir[2..].trim().to_ascii_uppercase();
                if rest.starts_with("MM") {
                    self.units = Units::Millimeters;
                    if !self.fs_explicit {
                        self.x_int = 4;
                        self.x_dec = 6;
                        self.y_int = 4;
                        self.y_dec = 6;
                    }
                } else if rest.starts_with("IN") {
                    self.units = Units::Inches;
                    if !self.fs_explicit {
                        self.x_int = 3;
                        self.x_dec = 4;
                        self.y_int = 3;
                        self.y_dec = 4;
                    }
                }
            }
            b"LP" => {
                self.recognized = true;
                let rest = dir[2..].trim().to_ascii_uppercase();
                if rest.starts_with('C') {
                    self.polarity = Polarity::Clear;
                } else if rest.starts_with('D') {
                    self.polarity = Polarity::Dark;
                }
            }
            b"AD" => {
                self.recognized = true;
                self.parse_aperture_def(&dir[2..]);
            }
            b"TF" => {
                self.recognized = true;
                if let Some(rest) = dir[2..].strip_prefix(".FileFunction,") {
                    self.file_function = Some(rest.trim().to_owned());
                }
            }
            b"TA" | b"TO" | b"TD" | b"SR" | b"OF" | b"SF" | b"IN" | b"IP" | b"MI" | b"AS"
            | b"LM" | b"LR" | b"LS" | b"AB" => {
                self.recognized = true;
            }
            _ => {}
        }
    }

    fn parse_format_spec(&mut self, spec: &str) {
        let bytes = spec.as_bytes();
        let mut i = 0usize;
        let mut parsed_xy = false;
        while i < bytes.len() {
            match bytes[i].to_ascii_uppercase() {
                b'L' => {
                    self.zero_omission = ZeroOmission::Leading;
                    i += 1;
                }
                b'T' => {
                    self.zero_omission = ZeroOmission::Trailing;
                    i += 1;
                }
                b'A' => {
                    self.coord_mode = CoordMode::Absolute;
                    i += 1;
                }
                b'I' => {
                    self.coord_mode = CoordMode::Incremental;
                    i += 1;
                }
                b'X' => {
                    if i + 2 < bytes.len()
                        && bytes[i + 1].is_ascii_digit()
                        && bytes[i + 2].is_ascii_digit()
                    {
                        self.x_int = (bytes[i + 1] - b'0').min(9);
                        self.x_dec = (bytes[i + 2] - b'0').min(9);
                        parsed_xy = true;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
                b'Y' => {
                    if i + 2 < bytes.len()
                        && bytes[i + 1].is_ascii_digit()
                        && bytes[i + 2].is_ascii_digit()
                    {
                        self.y_int = (bytes[i + 1] - b'0').min(9);
                        self.y_dec = (bytes[i + 2] - b'0').min(9);
                        parsed_xy = true;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }
        if parsed_xy {
            self.fs_explicit = true;
        }
    }

    fn parse_aperture_def(&mut self, body: &str) {
        // Expect `D<code><type>[,<params>]`
        let rest = body
            .strip_prefix('D')
            .or_else(|| body.strip_prefix('d'))
            .unwrap_or(body);
        let bytes = rest.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == 0 {
            return;
        }
        let Ok(code) = rest[..pos].parse::<u32>() else {
            return;
        };
        if code < 10 {
            return;
        }
        let tail = rest[pos..].trim();
        let (tmpl_raw, params_raw) = match tail.split_once(',') {
            Some((t, p)) => (t.trim(), Some(p.trim())),
            None => (tail, None),
        };
        let scale = self.units.to_mm_scale();
        let params: Vec<f64> = params_raw
            .map(|p| {
                p.split(['X', 'x'])
                    .filter_map(|tok| {
                        let v = tok.trim().parse::<f64>().ok()?;
                        v.is_finite().then_some(v)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let aperture = match tmpl_raw {
            "C" | "c" => {
                let diameter = params.first().copied().unwrap_or(0.2).abs() * scale;
                let hole = params.get(1).copied().unwrap_or(0.0).abs() * scale;
                Aperture::Circle { diameter, hole }
            }
            "R" | "r" => {
                let raw_w = params.first().copied().unwrap_or(0.2).abs();
                let raw_h = params.get(1).copied().unwrap_or(raw_w).abs();
                let width = raw_w * scale;
                let height = raw_h * scale;
                let hole = params.get(2).copied().unwrap_or(0.0).abs() * scale;
                Aperture::Rect {
                    width,
                    height,
                    hole,
                }
            }
            "O" | "o" => {
                let raw_w = params.first().copied().unwrap_or(0.2).abs();
                let raw_h = params.get(1).copied().unwrap_or(raw_w).abs();
                let width = raw_w * scale;
                let height = raw_h * scale;
                let hole = params.get(2).copied().unwrap_or(0.0).abs() * scale;
                Aperture::Obround {
                    width,
                    height,
                    hole,
                }
            }
            "P" | "p" => {
                let outer_diam = params.first().copied().unwrap_or(0.2).abs() * scale;
                let vertices = params
                    .get(1)
                    .copied()
                    .unwrap_or(6.0)
                    .round()
                    .clamp(3.0, 64.0) as usize;
                let rotation_deg = params.get(2).copied().unwrap_or(0.0);
                let hole = params.get(3).copied().unwrap_or(0.0).abs() * scale;
                Aperture::Polygon {
                    outer_diam,
                    vertices,
                    rotation_deg,
                    hole,
                }
            }
            _ => {
                // Unknown custom macro aperture: gracefully approximate with a circle so
                // flashes/draws referencing it still appear cleanly without failing.
                let approx_diam = params
                    .iter()
                    .copied()
                    .find(|v| *v > 0.0)
                    .map(|v| (v * scale).clamp(0.08, 25.0))
                    .unwrap_or(0.35);
                Aperture::Circle {
                    diameter: approx_diam,
                    hole: 0.0,
                }
            }
        };
        self.apertures.insert(code, aperture);
    }

    fn handle_word_command(&mut self, cmd: &str) -> bool {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return false;
        }
        // Fast path for `G04` comment blocks (may contain arbitrary UTF-8 or letters).
        if let Some(rest) = trimmed
            .strip_prefix("G04")
            .or_else(|| trimmed.strip_prefix("g04"))
        {
            let _ = rest;
            self.recognized = true;
            return false;
        }
        if let Some(rest) = trimmed
            .strip_prefix("G4")
            .or_else(|| trimmed.strip_prefix("g4"))
        {
            if rest.is_empty() || !rest.as_bytes()[0].is_ascii_digit() {
                self.recognized = true;
                return false;
            }
        }

        let bytes = trimmed.as_bytes();
        let mut i = 0usize;
        let mut parsed_x: Option<f64> = None;
        let mut parsed_y: Option<f64> = None;
        let mut parsed_i: Option<f64> = None;
        let mut parsed_j: Option<f64> = None;
        let mut d_op: Option<u32> = None;
        let mut end_region_after = false;
        let mut eof = false;

        while i < bytes.len() {
            if bytes[i].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if !bytes[i].is_ascii() {
                i += 1;
                while i < bytes.len() && !trimmed.is_char_boundary(i) {
                    i += 1;
                }
                continue;
            }
            let code = bytes[i].to_ascii_uppercase();
            i += 1;
            let val_start = i;
            if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                i += 1;
            }
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let val_str = &trimmed[val_start..i];
            let scale = self.units.to_mm_scale();

            match code {
                b'G' => {
                    if let Ok(g) = val_str.parse::<u32>() {
                        self.recognized = true;
                        match g {
                            1 => self.interp = InterpMode::Linear,
                            2 => self.interp = InterpMode::ArcCw,
                            3 => self.interp = InterpMode::ArcCcw,
                            4 => break,
                            36 => {
                                self.in_region = true;
                                self.region_contour.clear();
                                self.region_has_start = false;
                            }
                            37 => {
                                end_region_after = true;
                            }
                            70 => self.units = Units::Inches,
                            71 => self.units = Units::Millimeters,
                            74 => self.quadrant = QuadrantMode::Single,
                            75 => self.quadrant = QuadrantMode::Multi,
                            90 => self.coord_mode = CoordMode::Absolute,
                            91 => self.coord_mode = CoordMode::Incremental,
                            _ => {}
                        }
                    }
                }
                b'X' => {
                    parsed_x = parse_fixed_coord(
                        val_str,
                        self.x_int,
                        self.x_dec,
                        self.zero_omission,
                        scale,
                    );
                }
                b'Y' => {
                    parsed_y = parse_fixed_coord(
                        val_str,
                        self.y_int,
                        self.y_dec,
                        self.zero_omission,
                        scale,
                    );
                }
                b'I' => {
                    parsed_i = parse_fixed_coord(
                        val_str,
                        self.x_int,
                        self.x_dec,
                        self.zero_omission,
                        scale,
                    );
                }
                b'J' => {
                    parsed_j = parse_fixed_coord(
                        val_str,
                        self.y_int,
                        self.y_dec,
                        self.zero_omission,
                        scale,
                    );
                }
                b'D' => {
                    if let Ok(d) = val_str.parse::<u32>() {
                        self.recognized = true;
                        if matches!(d, 1..=3) {
                            d_op = Some(d);
                        } else if d >= 10 {
                            self.current_aperture = Some(d);
                        }
                    }
                }
                b'M' => {
                    if let Ok(m) = val_str.parse::<u32>() {
                        if matches!(m, 0..=2) {
                            self.recognized = true;
                            eof = true;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }

        let has_coord =
            parsed_x.is_some() || parsed_y.is_some() || parsed_i.is_some() || parsed_j.is_some();
        let effective_op = match d_op {
            Some(op) => {
                self.modal_d_op = op;
                Some(op)
            }
            None if has_coord => Some(self.modal_d_op),
            None => None,
        };

        if let Some(op) = effective_op {
            let (nx, ny) = match self.coord_mode {
                CoordMode::Absolute => (
                    parsed_x.unwrap_or(self.cur_x),
                    parsed_y.unwrap_or(self.cur_y),
                ),
                CoordMode::Incremental => (
                    self.cur_x + parsed_x.unwrap_or(0.0),
                    self.cur_y + parsed_y.unwrap_or(0.0),
                ),
            };
            match op {
                2 => {
                    if self.in_region {
                        if self.region_contour.len() >= 3 {
                            self.flush_region();
                        } else {
                            self.region_contour.clear();
                        }
                        self.region_contour.push([nx, ny]);
                        self.region_has_start = true;
                    }
                    self.cur_x = nx;
                    self.cur_y = ny;
                }
                1 => {
                    let start = [self.cur_x, self.cur_y];
                    let end = [nx, ny];
                    let seg_pts = match self.interp {
                        InterpMode::Linear => vec![start, end],
                        InterpMode::ArcCw => tessellate_gerber_arc(
                            start,
                            end,
                            parsed_i.unwrap_or(0.0),
                            parsed_j.unwrap_or(0.0),
                            self.quadrant,
                            true,
                        ),
                        InterpMode::ArcCcw => tessellate_gerber_arc(
                            start,
                            end,
                            parsed_i.unwrap_or(0.0),
                            parsed_j.unwrap_or(0.0),
                            self.quadrant,
                            false,
                        ),
                    };
                    if self.in_region {
                        if !self.region_has_start {
                            self.region_contour.push(start);
                            self.region_has_start = true;
                        }
                        for pt in seg_pts.into_iter().skip(1) {
                            if self.region_contour.len() < MAX_REGION_VERTS {
                                self.region_contour.push(pt);
                            } else {
                                self.capped = true;
                                break;
                            }
                        }
                    } else {
                        self.push_stroke(seg_pts);
                    }
                    self.cur_x = nx;
                    self.cur_y = ny;
                }
                3 => {
                    self.cur_x = nx;
                    self.cur_y = ny;
                    if !self.in_region {
                        self.push_flash([nx, ny]);
                    }
                }
                _ => {}
            }
        }

        if end_region_after {
            self.flush_region();
            self.in_region = false;
        }

        eof
    }
}

fn parse_gerber(
    src: &str,
    display_name: &str,
    ext: &str,
    read_truncated: bool,
) -> Result<CamDoc, String> {
    let mut st = GerberParserState::new(read_truncated);
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'%' {
            let start = i + 1;
            let mut end = start;
            while end < len && bytes[end] != b'%' {
                end += 1;
            }
            if end <= len {
                st.handle_extended_block(&src[start..end]);
            }
            i = if end < len { end + 1 } else { len };
        } else {
            let start = i;
            let mut end = start;
            while end < len && bytes[end] != b'*' {
                end += 1;
            }
            let eof = st.handle_word_command(&src[start..end]);
            i = if end < len { end + 1 } else { len };
            if eof {
                break;
            }
        }
    }

    if st.in_region {
        st.flush_region();
    }

    if !st.recognized && st.prims.is_empty() {
        return Err(format!(
            "`{display_name}` does not contain recognized RS-274X Gerber directives."
        ));
    }

    let role = detect_layer_role(
        display_name,
        ext,
        CamKind::Gerber,
        st.file_function.as_deref(),
        None,
    );

    Ok(CamDoc {
        filename: display_name.to_owned(),
        kind: CamKind::Gerber,
        role,
        units: st.units,
        bounds: st.bounds,
        aperture_or_tool_count: st.apertures.len(),
        draw_count: st.draw_count,
        flash_count: st.flash_count,
        region_count: st.region_count,
        hit_count: 0,
        slot_count: 0,
        capped: st.capped,
        gerber_prims: st.prims,
        drill_hits: Vec::new(),
        drill_slots: Vec::new(),
    })
}

fn parse_fixed_coord(
    raw: &str,
    int_digits: u8,
    dec_digits: u8,
    omission: ZeroOmission,
    unit_scale: f64,
) -> Option<f64> {
    if raw.is_empty() {
        return None;
    }
    let (sign, body) = if let Some(rest) = raw.strip_prefix('-') {
        (-1.0_f64, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (1.0_f64, rest)
    } else {
        (1.0_f64, raw)
    };
    if body.is_empty() {
        return None;
    }
    if body.contains('.') {
        let v = body.parse::<f64>().ok()?;
        let scaled = sign * v * unit_scale;
        return scaled.is_finite().then_some(scaled);
    }
    if !body.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let val = match omission {
        ZeroOmission::Leading => {
            let trimmed = body.trim_start_matches('0');
            if trimmed.is_empty() {
                0.0
            } else {
                let slice = if trimmed.len() > 18 {
                    &trimmed[..18]
                } else {
                    trimmed
                };
                let parsed = slice.parse::<f64>().ok()?;
                let extra_shift = (trimmed.len().saturating_sub(slice.len())) as i32;
                parsed * 10_f64.powi(extra_shift - i32::from(dec_digits))
            }
        }
        ZeroOmission::Trailing => {
            let slice = if body.len() > 18 { &body[..18] } else { body };
            let parsed = slice.parse::<f64>().ok()?;
            if parsed == 0.0 {
                0.0
            } else {
                parsed * 10_f64.powi(i32::from(int_digits) - (slice.len() as i32))
            }
        }
    };

    let scaled = sign * val * unit_scale;
    scaled.is_finite().then_some(scaled)
}

fn tessellate_gerber_arc(
    start: [f64; 2],
    end: [f64; 2],
    i_off: f64,
    j_off: f64,
    quadrant: QuadrantMode,
    cw: bool,
) -> Vec<[f64; 2]> {
    let chord = (end[0] - start[0]).hypot(end[1] - start[1]);

    let (center, radius, a0, sweep, is_full_circle) = match quadrant {
        QuadrantMode::Multi => {
            let cx = start[0] + i_off;
            let cy = start[1] + j_off;
            let r = (start[0] - cx).hypot(start[1] - cy);
            if !r.is_finite() || r < 1e-9 {
                return vec![start, end];
            }
            let a0 = (start[1] - cy).atan2(start[0] - cx);
            let a1 = (end[1] - cy).atan2(end[0] - cx);
            let full = chord <= 1e-6 * r.max(1.0);
            let sweep = if full {
                if cw {
                    -TAU
                } else {
                    TAU
                }
            } else if cw {
                let s = -((a0 - a1).rem_euclid(TAU));
                if s.abs() < 1e-9 {
                    -TAU
                } else {
                    s
                }
            } else {
                let s = (a1 - a0).rem_euclid(TAU);
                if s.abs() < 1e-9 {
                    TAU
                } else {
                    s
                }
            };
            ([cx, cy], r, a0, sweep, full)
        }
        QuadrantMode::Single => {
            if chord < 1e-9 {
                return vec![start];
            }
            let ai = i_off.abs();
            let aj = j_off.abs();
            let r_ref = ai.hypot(aj);
            if !r_ref.is_finite() || r_ref < 1e-9 {
                return vec![start, end];
            }
            let candidates = [
                [start[0] + ai, start[1] + aj],
                [start[0] + ai, start[1] - aj],
                [start[0] - ai, start[1] + aj],
                [start[0] - ai, start[1] - aj],
            ];
            let mut best: Option<(f64, [f64; 2], f64, f64)> = None;
            for c in candidates {
                let r_end = (end[0] - c[0]).hypot(end[1] - c[1]);
                let err = (r_end - r_ref).abs();
                let a0 = (start[1] - c[1]).atan2(start[0] - c[0]);
                let a1 = (end[1] - c[1]).atan2(end[0] - c[0]);
                let sweep = if cw {
                    -((a0 - a1).rem_euclid(TAU))
                } else {
                    (a1 - a0).rem_euclid(TAU)
                };
                if sweep.abs() > PI * 0.5 + 1e-2 {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((best_err, _, _, _)) => err < best_err,
                };
                if better {
                    best = Some((err, c, a0, sweep));
                }
            }
            let Some((_, c, a0, sweep)) = best else {
                return vec![start, end];
            };
            (c, r_ref, a0, sweep, false)
        }
    };

    if !sweep.is_finite() || sweep.abs() < 1e-9 {
        return vec![start, end];
    }

    let segs = ((sweep.abs() / (PI / 18.0)).ceil() as usize).clamp(2, 64);
    let mut out = Vec::with_capacity(segs + 1);
    out.push(start);
    for k in 1..segs {
        let ang = a0 + sweep * (k as f64 / segs as f64);
        let (sin, cos) = ang.sin_cos();
        out.push([center[0] + radius * cos, center[1] + radius * sin]);
    }
    out.push(if is_full_circle { start } else { end });
    out
}

// ============================================================================
// Pure-Rust Excellon Drill Parser
// ============================================================================

fn parse_excellon(
    src: &str,
    display_name: &str,
    ext: &str,
    read_truncated: bool,
) -> Result<CamDoc, String> {
    let mut units = Units::Inches;
    let mut units_explicit = false;
    let mut zero_omission = ZeroOmission::Leading; // Excellon TZ default: trailing kept -> leading omitted
    let mut int_digits: u8 = 2;
    let mut dec_digits: u8 = 4;
    let mut format_explicit = false;
    let mut incremental = false;
    let mut in_header = false;

    // Track tools defined before a unit declaration so we can scale them if units appear later in header.
    let mut tools: HashMap<u32, (f64, bool)> = HashMap::new();
    let mut current_tool: Option<u32> = None;
    let mut cur_x = 0.0_f64;
    let mut cur_y = 0.0_f64;

    let mut file_function: Option<String> = None;
    let mut plated_hint: Option<bool> = None;
    let mut recognized = false;
    let mut capped = read_truncated;

    let mut hits: Vec<DrillHit> = Vec::new();
    let mut slots: Vec<DrillSlot> = Vec::new();
    let mut bounds = BBox::empty();

    let apply_units = |new_units: Units,
                       units_ref: &mut Units,
                       explicit_ref: &mut bool,
                       fmt_explicit: bool,
                       i_dig: &mut u8,
                       d_dig: &mut u8,
                       tools_map: &mut HashMap<u32, (f64, bool)>| {
        let scale = new_units.to_mm_scale();
        *units_ref = new_units;
        if !*explicit_ref {
            // Re-scale any tools defined earlier in the header before the unit line.
            for (diam, scaled_flag) in tools_map.values_mut() {
                if !*scaled_flag {
                    *diam *= scale;
                    *scaled_flag = true;
                }
            }
        }
        *explicit_ref = true;
        if !fmt_explicit {
            match new_units {
                Units::Millimeters => {
                    *i_dig = 3;
                    *d_dig = 3;
                }
                Units::Inches => {
                    *i_dig = 2;
                    *d_dig = 4;
                }
            }
        }
    };

    for raw_line in src.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        // Inspect `;` comment metadata before stripping comments.
        let (code_part, comment_part) = match line.split_once(';') {
            Some((c, cm)) => (c.trim(), Some(cm.trim())),
            None => (line, None),
        };
        if let Some(cm) = comment_part {
            parse_excellon_comment(
                cm,
                &mut file_function,
                &mut plated_hint,
                &mut int_digits,
                &mut dec_digits,
                &mut format_explicit,
                &mut zero_omission,
            );
        }

        if code_part.is_empty() {
            continue;
        }
        let upper = code_part.to_ascii_uppercase();

        if upper == "M48" {
            in_header = true;
            recognized = true;
            continue;
        }
        if upper == "%" || upper == "M95" {
            in_header = false;
            recognized = true;
            continue;
        }
        if upper == "M30" || upper == "M00" {
            recognized = true;
            break;
        }
        if upper == "G90" {
            incremental = false;
            recognized = true;
            continue;
        }
        if upper == "G91" {
            incremental = true;
            recognized = true;
            continue;
        }
        if upper == "M71" {
            apply_units(
                Units::Millimeters,
                &mut units,
                &mut units_explicit,
                format_explicit,
                &mut int_digits,
                &mut dec_digits,
                &mut tools,
            );
            recognized = true;
            continue;
        }
        if upper == "M72" {
            apply_units(
                Units::Inches,
                &mut units,
                &mut units_explicit,
                format_explicit,
                &mut int_digits,
                &mut dec_digits,
                &mut tools,
            );
            recognized = true;
            continue;
        }
        if upper.starts_with("METRIC") || upper.starts_with("INCH") {
            let new_units = if upper.starts_with("METRIC") {
                Units::Millimeters
            } else {
                Units::Inches
            };
            apply_units(
                new_units,
                &mut units,
                &mut units_explicit,
                format_explicit,
                &mut int_digits,
                &mut dec_digits,
                &mut tools,
            );
            for tok in upper.split(',').skip(1) {
                let tok = tok.trim();
                if tok == "TZ" {
                    zero_omission = ZeroOmission::Leading;
                } else if tok == "LZ" {
                    zero_omission = ZeroOmission::Trailing;
                } else if let Some((l, r)) = tok.split_once('.') {
                    if !l.is_empty()
                        && !r.is_empty()
                        && l.bytes().all(|b| b == b'0')
                        && r.bytes().all(|b| b == b'0')
                    {
                        int_digits = (l.len() as u8).min(9);
                        dec_digits = (r.len() as u8).min(9);
                        format_explicit = true;
                    }
                }
            }
            recognized = true;
            continue;
        }
        if upper.starts_with("FMAT")
            || upper.starts_with("ICI")
            || upper.starts_with("VER")
            || ((upper.starts_with("G05")
                || upper.starts_with("G00")
                || upper.starts_with("G01"))
                && !upper.contains('X')
                && !upper.contains('Y'))
        {
            recognized = true;
            continue;
        }

        // Tool definition or selection (`T01C1.500`, `T1C0.8F200S500`, `T01`, `T0`)
        if let Some(rest) = upper.strip_prefix('T') {
            let rbytes = rest.as_bytes();
            let mut pos = 0usize;
            while pos < rbytes.len() && rbytes[pos].is_ascii_digit() {
                pos += 1;
            }
            if pos > 0 {
                if let Ok(tool_id) = rest[..pos].parse::<u32>() {
                    recognized = true;
                    let after_id = &rest[pos..];
                    if let Some(diam_raw) = extract_excellon_tool_diam(after_id) {
                        let diam_mm = if units_explicit {
                            diam_raw * units.to_mm_scale()
                        } else {
                            diam_raw
                        };
                        tools.insert(tool_id, (diam_mm, units_explicit));
                        if !in_header {
                            current_tool = Some(tool_id);
                        }
                    } else if tool_id == 0 {
                        current_tool = None;
                    } else {
                        current_tool = Some(tool_id);
                    }
                    continue;
                }
            }
        }

        if in_header {
            continue;
        }

        let unit_scale = units.to_mm_scale();
        let tool_diam = current_tool
            .and_then(|tid| tools.get(&tid).copied())
            .map(|(d, scaled)| if scaled { d } else { d * unit_scale })
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(0.8);

        // Slot command `X...Y...G85X...Y...`
        if let Some((lhs, rhs)) = upper.split_once("G85") {
            let (lx, ly) = parse_excellon_xy(lhs, int_digits, dec_digits, zero_omission, unit_scale);
            let (rx, ry) = parse_excellon_xy(rhs, int_digits, dec_digits, zero_omission, unit_scale);
            if lx.is_some() || ly.is_some() || rx.is_some() || ry.is_some() {
                recognized = true;
                let s0 = resolve_excellon_pt(cur_x, cur_y, lx, ly, incremental);
                cur_x = s0[0];
                cur_y = s0[1];
                let s1 = resolve_excellon_pt(cur_x, cur_y, rx, ry, incremental);
                cur_x = s1[0];
                cur_y = s1[1];
                if hits.len() + slots.len() >= MAX_PRIMITIVES {
                    capped = true;
                } else {
                    let mut sbb = BBox::empty();
                    sbb.include(s0);
                    sbb.include(s1);
                    let sbb = sbb.expand(tool_diam * 0.5);
                    bounds.include_bbox(sbb);
                    slots.push(DrillSlot {
                        start: s0,
                        end: s1,
                        diameter: tool_diam,
                        bbox: sbb,
                    });
                }
            }
            continue;
        }

        // Standard drill hit (`X...Y...`, `X...`, or `Y...`)
        let (px, py) = parse_excellon_xy(&upper, int_digits, dec_digits, zero_omission, unit_scale);
        if px.is_some() || py.is_some() {
            recognized = true;
            let pt = resolve_excellon_pt(cur_x, cur_y, px, py, incremental);
            cur_x = pt[0];
            cur_y = pt[1];
            if hits.len() + slots.len() >= MAX_PRIMITIVES {
                capped = true;
            } else {
                let r = tool_diam * 0.5;
                bounds.include([pt[0] - r, pt[1] - r]);
                bounds.include([pt[0] + r, pt[1] + r]);
                hits.push(DrillHit {
                    pos: pt,
                    diameter: tool_diam,
                });
            }
        }
    }

    if !recognized && hits.is_empty() && slots.is_empty() {
        return Err(format!(
            "`{display_name}` does not contain recognized Excellon drill directives."
        ));
    }

    let role = detect_layer_role(
        display_name,
        ext,
        CamKind::Excellon,
        file_function.as_deref(),
        plated_hint,
    );

    let hit_count = hits.len();
    let slot_count = slots.len();

    Ok(CamDoc {
        filename: display_name.to_owned(),
        kind: CamKind::Excellon,
        role,
        units,
        bounds,
        aperture_or_tool_count: tools.len(),
        draw_count: 0,
        flash_count: 0,
        region_count: 0,
        hit_count,
        slot_count,
        capped,
        gerber_prims: Vec::new(),
        drill_hits: hits,
        drill_slots: slots,
    })
}

fn parse_excellon_comment(
    cm: &str,
    file_function: &mut Option<String>,
    plated_hint: &mut Option<bool>,
    int_digits: &mut u8,
    dec_digits: &mut u8,
    format_explicit: &mut bool,
    zero_omission: &mut ZeroOmission,
) {
    let lower = cm.to_ascii_lowercase();
    if let Some(idx) = cm.find("TF.FileFunction,") {
        let rest = cm[idx + "TF.FileFunction,".len()..].trim();
        if !rest.is_empty() {
            *file_function = Some(rest.to_owned());
        }
    }
    if lower.contains("nonplated") || lower.contains("non-plated") || lower.contains("npth") {
        *plated_hint = Some(false);
    } else if lower.contains("plated") {
        if plated_hint.is_none() {
            *plated_hint = Some(true);
        }
    }
    if lower.contains("suppress trailing") {
        *zero_omission = ZeroOmission::Trailing;
    } else if lower.contains("suppress leading") {
        *zero_omission = ZeroOmission::Leading;
    }
    if let Some(pos) = cm.find("FILE_FORMAT=").or_else(|| cm.find("FORMAT={")) {
        let sub = &cm[pos..];
        if let Some((l, r)) = sub
            .split(['=', '{', '/', ' ', '}'])
            .find_map(|tok| tok.split_once(':'))
        {
            if let (Ok(a), Ok(b)) = (l.trim().parse::<u8>(), r.trim().parse::<u8>()) {
                if a <= 9 && b <= 9 && (a > 0 || b > 0) {
                    *int_digits = a;
                    *dec_digits = b;
                    *format_explicit = true;
                }
            }
        }
    }
}

fn extract_excellon_tool_diam(after_id: &str) -> Option<f64> {
    let bytes = after_id.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'C' {
            i += 1;
            let start = i;
            if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                i += 1;
            }
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i > start {
                let v = after_id[start..i].parse::<f64>().ok()?;
                if v.is_finite() && v > 0.0 {
                    return Some(v);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_excellon_xy(
    s: &str,
    int_digits: u8,
    dec_digits: u8,
    omission: ZeroOmission,
    unit_scale: f64,
) -> (Option<f64>, Option<f64>) {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut x = None;
    let mut y = None;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'X' || ch == b'Y' {
            i += 1;
            let start = i;
            if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                i += 1;
            }
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i > start {
                let val = parse_fixed_coord(&s[start..i], int_digits, dec_digits, omission, unit_scale);
                if ch == b'X' {
                    x = val;
                } else {
                    y = val;
                }
            }
        } else {
            i += 1;
        }
    }
    (x, y)
}

fn resolve_excellon_pt(
    cur_x: f64,
    cur_y: f64,
    px: Option<f64>,
    py: Option<f64>,
    incremental: bool,
) -> [f64; 2] {
    if incremental {
        [cur_x + px.unwrap_or(0.0), cur_y + py.unwrap_or(0.0)]
    } else {
        [px.unwrap_or(cur_x), py.unwrap_or(cur_y)]
    }
}

// ============================================================================
// Viewport Transform (Gerber/Excellon Cartesian +Y UP -> Screen +Y DOWN)
// ============================================================================

#[derive(Clone, Copy, Debug)]
struct CamViewport {
    world_center: [f64; 2],
    screen_center: Pos2,
    scale: f64,
    visible_world: BBox,
}

impl CamViewport {
    fn compute(bounds: BBox, canvas_rect: Rect, zoom: f32, pan: Vec2, pad_px: f64) -> Self {
        let bw = bounds.width().max(1.0);
        let bh = bounds.height().max(1.0);
        let inner_w = (canvas_rect.width() as f64 - pad_px * 2.0).max(8.0);
        let inner_h = (canvas_rect.height() as f64 - pad_px * 2.0).max(8.0);
        let fit_scale = (inner_w / bw).min(inner_h / bh).max(1e-4);
        let scale = (fit_scale * (zoom.max(1e-3) as f64)).max(1e-4);
        let world_center = if bounds.valid {
            bounds.center()
        } else {
            [0.0, 0.0]
        };
        let screen_center = canvas_rect.center() + pan;

        let inv = |pos: Pos2| -> [f64; 2] {
            let sx = (pos.x - screen_center.x) as f64 / scale;
            let sy = (pos.y - screen_center.y) as f64 / scale;
            [world_center[0] + sx, world_center[1] - sy]
        };
        let p0 = inv(canvas_rect.min);
        let p1 = inv(canvas_rect.max);
        let visible_world = BBox {
            min: [p0[0].min(p1[0]), p0[1].min(p1[1])],
            max: [p0[0].max(p1[0]), p0[1].max(p1[1])],
            valid: true,
        };

        Self {
            world_center,
            screen_center,
            scale,
            visible_world,
        }
    }

    #[inline]
    fn to_screen(&self, pt: [f64; 2]) -> Pos2 {
        let dx = pt[0] - self.world_center[0];
        let dy = pt[1] - self.world_center[1];
        Pos2::new(
            self.screen_center.x + (dx * self.scale) as f32,
            self.screen_center.y - (dy * self.scale) as f32,
        )
    }

    #[inline]
    fn to_world(&self, pos: Pos2) -> [f64; 2] {
        let sx = (pos.x - self.screen_center.x) as f64 / self.scale;
        let sy = (pos.y - self.screen_center.y) as f64 / self.scale;
        [self.world_center[0] + sx, self.world_center[1] - sy]
    }

    #[inline]
    fn rect_to_screen(&self, bbox: BBox) -> Rect {
        let a = self.to_screen(bbox.min);
        let b = self.to_screen(bbox.max);
        Rect::from_min_max(
            Pos2::new(a.x.min(b.x), a.y.min(b.y)),
            Pos2::new(a.x.max(b.x), a.y.max(b.y)),
        )
    }

    #[inline]
    fn len_px(&self, mm: f64) -> f32 {
        (mm * self.scale) as f32
    }
}

// ============================================================================
// Interactive egui Canvas View
// ============================================================================

struct GerberCanvasView {
    doc: CamDoc,
    fit_mode: bool,
    zoom: f32,
    pan: Vec2,
    show_grid: bool,
    invert_polarity: bool,
    cursor_world: Option<[f64; 2]>,
    prev_hud_rect: Option<Rect>,
    prev_scale_rect: Option<Rect>,
}

impl GerberCanvasView {
    fn new(doc: CamDoc) -> Self {
        Self {
            doc,
            fit_mode: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
            show_grid: true,
            invert_polarity: false,
            cursor_world: None,
            prev_hud_rect: None,
            prev_scale_rect: None,
        }
    }

    fn reset_view(&mut self) {
        self.fit_mode = true;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    fn step_zoom(&mut self, factor: f32) {
        let prev = self.zoom.max(1e-4_f32);
        let next = (prev * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = next / prev;
        self.fit_mode = false;
        self.zoom = next;
        self.pan *= ratio;
    }

    fn copy_summary(&self) -> String {
        let dims = if self.doc.bounds.valid {
            format!(
                "{:.2} \u{00D7} {:.2} mm",
                self.doc.bounds.width(),
                self.doc.bounds.height()
            )
        } else {
            "empty".to_owned()
        };
        match self.doc.kind {
            CamKind::Gerber => format!(
                "{} | {} | {} | {} | {} apertures | {} draws, {} flashes, {} regions",
                self.doc.filename,
                self.doc.role.label(),
                self.doc.units.short_label(),
                dims,
                self.doc.aperture_or_tool_count,
                self.doc.draw_count,
                self.doc.flash_count,
                self.doc.region_count
            ),
            CamKind::Excellon => format!(
                "{} | {} | {} | {} | {} tools | {} hits, {} slots",
                self.doc.filename,
                self.doc.role.label(),
                self.doc.units.short_label(),
                dims,
                self.doc.aperture_or_tool_count,
                self.doc.hit_count,
                self.doc.slot_count
            ),
        }
    }

    fn paint_canvas(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        xf: &CamViewport,
        gt: GerberTheme,
        br_reserve: f32,
    ) -> Option<Rect> {
        painter.rect_filled(rect, CornerRadius::ZERO, gt.substrate);

        if self.show_grid {
            paint_metric_grid(painter, rect, xf, gt);
        }

        let has_geom = !self.doc.gerber_prims.is_empty()
            || !self.doc.drill_hits.is_empty()
            || !self.doc.drill_slots.is_empty();

        if !has_geom {
            let msg = painter.layout_no_wrap(
                "No geometry primitives in layer".to_owned(),
                FontId::proportional(13.0_f32),
                gt.hud_muted,
            );
            let pos = Pos2::new(
                rect.center().x - msg.size().x * 0.5,
                rect.center().y - msg.size().y * 0.5,
            );
            painter.galley(pos, msg, gt.hud_muted);
            return None;
        }

        let fg = gt.layer_color(self.doc.role);
        let (dark_col, clear_col) = if self.invert_polarity {
            (gt.substrate, fg)
        } else {
            (fg, gt.substrate)
        };

        if self.doc.bounds.valid {
            let sr = xf.rect_to_screen(self.doc.bounds);
            if self.invert_polarity && self.doc.kind == CamKind::Gerber {
                // Negative polarity plane: flood board envelope with layer ink so Dark
                // primitives render as crisp clearances.
                let plane_rect = sr.expand(4.0_f32).intersect(rect);
                if plane_rect.width() > 0.0 && plane_rect.height() > 0.0 {
                    painter.rect_filled(plane_rect, CornerRadius::ZERO, fg);
                }
            }
            if self.doc.role != LayerRole::EdgeOutline && sr.width() >= 4.0 && sr.height() >= 4.0 {
                painter.rect_stroke(
                    sr,
                    CornerRadius::ZERO,
                    Stroke::new(0.8_f32, gt.bounds_guide),
                    StrokeKind::Outside,
                );
            }
        }

        match self.doc.kind {
            CamKind::Gerber => {
                for prim in &self.doc.gerber_prims {
                    paint_gerber_prim(painter, xf, prim, dark_col, clear_col);
                }
            }
            CamKind::Excellon => {
                let drill_ring = if self.invert_polarity {
                    gt.hud_text
                } else {
                    fg
                };
                for slot in &self.doc.drill_slots {
                    paint_drill_slot(painter, xf, slot, drill_ring);
                }
                for hit in &self.doc.drill_hits {
                    paint_drill_hit(painter, xf, hit, drill_ring, gt.drill_core);
                }
            }
        }

        // Top-left crisp floating layer role micro-badge (canvas-first; replaces the legacy top bar).
        paint_layer_badge_hud(painter, rect, &self.doc, fg, gt);

        paint_scale_and_cursor_hud(painter, rect, xf, self.cursor_world, gt, br_reserve)
    }
}

impl RenderedView for GerberCanvasView {
    fn renderer_id(&self) -> &str {
        "builtin.gerber_canvas"
    }

    fn label(&self) -> &str {
        match self.doc.kind {
            CamKind::Gerber => "Gerber Layer",
            CamKind::Excellon => "Excellon Drill",
        }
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
            ViewCommand::ResetZoom => self.reset_view(),
            ViewCommand::Copy => ctx.copy_text(self.copy_summary()),
            ViewCommand::Find(_) | ViewCommand::ToggleWrap => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![
            MetadataChip::tinted(self.doc.role.label(), self.doc.role.badge_color()),
            MetadataChip::plain(self.doc.units.short_label()),
        ];
        if self.doc.bounds.valid {
            chips.push(MetadataChip::plain(format!(
                "{:.1} \u{00D7} {:.1} mm",
                self.doc.bounds.width(),
                self.doc.bounds.height()
            )));
        }
        match self.doc.kind {
            CamKind::Gerber => {
                chips.push(MetadataChip::plain(plural_count(
                    self.doc.aperture_or_tool_count,
                    "aperture",
                    "apertures",
                )));
                chips.push(MetadataChip::plain(plural_count(
                    self.doc.draw_count,
                    "draw",
                    "draws",
                )));
                chips.push(MetadataChip::plain(plural_count(
                    self.doc.flash_count,
                    "flash",
                    "flashes",
                )));
            }
            CamKind::Excellon => {
                chips.push(MetadataChip::plain(plural_count(
                    self.doc.aperture_or_tool_count,
                    "tool",
                    "tools",
                )));
                chips.push(MetadataChip::plain(plural_count(
                    self.doc.hit_count,
                    "hit",
                    "hits",
                )));
            }
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);
        let gt = GerberTheme::from_palette(p);

        // Full-bleed edge-to-edge canvas (0px top bar chrome).
        let avail = ui.available_rect_before_wrap();
        let canvas_rect = Rect::from_min_size(
            avail.min,
            Vec2::new(avail.width().max(48.0_f32), avail.height().max(48.0_f32)),
        );

        if self.fit_mode {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }

        let popup_open = egui::Popup::is_any_open(ui.ctx());
        if !ui.ctx().wants_keyboard_input() && !popup_open {
            let (zoom_in, zoom_out, fit_key, grid_key, pol_key) = ui.input_mut(|i| {
                let zoom_in = i.consume_key(egui::Modifiers::NONE, egui::Key::Plus)
                    || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Plus)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Equals)
                    || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Equals);
                let zoom_out = i.consume_key(egui::Modifiers::NONE, egui::Key::Minus)
                    || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Minus);
                let fit_key = i.consume_key(egui::Modifiers::NONE, egui::Key::Num0);
                let grid_key = i.consume_key(egui::Modifiers::NONE, egui::Key::G);
                let pol_key = i.consume_key(egui::Modifiers::NONE, egui::Key::P);
                (zoom_in, zoom_out, fit_key, grid_key, pol_key)
            });
            if fit_key {
                self.reset_view();
            } else if zoom_in {
                self.step_zoom(1.25_f32);
            } else if zoom_out {
                self.step_zoom(1.0_f32 / 1.25_f32);
            }
            if grid_key {
                self.show_grid = !self.show_grid;
            }
            if pol_key {
                self.invert_polarity = !self.invert_polarity;
            }
        }

        let mut response = ui.allocate_rect(canvas_rect, Sense::click_and_drag());
        let (pointer_pos, press_origin) =
            ui.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
        let interact_pos = response.interact_pointer_pos();
        let in_hud = |pos: Pos2| {
            self.prev_hud_rect.is_some_and(|r| r.contains(pos))
                || self.prev_scale_rect.is_some_and(|r| r.contains(pos))
        };
        let pointer_over_hud = popup_open || pointer_pos.is_some_and(in_hud);
        let press_in_hud =
            popup_open || press_origin.is_some_and(in_hud) || interact_pos.is_some_and(in_hud);

        if response.dragged() && !press_in_hud {
            self.fit_mode = false;
            self.pan += ui.input(|i| i.pointer.delta());
            response = response.on_hover_cursor(CursorIcon::Grabbing);
        } else if response.hovered() && !pointer_over_hud {
            response = response.on_hover_cursor(CursorIcon::Grab);
        }

        if response.hovered() && !pointer_over_hud {
            let (zoom_delta, scroll_y) =
                ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
            let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
                zoom_delta
            } else if scroll_y.abs() > 0.01_f32 {
                (scroll_y * 0.0028_f32).exp()
            } else {
                1.0_f32
            };
            if (factor - 1.0_f32).abs() > 1e-4_f32 {
                let prev = self.zoom;
                let next = (prev * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                if let Some(cursor) = response.hover_pos() {
                    let anchor = cursor - canvas_rect.center();
                    let ratio = next / prev.max(1e-4_f32);
                    self.pan = anchor * (1.0_f32 - ratio) + self.pan * ratio;
                }
                self.fit_mode = false;
                self.zoom = next;
            }
        }

        if response.double_clicked() && !press_in_hud && !pointer_over_hud {
            self.reset_view();
        }

        if self.fit_mode {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }

        let bounds = self.doc.bounds;
        let mut xf = CamViewport::compute(bounds, canvas_rect, self.zoom, self.pan, FIT_PAD_PX);
        if !self.fit_mode && bounds.valid {
            let max_pan_x = ((bounds.width() * xf.scale) as f32 * 0.72
                + canvas_rect.width() * 0.42)
                .max(120.0_f32);
            let max_pan_y = ((bounds.height() * xf.scale) as f32 * 0.72
                + canvas_rect.height() * 0.42)
                .max(120.0_f32);
            let clamped = Vec2::new(
                self.pan.x.clamp(-max_pan_x, max_pan_x),
                self.pan.y.clamp(-max_pan_y, max_pan_y),
            );
            if clamped != self.pan {
                self.pan = clamped;
                xf = CamViewport::compute(bounds, canvas_rect, self.zoom, self.pan, FIT_PAD_PX);
            }
        }

        self.cursor_world = if pointer_over_hud {
            None
        } else {
            response.hover_pos().map(|hp| xf.to_world(hp))
        };

        let safe = super::shell::hud_safe_zones(ui.ctx());
        let br_reserve = if safe.bottom_right_width > 0.0_f32 {
            safe.bottom_right_width + 8.0_f32
        } else {
            0.0_f32
        };
        let painter = ui.painter_at(canvas_rect);
        let scale_rect = self.paint_canvas(&painter, canvas_rect, &xf, gt, br_reserve);
        self.prev_scale_rect = scale_rect;

        // Unified floating bottom-center glass HUD pill:
        // `[−] 100% [+] [Fit] | [Grid] [Polarity]` matching kicad/canvas.rs & visual.rs
        if canvas_rect.width() >= 180.0_f32 && canvas_rect.height() >= 68.0_f32 {
            let dock_h = 26.0_f32;
            let left_floor = scale_rect
                .map(|r| r.right() + 8.0_f32)
                .unwrap_or(canvas_rect.left() + HUD_INSET);
            let bottom_row_right = canvas_rect.right() - HUD_INSET - br_reserve;
            let full_right = canvas_rect.right() - HUD_INSET;
            let prev_w = self.prev_hud_rect.map(|r| r.width());
            let max_avail_w = (full_right - canvas_rect.left() - HUD_INSET).max(120.0_f32);
            let dock_w = prev_w.unwrap_or(238.0_f32).min(max_avail_w);
            let ideal_left = canvas_rect.center().x - dock_w * 0.5_f32;
            // If scale bar + dock + bottom-right pill all fit on one line, place on bottom row;
            // otherwise float cleanly onto row 2 clear of both the scale bar and bottom-right pill.
            let fits_same_row = left_floor + dock_w <= bottom_row_right + 1.0_f32;
            let (dock_left, dock_bottom, dock_max_right) = if fits_same_row {
                let right_limit = bottom_row_right.max(canvas_rect.left() + HUD_INSET + 80.0_f32);
                let l = ideal_left
                    .max(left_floor)
                    .min((right_limit - dock_w).max(canvas_rect.left() + HUD_INSET));
                (l, canvas_rect.bottom() - HUD_INSET, right_limit.max(l + 80.0_f32))
            } else {
                let l = ideal_left.clamp(
                    canvas_rect.left() + HUD_INSET,
                    (full_right - dock_w).max(canvas_rect.left() + HUD_INSET),
                );
                let above_scale = scale_rect
                    .map(|r| r.top() - 6.0_f32)
                    .unwrap_or(canvas_rect.bottom() - HUD_INSET);
                let above_info = if safe.bottom_right_height > 0.0_f32 {
                    canvas_rect.bottom() - HUD_INSET - safe.bottom_right_height - 6.0_f32
                } else {
                    canvas_rect.bottom() - HUD_INSET
                };
                let lifted = above_scale
                    .min(above_info)
                    .max(canvas_rect.top() + HUD_INSET + dock_h);
                (l, lifted, full_right.max(l + 80.0_f32))
            };
            let dock_max = Rect::from_min_max(
                Pos2::new(dock_left, dock_bottom - dock_h),
                Pos2::new(dock_max_right, dock_bottom),
            );

            let zoom_pct = (self.zoom * 100.0_f32).round().max(1.0_f32) as u32;
            let is_fit = self.fit_mode && self.pan.length_sq() < 4.0_f32;
            let mut hud_changed = false;

            let hud_resp = ui.scope_builder(
                UiBuilder::new()
                    .id_salt("gerber-canvas-hud")
                    .max_rect(dock_max)
                    .layout(egui::Layout::left_to_right(Align::Center)),
                |ui| {
                    ui.set_clip_rect(canvas_rect.intersect(ui.clip_rect()));
                    {
                        let w = &mut ui.visuals_mut().widgets;
                        w.hovered.weak_bg_fill = gt.hud_hover_bg;
                        w.hovered.bg_fill = gt.hud_hover_bg;
                        w.hovered.bg_stroke = Stroke::NONE;
                        w.active.weak_bg_fill = gt.hud_active_bg;
                        w.active.bg_fill = gt.hud_active_bg;
                        w.active.bg_stroke = Stroke::NONE;
                    }
                    egui::Frame::new()
                        .fill(gt.hud_bg)
                        .stroke(Stroke::new(0.95_f32, gt.hud_border))
                        .corner_radius(CornerRadius::same(13))
                        .inner_margin(Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.set_height(22.0_f32);
                            ui.spacing_mut().item_spacing = Vec2::new(2.0_f32, 0.0_f32);
                            ui.spacing_mut().button_padding = Vec2::new(5.0_f32, 1.0_f32);
                            ui.spacing_mut().interact_size = Vec2::new(18.0_f32, 20.0_f32);

                            if gerber_hud_btn(ui, "−", gt.hud_text, false, gt.hud_active_bg, true)
                                .on_hover_text("Zoom out (-)")
                                .clicked()
                            {
                                self.step_zoom(1.0_f32 / 1.25_f32);
                                hud_changed = true;
                            }
                            let zoom_lbl = format!("{zoom_pct}%");
                            if gerber_hud_btn(
                                ui,
                                &zoom_lbl,
                                if is_fit { gt.hud_muted } else { gt.hud_text },
                                false,
                                gt.hud_active_bg,
                                true,
                            )
                            .on_hover_text("Click to fit layer to canvas (0)")
                            .clicked()
                            {
                                self.reset_view();
                                hud_changed = true;
                            }
                            if gerber_hud_btn(ui, "+", gt.hud_text, false, gt.hud_active_bg, true)
                                .on_hover_text("Zoom in (+)")
                                .clicked()
                            {
                                self.step_zoom(1.25_f32);
                                hud_changed = true;
                            }
                            if gerber_hud_btn(
                                ui,
                                "Fit",
                                if is_fit { gt.hud_accent } else { gt.hud_text },
                                is_fit,
                                gt.hud_active_bg,
                                false,
                            )
                            .on_hover_text("Reset zoom and center layer (double-click or 0)")
                            .clicked()
                            {
                                self.reset_view();
                                hud_changed = true;
                            }

                            gerber_hud_sep(ui, gt.hud_border);

                            if gerber_hud_btn(
                                ui,
                                "Grid",
                                if self.show_grid {
                                    gt.hud_accent
                                } else {
                                    gt.hud_muted
                                },
                                self.show_grid,
                                gt.hud_active_bg,
                                false,
                            )
                            .on_hover_text("Toggle metric reference grid (G)")
                            .clicked()
                            {
                                self.show_grid = !self.show_grid;
                                hud_changed = true;
                            }
                            let pol_label = if self.invert_polarity {
                                "Polarity −"
                            } else {
                                "Polarity"
                            };
                            if gerber_hud_btn(
                                ui,
                                pol_label,
                                if self.invert_polarity {
                                    gt.hud_accent
                                } else {
                                    gt.hud_muted
                                },
                                self.invert_polarity,
                                gt.hud_active_bg,
                                false,
                            )
                            .on_hover_text("Invert Gerber polarity (positive / negative plane) (P)")
                            .clicked()
                            {
                                self.invert_polarity = !self.invert_polarity;
                                hud_changed = true;
                            }
                        })
                        .response
                        .rect
                },
            );

            let actual_rect = hud_resp.inner;
            let width_shifted = prev_w.is_none_or(|w| (w - actual_rect.width()).abs() > 0.5_f32);
            self.prev_hud_rect = Some(actual_rect);
            if hud_changed || width_shifted {
                ui.ctx().request_repaint();
            }
        } else {
            self.prev_hud_rect = None;
        }
    }
}

// ============================================================================
// Vector Painting Helpers
// ============================================================================

fn paint_gerber_prim(
    painter: &egui::Painter,
    xf: &CamViewport,
    prim: &GerberPrim,
    dark_col: Color32,
    clear_col: Color32,
) {
    match prim {
        GerberPrim::Stroke {
            pts,
            width,
            polarity,
            round_cap,
            bbox,
        } => {
            if pts.is_empty() || (bbox.valid && !bbox.intersects(xf.visible_world)) {
                return;
            }
            let color = match polarity {
                Polarity::Dark => dark_col,
                Polarity::Clear => clear_col,
            };
            let w_px = xf.len_px(*width).max(1.15_f32);
            if pts.len() == 1 {
                let c = xf.to_screen(pts[0]);
                painter.circle_filled(c, (w_px * 0.5).max(1.25_f32), color);
                return;
            }
            if pts.len() == 2 {
                let a = xf.to_screen(pts[0]);
                let b = xf.to_screen(pts[1]);
                if (a - b).length_sq() < 0.01_f32 {
                    painter.circle_filled(a, (w_px * 0.5).max(1.25_f32), color);
                } else {
                    painter.line_segment([a, b], Stroke::new(w_px, color));
                    if *round_cap && w_px >= 2.5_f32 && color.a() >= 250 {
                        let r = w_px * 0.5;
                        painter.circle_filled(a, r, color);
                        painter.circle_filled(b, r, color);
                    }
                }
                return;
            }
            let screen_pts: Vec<Pos2> = pts.iter().map(|p| xf.to_screen(*p)).collect();
            let first = screen_pts[0];
            let last = screen_pts[screen_pts.len() - 1];
            painter.add(Shape::line(screen_pts, Stroke::new(w_px, color)));
            if *round_cap && w_px >= 2.5_f32 && color.a() >= 250 {
                let r = w_px * 0.5;
                painter.circle_filled(first, r, color);
                painter.circle_filled(last, r, color);
            }
        }
        GerberPrim::Flash {
            pos,
            aperture,
            polarity,
            bbox,
        } => {
            if bbox.valid && !bbox.intersects(xf.visible_world) {
                return;
            }
            let color = match polarity {
                Polarity::Dark => dark_col,
                Polarity::Clear => clear_col,
            };
            let c = xf.to_screen(*pos);
            let hole = match *aperture {
                Aperture::Circle { diameter, hole } => {
                    let r_px = (xf.len_px(diameter) * 0.5).max(1.25_f32);
                    painter.circle_filled(c, r_px, color);
                    hole
                }
                Aperture::Rect {
                    width,
                    height,
                    hole,
                } => {
                    let w_px = xf.len_px(width).max(2.0_f32);
                    let h_px = xf.len_px(height).max(2.0_f32);
                    painter.rect_filled(
                        Rect::from_center_size(c, Vec2::new(w_px, h_px)),
                        CornerRadius::ZERO,
                        color,
                    );
                    hole
                }
                Aperture::Obround {
                    width,
                    height,
                    hole,
                } => {
                    let w_px = xf.len_px(width).max(2.0_f32);
                    let h_px = xf.len_px(height).max(2.0_f32);
                    let r_px = (w_px.min(h_px) * 0.5).min(255.0_f32);
                    painter.rect_filled(
                        Rect::from_center_size(c, Vec2::new(w_px, h_px)),
                        CornerRadius::same(r_px.round() as u8),
                        color,
                    );
                    hole
                }
                Aperture::Polygon {
                    outer_diam,
                    vertices,
                    rotation_deg,
                    hole,
                } => {
                    let r_mm = (outer_diam * 0.5).max(1e-4);
                    let n = vertices.clamp(3, 64);
                    let base_rad = rotation_deg.to_radians();
                    let mut poly = Vec::with_capacity(n);
                    for k in 0..n {
                        let ang = base_rad + TAU * (k as f64 / n as f64);
                        let (sin, cos) = ang.sin_cos();
                        poly.push(xf.to_screen([pos[0] + r_mm * cos, pos[1] + r_mm * sin]));
                    }
                    painter.add(Shape::convex_polygon(poly, color, Stroke::NONE));
                    hole
                }
            };

            if hole > 0.0 && *polarity == Polarity::Dark {
                let hr_px = xf.len_px(hole) * 0.5;
                if hr_px >= 0.75_f32 {
                    painter.circle_filled(c, hr_px, clear_col);
                }
            }
        }
        GerberPrim::Region {
            verts,
            tris,
            polarity,
            bbox,
        } => {
            if verts.len() < 3 || (bbox.valid && !bbox.intersects(xf.visible_world)) {
                return;
            }
            let color = match polarity {
                Polarity::Dark => dark_col,
                Polarity::Clear => clear_col,
            };
            if !tris.is_empty() {
                paint_triangulated_region(painter, xf, verts, tris, color);
            } else {
                let mut pts: Vec<Pos2> = verts.iter().map(|p| xf.to_screen(*p)).collect();
                pts.push(pts[0]);
                painter.add(Shape::line(pts, Stroke::new(1.1_f32, color)));
            }
        }
    }
}

fn paint_triangulated_region(
    painter: &egui::Painter,
    xf: &CamViewport,
    verts: &[[f64; 2]],
    tris: &[[u32; 3]],
    color: Color32,
) {
    if verts.len() < 3 || tris.is_empty() || color.a() == 0 {
        return;
    }
    let clip = painter.clip_rect();
    let n = verts.len() as u32;
    let mut screen_pts = Vec::with_capacity(verts.len());
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for pt in verts {
        let sp = xf.to_screen(*pt);
        min_x = min_x.min(sp.x);
        min_y = min_y.min(sp.y);
        max_x = max_x.max(sp.x);
        max_y = max_y.max(sp.y);
        screen_pts.push(sp);
    }
    if max_x < clip.min.x || min_x > clip.max.x || max_y < clip.min.y || min_y > clip.max.y {
        return;
    }

    let mut mesh = egui::Mesh::with_texture(TextureId::default());
    let fully_inside = min_x >= clip.min.x
        && max_x <= clip.max.x
        && min_y >= clip.min.y
        && max_y <= clip.max.y;
    if fully_inside || tris.len() <= 64 {
        mesh.vertices.reserve(screen_pts.len());
        for sp in screen_pts {
            mesh.colored_vertex(sp, color);
        }
        mesh.indices.reserve(tris.len() * 3);
        for tri in tris {
            if tri[0] < n && tri[1] < n && tri[2] < n {
                mesh.add_triangle(tri[0], tri[1], tri[2]);
            }
        }
    } else {
        let mut remap = vec![u32::MAX; verts.len()];
        for tri in tris {
            let (i0, i1, i2) = (tri[0], tri[1], tri[2]);
            if i0 >= n || i1 >= n || i2 >= n {
                continue;
            }
            let p0 = screen_pts[i0 as usize];
            let p1 = screen_pts[i1 as usize];
            let p2 = screen_pts[i2 as usize];
            if p0.x.max(p1.x).max(p2.x) < clip.min.x
                || p0.x.min(p1.x).min(p2.x) > clip.max.x
                || p0.y.max(p1.y).max(p2.y) < clip.min.y
                || p0.y.min(p1.y).min(p2.y) > clip.max.y
            {
                continue;
            }
            let mut map_vert = |orig: u32, sp: Pos2| -> u32 {
                let slot = &mut remap[orig as usize];
                if *slot == u32::MAX {
                    let next = mesh.vertices.len() as u32;
                    mesh.colored_vertex(sp, color);
                    *slot = next;
                }
                *slot
            };
            let m0 = map_vert(i0, p0);
            let m1 = map_vert(i1, p1);
            let m2 = map_vert(i2, p2);
            mesh.add_triangle(m0, m1, m2);
        }
    }
    if !mesh.indices.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
}

fn paint_drill_hit(
    painter: &egui::Painter,
    xf: &CamViewport,
    hit: &DrillHit,
    ring_col: Color32,
    drill_core: Color32,
) {
    let r_mm = hit.diameter * 0.5;
    let bb = BBox {
        min: [hit.pos[0] - r_mm, hit.pos[1] - r_mm],
        max: [hit.pos[0] + r_mm, hit.pos[1] + r_mm],
        valid: true,
    };
    if !bb.intersects(xf.visible_world) {
        return;
    }

    let c = xf.to_screen(hit.pos);
    let r_px = xf.len_px(r_mm).max(2.5_f32);
    let ring_w = (r_px * 0.24_f32).clamp(1.4_f32, 3.0_f32);
    let inner_tint = Color32::from_rgba_unmultiplied(ring_col.r(), ring_col.g(), ring_col.b(), 44);

    painter.circle_filled(c, r_px, drill_core);
    painter.circle_filled(c, r_px, inner_tint);
    painter.circle_stroke(c, r_px, Stroke::new(ring_w, ring_col));

    if r_px >= 5.5_f32 {
        let arm = (r_px * 0.45_f32).clamp(2.5_f32, 8.0_f32);
        let cross_col =
            Color32::from_rgba_unmultiplied(ring_col.r(), ring_col.g(), ring_col.b(), 170);
        let stroke = Stroke::new(0.9_f32, cross_col);
        painter.line_segment([Pos2::new(c.x - arm, c.y), Pos2::new(c.x + arm, c.y)], stroke);
        painter.line_segment([Pos2::new(c.x, c.y - arm), Pos2::new(c.x, c.y + arm)], stroke);
    }
}

fn paint_drill_slot(
    painter: &egui::Painter,
    xf: &CamViewport,
    slot: &DrillSlot,
    ring_col: Color32,
) {
    if slot.bbox.valid && !slot.bbox.intersects(xf.visible_world) {
        return;
    }
    let a = xf.to_screen(slot.start);
    let b = xf.to_screen(slot.end);
    let d_px = xf.len_px(slot.diameter).max(5.0_f32);
    let r_px = d_px * 0.5;
    let ring_w = (r_px * 0.22_f32).clamp(1.4_f32, 3.0_f32);
    let fill_col = Color32::from_rgba_unmultiplied(ring_col.r(), ring_col.g(), ring_col.b(), 54);

    painter.line_segment([a, b], Stroke::new(d_px, fill_col));
    painter.circle_filled(a, r_px, fill_col);
    painter.circle_filled(b, r_px, fill_col);

    let dir = b - a;
    let len = dir.length();
    if len > 0.5_f32 {
        let normal = Vec2::new(-dir.y / len, dir.x / len) * r_px;
        let stroke = Stroke::new(ring_w, ring_col);
        painter.line_segment([a + normal, b + normal], stroke);
        painter.line_segment([a - normal, b - normal], stroke);
        painter.circle_stroke(a, r_px, Stroke::new(ring_w * 0.85, ring_col));
        painter.circle_stroke(b, r_px, Stroke::new(ring_w * 0.85, ring_col));
    } else {
        painter.circle_stroke(a, r_px, Stroke::new(ring_w, ring_col));
    }
}

fn paint_metric_grid(painter: &egui::Painter, rect: Rect, xf: &CamViewport, gt: GerberTheme) {
    const STEPS: [f64; 11] = [0.1, 0.25, 0.5, 1.0, 2.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0];
    let step = STEPS
        .iter()
        .copied()
        .find(|&s| s * xf.scale >= 16.0)
        .unwrap_or(100.0);
    if !step.is_finite() || step <= 0.0 {
        return;
    }
    let vis = xf.visible_world;
    if !vis.valid {
        return;
    }
    let x0 = (vis.min[0] / step).floor() as i64;
    let x1 = (vis.max[0] / step).ceil() as i64;
    let y0 = (vis.min[1] / step).floor() as i64;
    let y1 = (vis.max[1] / step).ceil() as i64;
    if (x1 - x0).abs() > 260 || (y1 - y0).abs() > 260 {
        return;
    }
    for ix in x0..=x1 {
        let wx = (ix as f64) * step;
        let sx = xf.to_screen([wx, 0.0]).x;
        let col = if ix % 5 == 0 {
            gt.grid_major
        } else {
            gt.grid_minor
        };
        painter.line_segment(
            [Pos2::new(sx, rect.top()), Pos2::new(sx, rect.bottom())],
            Stroke::new(0.7_f32, col),
        );
    }
    for iy in y0..=y1 {
        let wy = (iy as f64) * step;
        let sy = xf.to_screen([0.0, wy]).y;
        let col = if iy % 5 == 0 {
            gt.grid_major
        } else {
            gt.grid_minor
        };
        painter.line_segment(
            [Pos2::new(rect.left(), sy), Pos2::new(rect.right(), sy)],
            Stroke::new(0.7_f32, col),
        );
    }
}

fn paint_layer_badge_hud(
    painter: &egui::Painter,
    rect: Rect,
    doc: &CamDoc,
    swatch_col: Color32,
    gt: GerberTheme,
) {
    if rect.width() < 160.0_f32 || rect.height() < 72.0_f32 {
        return;
    }
    let mut text = doc.role.label().to_owned();
    if doc.bounds.valid && rect.width() >= 280.0_f32 {
        text.push_str(&format!(
            " · {:.1}×{:.1} mm",
            doc.bounds.width(),
            doc.bounds.height()
        ));
    }
    if doc.capped {
        text.push_str(" · Capped");
    }
    let galley = painter.layout_no_wrap(text, FontId::monospace(10.5_f32), gt.hud_text);
    let pad_x = 9.0_f32;
    let pad_y = 4.0_f32;
    let dot_space = 13.0_f32;
    let max_w = (rect.width() - HUD_INSET * 2.0_f32).max(60.0_f32);
    let pill_w = (pad_x * 2.0_f32 + dot_space + galley.size().x).min(max_w);
    let pill_h = (galley.size().y + pad_y * 2.0_f32).max(22.0_f32);
    let pill_rect = Rect::from_min_size(
        Pos2::new(rect.left() + HUD_INSET, rect.top() + HUD_INSET),
        Vec2::new(pill_w, pill_h),
    );
    painter.rect(
        pill_rect,
        CornerRadius::same(11),
        gt.hud_bg,
        Stroke::new(0.85_f32, gt.hud_border),
        StrokeKind::Inside,
    );
    let dot_c = Pos2::new(pill_rect.left() + pad_x + 3.5_f32, pill_rect.center().y);
    painter.circle_filled(dot_c, 3.8_f32, swatch_col.to_opaque());
    let text_pos = Pos2::new(
        pill_rect.left() + pad_x + dot_space,
        pill_rect.center().y - galley.size().y * 0.5_f32,
    );
    painter.galley(text_pos, galley, gt.hud_text);
}

fn paint_scale_and_cursor_hud(
    painter: &egui::Painter,
    rect: Rect,
    xf: &CamViewport,
    cursor_world: Option<[f64; 2]>,
    gt: GerberTheme,
    br_reserve: f32,
) -> Option<Rect> {
    let (step_mm, bar_px) = nice_scale_bar_mm(xf.scale)?;
    let label = format_scale_mm(step_mm);
    let zero_g = painter.layout_no_wrap("0".to_owned(), FontId::monospace(9.5_f32), gt.hud_muted);
    let lbl_g = painter.layout_no_wrap(label, FontId::monospace(10.0_f32), gt.hud_text);
    let coord_g = cursor_world.map(|cw| {
        painter.layout_no_wrap(
            format!("X {:.2}  Y {:.2} mm", cw[0], cw[1]),
            FontId::monospace(9.8_f32),
            gt.hud_muted,
        )
    });

    let pad_x = 8.0_f32;
    let pad_y = 4.5_f32;
    let bar_section_w = bar_px.max(zero_g.size().x + lbl_g.size().x + 12.0_f32);
    let coord_w = coord_g.as_ref().map(|g| g.size().x + 12.0_f32).unwrap_or(0.0);
    let avail_bottom_w = (rect.width() - HUD_INSET * 2.0 - br_reserve - 6.0_f32).max(0.0_f32);
    let show_coord = bar_section_w + coord_w + pad_x * 2.0 < avail_bottom_w
        && bar_section_w + coord_w + pad_x * 2.0 + HUD_INSET * 2.0 < rect.width() * 0.44;
    let box_w = bar_section_w + (if show_coord { coord_w } else { 0.0 }) + pad_x * 2.0;
    let box_h = lbl_g.size().y + 10.5_f32 + pad_y * 2.0;

    if box_w > avail_bottom_w || box_h + HUD_INSET * 2.0 >= rect.height() {
        return None;
    }

    let sb_rect = Rect::from_min_size(
        Pos2::new(rect.left() + HUD_INSET, rect.bottom() - HUD_INSET - box_h),
        Vec2::new(box_w, box_h),
    );
    painter.rect(
        sb_rect,
        CornerRadius::same(7),
        gt.hud_bg,
        Stroke::new(0.85_f32, gt.hud_border),
        StrokeKind::Inside,
    );

    let x0 = sb_rect.left() + pad_x;
    let x1 = x0 + bar_px;
    let xm = (x0 + x1) * 0.5;
    let ly = sb_rect.top() + pad_y;
    painter.galley(Pos2::new(x0, ly), zero_g, gt.hud_muted);
    painter.galley(
        Pos2::new((x1 - lbl_g.size().x).max(x0 + 12.0_f32), ly),
        lbl_g,
        gt.hud_text,
    );

    let bt = sb_rect.bottom() - pad_y - 4.5_f32;
    let bb = sb_rect.bottom() - pad_y - 1.5_f32;
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(x0, bt), Pos2::new(xm, bb)),
        CornerRadius::ZERO,
        gt.scale_fill_a,
    );
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(xm, bt), Pos2::new(x1, bb)),
        CornerRadius::ZERO,
        gt.scale_fill_b,
    );
    painter.rect_stroke(
        Rect::from_min_max(Pos2::new(x0, bt), Pos2::new(x1, bb)),
        CornerRadius::ZERO,
        Stroke::new(0.8_f32, gt.hud_text),
        StrokeKind::Outside,
    );
    let tick = Stroke::new(1.0_f32, gt.hud_text);
    painter.line_segment([Pos2::new(x0, bt - 2.5), Pos2::new(x0, bb + 1.5)], tick);
    painter.line_segment(
        [Pos2::new(xm, bt - 1.5), Pos2::new(xm, bb + 0.5)],
        Stroke::new(0.85_f32, gt.hud_muted),
    );
    painter.line_segment([Pos2::new(x1, bt - 2.5), Pos2::new(x1, bb + 1.5)], tick);

    if show_coord {
        if let Some(cg) = coord_g {
            let cx = x0 + bar_section_w + 10.0_f32;
            let cy = sb_rect.center().y - cg.size().y * 0.5;
            painter.galley(Pos2::new(cx, cy), cg, gt.hud_muted);
        }
    }
    Some(sb_rect)
}

fn nice_scale_bar_mm(px_per_mm: f64) -> Option<(f64, f32)> {
    if !px_per_mm.is_finite() || px_per_mm <= 0.0 {
        return None;
    }
    const STEPS: [f64; 14] = [
        0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 500.0,
    ];
    let mut best: Option<(f64, f32)> = None;
    for &mm in &STEPS {
        let px = (mm * px_per_mm) as f32;
        if (56.0_f32..=138.0_f32).contains(&px) {
            best = Some((mm, px));
        }
    }
    if best.is_some() {
        return best;
    }
    STEPS
        .iter()
        .map(|&mm| (mm, (mm * px_per_mm) as f32))
        .filter(|&(_, px)| (28.0_f32..=180.0_f32).contains(&px))
        .min_by(|a, b| (a.1 - 88.0_f32).abs().total_cmp(&(b.1 - 88.0_f32).abs()))
}

fn format_scale_mm(mm: f64) -> String {
    if mm >= 1.0 && (mm - mm.round()).abs() < 1e-6 {
        format!("{mm:.0} mm")
    } else if mm >= 0.1 {
        format!("{mm:.1} mm")
    } else {
        format!("{mm:.2} mm")
    }
}

fn gerber_hud_btn(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    active: bool,
    active_bg: Color32,
    mono: bool,
) -> egui::Response {
    let mut rt = RichText::new(label).size(11.0_f32).color(color);
    if mono {
        rt = rt.monospace();
    }
    ui.add(
        egui::Button::new(rt)
            .fill(if active {
                active_bg
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(18.0_f32, 20.0_f32)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

fn gerber_hud_sep(ui: &mut Ui, border: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(5.0_f32, 16.0_f32), Sense::hover());
    if ui.is_rect_visible(rect) {
        let x = rect.center().x;
        ui.painter().line_segment(
            [
                Pos2::new(x, rect.top() + 2.5_f32),
                Pos2::new(x, rect.bottom() - 2.5_f32),
            ],
            Stroke::new(1.0_f32, border.gamma_multiply(0.75_f32)),
        );
    }
}

fn plural_count(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {plural}")
    }
}
