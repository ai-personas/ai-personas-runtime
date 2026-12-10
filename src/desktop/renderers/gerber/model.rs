//! Gerber / Excellon intermediate representation (IR), shared parser limits,
//! format dispatch, and PCB layer role classification.

use eframe::egui::Color32;

use super::super::kicad::geom::BBox;
use super::super::FileProbe;
use super::parse_excellon::parse_excellon;
use super::parse_gerber::parse_gerber;

pub(super) const MAX_PRIMITIVES: usize = 50_000;
pub(super) const MAX_TOTAL_POINTS: usize = 150_000;
pub(super) const MAX_REGION_VERTS: usize = 4_096;

// Role-aware PCB badge fallback tokens (used for metadata chips)
const COLOR_TOP_COPPER: Color32 = Color32::from_rgb(0xC8, 0x75, 0x33);
const COLOR_BOT_COPPER: Color32 = Color32::from_rgb(0x3B, 0x82, 0xC4);
const COLOR_INNER_COPPER: Color32 = Color32::from_rgb(0xD4, 0xA3, 0x4A);
const COLOR_MASK_BADGE: Color32 = Color32::from_rgb(0x22, 0x8B, 0x5B);
const COLOR_SILK: Color32 = Color32::from_rgb(0x8C, 0x87, 0x7A);
const COLOR_PASTE: Color32 = Color32::from_rgb(0x6E, 0x7D, 0x8C);
const COLOR_EDGE: Color32 = Color32::from_rgb(0xE6, 0xA8, 0x35);
const COLOR_DRILL_PTH: Color32 = Color32::from_rgb(0xD9, 0x53, 0x4F);
const COLOR_DRILL_NPTH: Color32 = Color32::from_rgb(0xE8, 0x9B, 0x3C);

// ============================================================================
// Data Model
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CamKind {
    Gerber,
    Excellon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Units {
    Millimeters,
    Inches,
}

impl Units {
    pub(super) fn short_label(self) -> &'static str {
        match self {
            Self::Millimeters => "mm",
            Self::Inches => "in",
        }
    }

    pub(super) fn to_mm_scale(self) -> f64 {
        match self {
            Self::Millimeters => 1.0,
            Self::Inches => 25.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Polarity {
    Dark,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LayerRole {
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
    pub(super) fn label(self) -> &'static str {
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

    pub(super) fn badge_color(self) -> Color32 {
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
pub(super) enum Aperture {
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
    pub(super) fn stroke_width(self) -> f64 {
        match self {
            Self::Circle { diameter, .. } => diameter,
            Self::Rect { width, height, .. } | Self::Obround { width, height, .. } => {
                width.max(height)
            }
            Self::Polygon { outer_diam, .. } => outer_diam,
        }
    }

    pub(super) fn half_extents(self) -> [f64; 2] {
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

    pub(super) fn round_cap(self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Obround { .. })
    }
}

#[derive(Clone, Debug)]
pub(super) enum GerberPrim {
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
pub(super) struct DrillHit {
    pub(super) pos: [f64; 2],
    pub(super) diameter: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DrillSlot {
    pub(super) start: [f64; 2],
    pub(super) end: [f64; 2],
    pub(super) diameter: f64,
    pub(super) bbox: BBox,
}

pub(super) struct CamDoc {
    pub(super) filename: String,
    pub(super) kind: CamKind,
    pub(super) role: LayerRole,
    pub(super) units: Units,
    pub(super) bounds: BBox,
    pub(super) aperture_or_tool_count: usize,
    pub(super) draw_count: usize,
    pub(super) flash_count: usize,
    pub(super) region_count: usize,
    pub(super) hit_count: usize,
    pub(super) slot_count: usize,
    pub(super) capped: bool,
    pub(super) gerber_prims: Vec<GerberPrim>,
    pub(super) drill_hits: Vec<DrillHit>,
    pub(super) drill_slots: Vec<DrillSlot>,
}

// ============================================================================
// Format Dispatch & Layer Role Classification
// ============================================================================

pub(super) fn parse_cam_document(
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

pub(super) fn detect_layer_role(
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
        _ if super::super::probe::is_numbered_gerber_ext(&lower_ext) => {
            return LayerRole::InnerCopper
        }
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
