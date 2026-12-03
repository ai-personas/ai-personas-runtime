//! Color palettes for KiCad PCB layers, schematic sheets, and semantic diffs.
//!
//! PCB layer colors are harmonized with the studio's CAM Gerber overlay in
//! `desktop::neural::delivery_desk::cam`.

use eframe::egui::Color32;

#[allow(dead_code)]
pub const PCB_BG: Color32 = Color32::from_rgb(16, 25, 31);
#[allow(dead_code)]
pub const PCB_SUBSTRATE: Color32 = Color32::from_rgb(22, 34, 40);

#[allow(dead_code)]
pub const DIFF_ADDED: Color32 = Color32::from_rgb(76, 209, 128);
#[allow(dead_code)]
pub const DIFF_REMOVED: Color32 = Color32::from_rgb(236, 98, 96);
#[allow(dead_code)]
pub const DIFF_MODIFIED: Color32 = Color32::from_rgb(244, 192, 76);
#[allow(dead_code)]
pub const DIFF_UNCHANGED_ALPHA: f32 = 0.28;

const INNER_COPPER_PALETTE: [[u8; 3]; 4] = [
    [224, 188, 92],
    [118, 206, 166],
    [136, 172, 238],
    [232, 138, 174],
];

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerStyle {
    pub color: Color32,
    pub z_order: u8,
    pub default_visible: bool,
    pub short_label: &'static str,
}

#[allow(dead_code)]
pub fn pcb_layer_style(layer: &str) -> LayerStyle {
    if let Some(inner_num) = parse_inner_copper(layer) {
        let [r, g, b] = INNER_COPPER_PALETTE[(inner_num.saturating_sub(1)) % INNER_COPPER_PALETTE.len()];
        let z = 55u8.saturating_sub(inner_num.min(30) as u8);
        return LayerStyle {
            color: Color32::from_rgb(r, g, b),
            z_order: z,
            default_visible: true,
            short_label: "Inner Copper",
        };
    }

    match layer {
        "F.Cu" => LayerStyle {
            color: Color32::from_rgb(245, 148, 96),
            z_order: 60,
            default_visible: true,
            short_label: "Top Copper",
        },
        "B.Cu" => LayerStyle {
            color: Color32::from_rgb(84, 198, 224),
            z_order: 20,
            default_visible: true,
            short_label: "Bottom Copper",
        },
        "*.Cu" => LayerStyle {
            color: Color32::from_rgb(245, 148, 96),
            z_order: 62,
            default_visible: true,
            short_label: "All Copper",
        },
        "F.SilkS" | "F.Silkscreen" => LayerStyle {
            color: Color32::from_rgb(246, 214, 106),
            z_order: 75,
            default_visible: true,
            short_label: "Top Silk",
        },
        "B.SilkS" | "B.Silkscreen" => LayerStyle {
            color: Color32::from_rgb(208, 224, 138),
            z_order: 70,
            default_visible: true,
            short_label: "Bottom Silk",
        },
        "Edge.Cuts" => LayerStyle {
            color: Color32::from_rgb(202, 218, 234),
            z_order: 85,
            default_visible: true,
            short_label: "Board Outline",
        },
        "F.Mask" => LayerStyle {
            color: Color32::from_rgb(126, 204, 122),
            z_order: 65,
            default_visible: false,
            short_label: "Top Mask",
        },
        "B.Mask" => LayerStyle {
            color: Color32::from_rgb(178, 146, 228),
            z_order: 10,
            default_visible: false,
            short_label: "Bottom Mask",
        },
        "*.Mask" => LayerStyle {
            color: Color32::from_rgb(139, 204, 119),
            z_order: 65,
            default_visible: false,
            short_label: "Soldermask",
        },
        "F.Paste" => LayerStyle {
            color: Color32::from_rgb(238, 122, 144),
            z_order: 66,
            default_visible: false,
            short_label: "Top Paste",
        },
        "B.Paste" => LayerStyle {
            color: Color32::from_rgb(126, 176, 238),
            z_order: 11,
            default_visible: false,
            short_label: "Bottom Paste",
        },
        "F.CrtYd" => LayerStyle {
            color: Color32::from_rgb(166, 138, 214),
            z_order: 4,
            default_visible: false,
            short_label: "Top Courtyard",
        },
        "B.CrtYd" => LayerStyle {
            color: Color32::from_rgb(124, 142, 196),
            z_order: 3,
            default_visible: false,
            short_label: "Bottom Courtyard",
        },
        "F.Fab" => LayerStyle {
            color: Color32::from_rgb(156, 170, 186),
            z_order: 2,
            default_visible: false,
            short_label: "Top Fab",
        },
        "B.Fab" => LayerStyle {
            color: Color32::from_rgb(112, 128, 146),
            z_order: 1,
            default_visible: false,
            short_label: "Bottom Fab",
        },
        "F.Adhes" => LayerStyle {
            color: Color32::from_rgb(196, 142, 180),
            z_order: 6,
            default_visible: false,
            short_label: "Top Adhesive",
        },
        "B.Adhes" => LayerStyle {
            color: Color32::from_rgb(142, 166, 196),
            z_order: 5,
            default_visible: false,
            short_label: "Bottom Adhesive",
        },
        "Dwgs.User" | "User.Drawings" => LayerStyle {
            color: Color32::from_rgb(168, 190, 208),
            z_order: 7,
            default_visible: false,
            short_label: "Drawings",
        },
        "Cmts.User" | "User.Comments" => LayerStyle {
            color: Color32::from_rgb(150, 182, 168),
            z_order: 8,
            default_visible: false,
            short_label: "Comments",
        },
        "Eco1.User" | "User.Eco1" => LayerStyle {
            color: Color32::from_rgb(186, 178, 132),
            z_order: 9,
            default_visible: false,
            short_label: "ECO 1",
        },
        "Eco2.User" | "User.Eco2" => LayerStyle {
            color: Color32::from_rgb(164, 152, 188),
            z_order: 9,
            default_visible: false,
            short_label: "ECO 2",
        },
        "Margin" => LayerStyle {
            color: Color32::from_rgb(218, 158, 214),
            z_order: 80,
            default_visible: false,
            short_label: "Margin",
        },
        _ if layer.ends_with(".CrtYd") => LayerStyle {
            color: Color32::from_rgb(148, 140, 204),
            z_order: 3,
            default_visible: false,
            short_label: "Courtyard",
        },
        _ if layer.ends_with(".Fab") => LayerStyle {
            color: Color32::from_rgb(138, 152, 168),
            z_order: 1,
            default_visible: false,
            short_label: "Fabrication",
        },
        _ => LayerStyle {
            color: Color32::from_rgb(152, 168, 182),
            z_order: 5,
            default_visible: false,
            short_label: "User Layer",
        },
    }
}

