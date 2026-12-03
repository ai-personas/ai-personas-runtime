//! Workspace-wide Deliveries Showcase Hub: filter, compare, quick-preview,
//! and export everything personas have formally delivered across activities.
use super::*;
use ecosystem::format_pill;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FilterMode {
    #[default]
    All,
    Checked,
    Reviewed,
    Unreviewed,
    WithOpenItems,
    CompleteClaims,
    Partial,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SortMode {
    #[default]
    Newest,
    MostFiles,
}

#[derive(Default)]
pub(super) struct Hub {
    query: String,
    activity: Option<String>,
    owner: Option<String>,
    selected_format: String,
    filter: FilterMode,
    sort: SortMode,
    page: usize,
}

impl Hub {
    fn has_active_filters(&self) -> bool {
        !self.query.trim().is_empty()
            || self.activity.is_some()
            || self.owner.is_some()
            || !self.selected_format.is_empty()
            || self.filter != FilterMode::All
    }

    fn clear_filters(&mut self) {
        self.query.clear();
        self.activity = None;
        self.owner = None;
        self.selected_format.clear();
        self.filter = FilterMode::All;
        self.page = 0;
    }
}

enum HubAction {
    OpenDelivery(String, String),
    OpenFile { delivery: String, work: String, file: String },
    OpenActivity(String),
    OpenPerson(String),
    SaveHandoff(String, String, usize),
    SaveZip(String, String),
    Feedback { reference: String, work: String, owner: String, title: String },
    ExportAll,
}

const CAM_COLOR: Color32 = Color32::from_rgb(82, 206, 152);
const EDA_COLOR: Color32 = Color32::from_rgb(238, 178, 88);
pub(super) const PEER_CONCERN_COLOR: Color32 = Color32::from_rgb(237, 133, 130);
const SIM_COLOR: Color32 = Color32::from_rgb(121, 166, 230);
const IMG_COLOR: Color32 = Color32::from_rgb(219, 134, 158);
const ZIP_COLOR: Color32 = Color32::from_rgb(230, 180, 96);
const FILE_COLOR: Color32 = Color32::from_rgb(160, 166, 172);

pub(super) fn dual_wash(p: theme::Palette, dark: bool, color: Color32) -> Color32 {
    p.panel
        .lerp_to_gamma(color, if dark { 0.16_f32 } else { 0.09_f32 })
}

pub(super) fn dual_border(p: theme::Palette, dark: bool, color: Color32) -> Color32 {
    let ink = p.ink(color);
    p.border
        .lerp_to_gamma(ink, if dark { 0.42_f32 } else { 0.34_f32 })
}

pub(super) fn folio_shadow(dark: bool) -> egui::Shadow {
    if dark {
        egui::Shadow::NONE
    } else {
        egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(10),
        }
    }
}

/// Paints crisp 4-corner blueprint registration L-brackets inset inside a folio card border.
pub(super) fn paint_blueprint_ticks(
    painter: &egui::Painter,
    rect: egui::Rect,
    border: Color32,
    ink: Color32,
) {
    if rect.width() < 32.0_f32 || rect.height() < 32.0_f32 {
        return;
    }
    let inset = 5.0_f32;
    let arm = 6.0_f32;
    let stroke = Stroke::new(1.0_f32, border.lerp_to_gamma(ink, 0.25_f32));
    let l = rect.left() + inset;
    let r = rect.right() - inset;
    let t = rect.top() + inset;
    let b = rect.bottom() - inset;
    painter.line_segment([egui::pos2(l, t), egui::pos2(l + arm, t)], stroke);
    painter.line_segment([egui::pos2(l, t), egui::pos2(l, t + arm)], stroke);
    painter.line_segment([egui::pos2(r, t), egui::pos2(r - arm, t)], stroke);
    painter.line_segment([egui::pos2(r, t), egui::pos2(r, t + arm)], stroke);
    painter.line_segment([egui::pos2(l, b), egui::pos2(l + arm, b)], stroke);
    painter.line_segment([egui::pos2(l, b), egui::pos2(l, b - arm)], stroke);
    painter.line_segment([egui::pos2(r, b), egui::pos2(r - arm, b)], stroke);
    painter.line_segment([egui::pos2(r, b), egui::pos2(r, b - arm)], stroke);
}

/// Paints a concentric vector double-circle blueprint seal medallion (`diameter` px)
/// with either a vector checkmark (verified) or exclamation mark (issue).
pub(super) fn paint_seal_medallion(
    painter: &egui::Painter,
    center: egui::Pos2,
    diameter: f32,
    color: Color32,
    p: theme::Palette,
    dark: bool,
    is_issue: bool,
) {
    let ink = p.ink(color);
    let wash = dual_wash(p, dark, color);
    let outer_r = diameter * 0.5_f32;
    let inner_r = (outer_r - 2.1_f32).max(2.5_f32);
    painter.circle_filled(center, outer_r, wash);
    painter.circle_stroke(center, outer_r, Stroke::new(1.1_f32, ink));
    painter.circle_stroke(
        center,
        inner_r,
        Stroke::new(
            0.65_f32,
            p.border
                .lerp_to_gamma(ink, if dark { 0.65_f32 } else { 0.55_f32 }),
        ),
    );
    let s = inner_r * 0.62_f32;
    if is_issue {
        painter.line_segment(
            [
                egui::pos2(center.x, center.y - s * 0.85_f32),
                egui::pos2(center.x, center.y + s * 0.16_f32),
            ],
            Stroke::new(1.45_f32, ink),
        );
        painter.circle_filled(egui::pos2(center.x, center.y + s * 0.72_f32), 0.9_f32, ink);
    } else {
        let pts = vec![
            egui::pos2(center.x - s * 0.85_f32, center.y + s * 0.05_f32),
            egui::pos2(center.x - s * 0.18_f32, center.y + s * 0.72_f32),
            egui::pos2(center.x + s * 0.92_f32, center.y - s * 0.62_f32),
        ];
        painter.add(egui::Shape::line(pts, Stroke::new(1.45_f32, ink)));
    }
}

