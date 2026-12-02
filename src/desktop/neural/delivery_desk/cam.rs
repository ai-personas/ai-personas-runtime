//! Local receiving inspection of one exact issue. Never a supplier submission.
mod plot;
use super::*;
use crate::desktop::artifacts::PreviewCancellation;
use plot::{Archive, Bounds, Info, Plot};
use std::{fmt::Write as _, path::Path};

const TOP_COPPER_HUE: Color32 = Color32::from_rgb(245, 148, 96);
const BOTTOM_COPPER_HUE: Color32 = Color32::from_rgb(84, 198, 224);
const OUTLINE_HUE: Color32 = Color32::from_rgb(202, 218, 234);

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerRole {
    Drill,
    Outline,
    Legend,
    Paste,
    Copper,
    Soldermask,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerSide {
    Top,
    Bottom,
    Inner,
    Both,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayerKind {
    role: LayerRole,
    side: LayerSide,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerPreset {
    All,
    TopSide,
    BottomSide,
    DrillOutline,
}

fn is_layer_keyword(token: &str) -> bool {
    matches!(
        token,
        "cu" | "copper"
            | "mask"
            | "soldermask"
            | "silk"
            | "silks"
            | "silkscreen"
            | "legend"
            | "paste"
            | "solderpaste"
            | "fab"
            | "crtyd"
            | "courtyard"
            | "adhes"
            | "adhesive"
    )
}

fn is_inner_token(token: &str) -> bool {
    token == "inner"
        || token == "inr"
        || token
            .strip_prefix("in")
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        || token
            .strip_prefix("inner")
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn classify_layer(path: &str, function: &str) -> LayerKind {
    if plot::format(path) == Some("Excellon") {
        return LayerKind {
            role: LayerRole::Drill,
            side: LayerSide::Both,
        };
    }

    let mut role = None;
    let mut side = None;

    if !function.is_empty() {
        let mut parts = function.split(',').map(str::trim);
        if let Some(first) = parts.next() {
            role = match first.to_ascii_lowercase().as_str() {
                "copper" => Some(LayerRole::Copper),
                "soldermask" => Some(LayerRole::Soldermask),
                "legend" | "silkscreen" => Some(LayerRole::Legend),
                "paste" => Some(LayerRole::Paste),
                "profile" | "outline" => Some(LayerRole::Outline),
                "plated" | "nonplated" | "drill" | "drillmap" | "mixedplating" => {
                    Some(LayerRole::Drill)
                }
                _ => None,
            };
        }
        for token in function.split(',').map(|s| s.trim().to_ascii_lowercase()) {
            match token.as_str() {
                "top" => side = Some(LayerSide::Top),
                "bot" | "bottom" => side = Some(LayerSide::Bottom),
                "inr" | "inner" => side = Some(LayerSide::Inner),
                _ => {}
            }
        }
    }

    if matches!(role, Some(LayerRole::Drill | LayerRole::Outline)) {
        return LayerKind {
            role: role.unwrap_or(LayerRole::Other),
            side: LayerSide::Both,
        };
    }

    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name.as_str(), ""), |(s, e)| (s, e));

    let (ext_role, ext_side) = match ext {
        "drl" | "xln" | "exc" => (Some(LayerRole::Drill), Some(LayerSide::Both)),
        "gtl" => (Some(LayerRole::Copper), Some(LayerSide::Top)),
        "gbl" => (Some(LayerRole::Copper), Some(LayerSide::Bottom)),
        "gts" => (Some(LayerRole::Soldermask), Some(LayerSide::Top)),
        "gbs" => (Some(LayerRole::Soldermask), Some(LayerSide::Bottom)),
        "gto" => (Some(LayerRole::Legend), Some(LayerSide::Top)),
        "gbo" => (Some(LayerRole::Legend), Some(LayerSide::Bottom)),
        "gtp" => (Some(LayerRole::Paste), Some(LayerSide::Top)),
        "gbp" => (Some(LayerRole::Paste), Some(LayerSide::Bottom)),
        "gko" | "gml" | "gm1" => (Some(LayerRole::Outline), Some(LayerSide::Both)),
        _ if ext
            .strip_prefix('g')
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())) =>
        {
            (Some(LayerRole::Copper), Some(LayerSide::Inner))
        }
        _ => (None, None),
    };
    role = role.or(ext_role);
    side = side.or(ext_side);

    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    if role.is_none() {
        let has_tok = |list: &[&str]| tokens.iter().any(|t| list.contains(t));
        role = if has_tok(&["drl", "drill", "pth", "npth", "ncdrill", "excellon"])
            || stem.contains("drill")
            || stem.contains("npth")
            || (stem.contains("pth") && !stem.contains("depth"))
        {
            Some(LayerRole::Drill)
        } else if has_tok(&[
            "edge",
            "cuts",
            "edgecuts",
            "outline",
            "profile",
            "keepout",
            "border",
            "milling",
            "cutout",
            "mech",
            "mechanical",
            "gm1",
            "gko",
            "gml",
        ]) || stem.contains("edgecuts")
            || stem.contains("outline")
            || stem.contains("profile")
            || stem.contains("keepout")
        {
            Some(LayerRole::Outline)
        } else if has_tok(&[
            "paste",
            "solderpaste",
            "tcream",
            "bcream",
            "gtp",
            "gbp",
            "crc",
            "crs",
        ]) || stem.contains("paste")
            || stem.contains("cream")
        {
            Some(LayerRole::Paste)
        } else if has_tok(&[
            "mask",
            "soldermask",
            "tstop",
            "bstop",
            "tsm",
            "bsm",
            "gts",
            "gbs",
            "stc",
            "sts",
        ]) || stem.contains("mask")
            || stem.contains("tstop")
            || stem.contains("bstop")
        {
            Some(LayerRole::Soldermask)
        } else if has_tok(&[
            "silk",
            "silks",
            "silkscreen",
            "legend",
            "overlay",
            "tplace",
            "bplace",
            "gto",
            "gbo",
            "plc",
            "pls",
        ]) || stem.contains("silk")
            || stem.contains("legend")
            || stem.contains("overlay")
        {
            Some(LayerRole::Legend)
        } else if has_tok(&[
            "cu",
            "copper",
            "gtl",
            "gbl",
            "cmp",
            "sol",
            "toplayer",
            "bottomlayer",
            "botlayer",
            "signal",
            "gnd",
            "pwr",
            "plane",
        ]) || stem.contains("copper")
        {
            Some(LayerRole::Copper)
        } else {
            None
        };
    }

    if matches!(role, Some(LayerRole::Drill | LayerRole::Outline)) {
        return LayerKind {
            role: role.unwrap_or(LayerRole::Other),
            side: LayerSide::Both,
        };
    }

    if side.is_none() {
        for pair in tokens.windows(2) {
            if is_layer_keyword(pair[1]) {
                match pair[0] {
                    "f" | "front" => {
                        side = Some(LayerSide::Top);
                        break;
                    }
                    "b" | "back" => {
                        side = Some(LayerSide::Bottom);
                        break;
                    }
                    t if is_inner_token(t) => {
                        side = Some(LayerSide::Inner);
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if side.is_none() {
        let has_tok = |list: &[&str]| tokens.iter().any(|t| list.contains(t));
        side = if has_tok(&[
            "top",
            "front",
            "toplayer",
            "topcopper",
            "topmask",
            "topsilk",
            "topsilkscreen",
            "toppaste",
            "topoverlay",
            "tstop",
            "tcream",
            "tplace",
            "tsm",
            "gtl",
            "gts",
            "gto",
            "gtp",
        ]) {
            Some(LayerSide::Top)
        } else if has_tok(&[
            "bot",
            "bottom",
            "back",
            "bottomlayer",
            "botlayer",
            "bottomcopper",
            "botcopper",
            "bottommask",
            "botmask",
            "bottomsilk",
            "botsilk",
            "bottomsilkscreen",
            "bottompaste",
            "botpaste",
            "bottomoverlay",
            "bstop",
            "bcream",
            "bplace",
            "bsm",
            "gbl",
            "gbs",
            "gbo",
            "gbp",
        ]) {
            Some(LayerSide::Bottom)
        } else if tokens.iter().any(|t| is_inner_token(t)) {
            Some(LayerSide::Inner)
        } else if stem.contains("bottom") || stem.contains("bstop") || stem.contains("bcream") {
            Some(LayerSide::Bottom)
        } else if stem.contains("front") || stem.contains("tstop") || stem.contains("tcream") {
            Some(LayerSide::Top)
        } else if stem.contains("back") {
            Some(LayerSide::Bottom)
        } else if stem.contains("top") && !stem.contains("stop") {
            Some(LayerSide::Top)
        } else {
            None
        };
    }

    LayerKind {
        role: role.unwrap_or(LayerRole::Other),
        side: side.unwrap_or(LayerSide::Both),
    }
}

fn layer_style(kind: LayerKind, index: usize) -> (u8, Color32) {
    const INNER_PALETTE: [[u8; 3]; 4] = [
        [224, 188, 92],
        [118, 206, 166],
        [136, 172, 238],
        [232, 138, 174],
    ];
    const OTHER_PALETTE: [[u8; 3]; 6] = [
        [242, 164, 99],
        [76, 209, 201],
        [178, 148, 239],
        [238, 201, 98],
        [122, 190, 117],
        [112, 170, 235],
    ];
    let (order, [r, g, b]) = match (kind.role, kind.side) {
        (LayerRole::Drill, _) => (6, [250, 251, 249]),
        (LayerRole::Outline, _) => (5, [202, 218, 234]),
        (LayerRole::Legend, LayerSide::Top) => (4, [246, 214, 106]),
        (LayerRole::Legend, LayerSide::Bottom) => (4, [208, 224, 138]),
        (LayerRole::Legend, _) => (4, [242, 205, 105]),
        (LayerRole::Paste, LayerSide::Top) => (3, [238, 122, 144]),
        (LayerRole::Paste, LayerSide::Bottom) => (3, [126, 176, 238]),
        (LayerRole::Paste, _) => (3, [218, 152, 184]),
        (LayerRole::Copper, LayerSide::Top) => (2, [245, 148, 96]),
        (LayerRole::Copper, LayerSide::Bottom) => (2, [84, 198, 224]),
        (LayerRole::Copper, LayerSide::Inner) => (1, INNER_PALETTE[index % INNER_PALETTE.len()]),
        (LayerRole::Copper, LayerSide::Both) => (2, [245, 148, 96]),
        (LayerRole::Soldermask, LayerSide::Top) => (0, [126, 204, 122]),
        (LayerRole::Soldermask, LayerSide::Bottom) => (0, [178, 146, 228]),
        (LayerRole::Soldermask, _) => (0, [139, 204, 119]),
        (LayerRole::Other, _) => (1, OTHER_PALETTE[index % OTHER_PALETTE.len()]),
    };
    (order, Color32::from_rgb(r, g, b))
}

fn layer_short_role(kind: LayerKind) -> &'static str {
    match (kind.role, kind.side) {
        (LayerRole::Drill, _) => "Drill",
        (LayerRole::Outline, _) => "Outline",
        (LayerRole::Copper, LayerSide::Top) => "Top Copper",
        (LayerRole::Copper, LayerSide::Bottom) => "Bottom Copper",
        (LayerRole::Copper, LayerSide::Inner) => "Inner Copper",
        (LayerRole::Copper, LayerSide::Both) => "Copper",
        (LayerRole::Soldermask, LayerSide::Top) => "Top Mask",
        (LayerRole::Soldermask, LayerSide::Bottom) => "Bottom Mask",
        (LayerRole::Soldermask, _) => "Soldermask",
        (LayerRole::Legend, LayerSide::Top) => "Top Silk",
        (LayerRole::Legend, LayerSide::Bottom) => "Bottom Silk",
        (LayerRole::Legend, _) => "Silkscreen",
        (LayerRole::Paste, LayerSide::Top) => "Top Paste",
        (LayerRole::Paste, LayerSide::Bottom) => "Bottom Paste",
        (LayerRole::Paste, _) => "Paste",
        (LayerRole::Other, LayerSide::Top) => "Top Layer",
        (LayerRole::Other, LayerSide::Bottom) => "Bottom Layer",
        (LayerRole::Other, LayerSide::Inner) => "Inner Layer",
        (LayerRole::Other, LayerSide::Both) => "CAM Layer",
    }
}

fn preset_matches(kind: LayerKind, preset: LayerPreset) -> bool {
    match preset {
        LayerPreset::All => true,
        LayerPreset::TopSide => {
            kind.side == LayerSide::Top || kind.role == LayerRole::Outline
        }
        LayerPreset::BottomSide => {
            kind.side == LayerSide::Bottom || kind.role == LayerRole::Outline
        }
        LayerPreset::DrillOutline => {
            matches!(kind.role, LayerRole::Drill | LayerRole::Outline)
        }
    }
}

fn folder_of(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(dir, _)| dir)
}

fn smart_basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn extent([[l, b], [r, t]]: Bounds) -> String {
    format!("X {l:.6} to {r:.6}; Y {b:.6} to {t:.6} mm")
}

fn layer_description(info: &Info, kind: LayerKind) -> String {
    let role = if info.function.is_empty() {
        layer_short_role(kind)
    } else {
        info.function.as_str()
    };
    if info.polarity == "Negative" {
        format!("{role} · negative film")
    } else {
        role.into()
    }
}

fn round_drills(info: &Info) -> String {
    info.round_hits
        .iter()
        .map(|(diam, n)| format!("{n} × Ø{diam} mm"))
        .collect::<Vec<_>>()
        .join("; ")
}

struct OverlayLayer {
    info: Info,
    hash: String,
    texture: egui::TextureHandle,
    kind: LayerKind,
    color: Color32,
    visible: bool,
}

struct Overlay {
    renderer: String,
    bounds: Bounds,
    layers: Vec<OverlayLayer>,
    zoom: f32,
    pan: egui::Vec2,
}

impl Overlay {
    fn new(ctx: &egui::Context, p: Plot) -> Self {
        let mut layers: Vec<_> = p
            .layers
            .into_iter()
            .enumerate()
            .map(|(i, (info, hash, image))| {
                let kind = classify_layer(&info.path, &info.function);
                let (order, color) = layer_style(kind, i);
                let texture =
                    ctx.load_texture(format!("cam-{hash}"), image, egui::TextureOptions::LINEAR);
                (
                    order,
                    OverlayLayer {
                        info,
                        hash,
                        texture,
                        kind,
                        color,
                        visible: true,
                    },
                )
            })
            .collect();
        layers.sort_by_key(|(order, _)| *order); // paint order, not a physical stackup
        Self {
            renderer: p.renderer,
            bounds: p.bounds,
            layers: layers.into_iter().map(|(_, l)| l).collect(),
            zoom: 1.0_f32,
            pan: egui::Vec2::ZERO,
        }
    }

    fn visible_count(&self) -> usize {
        self.layers.iter().filter(|l| l.visible).count()
    }

    fn details(&self, archive: &Archive) -> String {
        let src = &archive.source;
        let mut out = format!(
            "CAM overlay · {}\nIssued by {}: {}\n{}\n{} · {}\nZIP SHA-256: {}\nPlot bounds (including stroke widths): {}\nSelected layers in paint order; bottom files are not mirrored.\n",
            self.renderer,
            src.at_issue.issuer,
            src.title,
            src.edition,
            src.path,
            src.file,
            src.sha256,
            extent(self.bounds)
        );
        for l in &self.layers {
            let _ = writeln!(
                out,
                "{}  {}  {}",
                if l.visible { "shown" } else { "hidden" },
                l.hash,
                l.info.path
            );
            let _ = writeln!(
                out,
                "  {} · {} · {}",
                layer_description(&l.info, l.kind),
                counted(l.info.objects as u64, "object", "objects"),
                l.info.bounds.map_or_else(|| "empty".into(), extent)
            );
            if !l.info.round_hits.is_empty() {
                let _ = writeln!(out, "  Round drill hits: {}", round_drills(&l.info));
            }
            for note in &l.info.warnings {
                let _ = writeln!(out, "  Parser: {note}");
            }
        }
        let selected: BTreeSet<_> = self.layers.iter().map(|l| &l.info.path).collect();
        for path in &archive.paths {
            if !selected.contains(path) {
                let _ = writeln!(out, "not plotted  {path}");
            }
        }
        out + "Only recognized, selected Gerber/Excellon files are plotted. Local artwork inspection; no registration verdict, order, fabrication or physical receipt."
    }

    fn fit(&mut self) {
        self.zoom = 1.0_f32;
        self.pan = egui::Vec2::ZERO;
    }

    fn zoom_by(&mut self, by: f32) {
        let zoom = (self.zoom * by).clamp(1.0_f32, 24.0_f32);
        self.pan *= zoom / self.zoom;
        self.zoom = zoom;
    }

    fn canvas(&mut self, ui: &mut Ui, h: f32) {
        let p = theme::palette(ui);
        let [[x0, y0], [x1, y1]] = self.bounds;
        let (w, ht) = (x1 - x0, y1 - y0);
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.0_f32), h),
            egui::Sense::click_and_drag(),
        );
        if resp.dragged() {
            self.pan += resp.drag_delta();
        }
        if resp.double_clicked() {
            self.fit();
        }
        let size = rect.shrink(12.0_f32).size();
        let scale = (f64::from(size.x) / w)
            .min(f64::from(size.y) / ht)
            .max(0.0_f64)
            * f64::from(self.zoom);
        let dest = egui::Rect::from_center_size(
            rect.center() + self.pan,
            egui::vec2((w * scale) as f32, (ht * scale) as f32),
        );
        let paint = ui.painter_at(rect);
        let radius = egui::CornerRadius::same(6);
        paint.rect_filled(rect, radius, Color32::from_rgb(16, 25, 31));
        let uv = egui::Rect::from_min_max(
            egui::pos2(0.0_f32, 0.0_f32),
            egui::pos2(1.0_f32, 1.0_f32),
        );
        for l in self.layers.iter().filter(|l| l.visible) {
            let alpha = match l.kind.role {
                LayerRole::Drill | LayerRole::Outline => 0.95_f32,
                LayerRole::Soldermask => 0.78_f32,
                _ => 0.88_f32,
            };
            paint.image(l.texture.id(), dest, uv, l.color.gamma_multiply(alpha));
        }
        let visible = self.visible_count();
        if visible == 0 {
            paint.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "No layers active",
                FontId::proportional(15.0_f32),
                Color32::from_rgb(190, 200, 208),
            );
        }
        let hover = resp
            .hover_pos()
            .filter(|pos| scale.is_finite() && scale > 0.0_f64 && rect.contains(*pos) && dest.contains(*pos));
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if hover.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let cursor = hover.map(|pos| {
            let x = x0 + f64::from(pos.x - dest.left()) / scale;
            let y = y1 - f64::from(pos.y - dest.top()) / scale;
            format!("X {x:.2}  Y {y:.2} mm")
        });
        if let (Some(pos), Some(coord)) = (hover, cursor.as_deref()) {
            let guide = Stroke::new(
                0.75_f32,
                Color32::from_rgba_unmultiplied(148, 220, 196, 68),
            );
            paint.line_segment(
                [egui::pos2(rect.left(), pos.y), egui::pos2(rect.right(), pos.y)],
                guide,
            );
            paint.line_segment(
                [egui::pos2(pos.x, rect.top()), egui::pos2(pos.x, rect.bottom())],
                guide,
            );
            let pill_text = Color32::from_rgb(232, 245, 239);
            let galley = egui::WidgetText::from(
                RichText::new(coord)
                    .monospace()
                    .size(11.5_f32)
                    .color(pill_text),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Monospace,
            );
            let pad = egui::vec2(8.0_f32, 4.0_f32);
            let pill_size = galley.size() + pad * 2.0_f32;
            let inset = 8.0_f32;
            let offset_x = 14.0_f32;
            let offset_up = 22.0_f32;
            let offset_down = 18.0_f32;
            let mut pill_min = egui::pos2(pos.x + offset_x, pos.y - offset_up - pill_size.y);
            if pill_min.x + pill_size.x > rect.right() - inset {
                pill_min.x = pos.x - offset_x - pill_size.x;
            }
            if pill_min.y < rect.top() + inset {
                pill_min.y = pos.y + offset_down;
            }
            let min_x = rect.left() + inset;
            let max_x = (rect.right() - inset - pill_size.x).max(min_x);
            let min_y = rect.top() + inset;
            let max_y = (rect.bottom() - inset - pill_size.y).max(min_y);
            pill_min.x = pill_min.x.clamp(min_x, max_x);
            pill_min.y = pill_min.y.clamp(min_y, max_y);
            let pill_rect = egui::Rect::from_min_size(pill_min, pill_size);
            paint.rect(
                pill_rect,
                egui::CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(15, 22, 20, 232),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(92, 178, 152, 165),
                ),
                egui::StrokeKind::Inside,
            );
            paint.galley(pill_min + pad, galley, pill_text);
        }
        paint.rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.0_f32,
                if ui.visuals().dark_mode {
                    Color32::from_rgb(54, 72, 78)
                } else {
                    Color32::from_rgb(44, 58, 66)
                },
            ),
            egui::StrokeKind::Inside,
        );
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("Fit")
                .on_hover_text("Fit board to viewport")
                .clicked()
            {
                self.fit();
            }
            if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                self.zoom_by(1.0_f32 / 1.5_f32);
            }
            if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                self.zoom_by(1.5_f32);
            }
            cam_pill(ui, &format!("{:.1}×", self.zoom), theme::BLUE, true);
            ui.label(
                RichText::new(cursor.unwrap_or_else(|| "Drag to pan · double-click to fit".into()))
                    .monospace()
                    .size(12.0_f32)
                    .color(p.muted),
            );
        });
        ui.small(format!(
            "Plotted extent {w:.3} × {ht:.3} mm, including stroke widths."
        ));
    }

    fn controls(&mut self, ui: &mut Ui, list_max_height: f32) {
        let p = theme::palette(ui);
        let total = self.layers.len();
        let visible = self.visible_count();
        let kinds: Vec<LayerKind> = self.layers.iter().map(|l| l.kind).collect();
        let states: Vec<bool> = self.layers.iter().map(|l| l.visible).collect();
        let single_folder = self
            .layers
            .windows(2)
            .all(|w| folder_of(&w[0].info.path) == folder_of(&w[1].info.path));

        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Layers").strong().color(p.text));
                    active_layers_badge(ui, visible, total);
                });
                ui.add_space(3.0_f32);
                if let Some(action) = preset_chips_bar(ui, &kinds, &states, "None") {
                    match action {
                        Some(preset) => {
                            for l in &mut self.layers {
                                l.visible = preset_matches(l.kind, preset);
                            }
                        }
                        None => {
                            for l in &mut self.layers {
                                l.visible = false;
                            }
                        }
                    }
                }
                ui.add_space(3.0_f32);
                ui.separator();
                ui.add_space(3.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("cam-legend")
                    .max_height(list_max_height.max(160.0_f32))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 3.0_f32;
                        for l in self.layers.iter_mut().rev() {
                            let desc = layer_description(&l.info, l.kind);
                            let short_name = smart_basename(&l.info.path);
                            let parent_dir = (!single_folder)
                                .then(|| folder_of(&l.info.path))
                                .flatten();
                            let hover = format!(
                                "{}\n{desc} · {}\n{}\nSHA-256: {}",
                                l.info.path,
                                counted(l.info.objects as u64, "object", "objects"),
                                l.info.bounds.map_or_else(|| "No geometry".into(), extent),
                                l.hash
                            );
                            let hue_ink = p.ink(l.color);
                            egui::Frame::new()
                                .fill(if l.visible { p.panel } else { p.field })
                                .stroke(Stroke::new(
                                    if l.visible { 0.85_f32 } else { 0.5_f32 },
                                    if l.visible {
                                        hue_ink.gamma_multiply(0.45_f32)
                                    } else {
                                        p.border.gamma_multiply(0.55_f32)
                                    },
                                ))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 1.0_f32;
                                    ui.spacing_mut().interact_size.y = 18.0_f32;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                                        ui.checkbox(&mut l.visible, "")
                                            .on_hover_text(&hover);
                                        if layer_swatch(ui, l.color, l.visible, &hover) {
                                            l.visible = !l.visible;
                                        }
                                        let label_resp = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(short_name)
                                                        .monospace()
                                                        .size(11.5_f32)
                                                        .color(if l.visible {
                                                            p.text
                                                        } else {
                                                            p.muted
                                                        }),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(&hover);
                                        if label_resp.clicked() {
                                            l.visible = !l.visible;
                                        }
                                    });
                                    let detail = if l.info.round_hits.is_empty() {
                                        format!(
                                            "{desc} · {}",
                                            counted(l.info.objects as u64, "obj", "objs")
                                        )
                                    } else {
                                        format!("Round hits: {}", round_drills(&l.info))
                                    };
                                    ui.horizontal(|ui| {
                                        ui.add_space(22.0_f32);
                                        let line = if let Some(dir) = parent_dir {
                                            format!("{detail} · {dir}/")
                                        } else {
                                            detail
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .size(10.5_f32)
                                                    .color(if l.visible {
                                                        p.muted
                                                    } else {
                                                        p.muted.gamma_multiply(0.75_f32)
                                                    }),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&hover);
                                    });
                                });
                        }
                        ui.add_space(6.0_f32);
                    });
            });
    }

    fn show(&mut self, ui: &mut Ui, height: f32) {
        if ui.available_width() >= 735.0_f32 {
            let width = ui.available_width();
            let gap = 10.0_f32;
            let panel_w = (width * 0.30_f32).clamp(278.0_f32, 344.0_f32);
            let canvas_w = (width - gap - panel_w).max(320.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.vertical(|ui| {
                    ui.set_width(canvas_w);
                    self.canvas(ui, height);
                });
                ui.vertical(|ui| {
                    ui.set_width(panel_w);
                    self.controls(ui, height - 26.0_f32);
                });
            });
        } else {
            self.canvas(ui, height);
            ui.add_space(6.0_f32);
            egui::CollapsingHeader::new(format!(
                "Layers · {}/{} active",
                self.visible_count(),
                self.layers.len()
            ))
            .default_open(true)
            .show(ui, |ui| self.controls(ui, 260.0_f32));
        }
        let notes = self
            .layers
            .iter()
            .map(|l| l.info.warnings.len())
            .sum::<usize>();
        if notes > 0 {
            ui.add_space(4.0_f32);
            egui::CollapsingHeader::new(format!("Parser notes · {notes}")).show(ui, |ui| {
                for l in &self.layers {
                    for note in &l.info.warnings {
                        ui.label(format!("{}: {note}", l.info.path));
                    }
                }
            });
        }
        ui.add_space(3.0_f32);
        ui.weak(format!(
            "{} · Raster preview in file coordinates, X right and Y up. Colors show plotted artwork, not a physical stackup or fabrication check.",
            self.renderer
        ));
    }
}