fn parse_inner_copper(layer: &str) -> Option<usize> {
    let rest = layer.strip_prefix("In")?.strip_suffix(".Cu")?;
    let n = rest.parse::<usize>().ok()?;
    (1..=30).contains(&n).then_some(n)
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct SchPalette {
    pub bg: Color32,
    pub paper_border: Color32,
    pub grid: Color32,
    pub wire: Color32,
    pub bus: Color32,
    pub symbol_stroke: Color32,
    pub symbol_fill: Color32,
    pub pin: Color32,
    pub junction: Color32,
    pub no_connect: Color32,
    pub label_local: Color32,
    pub label_global: Color32,
    pub label_hier: Color32,
    pub sheet_stroke: Color32,
    pub sheet_fill: Color32,
    pub refdes: Color32,
    pub value: Color32,
    pub note_text: Color32,
}

#[allow(dead_code)]
impl SchPalette {
    pub fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                bg: Color32::from_rgb(20, 25, 31),
                paper_border: Color32::from_rgb(68, 82, 96),
                grid: Color32::from_rgb(34, 42, 52),
                wire: Color32::from_rgb(92, 204, 134),
                bus: Color32::from_rgb(104, 168, 240),
                symbol_stroke: Color32::from_rgb(232, 122, 108),
                symbol_fill: Color32::from_rgba_unmultiplied(238, 210, 124, 30),
                pin: Color32::from_rgb(236, 136, 118),
                junction: Color32::from_rgb(92, 204, 134),
                no_connect: Color32::from_rgb(112, 174, 242),
                label_local: Color32::from_rgb(226, 232, 238),
                label_global: Color32::from_rgb(242, 134, 124),
                label_hier: Color32::from_rgb(240, 198, 102),
                sheet_stroke: Color32::from_rgb(196, 134, 224),
                sheet_fill: Color32::from_rgba_unmultiplied(196, 134, 224, 28),
                refdes: Color32::from_rgb(112, 214, 218),
                value: Color32::from_rgb(168, 192, 216),
                note_text: Color32::from_rgb(184, 194, 206),
            }
        } else {
            Self {
                bg: Color32::from_rgb(248, 246, 240),
                paper_border: Color32::from_rgb(168, 158, 144),
                grid: Color32::from_rgb(228, 224, 214),
                wire: Color32::from_rgb(0, 128, 48),
                bus: Color32::from_rgb(24, 72, 168),
                symbol_stroke: Color32::from_rgb(138, 28, 28),
                symbol_fill: Color32::from_rgb(252, 248, 206),
                pin: Color32::from_rgb(148, 36, 36),
                junction: Color32::from_rgb(0, 128, 48),
                no_connect: Color32::from_rgb(36, 78, 164),
                label_local: Color32::from_rgb(32, 36, 42),
                label_global: Color32::from_rgb(156, 34, 34),
                label_hier: Color32::from_rgb(154, 108, 14),
                sheet_stroke: Color32::from_rgb(122, 34, 128),
                sheet_fill: Color32::from_rgba_unmultiplied(122, 34, 128, 18),
                refdes: Color32::from_rgb(0, 102, 114),
                value: Color32::from_rgb(56, 84, 112),
                note_text: Color32::from_rgb(64, 72, 82),
            }
        }
    }
}