/// Framed monospace verification stamp paired with a `14.0_f32` concentric vector medallion.
pub(super) fn verification_seal_stamp(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    is_issue: bool,
    hover: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let wash = dual_wash(p, dark, color);
    let stroke_col = p
        .border
        .lerp_to_gamma(ink, if dark { 0.58_f32 } else { 0.48_f32 });
    let medallion_d = 14.0_f32;
    let pad = egui::vec2(6.0_f32, 3.0_f32);
    let gap = 5.0_f32;
    let max_text_w =
        (ui.max_rect().width() - medallion_d - gap - pad.x * 2.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .strong()
            .extra_letter_spacing(0.6_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let text_w = galley.size().x;
    let text_h = galley.size().y;
    let size = egui::vec2(
        (pad.x * 2.0_f32 + medallion_d + gap + text_w).min(ui.max_rect().width().max(60.0_f32)),
        medallion_d.max(text_h) + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        wash,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.left() + pad.x + medallion_d * 0.5_f32, rect.center().y);
    paint_seal_medallion(ui.painter(), center, medallion_d, color, p, dark, is_issue);
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x + medallion_d + gap,
            rect.center().y - text_h * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

/// Framed monospace operator-acceptance stamp used when an operator accepted an edition
/// that has zero recorded receiving checks — visually and verbally distinct from `VERIFIED SEAL`.
pub(super) fn operator_accepted_stamp(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    clickable: bool,
    hover: &str,
) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let mark_d = 12.0_f32;
    let pad = egui::vec2(6.0_f32, 3.0_f32);
    let gap = 5.0_f32;
    let max_text_w =
        (ui.max_rect().width() - mark_d - gap - pad.x * 2.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .strong()
            .extra_letter_spacing(0.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let text_w = galley.size().x;
    let text_h = galley.size().y;
    let size = egui::vec2(
        (pad.x * 2.0_f32 + mark_d + gap + text_w).min(ui.max_rect().width().max(60.0_f32)),
        mark_d.max(text_h) + pad.y * 2.0_f32,
    );
    let sense = if clickable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(size, sense);
    let hovered = clickable && resp.hovered();
    let wash = if hovered {
        p.panel
            .lerp_to_gamma(color, if dark { 0.22_f32 } else { 0.14_f32 })
    } else {
        dual_wash(p, dark, color)
    };
    let ink = p.ink_on(color, wash);
    let stroke_col = p.border.lerp_to_gamma(
        ink,
        if hovered {
            if dark { 0.72_f32 } else { 0.62_f32 }
        } else if dark {
            0.52_f32
        } else {
            0.44_f32
        },
    );
    ui.painter().rect(
        rect,
        5,
        wash,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.left() + pad.x + mark_d * 0.5_f32, rect.center().y);
    let outer_r = mark_d * 0.5_f32;
    ui.painter().circle_stroke(center, outer_r, Stroke::new(1.05_f32, ink));
    let d = 2.4_f32;
    let diamond = vec![
        egui::pos2(center.x, center.y - d),
        egui::pos2(center.x + d, center.y),
        egui::pos2(center.x, center.y + d),
        egui::pos2(center.x - d, center.y),
    ];
    ui.painter()
        .add(egui::Shape::closed_line(diamond, Stroke::new(1.05_f32, ink)));
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x + mark_d + gap,
            rect.center().y - text_h * 0.5_f32,
        ),
        galley,
        ink,
    );
    if clickable {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    clickable && resp.clicked()
}

struct AssetMeta {
    path: String,
    bytes: Option<u64>,
}

fn asset_path<'a>(assets: &'a BTreeMap<String, AssetMeta>, reference: &'a str) -> &'a str {
    assets
        .get(reference)
        .map(|m| m.path.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(reference)
}

fn is_numbered_gerber_ext(ext: &str) -> bool {
    let rest = ext
        .strip_prefix("gp")
        .or_else(|| ext.strip_prefix("gm"))
        .or_else(|| ext.strip_prefix("gl"))
        .or_else(|| ext.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn is_fabrication_ext(path: &str) -> bool {
    let basename = ai_personas::library_folders::split(path).1;
    let Some((_, ext)) = basename.rsplit_once('.') else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "drl"
            | "xln"
            | "exc"
            | "gbr"
            | "ger"
            | "gerber"
            | "gbrjob"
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
            | "kicad_pcb"
            | "kicad_sch"
    ) || is_numbered_gerber_ext(&ext)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DisciplineSlot {
    Sch,
    Pcb,
    Cam,
    Bom,
    Sim,
    Cad,
    Doc,
    Data,
    Code,
    Img,
    Zip,
    File,
}

impl DisciplineSlot {
    fn code(self) -> &'static str {
        match self {
            Self::Sch => "SCH",
            Self::Pcb => "PCB",
            Self::Cam => "CAM",
            Self::Bom => "BOM",
            Self::Sim => "SIM",
            Self::Cad => "CAD",
            Self::Doc => "DOC",
            Self::Data => "DATA",
            Self::Code => "CODE",
            Self::Img => "IMG",
            Self::Zip => "ZIP",
            Self::File => "FILE",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Sch => "Schematic",
            Self::Pcb => "PCB Layout",
            Self::Cam => "CAM / Gerber & Drill",
            Self::Bom => "Bill of Materials / Pick & Place",
            Self::Sim => "Simulation / SPICE",
            Self::Cad => "3D / Mechanical CAD",
            Self::Doc => "Documents & Notes",
            Self::Data => "Structured Data",
            Self::Code => "Source & Scripts",
            Self::Img => "Images & Diagrams",
            Self::Zip => "Archives & Bundles",
            Self::File => "Other Files",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Sch => EDA_COLOR,
            Self::Pcb => TEAL,
            Self::Cam => CAM_COLOR,
            Self::Bom => PURPLE,
            Self::Sim => SIM_COLOR,
            Self::Cad => theme::GREEN,
            Self::Doc => theme::ACCENT,
            Self::Data => PURPLE,
            Self::Code => theme::BLUE,
            Self::Img => IMG_COLOR,
            Self::Zip => ZIP_COLOR,
            Self::File => FILE_COLOR,
        }
    }

    fn is_hardware(self) -> bool {
        matches!(self, Self::Sch | Self::Pcb | Self::Cam | Self::Bom | Self::Sim)
    }
}

fn stem_has_token(basename_lower: &str, targets: &[&str]) -> bool {
    let stem = basename_lower
        .rsplit_once('.')
        .map_or(basename_lower, |(s, _)| s);
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .any(|tok| targets.contains(&tok))
}

fn classify_discipline(path: &str) -> DisciplineSlot {
    let basename = ai_personas::library_folders::split(path).1;
    let lower = basename.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "kicad_sch" | "sch" | "kicad_sym" | "schdoc" | "kicad_pro" => DisciplineSlot::Sch,
        "kicad_pcb" | "kicad_mod" | "pcb" | "pcbdoc" | "brd" | "kicad_dru" => DisciplineSlot::Pcb,
        "gbr" | "ger" | "gerber" | "gbrjob" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo"
        | "gtp" | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" => DisciplineSlot::Cam,
        other if is_numbered_gerber_ext(other) => DisciplineSlot::Cam,
        "bom" | "pos" | "cpl" | "xy" => DisciplineSlot::Bom,
        "cir" | "spice" | "sp" | "net" | "raw" | "asc" | "vcd" | "wbk" | "s1p" | "s2p" | "s4p" => {
            DisciplineSlot::Sim
        }
        "stl" | "scad" | "obj" | "step" | "stp" | "dxf" | "gltf" | "glb" | "3mf" | "iges"
        | "igs" => DisciplineSlot::Cad,
        "csv" | "tsv" | "xlsx" | "xls" | "ods" | "json" | "yaml" | "yml" | "toml" | "xml"
        | "sqlite" | "db" | "parquet" | "log" => {
            if stem_has_token(
                &lower,
                &["bom", "ibom", "cpl", "pnp", "pickandplace", "centroid"],
            ) {
                DisciplineSlot::Bom
            } else if stem_has_token(
                &lower,
                &["spice", "ngspice", "ltspice", "waveform", "bode"],
            ) {
                DisciplineSlot::Sim
            } else {
                DisciplineSlot::Data
            }
        }
        "md" | "txt" | "rst" | "pdf" | "html" | "htm" | "docx" | "rtf" | "tex" => {
            if stem_has_token(&lower, &["bom", "ibom"]) {
                DisciplineSlot::Bom
            } else if ext == "pdf" && stem_has_token(&lower, &["schematic", "schematics"]) {
                DisciplineSlot::Sch
            } else if ext == "pdf" && stem_has_token(&lower, &["pcb"]) {
                DisciplineSlot::Pcb
            } else if stem_has_token(&lower, &["spice", "ngspice", "ltspice"]) {
                DisciplineSlot::Sim
            } else {
                DisciplineSlot::Doc
            }
        }
        "py" | "rs" | "js" | "ts" | "tsx" | "jsx" | "sh" | "bash" | "c" | "cpp" | "cc" | "h"
        | "hpp" | "go" | "java" | "sql" => {
            if stem_has_token(&lower, &["spice", "ngspice", "ltspice"]) {
                DisciplineSlot::Sim
            } else {
                DisciplineSlot::Code
            }
        }
        "png" | "jpg" | "jpeg" | "svg" | "webp" | "gif" | "bmp" | "tiff" => {
            if stem_has_token(&lower, &["schematic", "schematics"]) {
                DisciplineSlot::Sch
            } else if stem_has_token(&lower, &["pcb"]) {
                DisciplineSlot::Pcb
            } else if stem_has_token(&lower, &["spice", "ngspice", "ltspice", "waveform", "bode"])
            {
                DisciplineSlot::Sim
            } else {
                DisciplineSlot::Img
            }
        }
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst" => DisciplineSlot::Zip,
        _ => DisciplineSlot::File,
    }
}

fn paint_discipline_slot(ui: &mut Ui, slot: DisciplineSlot, count: usize, total: usize) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let active = count > 0;
    let hue = slot.color();
    let text_color = if active {
        p.ink(hue)
    } else {
        p.panel
            .lerp_to_gamma(p.muted, if dark { 0.42_f32 } else { 0.36_f32 })
    };
    let text = if active {
        format!("{} {count}", slot.code())
    } else {
        slot.code().to_owned()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::monospace(10.0_f32), text_color);
    let gw = galley.size().x;
    let gh = galley.size().y;
    let sw = 5.0_f32;
    let pad_x = 4.5_f32;
    let gap = 4.0_f32;
    let size = egui::vec2(pad_x * 2.0_f32 + sw + gap + gw, (gh + 4.0_f32).max(16.0_f32));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    if active {
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(4),
            dual_wash(p, dark, hue),
            Stroke::new(0.75_f32, dual_border(p, dark, hue)),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(4),
            p.field,
            Stroke::new(0.75_f32, p.border),
            egui::StrokeKind::Inside,
        );
    }
    let sw_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + pad_x + sw * 0.5_f32, rect.center().y),
        egui::vec2(sw, sw),
    );
    ui.painter()
        .rect_filled(sw_rect, egui::CornerRadius::same(1), text_color);
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad_x + sw + gap,
            rect.center().y - gh * 0.5_f32,
        ),
        galley,
        text_color,
    );
    let pct = if total > 0 {
        ((count as f32 / total as f32) * 100.0_f32).round() as usize
    } else {
        0
    };
    let hover = if active {
        format!(
            "{} — {} ({pct}% of edition)",
            slot.label(),
            counted(count as u64, "file", "files")
        )
    } else {
        format!("{} — not included in this edition", slot.label())
    };
    resp.on_hover_text(hover);
}