enum Reply {
    Directory(Archive),
    Layers(Plot),
}
type Answer = Result<Reply, String>;

pub(super) struct Window {
    root: PathBuf,
    edition: String,
    file: String,
    name: String,
    archive: Option<Arc<Archive>>,
    chosen: Vec<bool>,
    pending: Option<mpsc::Receiver<Answer>>,
    cancel: Arc<PreviewCancellation>,
    overlay: Option<Overlay>,
    error: Option<String>,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Window {
    pub(super) fn new(ctx: &egui::Context, root: &Path, p: &Package, f: &File) -> Self {
        let mut w = Self {
            root: root.into(),
            edition: p.reference.clone(),
            file: f.reference.clone(),
            name: f.path.clone(),
            archive: None,
            chosen: Vec::new(),
            pending: None,
            cancel: Default::default(),
            overlay: None,
            error: None,
        };
        w.open_archive(ctx);
        w
    }

    fn run(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&PreviewCancellation) -> ai_personas::neural::Result<Reply> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.cancel.cancel();
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        self.pending = Some(rx);
        self.error = None;
        self.overlay = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work(&cancel).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn open_archive(&mut self, ctx: &egui::Context) {
        let (root, edition, file) = (self.root.clone(), self.edition.clone(), self.file.clone());
        self.run(ctx, move |cancel| {
            Archive::open(&root, &edition, &file, cancel).map(Reply::Directory)
        });
    }

    fn plot(&mut self, ctx: &egui::Context) {
        let Some(a) = self.archive.clone() else {
            return;
        };
        let paths = a
            .paths
            .iter()
            .zip(&self.chosen)
            .filter(|(_, on)| **on)
            .map(|(p, _)| p.clone())
            .collect::<Vec<_>>();
        self.run(ctx, move |cancel| a.plot(&paths, cancel).map(Reply::Layers));
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending else { return };
        let answer = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The local CAM reader disconnected.".into())
            }
            Ok(a) => a,
        };
        self.pending = None;
        match answer {
            Ok(Reply::Directory(a)) => {
                // Several folders may be different board revisions. Ask rather
                // than silently mixing them; allow cross-folder selection.
                let one = !a.paths.is_empty()
                    && a.paths
                        .windows(2)
                        .all(|w| folder_of(&w[0]) == folder_of(&w[1]));
                self.chosen = vec![one; a.paths.len()];
                self.archive = Some(Arc::new(a));
                if one {
                    self.plot(ctx);
                }
            }
            Ok(Reply::Layers(p)) => self.overlay = Some(Overlay::new(ctx, p)),
            Err(e) => self.error = Some(e),
        }
    }

    fn picker(&mut self, ui: &mut Ui) {
        let Some(a) = self.archive.clone() else {
            if ui.button("Retry reading this issue").clicked() {
                self.open_archive(ui.ctx());
            }
            return;
        };
        if a.paths.is_empty() {
            ui.label("No regular files with recognized Gerber or Excellon extensions in this ZIP. Its original files remain available in the delivery.");
            return;
        }
        let p = theme::palette(ui);
        let kinds: Vec<LayerKind> = a.paths.iter().map(|path| classify_layer(path, "")).collect();
        let selected_n = self.chosen.iter().filter(|on| **on).count();
        ui.label("Select files for one board. Artwork and drills keep their original coordinates. Job files and nested archives are not plotted.");
        ui.add_space(5.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Layers").strong().color(p.text));
            active_layers_badge(ui, selected_n, a.paths.len());
        });
        ui.add_space(4.0_f32);
        if let Some(action) = preset_chips_bar(ui, &kinds, &self.chosen, "Clear") {
            match action {
                Some(preset) => {
                    for (on, kind) in self.chosen.iter_mut().zip(&kinds) {
                        *on = preset_matches(*kind, preset);
                    }
                }
                None => self.chosen.fill(false),
            }
        }
        ui.add_space(5.0_f32);
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt(("cam-layer-picker", &self.edition, &self.file))
                    .max_height(300.0_f32)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, ((path, on), kind)) in
                            a.paths.iter().zip(&mut self.chosen).zip(&kinds).enumerate()
                        {
                            let (_, swatch_color) = layer_style(*kind, i);
                            let role_label = layer_short_role(*kind);
                            let hue_ink = p.ink(swatch_color);
                            egui::Frame::new()
                                .fill(if *on { p.selection } else { p.panel })
                                .stroke(Stroke::new(
                                    if *on { 0.85_f32 } else { 0.5_f32 },
                                    if *on {
                                        hue_ink.gamma_multiply(0.45_f32)
                                    } else {
                                        p.border.gamma_multiply(0.6_f32)
                                    },
                                ))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(7, 4))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        ui.checkbox(on, "");
                                        if layer_swatch(ui, swatch_color, *on, role_label) {
                                            *on = !*on;
                                        }
                                        cam_pill(ui, role_label, swatch_color, true);
                                        let label_resp = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(path)
                                                        .monospace()
                                                        .size(12.5_f32)
                                                        .color(if *on { p.text } else { p.muted }),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(path);
                                        if label_resp.clicked() {
                                            *on = !*on;
                                        }
                                    });
                                });
                            ui.add_space(3.0_f32);
                        }
                    });
            });
        ui.add_space(6.0_f32);
        let n = self.chosen.iter().filter(|on| **on).count();
        if ui
            .add_enabled(n > 0, theme::primary(&format!("Plot selected files · {n}")))
            .clicked()
        {
            self.plot(ui.ctx());
        }
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        issuer: &str,
        owner_color: Color32,
        owner_sigil: Option<design::PersonaSigilSpec>,
        title: &str,
        height: f32,
        open: &mut bool,
    ) -> bool {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let issuer_ink = p.ink(owner_color);
        let mut choose = false;
        let mut feedback = false;
        let mut copy_details = false;

        let header_resp = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(15.0_f32).strong().color(p.text),
                                )
                                .small()
                                .min_size(egui::vec2(24.0_f32, 22.0_f32)),
                            )
                            .on_hover_text("Close CAM layer overlay")
                            .clicked()
                        {
                            *open = false;
                        }
                        if self.overlay.is_some() {
                            if let Some(a) = &self.archive {
                                let n = self.chosen.iter().filter(|on| **on).count();
                                let total = a.paths.len();
                                cam_pill(
                                    ui,
                                    &format!("{}/{} plotted", number(n as u64), number(total as u64)),
                                    if n == total { theme::GREEN } else { TEAL },
                                    true,
                                );
                            }
                            feedback = ui
                                .small_button(format!("Feedback to {issuer}…"))
                                .on_hover_text("Open an unsent message about this exact edition")
                                .clicked();
                            copy_details = ui
                                .small_button("Copy details")
                                .on_hover_text("Copy layer hashes, bounds, and view metadata")
                                .clicked();
                            choose = ui
                                .small_button("Choose files…")
                                .on_hover_text("Select the layers for one board within this ZIP")
                                .clicked();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            cam_pill(ui, "CAM OVERLAY", TOP_COPPER_HUE, true);
                            cam_pill(ui, "Local inspection", TEAL, false);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&self.name)
                                        .monospace()
                                        .size(12.5_f32)
                                        .strong()
                                        .color(p.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(format!("{}\n{}", self.name, self.file));
                        });
                    });
                });
                ui.add_space(3.0_f32);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if let Some(spec) = owner_sigil {
                        let (av, _) = ui.allocate_exact_size(
                            egui::vec2(18.0_f32, 18.0_f32),
                            egui::Sense::hover(),
                        );
                        design::persona_sigil(ui, av, issuer, owner_color, &spec);
                    }
                    ui.label(RichText::new("Issued by").small().color(p.muted));
                    ui.label(RichText::new(issuer).small().strong().color(issuer_ink));
                    ui.label(RichText::new("·").small().color(p.muted));
                    ui.add(
                        egui::Label::new(RichText::new(title).small().color(p.text)).truncate(),
                    )
                    .on_hover_text(format!("{title}\n{}", self.edition));
                });
            })
            .response;

        // Subtle CAD copper-to-teal accent hairline along the top edge of the precision header.
        let hr = header_resp.rect;
        if hr.width() > 36.0_f32 {
            let mid_x = hr.left() + hr.width() * 0.42_f32;
            let y = hr.top() + 1.0_f32;
            let copper = p
                .ink(TOP_COPPER_HUE)
                .gamma_multiply(if dark { 0.80_f32 } else { 0.68_f32 });
            let teal = p
                .ink(TEAL)
                .gamma_multiply(if dark { 0.68_f32 } else { 0.58_f32 });
            ui.painter().line_segment(
                [egui::pos2(hr.left() + 8.0_f32, y), egui::pos2(mid_x, y)],
                Stroke::new(1.75_f32, copper),
            );
            ui.painter().line_segment(
                [egui::pos2(mid_x, y), egui::pos2(hr.right() - 8.0_f32, y)],
                Stroke::new(1.75_f32, teal),
            );
        }

        ui.add_space(6.0_f32);
        if self.pending.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(if self.archive.is_some() {
                    "Plotting selected artwork and drills…"
                } else {
                    "Verifying issued ZIP…"
                });
                if ui.button("Cancel").clicked() {
                    self.cancel.cancel();
                    self.pending = None;
                }
            });
            return false;
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let (Some(a), Some(overlay)) = (&self.archive, &mut self.overlay) else {
            self.picker(ui);
            return false;
        };
        if copy_details {
            ui.ctx().copy_text(overlay.details(a));
        }
        if choose {
            self.overlay = None;
        } else {
            overlay.show(ui, height);
        }
        feedback
    }
}