fn paint_discipline_spectrum_bar(
    painter: &egui::Painter,
    rect: egui::Rect,
    discipline_counts: &BTreeMap<DisciplineSlot, usize>,
    total_files: usize,
    p: theme::Palette,
    dark: bool,
    machined: bool,
) {
    if total_files == 0 || discipline_counts.is_empty() || rect.width() < 8.0_f32 {
        return;
    }
    let radius = if machined { 3_u8 } else { 1_u8 };
    if machined {
        painter.rect_filled(rect, egui::CornerRadius::same(radius), p.field);
    }
    let inner = if machined { rect.shrink(0.75_f32) } else { rect };
    let bar_w = inner.width().max(1.0_f32);
    let total_f = total_files as f32;
    let min_seg = if machined { 7.0_f32 } else { 5.0_f32 };
    let raw: Vec<(DisciplineSlot, usize, f32)> = discipline_counts
        .iter()
        .map(|(&slot, &n)| (slot, n, (bar_w * (n as f32 / total_f)).max(min_seg)))
        .collect();
    let sum_w: f32 = raw.iter().map(|r| r.2).sum::<f32>().max(1.0_f32);
    let scale = if sum_w > bar_w { bar_w / sum_w } else { 1.0_f32 };
    let seg_count = raw.len();
    let seg_r = if machined { 2_u8 } else { 1_u8 };
    let mut x = inner.left();
    for (idx, &(slot, _n, w)) in raw.iter().enumerate() {
        let is_first = idx == 0;
        let is_last = idx + 1 == seg_count;
        let next_x = if is_last {
            inner.right()
        } else {
            (x + w * scale).min(inner.right())
        };
        let seg = egui::Rect::from_min_max(
            egui::pos2(x, inner.top()),
            egui::pos2(next_x, inner.bottom()),
        );
        let rounding = match (is_first, is_last) {
            (true, true) => egui::CornerRadius::same(seg_r),
            (true, false) => egui::CornerRadius {
                nw: seg_r,
                sw: seg_r,
                ne: 0,
                se: 0,
            },
            (false, true) => egui::CornerRadius {
                nw: 0,
                sw: 0,
                ne: seg_r,
                se: seg_r,
            },
            (false, false) => egui::CornerRadius::ZERO,
        };
        let fill_col = p.ink(slot.color());
        painter.rect_filled(seg, rounding, fill_col);
        if machined && seg.width() > 3.0_f32 {
            painter.line_segment(
                [
                    egui::pos2(seg.left() + 1.0_f32, seg.top() + 0.75_f32),
                    egui::pos2(seg.right() - 1.0_f32, seg.top() + 0.75_f32),
                ],
                Stroke::new(
                    1.0_f32,
                    Color32::from_white_alpha(if dark { 42 } else { 74 }),
                ),
            );
        }
        if !is_last && next_x < inner.right() {
            painter.vline(next_x, inner.y_range(), Stroke::new(1.5_f32, p.panel));
        }
        x = next_x;
    }
    if machined {
        // Subtle quarter-span architectural calibration ticks along bottom rim
        let tick_col = if dark {
            Color32::from_white_alpha(36)
        } else {
            Color32::from_black_alpha(38)
        };
        for frac in [0.25_f32, 0.50_f32, 0.75_f32] {
            let tx = inner.left() + inner.width() * frac;
            painter.line_segment(
                [
                    egui::pos2(tx, inner.bottom() - 2.0_f32),
                    egui::pos2(tx, inner.bottom()),
                ],
                Stroke::new(0.8_f32, tick_col),
            );
        }
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(radius),
            Stroke::new(0.75_f32, p.border.gamma_multiply(0.85_f32)),
            egui::StrokeKind::Inside,
        );
    }
}