fn active_layers_badge(ui: &mut Ui, visible: usize, total: usize) {
    let p = theme::palette(ui);
    let color = if total > 0 && visible == total {
        theme::GREEN
    } else if visible > 0 {
        TEAL
    } else {
        p.muted
    };
    cam_pill(
        ui,
        &format!(
            "{}/{} active",
            number(visible as u64),
            counted(total as u64, "layer", "layers"),
        ),
        color,
        false,
    );
}

fn preset_chips_bar(
    ui: &mut Ui,
    kinds: &[LayerKind],
    states: &[bool],
    clear_label: &str,
) -> Option<Option<LayerPreset>> {
    let total = kinds.len();
    let visible = states.iter().filter(|on| **on).count();
    let has_top = kinds.iter().any(|k| k.side == LayerSide::Top);
    let has_bottom = kinds.iter().any(|k| k.side == LayerSide::Bottom);
    let has_mech = kinds
        .iter()
        .any(|k| matches!(k.role, LayerRole::Drill | LayerRole::Outline));
    let exact_match = |preset: LayerPreset| -> bool {
        kinds
            .iter()
            .zip(states)
            .all(|(k, on)| *on == preset_matches(*k, preset))
    };

    let all_active = total > 0 && visible == total;
    let top_active = has_top && visible < total && exact_match(LayerPreset::TopSide);
    let bot_active = has_bottom && visible < total && exact_match(LayerPreset::BottomSide);
    let mech_active = has_mech && visible < total && exact_match(LayerPreset::DrillOutline);

    let mut chosen = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(3.5_f32, 3.0_f32);
        ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
        ui.horizontal_wrapped(|ui| {
            if preset_chip(
                ui,
                "All",
                TEAL,
                all_active,
                total > 0,
                "Show every layer in this board",
                "No layers available",
            ) {
                chosen = Some(Some(LayerPreset::All));
            }
            if preset_chip(
                ui,
                "Top",
                TOP_COPPER_HUE,
                top_active,
                has_top,
                "Show top copper, soldermask, silkscreen, paste, and board outline",
                "No top-side layers detected in this board",
            ) {
                chosen = Some(Some(LayerPreset::TopSide));
            }
            if preset_chip(
                ui,
                "Bottom",
                BOTTOM_COPPER_HUE,
                bot_active,
                has_bottom,
                "Show bottom copper, soldermask, silkscreen, paste, and board outline",
                "No bottom-side layers detected in this board",
            ) {
                chosen = Some(Some(LayerPreset::BottomSide));
            }
            if preset_chip(
                ui,
                "Drill+Edge",
                OUTLINE_HUE,
                mech_active,
                has_mech,
                "Show drill files and board outline / profile only",
                "No drill or board outline layers detected in this board",
            ) {
                chosen = Some(Some(LayerPreset::DrillOutline));
            }
            let p = theme::palette(ui);
            if preset_chip(
                ui,
                clear_label,
                p.muted,
                total > 0 && visible == 0,
                visible > 0,
                "Hide all layers",
                "All layers are already hidden",
            ) {
                chosen = Some(None);
            }
        });
    });
    chosen
}

fn preset_chip(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    active: bool,
    enabled: bool,
    hover_text: &str,
    disabled_text: &str,
) -> bool {
    let p = theme::palette(ui);
    let ink = p.ink(accent);
    let fill = if active {
        ink.gamma_multiply(0.18_f32)
    } else {
        p.header
    };
    let stroke = if active {
        Stroke::new(1.0_f32, ink.gamma_multiply(0.70_f32))
    } else {
        Stroke::new(0.75_f32, p.border)
    };
    let text_color = if !enabled {
        p.muted
    } else if active {
        ink
    } else {
        p.text
    };
    let mut text = RichText::new(label).size(11.0_f32).color(text_color);
    if active {
        text = text.strong();
    }
    let button = egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(11))
        .small();
    let mut resp = ui
        .add_enabled(enabled, button)
        .on_hover_text(hover_text)
        .on_disabled_hover_text(disabled_text);
    if enabled {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn layer_swatch(ui: &mut Ui, color: Color32, active: bool, tooltip: &str) -> bool {
    let p = theme::palette(ui);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(12.0_f32, 12.0_f32), egui::Sense::click());
    let radius = egui::CornerRadius::same(3);
    if active {
        ui.painter().rect_filled(rect, radius, color);
        let border = if ui.visuals().dark_mode {
            Color32::from_white_alpha(70)
        } else {
            Color32::from_black_alpha(75)
        };
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter()
            .rect_filled(rect, radius, color.gamma_multiply(0.18_f32));
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, p.ink(color).gamma_multiply(0.55_f32)),
            egui::StrokeKind::Inside,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

fn cam_pill(ui: &mut Ui, text: &str, color: Color32, mono: bool) {
    let ink = theme::palette(ui).ink(color);
    let mut rt = RichText::new(text).color(ink);
    rt = if mono {
        rt.monospace().size(10.5_f32)
    } else {
        rt.size(theme::SMALL_TEXT)
    };
    egui::Frame::new()
        .fill(ink.gamma_multiply(0.10_f32))
        .stroke(Stroke::new(0.75_f32, ink.gamma_multiply(0.32_f32)))
        .inner_margin(if mono {
            egui::Margin::symmetric(5, 1)
        } else {
            egui::Margin::symmetric(6, 2)
        })
        .corner_radius(if mono { 4 } else { 6 })
        .show(ui, |ui| {
            ui.label(rt);
        });
}

impl App {
    pub(super) fn cam_overlay_window(&mut self, ctx: &egui::Context, p: &Package) {
        let Some(mut w) = self.delivery_desk.cam.take() else {
            return;
        };
        if self.root != w.root
            || w.edition != p.reference
            || self.delivery_desk.selected_file() != Some(&w.file)
        {
            return;
        }
        w.receive(ctx);
        let mut open = true;
        let mut feedback = false;
        let rect = ctx.content_rect().shrink(12.0_f32);
        let bounds = (rect.size() - egui::vec2(24.0_f32, 24.0_f32))
            .max(egui::vec2(1.0_f32, 1.0_f32));
        let owner = s(&p.body, "owner");
        let work = s(&p.body, "work");
        let owner_color = persona_color(owner);
        let owner_sigil = (!owner.is_empty() && !owner.starts_with("operator:"))
            .then(|| self.persona_sigil_spec(owner, (!work.is_empty()).then_some(work)));
        let title = s(&p.body, "title");
        let pal = theme::Palette::new(ctx.style().visuals.dark_mode);
        let default_size = egui::vec2(1180.0_f32, 760.0_f32).min(bounds);
        let canvas_h = (default_size.y - 172.0_f32).clamp(240.0_f32, 540.0_f32);
        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0_f32, pal.border.lerp_to_gamma(pal.muted, 0.25_f32)))
            .corner_radius(egui::CornerRadius::same(9))
            .inner_margin(egui::Margin::same(10))
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if ctx.style().visuals.dark_mode { 140 } else { 48 }),
            });
        egui::Window::new("CAM layer overlay")
            .id(egui::Id::new(("issued-cam", &w.edition, &w.file)))
            .title_bar(false)
            .frame(modal_frame)
            .default_pos(rect.center() - default_size * 0.5_f32)
            .min_size(egui::vec2(260.0_f32, 220.0_f32).min(bounds))
            .max_size(bounds)
            .default_size(default_size)
            .constrain_to(rect)
            .resizable(true)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.set_max_width(ui.available_width());
                feedback = w.body(
                    ui,
                    self.label(owner),
                    owner_color,
                    owner_sigil,
                    title,
                    canvas_h,
                    &mut open,
                );
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        if feedback {
            self.open_delivery_feedback(&p.reference, s(&p.body, "work"), owner, title);
        } else if open {
            self.delivery_desk.cam = Some(w);
        }
    }
}