fn file_chip(ui: &mut Ui, short_name: &str, color: Color32, hover: &str) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let dot_r = 2.6_f32;
    let dot_space = dot_r * 2.0_f32 + 5.0_f32;
    let pad = egui::vec2(7.0_f32, 3.0_f32);
    let max_text_w = (ui.max_rect().width() - pad.x * 2.0_f32 - dot_space).max(40.0_f32);
    let galley = egui::WidgetText::from(RichText::new(short_name).size(11.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let gw = galley.size().x;
    let gh = galley.size().y;
    let size = egui::vec2(
        (pad.x * 2.0_f32 + dot_space + gw).min(ui.max_rect().width().max(50.0_f32)),
        gh + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let fill = if hovered {
        p.panel
            .lerp_to_gamma(color, if dark { 0.24_f32 } else { 0.15_f32 })
    } else {
        dual_wash(p, dark, color)
    };
    let border = if hovered {
        ink
    } else {
        dual_border(p, dark, color)
    };
    ui.painter().rect(
        rect,
        5,
        fill,
        Stroke::new(0.8_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().circle_filled(
        egui::pos2(rect.left() + pad.x + dot_r, rect.center().y),
        dot_r,
        ink,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + pad.x + dot_space, rect.center().y - gh * 0.5_f32),
        galley,
        p.text,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}

fn short_utc(utc: &str) -> String {
    if let Some((date, rest)) = utc.split_once('T') {
        if date.len() == 10 {
            if let Some(hm) = rest.get(..5) {
                if hm.as_bytes().get(2) == Some(&b':') {
                    return format!("{date} {hm} UTC");
                }
            }
        }
    }
    utc.to_owned()
}

/// Atomic pill badge that measures its text before allocation so `horizontal_wrapped`
/// always wraps cleanly onto the next row with zero right-edge overflow.
pub(super) fn micro_badge(ui: &mut Ui, text: &str, color: Color32, hover: &str) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let max_text_w = (ui.max_rect().width() - 16.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(RichText::new(text).size(11.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.0_f32, 2.5_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(40.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        dual_wash(p, dark, color),
        Stroke::new(0.8_f32, dual_border(p, dark, color)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn delivery_review_badge(review: &Value) -> Option<(String, Color32, String, Option<String>)> {
    if let Some(accepted) = review["accepted"].as_bool() {
        let decisions = review["decision_count"].as_u64().unwrap_or(1);
        let reviewer = s(review, "reviewer");
        let brief_rev = review["reviewed_brief"].as_str().map(brief_terms::revision);
        let reference = s(review, "reference");
        let (label, color, verdict_word) = if accepted {
            ("✓ Accepted".to_owned(), theme::GREEN, "Accepted")
        } else {
            (
                "! Changes requested".to_owned(),
                theme::ACCENT,
                "Changes requested",
            )
        };
        let mut hover = if decisions > 1 {
            format!("Operator verdict: {verdict_word} (latest of {decisions} decisions)")
        } else {
            format!("Operator verdict: {verdict_word}")
        };
        if !reviewer.is_empty() {
            hover.push_str(&format!("\nReviewer: {reviewer}"));
        }
        if let Some(rev) = brief_rev {
            hover.push_str(&format!("\nReviewed against brief {rev}"));
        }
        if !reference.is_empty() {
            hover.push_str(&format!("\n{reference}"));
        }
        let mut attr_parts = Vec::new();
        if !reviewer.is_empty() {
            attr_parts.push(format!("Reviewed by {reviewer}"));
        }
        if let Some(rev) = brief_rev {
            attr_parts.push(format!("brief {rev}"));
        }
        if decisions > 1 {
            attr_parts.push(format!("{decisions} decisions"));
        }
        let attribution = (!attr_parts.is_empty()).then(|| attr_parts.join(" · "));
        return Some((label, color, hover, attribution));
    }
    let decisions = review["decision_count"].as_u64().unwrap_or(0);
    if decisions > 0 {
        let label = format!("Reviewed · {decisions}");
        let hover = format!(
            "{} recorded on this edition",
            counted(decisions, "review decision", "review decisions")
        );
        return Some((label, PURPLE, hover, None));
    }
    None
}

fn delivery_package_review_badge(summary: &Value) -> Option<(String, Color32, String)> {
    let total = summary["total"].as_u64().unwrap_or(0);
    if total == 0 {
        return None;
    }
    let supported = summary["supported"].as_u64().unwrap_or(0);
    let concern = summary["concern"].as_u64().unwrap_or(0);
    let inconclusive = summary["inconclusive"].as_u64().unwrap_or(0);

    let (label, color) = if concern > 0 {
        (
            format!("! {}", counted(concern, "peer concern", "peer concerns")),
            PEER_CONCERN_COLOR,
        )
    } else if supported > 0 {
        let text = if total == 1 {
            "✓ Peer reviewed".to_owned()
        } else {
            format!("✓ {}", counted(total, "peer review", "peer reviews"))
        };
        (text, TEAL)
    } else {
        (counted(total, "peer review", "peer reviews"), theme::BLUE)
    };

    let mut breakdown = Vec::new();
    if supported > 0 {
        breakdown.push(format!("{supported} supported"));
    }
    if concern > 0 {
        breakdown.push(counted(concern, "concern", "concerns"));
    }
    if inconclusive > 0 {
        breakdown.push(format!("{inconclusive} inconclusive"));
    }
    let mut hover = format!(
        "Peer verification findings: {}",
        counted(total, "review", "reviews")
    );
    if !breakdown.is_empty() {
        hover.push_str(&format!(" ({})", breakdown.join(", ")));
    }
    hover.push_str("\nOpen delivery to read full findings and evidence.");
    Some((label, color, hover))
}

fn delivery_has_format(
    body: &Value,
    assets: &BTreeMap<String, AssetMeta>,
    selected_format: &str,
) -> bool {
    if selected_format.is_empty() {
        return true;
    }
    body["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|f| format_pill(asset_path(assets, f)).0 == selected_format)
}

pub(super) struct DeliveryCheckSummary {
    pub(super) total: usize,
    pub(super) passed: usize,
    pub(super) issues: usize,
    pub(super) latest_detail: Option<String>,
}

impl DeliveryCheckSummary {
    pub(super) fn all_passed(&self) -> bool {
        self.total > 0 && self.passed == self.total && self.issues == 0
    }

    pub(super) fn has_issues(&self) -> bool {
        self.issues > 0
    }

    pub(super) fn is_partially_resolved(&self) -> bool {
        self.issues == 0 && self.passed > 0 && self.passed < self.total
    }

    pub(super) fn hover_text(&self) -> String {
        let mut hover = format!(
            "Receiving verification: {}",
            counted(self.total as u64, "run", "runs")
        );
        let unresolved = self.total.saturating_sub(self.passed + self.issues);
        let mut parts = Vec::new();
        if self.passed > 0 {
            parts.push(format!("{} passed", self.passed));
        }
        if self.issues > 0 {
            parts.push(format!("{} with issues", self.issues));
        }
        if unresolved > 0 {
            parts.push(format!("{unresolved} awaiting details"));
        }
        if !parts.is_empty() {
            hover.push_str(&format!(" ({})", parts.join(", ")));
        }
        if let Some(detail) = &self.latest_detail {
            hover.push_str(&format!("\nLatest: {detail}"));
        }
        hover
    }
}

fn classify_receiving_check(check: &Value) -> (String, bool) {
    if check["timed_out"] == true {
        ("Timed out".to_owned(), false)
    } else if check["cancelled"] == true {
        ("Cancelled".to_owned(), false)
    } else if check["process_started"] != true {
        ("Did not start".to_owned(), false)
    } else if let Some(code) = check["exit_code"].as_i64() {
        let missing = check["missing_outputs"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
        let has_error = !check["error"].is_null()
            && check["error"]
                .as_str()
                .map_or(true, |e| !e.trim().is_empty());
        if missing {
            (format!("Exit {code} · missing output"), false)
        } else if has_error {
            (format!("Exit {code} · error"), false)
        } else {
            let ok = code == 0 && check["success"].as_bool() != Some(false);
            let status = if code == 0 && !ok {
                "Exit 0 · failed".to_owned()
            } else {
                format!("Exit {code}")
            };
            (status, ok)
        }
    } else {
        ("Interrupted".to_owned(), false)
    }
}

impl App {
    fn persona_epoch(&self, persona_id: &str) -> Option<u64> {
        if persona_id.is_empty() {
            return None;
        }
        self.snapshot.status["personas"]
            .as_array()?
            .iter()
            .find(|r| s(&r["body"], "id") == persona_id)
            .and_then(|r| r["body"]["epoch"].as_u64())
            .filter(|&ep| ep > 0)
    }

    fn delivery_is_reviewed(&self, href: &str) -> bool {
        let review = &self.snapshot.status["delivery_reviews"][href];
        review["decision_count"].as_u64().unwrap_or(0) > 0 || review["accepted"].as_bool().is_some()
    }

    pub(super) fn delivery_check_summary(&self, href: &str) -> Option<DeliveryCheckSummary> {
        let seqs = self.home_index.receiving_checks(href);
        if seqs.is_empty() {
            return None;
        }
        let mut passed = 0usize;
        let mut issues = 0usize;
        let mut latest_detail: Option<String> = None;
        for &seq in seqs {
            let Ok(idx) = self
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            else {
                continue;
            };
            let ev = &self.events[idx];
            let check = &ev["body"];
            let (status_txt, ok) = classify_receiving_check(check);
            if ok {
                passed += 1;
            } else {
                issues += 1;
            }
            let checker = self.label(s(ev, "actor"));
            let program = s(check, "program");
            let mut parts = Vec::new();
            if !checker.is_empty() {
                parts.push(checker.to_owned());
            }
            if !program.is_empty() {
                parts.push(program.to_owned());
            }
            parts.push(status_txt);
            latest_detail = Some(parts.join(" · "));
        }
        Some(DeliveryCheckSummary {
            total: seqs.len(),
            passed,
            issues,
            latest_detail,
        })
    }

    fn delivery_matches_base(
        &self,
        rec: &Value,
        assets: &BTreeMap<String, AssetMeta>,
        needle: &str,
    ) -> bool {
        let b = &rec["body"];
        let href = inbox::handle(rec);
        if self
            .deliveries_hub
            .activity
            .as_deref()
            .is_some_and(|w| s(b, "work") != w)
        {
            return false;
        }
        if self
            .deliveries_hub
            .owner
            .as_deref()
            .is_some_and(|o| s(b, "owner") != o)
        {
            return false;
        }
        if !delivery_has_format(b, assets, &self.deliveries_hub.selected_format) {
            return false;
        }
        if needle.is_empty() {
            return true;
        }
        if s(b, "title").to_lowercase().contains(needle)
            || s(b, "supported_use").to_lowercase().contains(needle)
            || self.label(s(b, "owner")).to_lowercase().contains(needle)
            || href.to_lowercase().contains(needle)
        {
            return true;
        }
        b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|f| asset_path(assets, f).to_lowercase().contains(needle))
    }

    fn delivery_matches_filter(&self, rec: &Value, mode: FilterMode) -> bool {
        let b = &rec["body"];
        let href = inbox::handle(rec);
        match mode {
            FilterMode::All => true,
            FilterMode::Checked => !self.home_index.receiving_checks(&href).is_empty(),
            FilterMode::Reviewed => self.delivery_is_reviewed(&href),
            FilterMode::Unreviewed => !self.delivery_is_reviewed(&href),
            FilterMode::WithOpenItems => b["remaining"].as_array().is_some_and(|r| !r.is_empty()),
            FilterMode::CompleteClaims => s(b, "scope") == "claimed_complete",
            FilterMode::Partial => s(b, "scope") == "partial",
        }
    }

    pub(super) fn deliveries_hub(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let all = self.records("deliveries").to_vec();
        let assets: BTreeMap<String, AssetMeta> = self
            .snapshot
            .assets
            .iter()
            .map(|a| {
                (
                    s(a, "reference").to_owned(),
                    AssetMeta {
                        path: s(&a["body"], "path").to_owned(),
                        bytes: a["size"].as_u64(),
                    },
                )
            })
            .collect();

        let total_deliveries = all.len();
        let total_files: usize = all
            .iter()
            .map(|d| d["body"]["artifacts"].as_array().map_or(0, Vec::len))
            .sum();
        let mut checked_count = 0usize;
        let mut passed_checks = 0usize;
        let mut check_issues = 0usize;
        for rec in &all {
            let href = inbox::handle(rec);
            if let Some(summary) = self.delivery_check_summary(&href) {
                checked_count += 1;
                if summary.all_passed() {
                    passed_checks += 1;
                } else if summary.has_issues() {
                    check_issues += 1;
                }
            }
        }
        let unresolved_checks = checked_count.saturating_sub(passed_checks + check_issues);
        let reviewed_count = all
            .iter()
            .filter(|d| self.delivery_is_reviewed(&inbox::handle(d)))
            .count();
        let mut peer_reviewed_count = 0usize;
        let mut peer_concern_editions = 0usize;
        for rec in &all {
            let summary = &self.snapshot.status["delivery_package_reviews"][&inbox::handle(rec)];
            if summary["total"].as_u64().unwrap_or(0) > 0 {
                peer_reviewed_count += 1;
                if summary["concern"].as_u64().unwrap_or(0) > 0 {
                    peer_concern_editions += 1;
                }
            }
        }

        // Dynamically collect format_pill tags strictly from files present across workspace deliveries
        let mut fab_deliveries_count = 0usize;
        let mut available_formats: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        for rec in &all {
            let mut seen: BTreeSet<&'static str> = BTreeSet::new();
            let mut has_fab = false;
            for f in rec["body"]["artifacts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let path = asset_path(&assets, f);
                let (tag, col) = format_pill(path);
                if seen.insert(tag) {
                    available_formats.entry(tag).or_insert((0, col)).0 += 1;
                }
                if is_fabrication_ext(path) {
                    has_fab = true;
                }
            }
            if has_fab {
                fab_deliveries_count += 1;
            }
        }

        let mut action: Option<HubAction> = None;

        egui::ScrollArea::vertical()
            .id_salt("deliveries-hub-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let content_w = (ui.available_width() - 6.0_f32).max(240.0_f32);
                ui.set_width(content_w);
                ui.set_max_width(content_w);

                // Compact Gallery Header Ribbon: Serif title + inline telemetry pills + Export CTA
                if content_w >= 640.0_f32 {
                    ui.horizontal(|ui| {
                        ui.set_width(content_w);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut export_btn = ui.add_enabled(
                                total_deliveries > 0,
                                egui::Button::new("Export deliveries…").small(),
                            );
                            if total_deliveries > 0 {
                                export_btn =
                                    export_btn.on_hover_cursor(egui::CursorIcon::PointingHand);
                            }
                            if export_btn.clicked() {
                                action = Some(HubAction::ExportAll);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(design::display("Deliveries", 25.0_f32).color(p.text));
                                ui.add_space(4.0_f32);
                                micro_badge(
                                    ui,
                                    &counted(total_deliveries as u64, "edition", "editions"),
                                    theme::ACCENT,
                                    "Total issued delivery editions across all activities",
                                );
                                micro_badge(
                                    ui,
                                    &counted(total_files as u64, "file", "files"),
                                    TEAL,
                                    "Total file revisions listed across issued deliveries",
                                );
                                if passed_checks > 0 {
                                    micro_badge(
                                        ui,
                                        &format!("✓ {} passed", number(passed_checks as u64)),
                                        theme::GREEN,
                                        "Editions whose recorded receiving checks all passed",
                                    );
                                }
                                if check_issues > 0 {
                                    micro_badge(
                                        ui,
                                        &format!(
                                            "! {} {}",
                                            number(check_issues as u64),
                                            if check_issues == 1 { "issue" } else { "issues" }
                                        ),
                                        PEER_CONCERN_COLOR,
                                        "Editions with a receiving check that failed, timed out, or did not start",
                                    );
                                }
                                if unresolved_checks > 0 {
                                    micro_badge(
                                        ui,
                                        &format!("{} checking", number(unresolved_checks as u64)),
                                        p.muted,
                                        "Editions with recorded receiving checks awaiting full event details",
                                    );
                                }
                                if reviewed_count > 0 {
                                    micro_badge(
                                        ui,
                                        &format!("{} reviewed", number(reviewed_count as u64)),
                                        PURPLE,
                                        "Editions with at least one recorded operator review",
                                    );
                                }
                                if peer_reviewed_count > 0 {
                                    let (label, color) = if peer_concern_editions > 0 {
                                        (
                                            format!(
                                                "{} peer · {} concerns",
                                                number(peer_reviewed_count as u64),
                                                number(peer_concern_editions as u64)
                                            ),
                                            PEER_CONCERN_COLOR,
                                        )
                                    } else {
                                        (
                                            format!("{} peer reviewed", number(peer_reviewed_count as u64)),
                                            TEAL,
                                        )
                                    };
                                    micro_badge(
                                        ui,
                                        &label,
                                        color,
                                        "Editions with at least one published peer package review",
                                    );
                                }
                                if fab_deliveries_count > 0 {
                                    micro_badge(
                                        ui,
                                        &format!("{} CAM/EDA", number(fab_deliveries_count as u64)),
                                        CAM_COLOR,
                                        "Editions containing Gerber, Excellon drill, or KiCad schematic/PCB files",
                                    );
                                }
                            });
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(design::display("Deliveries", 24.0_f32).color(p.text));
                        let mut export_btn = ui.add_enabled(
                            total_deliveries > 0,
                            egui::Button::new("Export deliveries…").small(),
                        );
                        if total_deliveries > 0 {
                            export_btn = export_btn.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                        if export_btn.clicked() {
                            action = Some(HubAction::ExportAll);
                        }
                    });
                    ui.add_space(3.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        micro_badge(
                            ui,
                            &counted(total_deliveries as u64, "edition", "editions"),
                            theme::ACCENT,
                            "Total issued delivery editions across all activities",
                        );
                        micro_badge(
                            ui,
                            &counted(total_files as u64, "file", "files"),
                            TEAL,
                            "Total file revisions listed across issued deliveries",
                        );
                        if passed_checks > 0 {
                            micro_badge(
                                ui,
                                &format!("✓ {} passed", number(passed_checks as u64)),
                                theme::GREEN,
                                "Editions whose recorded receiving checks all passed",
                            );
                        }
                        if check_issues > 0 {
                            micro_badge(
                                ui,
                                &format!(
                                    "! {} {}",
                                    number(check_issues as u64),
                                    if check_issues == 1 { "issue" } else { "issues" }
                                ),
                                PEER_CONCERN_COLOR,
                                "Editions with a receiving check issue",
                            );
                        }
                    });
                }
                ui.add_space(4.0_f32);

                // Slim Filter & Search Ribbon
                let mut cleared = false;
                let base_indices: Vec<usize> = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        let inner_w = ui.available_width();
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.deliveries_hub.query)
                                        .hint_text("Search title, author, file…")
                                        .desired_width(ui.available_width().min(220.0_f32)),
                                )
                                .changed()
                            {
                                self.deliveries_hub.page = 0;
                            }

                            // Activity selector
                            let act_label = self
                                .deliveries_hub
                                .activity
                                .as_deref()
                                .and_then(|w| self.home_index.activity(w))
                                .map(|a| home::short_text(&a.title, 24))
                                .unwrap_or_else(|| "All activities".into());
                            egui::ComboBox::from_id_salt("hub-activity-filter")
                                .selected_text(act_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.activity.is_none(), "All activities")
                                        .clicked()
                                    {
                                        self.deliveries_hub.activity = None;
                                        self.deliveries_hub.page = 0;
                                    }
                                    for a in &self.home_index.activities {
                                        let sel = self.deliveries_hub.activity.as_deref() == Some(&a.id);
                                        if ui
                                            .selectable_label(sel, home::short_text(&a.title, 44))
                                            .clicked()
                                        {
                                            self.deliveries_hub.activity = Some(a.id.clone());
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                });

                            // Author selector
                            let owner_label = self
                                .deliveries_hub
                                .owner
                                .as_deref()
                                .map(|id| home::short_text(self.label(id), 20))
                                .unwrap_or_else(|| "All issuers".into());
                            let persona_choices: Vec<(String, String)> = self
                                .records("personas")
                                .iter()
                                .map(|pr| {
                                    let id = s(&pr["body"], "id").to_owned();
                                    let label = self.label(&id).to_owned();
                                    (id, label)
                                })
                                .collect();
                            egui::ComboBox::from_id_salt("hub-owner-filter")
                                .selected_text(owner_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.owner.is_none(), "All issuers")
                                        .clicked()
                                    {
                                        self.deliveries_hub.owner = None;
                                        self.deliveries_hub.page = 0;
                                    }
                                    for (id, label) in &persona_choices {
                                        let sel = self.deliveries_hub.owner.as_deref() == Some(id.as_str());
                                        if ui.selectable_label(sel, label).clicked() {
                                            self.deliveries_hub.owner = Some(id.clone());
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                });

                            // Dynamic format selector (strictly from format_pill tags present in workspace deliveries)
                            let selected_format_color = available_formats
                                .iter()
                                .find_map(|(&tag, &(_, col))| {
                                    (tag == self.deliveries_hub.selected_format.as_str()).then_some(col)
                                });
                            let format_label = if self.deliveries_hub.selected_format.is_empty() {
                                RichText::new("All formats")
                            } else if let Some(col) = selected_format_color {
                                RichText::new(format!("Format · {}", self.deliveries_hub.selected_format))
                                    .strong()
                                    .color(p.ink(col))
                            } else {
                                RichText::new(format!("Format · {}", self.deliveries_hub.selected_format)).strong()
                            };
                            egui::ComboBox::from_id_salt("hub-format-filter")
                                .selected_text(format_label)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(self.deliveries_hub.selected_format.is_empty(), "All formats")
                                        .clicked()
                                    {
                                        self.deliveries_hub.selected_format.clear();
                                        self.deliveries_hub.page = 0;
                                    }
                                    for (&tag, &(count, col)) in &available_formats {
                                        let sel = self.deliveries_hub.selected_format == tag;
                                        let text = RichText::new(format!("{tag} · {count}")).color(p.ink(col));
                                        if ui.selectable_label(sel, text).clicked() {
                                            self.deliveries_hub.selected_format = tag.to_owned();
                                            self.deliveries_hub.page = 0;
                                        }
                                    }
                                    if available_formats.is_empty() {
                                        ui.label(
                                            RichText::new("No file formats yet")
                                                .size(theme::SMALL_TEXT)
                                                .color(p.muted),
                                        );
                                    }
                                });

                            // Sort
                            egui::ComboBox::from_id_salt("hub-sort")
                                .selected_text(match self.deliveries_hub.sort {
                                    SortMode::Newest => "Newest first",
                                    SortMode::MostFiles => "Most files",
                                })
                                .show_ui(ui, |ui| {
                                    let newest_changed = ui
                                        .selectable_value(&mut self.deliveries_hub.sort, SortMode::Newest, "Newest first")
                                        .changed();
                                    let files_changed = ui
                                        .selectable_value(&mut self.deliveries_hub.sort, SortMode::MostFiles, "Most files")
                                        .changed();
                                    if newest_changed || files_changed {
                                        self.deliveries_hub.page = 0;
                                    }
                                });

                            if self.deliveries_hub.has_active_filters() {
                                let dark = ui.visuals().dark_mode;
                                let clear_ink = p.ink(theme::ACCENT);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Clear")
                                                .size(12.0_f32)
                                                .color(clear_ink),
                                        )
                                        .fill(dual_wash(p, dark, theme::ACCENT))
                                        .stroke(Stroke::new(0.8_f32, dual_border(p, dark, theme::ACCENT)))
                                        .corner_radius(5)
                                        .small(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Clear active search and filters")
                                    .clicked()
                                {
                                    self.deliveries_hub.clear_filters();
                                    cleared = true;
                                }
                            }
                        });

                        let needle = self.deliveries_hub.query.trim().to_lowercase();
                        let base_indices: Vec<usize> = self
                            .home_index
                            .deliveries
                            .iter()
                            .copied()
                            .filter(|&i| {
                                all.get(i).is_some_and(|rec| {
                                    self.delivery_matches_base(rec, &assets, &needle)
                                })
                            })
                            .collect();

                        let count_all = base_indices.len();
                        let mut count_checked = 0usize;
                        let mut count_reviewed = 0usize;
                        let mut count_unreviewed = 0usize;
                        let mut count_open_items = 0usize;
                        let mut count_complete = 0usize;
                        let mut count_partial = 0usize;
                        for &i in &base_indices {
                            let rec = &all[i];
                            let b = &rec["body"];
                            let href = inbox::handle(rec);
                            if !self.home_index.receiving_checks(&href).is_empty() {
                                count_checked += 1;
                            }
                            if self.delivery_is_reviewed(&href) {
                                count_reviewed += 1;
                            } else {
                                count_unreviewed += 1;
                            }
                            if b["remaining"].as_array().is_some_and(|r| !r.is_empty()) {
                                count_open_items += 1;
                            }
                            match s(b, "scope") {
                                "claimed_complete" => count_complete += 1,
                                "partial" => count_partial += 1,
                                _ => {}
                            }
                        }

                        ui.add_space(2.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                            for (mode, label, count) in [
                                (FilterMode::All, "All", count_all),
                                (FilterMode::Checked, "Checked", count_checked),
                                (FilterMode::Reviewed, "Reviewed", count_reviewed),
                                (FilterMode::Unreviewed, "Unreviewed", count_unreviewed),
                                (FilterMode::WithOpenItems, "Open items", count_open_items),
                                (FilterMode::CompleteClaims, "Claimed complete", count_complete),
                                (FilterMode::Partial, "Partial", count_partial),
                            ] {
                                let selected = self.deliveries_hub.filter == mode;
                                let text = if selected {
                                    RichText::new(format!("{label} · {count}"))
                                        .size(12.5_f32)
                                        .strong()
                                } else if count == 0 {
                                    RichText::new(format!("{label} · {count}"))
                                        .size(12.5_f32)
                                        .color(p.muted)
                                } else {
                                    RichText::new(format!("{label} · {count}"))
                                        .size(12.5_f32)
                                        .color(p.text)
                                };
                                if ui
                                    .selectable_label(selected, text)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.deliveries_hub.filter = mode;
                                    self.deliveries_hub.page = 0;
                                }
                            }
                        });

                        base_indices
                    })
                    .inner;

                // Filter by selected mode and order indices
                let mut indices: Vec<usize> = if cleared {
                    self.home_index
                        .deliveries
                        .iter()
                        .copied()
                        .filter(|&i| i < all.len())
                        .collect()
                } else {
                    base_indices
                        .into_iter()
                        .filter(|&i| {
                            all.get(i).is_some_and(|rec| {
                                self.delivery_matches_filter(rec, self.deliveries_hub.filter)
                            })
                        })
                        .collect()
                };

                if self.deliveries_hub.sort == SortMode::MostFiles {
                    indices.sort_by_key(|&i| {
                        std::cmp::Reverse(
                            all[i]["body"]["artifacts"]
                                .as_array()
                                .map_or(0, Vec::len),
                        )
                    });
                }

                ui.add_space(6.0_f32);

                if indices.is_empty() {
                    card(ui).show(ui, |ui| {
                        let empty_w = ui.available_width();
                        ui.set_width(empty_w);
                        ui.set_max_width(empty_w);
                        ui.add_space(16.0_f32);
                        if total_deliveries == 0 {
                            ui.strong("No deliveries have been issued in this workspace yet.");
                            ui.add_space(4.0_f32);
                            ui.label(
                                RichText::new("Deliveries will appear here as personas issue completed packages.")
                                    .color(p.muted),
                            );
                        } else {
                            ui.strong("No deliveries match the current filters.");
                            ui.add_space(4.0_f32);
                            ui.label(
                                RichText::new("Adjust your search, format, or filter tab, or clear filters to see every issued edition.")
                                    .color(p.muted),
                            );
                        }
                        if self.deliveries_hub.has_active_filters() {
                            ui.add_space(8.0_f32);
                            let dark = ui.visuals().dark_mode;
                            let clear_ink = p.ink(theme::ACCENT);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Clear filters")
                                            .color(clear_ink),
                                    )
                                    .fill(dual_wash(p, dark, theme::ACCENT))
                                    .stroke(Stroke::new(0.8_f32, dual_border(p, dark, theme::ACCENT)))
                                    .corner_radius(5),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.deliveries_hub.clear_filters();
                            }
                        }
                        ui.add_space(16.0_f32);
                    });
                    return;
                }

                const PAGE: usize = 8;
                let last_page = (indices.len() - 1) / PAGE;
                self.deliveries_hub.page = self.deliveries_hub.page.min(last_page);
                let slice = &indices[self.deliveries_hub.page * PAGE..((self.deliveries_hub.page + 1) * PAGE).min(indices.len())];

                let cols = if content_w >= 920.0_f32 { 2 } else { 1 };
                let gap = 12.0_f32;
                let card_w = ((content_w - gap * (cols - 1) as f32) / cols as f32).floor();
                let base_spacing_x = ui.spacing().item_spacing.x;

                for row in slice.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &idx in row {
                            let rec = &all[idx];
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.x = base_spacing_x;
                                ui.set_width(card_w);
                                ui.set_max_width(card_w);
                                self.delivery_showcase_card(ui, rec, &assets, &mut action);
                            });
                        }
                    });
                    ui.add_space(7.0_f32);
                }

                if last_page > 0 {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(self.deliveries_hub.page > 0, egui::Button::new("← Previous"))
                            .clicked()
                        {
                            self.deliveries_hub.page -= 1;
                        }
                        ui.small(format!(
                            "Page {} of {} ({} matching)",
                            self.deliveries_hub.page + 1,
                            last_page + 1,
                            indices.len()
                        ));
                        if ui
                            .add_enabled(self.deliveries_hub.page < last_page, egui::Button::new("Next →"))
                            .clicked()
                        {
                            self.deliveries_hub.page += 1;
                        }
                    });
                }
            });

        match action {
            Some(HubAction::OpenDelivery(reference, work)) => self.open_home_delivery(&reference, &work),
            Some(HubAction::OpenFile { delivery, work, file }) => {
                self.open_home_delivery(&delivery, &work);
                self.delivery_desk.select_file_reference(&delivery, &file);
            }
            Some(HubAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(HubAction::OpenPerson(id)) => self.show_person(&id),
            Some(HubAction::SaveHandoff(reference, title, count)) => {
                self.save_delivery_handoff(&reference, &title, count);
            }
            Some(HubAction::SaveZip(reference, title)) => self.export_package(&reference, &title),
            Some(HubAction::Feedback { reference, work, owner, title }) => {
                self.open_delivery_feedback(&reference, &work, &owner, &title);
            }
            Some(HubAction::ExportAll) => self.export_deliveries(),
            None => {}
        }
    }

    fn delivery_showcase_card(
        &self,
        ui: &mut Ui,
        rec: &Value,
        assets: &BTreeMap<String, AssetMeta>,
        action: &mut Option<HubAction>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let b = &rec["body"];
        let href = inbox::handle(rec);
        let owner = s(b, "owner");
        let work = s(b, "work");
        let title_txt = s(b, "title");
        let hue = persona_color(owner);
        let ink = p.ink(hue);
        let (scope_label, scope_tint) = delivery_desk::scope(b);
        let files: Vec<&str> = b["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let issued_utc = self
            .indexed_issue(&href, b)
            .and_then(|e| e["created_utc"].as_str())
            .unwrap_or("");
        let short_issued = if issued_utc.is_empty() {
            String::new()
        } else {
            short_utc(issued_utc)
        };
        let gaps = b["remaining"].as_array().map_or(0, Vec::len);
        let open_hover = if gaps > 0 {
            let items: Vec<&str> = b["remaining"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut tip = format!(
                "{} listed at issue",
                counted(gaps as u64, "open item", "open items")
            );
            for item in items.iter().take(3) {
                tip.push_str("\n• ");
                tip.push_str(&home::short_text(item, 96));
            }
            if items.len() > 3 {
                tip.push_str(&format!("\n… +{} more", items.len() - 3));
            }
            tip
        } else {
            String::new()
        };

        // Compute discipline spectrum, package byte summary, and verification truth
        let mut discipline_counts: BTreeMap<DisciplineSlot, usize> = BTreeMap::new();
        let mut total_bytes = 0u64;
        let mut known_size_count = 0usize;
        for f in &files {
            let path = asset_path(assets, f);
            let slot = classify_discipline(path);
            *discipline_counts.entry(slot).or_insert(0) += 1;
            if let Some(bytes) = assets.get(*f).and_then(|m| m.bytes) {
                total_bytes = total_bytes.saturating_add(bytes);
                known_size_count += 1;
            }
        }
        let has_hardware = discipline_counts.keys().any(|slot| slot.is_hardware());
        let review = &self.snapshot.status["delivery_reviews"][&href];
        let operator_accepted = review["accepted"].as_bool();
        let review_badge = delivery_review_badge(review);
        let peer_review = &self.snapshot.status["delivery_package_reviews"][&href];
        let peer_review_badge = delivery_package_review_badge(peer_review);
        let check_summary = self.delivery_check_summary(&href);
        let check_all_passed = check_summary
            .as_ref()
            .is_some_and(DeliveryCheckSummary::all_passed);
        let check_has_issues = check_summary
            .as_ref()
            .is_some_and(DeliveryCheckSummary::has_issues);
        let no_receiving_checks = check_summary.as_ref().is_none_or(|sum| sum.total == 0);
        let accepted_without_checks = no_receiving_checks && operator_accepted == Some(true);

        let mut file_meta_parts = Vec::new();
        if known_size_count > 0 {
            if known_size_count == files.len() {
                file_meta_parts.push(size(total_bytes));
            } else {
                file_meta_parts.push(format!("{}+", size(total_bytes)));
            }
        }
        if discipline_counts.len() > 1 {
            let (sing, plur) = if has_hardware {
                ("discipline", "disciplines")
            } else {
                ("format", "formats")
            };
            file_meta_parts.push(counted(discipline_counts.len() as u64, sing, plur));
        }
        let file_meta_right = file_meta_parts.join(" · ");

        let frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(13, 9))
            .shadow(folio_shadow(dark))
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 3.5_f32;

                // Row 1: Issuer attribution on the left + revision & timestamp aligned on the right
                let owner_label = self.label(owner);
                let owner_epoch = self.persona_epoch(owner);
                let clickable_owner = !owner.is_empty();
                let draw_owner = |ui: &mut Ui, action: &mut Option<HubAction>| {
                    let (av, av_resp) = ui.allocate_exact_size(
                        egui::vec2(24.0_f32, 24.0_f32),
                        if clickable_owner {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    if owner.starts_with("operator:") {
                        theme::paint_icon(ui.painter(), av.shrink(3.0_f32), Icon::People, p.muted);
                    } else if clickable_owner {
                        self.paint_persona_sigil(ui, av, owner, (!work.is_empty()).then_some(work));
                    } else {
                        theme::paint_icon(ui.painter(), av.shrink(3.0_f32), Icon::People, p.muted);
                    }
                    if clickable_owner
                        && av_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {owner_label} profile"))
                            .clicked()
                    {
                        *action = Some(HubAction::OpenPerson(owner.to_owned()));
                    }
                    let epoch_pad = egui::vec2(5.0_f32, 1.5_f32);
                    let epoch_galley = owner_epoch.map(|ep| {
                        let g = egui::WidgetText::from(
                            RichText::new(format!("E{ep}"))
                                .monospace()
                                .size(10.5_f32)
                                .strong(),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Small,
                        );
                        (ep, g)
                    });
                    let epoch_reserve = epoch_galley.as_ref().map_or(0.0_f32, |(_, g)| {
                        g.size().x + epoch_pad.x * 2.0_f32 + ui.spacing().item_spacing.x
                    });
                    let name_max_w = (ui.available_width() - epoch_reserve).max(40.0_f32);
                    let name_galley =
                        egui::WidgetText::from(RichText::new(owner_label).strong().color(ink))
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                name_max_w,
                                egui::TextStyle::Body,
                            );
                    let name_sense = if clickable_owner {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    };
                    let (name_rect, name_resp) =
                        ui.allocate_exact_size(name_galley.size(), name_sense);
                    ui.painter().galley(name_rect.min, name_galley, ink);
                    if clickable_owner {
                        let name_resp = name_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Open {owner_label} profile"));
                        if name_resp.hovered() {
                            let nr = name_resp.rect;
                            ui.painter().line_segment(
                                [
                                    egui::pos2(nr.left(), nr.bottom() - 1.0_f32),
                                    egui::pos2(nr.right(), nr.bottom() - 1.0_f32),
                                ],
                                Stroke::new(1.0_f32, ink.gamma_multiply(0.75_f32)),
                            );
                        }
                        if name_resp.clicked() {
                            *action = Some(HubAction::OpenPerson(owner.to_owned()));
                        }
                    } else if !owner_label.is_empty() {
                        name_resp.on_hover_text(owner_label);
                    }
                    if let Some((ep, ep_galley)) = epoch_galley {
                        let ep_h = ep_galley.size().y;
                        let ep_size = egui::vec2(
                            ep_galley.size().x + epoch_pad.x * 2.0_f32,
                            ep_h + epoch_pad.y * 2.0_f32,
                        );
                        let (ep_rect, ep_resp) =
                            ui.allocate_exact_size(ep_size, egui::Sense::hover());
                        ui.painter().rect(
                            ep_rect,
                            4,
                            dual_wash(p, dark, hue),
                            Stroke::new(0.75_f32, dual_border(p, dark, hue)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().galley(
                            egui::pos2(
                                ep_rect.left() + epoch_pad.x,
                                ep_rect.center().y - ep_h * 0.5_f32,
                            ),
                            ep_galley,
                            ink,
                        );
                        ep_resp.on_hover_text(format!(
                            "{owner_label} · active character epoch {ep}"
                        ));
                    }
                };
                if inner_w >= 300.0_f32 {
                    ui.horizontal(|ui| {
                        ui.set_width(inner_w);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !short_issued.is_empty() {
                                ui.label(
                                    RichText::new(&short_issued)
                                        .size(11.5_f32)
                                        .color(p.muted),
                                )
                                .on_hover_text(format!("Issued {issued_utc}"));
                            }
                            if let Some((_, rev)) = href.rsplit_once('@') {
                                micro_badge(ui, &format!("v{rev}"), p.muted, &href);
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| draw_owner(ui, &mut *action),
                            );
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        draw_owner(ui, &mut *action);
                        if let Some((_, rev)) = href.rsplit_once('@') {
                            micro_badge(ui, &format!("v{rev}"), p.muted, &href);
                        }
                        if !short_issued.is_empty() {
                            ui.label(
                                RichText::new(&short_issued)
                                    .size(11.5_f32)
                                    .color(p.muted),
                            )
                            .on_hover_text(format!("Issued {issued_utc}"));
                        }
                    });
                }
                ui.add_space(2.0_f32);

                // Row 2: Editorial Instrument Serif folio title (bounded for clean 2x2 height) + Activity link
                let card_title = home::short_text(title_txt, 88);
                let title_hover = if card_title != title_txt {
                    format!("{title_txt}\n{href}")
                } else {
                    href.clone()
                };
                if ui
                    .add(
                        egui::Label::new(design::display(&card_title, 18.5_f32).color(p.text))
                            .wrap()
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(title_hover)
                    .clicked()
                {
                    *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                }

                if let Some(act) = self.home_index.activity(work) {
                    let act_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("Activity · {}", act.title))
                                    .size(12.0_f32)
                                    .color(p.accent),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&act.title);
                    if act_resp.hovered() {
                        let ar = act_resp.rect;
                        ui.painter().line_segment(
                            [
                                egui::pos2(ar.left(), ar.bottom() - 1.0_f32),
                                egui::pos2(ar.right(), ar.bottom() - 1.0_f32),
                            ],
                            Stroke::new(1.0_f32, p.accent.gamma_multiply(0.75_f32)),
                        );
                    }
                    if act_resp.clicked() {
                        *action = Some(HubAction::OpenActivity(work.to_owned()));
                    }
                }
                ui.add_space(2.5_f32);

                // Row 3: Honest edition verdict (Scope + Open qualifications first, then Checks + Operator verdict)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                    micro_badge(
                        ui,
                        scope_label,
                        scope_tint,
                        "Issuer's declared scope for this edition",
                    );
                    if gaps > 0 {
                        micro_badge(
                            ui,
                            &counted(gaps as u64, "open item", "open items"),
                            theme::ACCENT,
                            &open_hover,
                        );
                    }
                    if check_has_issues {
                        if let Some(ref sum) = check_summary {
                            let issue_col = if sum.passed > 0 {
                                theme::ACCENT
                            } else {
                                PEER_CONCERN_COLOR
                            };
                            let stamp_lbl = if sum.total > 1 {
                                format!("! CHECK ISSUE · {}/{}", sum.issues, sum.total)
                            } else {
                                "! CHECK ISSUE".to_owned()
                            };
                            verification_seal_stamp(
                                ui,
                                &stamp_lbl,
                                issue_col,
                                true,
                                &sum.hover_text(),
                            );
                        }
                    } else if check_all_passed {
                        if let Some(ref sum) = check_summary {
                            let mut seal_hover = sum.hover_text();
                            if s(b, "scope") == "partial" || gaps > 0 {
                                seal_hover.push_str(
                                    "\nNote: issuer declared this edition partial or with open items.",
                                );
                            }
                            verification_seal_stamp(
                                ui,
                                "VERIFIED SEAL",
                                theme::GREEN,
                                false,
                                &seal_hover,
                            );
                        }
                    } else if accepted_without_checks {
                        let base = review_badge
                            .as_ref()
                            .map(|(_, _, h, _)| h.as_str())
                            .unwrap_or("Operator verdict: Accepted");
                        let hover = format!(
                            "{base}\n0 receiving checks recorded for this edition — operator acceptance is distinct from a Verified Seal."
                        );
                        operator_accepted_stamp(
                            ui,
                            "ACCEPTED · NO CHECKS",
                            theme::BLUE,
                            false,
                            &hover,
                        );
                    } else if let Some(ref sum) = check_summary {
                        if sum.is_partially_resolved() {
                            micro_badge(
                                ui,
                                &format!("{}/{} checks passed", sum.passed, sum.total),
                                p.muted,
                                &sum.hover_text(),
                            );
                        } else {
                            micro_badge(
                                ui,
                                &counted(sum.total as u64, "receiving check", "receiving checks"),
                                p.muted,
                                &sum.hover_text(),
                            );
                        }
                    }
                    if !accepted_without_checks {
                        if let Some((ref label, color, ref hover, _)) = review_badge {
                            micro_badge(ui, label, color, hover);
                        }
                    }
                    if let Some((ref label, color, ref hover)) = peer_review_badge {
                        micro_badge(ui, label, color, hover);
                    }
                });
                ui.add_space(1.5_f32);

                // Row 4: Aligned file-count summary + 3px architectural hairline + Discipline Spectrum Strip
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0_f32;
                    ui.horizontal(|ui| {
                        ui.set_width(inner_w);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !file_meta_right.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&file_meta_right)
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    )
                                    .truncate(),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    theme::glyph(ui, Icon::Files, p.muted);
                                    if files.is_empty() {
                                        ui.label(
                                            RichText::new("No files listed")
                                                .size(12.5_f32)
                                                .color(p.muted),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new(counted(
                                                files.len() as u64,
                                                "file",
                                                "files",
                                            ))
                                            .size(12.5_f32)
                                            .strong()
                                            .color(p.text),
                                        );
                                    }
                                },
                            );
                        });
                    });
                });

                if !files.is_empty() {
                    ui.add_space(1.0_f32);
                    let bar_w = inner_w.max(40.0_f32);
                    let (bar_r, bar_resp) =
                        ui.allocate_exact_size(egui::vec2(bar_w, 5.5_f32), egui::Sense::hover());
                    paint_discipline_spectrum_bar(
                        ui.painter(),
                        bar_r,
                        &discipline_counts,
                        files.len(),
                        p,
                        dark,
                        true,
                    );
                    let mut breakdown = format!(
                        "Discipline composition — {}",
                        counted(files.len() as u64, "file", "files")
                    );
                    for (&slot, &n) in &discipline_counts {
                        let pct = ((n as f32 / files.len() as f32) * 100.0_f32).round() as usize;
                        breakdown.push_str(&format!(
                            "\n• {}: {} ({pct}%)",
                            slot.label(),
                            counted(n as u64, "file", "files")
                        ));
                    }
                    bar_resp.on_hover_text(breakdown);

                    // Dynamic Discipline Spectrum Strip: strictly reflects real file disciplines present
                    // in this package (zero hardcoded hardware ghost slots).
                    ui.add_space(1.5_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 2.0_f32);
                        for (&slot, &n) in &discipline_counts {
                            paint_discipline_slot(ui, slot, n, files.len());
                        }
                    });
                }

                // Row 5: Supported use excerpt (1-line crisp truncation with full hover for clean 2x2 gallery rhythm)
                let use_txt = s(b, "supported_use");
                if !use_txt.is_empty() {
                    ui.add_space(2.0_f32);
                    ui.add(
                        egui::Label::new(RichText::new(use_txt).size(12.0_f32).color(p.muted))
                            .truncate(),
                    )
                    .on_hover_text(use_txt);
                }

                // Row 6: Compact single-row quick-open file chips
                if !files.is_empty() {
                    ui.add_space(2.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 4.0_f32);
                        for f in files.iter().take(4) {
                            let path = asset_path(assets, f);
                            let slot = classify_discipline(path);
                            let basename = ai_personas::library_folders::split(path).1;
                            let short_name = home::short_text(basename, 22);
                            let hover = format!("Preview {path}\n{} · {f}", slot.code());
                            if file_chip(ui, &short_name, slot.color(), &hover) {
                                *action = Some(HubAction::OpenFile {
                                    delivery: href.clone(),
                                    work: work.to_owned(),
                                    file: (*f).to_owned(),
                                });
                            }
                        }
                        if files.len() > 4
                            && ui
                                .link(
                                    RichText::new(format!(
                                        "+{}",
                                        counted((files.len() - 4) as u64, "more", "more")
                                    ))
                                    .size(11.5_f32),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "Open delivery to view all {}",
                                    counted(files.len() as u64, "file", "files")
                                ))
                                .clicked()
                        {
                            *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                        }
                    });
                }

                // Row 7: Concise review attribution note when reviewer/brief metadata is present
                if let Some((_, _, ref hover, Some(ref attribution))) = review_badge {
                    ui.add_space(3.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(attribution).size(11.0_f32).color(p.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(hover);
                }

                // Row 8: Cleanly aligned footer action bar with crisp "Open Delivery →" CTA
                ui.add_space(3.0_f32);
                ui.separator();
                ui.add_space(2.0_f32);

                let draw_open_btn = |ui: &mut Ui, action: &mut Option<HubAction>| {
                    if ui
                        .add(theme::primary("Open Delivery →"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Open delivery package, preview files, and inspect checks")
                        .clicked()
                    {
                        *action = Some(HubAction::OpenDelivery(href.clone(), work.to_owned()));
                    }
                };
                let draw_secondary_btns = |ui: &mut Ui, action: &mut Option<HubAction>| {
                    let saved_pad = ui.spacing().button_padding;
                    let saved_gap = ui.spacing().item_spacing.x;
                    ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 4.0_f32);
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Save handoff…").size(12.5_f32))
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Save the printable delivery sheet and its exact files")
                        .clicked()
                    {
                        *action = Some(HubAction::SaveHandoff(
                            href.clone(),
                            title_txt.to_owned(),
                            files.len(),
                        ));
                    }
                    if files.len() > 1
                        && ui
                            .add(
                                egui::Button::new(RichText::new("Save ZIP…").size(12.5_f32))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Collect all issued files into a ZIP archive")
                            .clicked()
                    {
                        *action = Some(HubAction::SaveZip(href.clone(), title_txt.to_owned()));
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Feedback…").size(12.5_f32))
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "Write feedback to {} about this edition",
                            self.label(owner)
                        ))
                        .clicked()
                    {
                        *action = Some(HubAction::Feedback {
                            reference: href.clone(),
                            work: work.to_owned(),
                            owner: owner.to_owned(),
                            title: title_txt.to_owned(),
                        });
                    }
                    ui.spacing_mut().button_padding = saved_pad;
                    ui.spacing_mut().item_spacing.x = saved_gap;
                };

                let single_row_footer =
                    inner_w >= if files.len() > 1 { 460.0_f32 } else { 375.0_f32 };
                if single_row_footer {
                    ui.horizontal(|ui| {
                        ui.set_width(inner_w);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            draw_open_btn(ui, &mut *action);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| draw_secondary_btns(ui, &mut *action),
                            );
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        draw_open_btn(ui, &mut *action);
                        draw_secondary_btns(ui, &mut *action);
                    });
                }
            });

        // Blueprint 4-corner registration ticks + top-edge Folio Discipline Mini-Spectrum Rail
        let r = frame.response.rect;
        paint_blueprint_ticks(ui.painter(), r, p.border, ink);
        if r.width() > 36.0_f32 {
            if !discipline_counts.is_empty() && !files.is_empty() {
                let rail_rect = egui::Rect::from_min_max(
                    egui::pos2(r.left() + 14.0_f32, r.top() + 1.0_f32),
                    egui::pos2(r.right() - 14.0_f32, r.top() + 3.5_f32),
                );
                paint_discipline_spectrum_bar(
                    ui.painter(),
                    rail_rect,
                    &discipline_counts,
                    files.len(),
                    p,
                    dark,
                    false,
                );
            } else {
                ui.painter().line_segment(
                    [
                        egui::pos2(r.left() + 14.0_f32, r.top() + 1.5_f32),
                        egui::pos2(r.right() - 14.0_f32, r.top() + 1.5_f32),
                    ],
                    Stroke::new(2.0_f32, ink),
                );
            }
        }
    }
}
