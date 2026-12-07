//! Multi-view structured data renderers:
//! - `JsonTreeRenderer` + `JsonTableRenderer` (JSON / GeoJSON / KiCad project / Gerber job / ipynb)
//! - `JsonlRenderer` (JSON Lines / NDJSON)
//! - `CsvTableRenderer` (CSV / TSV / columnar `.dat`)
//! - `XmlTreeRenderer` (XML / net.xml / plist / XSD / XHTML / SVG DOM)
//! - `ConfigOutlineRenderer` (YAML / TOML / INI / CFG / CONF / ENV / KiCad DRC & ERC `.rpt`)
//! - `KicadSexprRenderer` (KiCad PCB / Schematic / Footprint / Symbol / Lib-tables)

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{data_view, design, document, theme};
use eframe::egui::{self, Align, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

const MAX_STRUCTURED_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TREE_NODES: usize = 250_000;

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(JsonTreeRenderer::new()));
    reg.register(Arc::new(JsonTableRenderer::new()));
    reg.register(Arc::new(JsonlRenderer::new()));
    reg.register(Arc::new(CsvTableRenderer::new()));
    reg.register(Arc::new(XmlTreeRenderer::new()));
    reg.register(Arc::new(ConfigOutlineRenderer::new()));
    reg.register(Arc::new(KicadSexprRenderer::new()));
}

// ============================================================================
// Shared presentation & helper utilities
// ============================================================================

fn safe_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn lower_basename(probe: &FileProbe) -> String {
    Path::new(&probe.filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&probe.filename)
        .to_ascii_lowercase()
}

fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn counted(n: usize, singular: &str, plural: &str) -> String {
    format!(
        "{} {}",
        format_count(n),
        if n == 1 { singular } else { plural }
    )
}

fn single_line_excerpt(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(max_chars.min(text.len()) + 3);
    let mut count = 0_usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if count >= max_chars {
            let next = if ch == '\r' || ch == '\n' { ' ' } else { ch };
            return document::truncate_head(out, Some(next), max_chars);
        }
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
            count += 1;
        } else if ch == '\n' || ch == '\t' {
            out.push(' ');
            count += 1;
        } else {
            out.push(ch);
            count += 1;
        }
    }
    out
}

fn chip_pill(ui: &mut Ui, text: &str, fill: Color32, stroke: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, stroke))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.0_f32)
                        .color(fg),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

fn paint_badge_in_row(
    painter: &egui::Painter,
    left: f32,
    center_y: f32,
    text: &str,
    fill: Color32,
    stroke: Color32,
    fg: Color32,
    max_w: f32,
) -> f32 {
    if max_w < 18.0_f32 {
        return 0.0_f32;
    }
    let font = FontId::monospace(10.5_f32);
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, fg);
    job.wrap.max_width = (max_w - 10.0_f32).max(8.0_f32);
    job.wrap.max_rows = 1;
    let galley = painter.layout_job(job);
    let w = (galley.size().x + 9.0_f32).min(max_w);
    let h = (galley.size().y + 3.0_f32).clamp(15.0_f32, 18.0_f32);
    let rect = Rect::from_min_size(Pos2::new(left, center_y - h * 0.5_f32), egui::vec2(w, h));
    painter.rect_filled(rect, 3, fill);
    painter.rect_stroke(rect, 3, Stroke::new(0.75_f32, stroke), egui::StrokeKind::Inside);
    painter.galley(
        Pos2::new(rect.left() + 4.5_f32, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        fg,
    );
    w
}

fn contains_ascii_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() {
        return true;
    }
    if nb.len() > hb.len() {
        return false;
    }
    let first = nb[0];
    let end = hb.len() - nb.len();
    let mut i = 0_usize;
    while i <= end {
        if hb[i].to_ascii_lowercase() == first && hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
            return true;
        }
        i += 1;
    }
    false
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        contains_ascii_ignore_case(haystack, needle_lower)
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

fn lazy_hover_text(
    resp: egui::Response,
    make_text: impl FnOnce() -> String,
) -> egui::Response {
    resp.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(make_text()));
    })
}

fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    text: &str,
    needle: &str,
    base: egui::TextFormat,
    hl_bg: Color32,
) {
    if needle.is_empty() {
        job.append(text, 0.0_f32, base);
        return;
    }
    if text.is_ascii() && needle.is_ascii() {
        let tb = text.as_bytes();
        let nb = needle.as_bytes();
        let nlen = nb.len();
        let mut cursor = 0_usize;
        let mut i = 0_usize;
        while i + nlen <= tb.len() {
            if tb[i].to_ascii_lowercase() == nb[0]
                && tb[i..i + nlen].eq_ignore_ascii_case(nb)
            {
                if i > cursor {
                    job.append(&text[cursor..i], 0.0_f32, base.clone());
                }
                job.append(
                    &text[i..i + nlen],
                    0.0_f32,
                    egui::TextFormat {
                        background: hl_bg,
                        ..base.clone()
                    },
                );
                i += nlen;
                cursor = i;
            } else {
                i += 1;
            }
        }
        if cursor < text.len() {
            job.append(&text[cursor..], 0.0_f32, base);
        }
        return;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        if lower.contains(needle) {
            job.append(
                text,
                0.0_f32,
                egui::TextFormat {
                    background: hl_bg,
                    ..base
                },
            );
        } else {
            job.append(text, 0.0_f32, base);
        }
        return;
    }
    let mut cursor = 0_usize;
    while let Some(pos) = lower[cursor..].find(needle) {
        let start = cursor + pos;
        let end = start + needle.len();
        if start > cursor {
            if let Some(before) = text.get(cursor..start) {
                job.append(before, 0.0_f32, base.clone());
            }
        }
        if let Some(hit) = text.get(start..end) {
            job.append(
                hit,
                0.0_f32,
                egui::TextFormat {
                    background: hl_bg,
                    ..base.clone()
                },
            );
        }
        cursor = end;
    }
    if cursor < text.len() {
        if let Some(tail) = text.get(cursor..) {
            job.append(tail, 0.0_f32, base);
        }
    }
}

fn highlighted_job(
    text: &str,
    needle: &str,
    font_id: FontId,
    color: Color32,
    hl_bg: Color32,
    max_width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width.max(8.0_f32);
    job.wrap.max_rows = 1;
    let base = egui::TextFormat {
        font_id,
        color,
        ..Default::default()
    };
    append_highlighted(&mut job, text, needle, base, hl_bg);
    job
}

fn copy_with_toast(
    ctx: &egui::Context,
    actions: &mut Vec<ShellAction>,
    text: String,
    toast_msg: impl Into<String>,
) {
    ctx.copy_text(text.clone());
    actions.push(ShellAction::CopyText(text));
    actions.push(ShellAction::Toast(toast_msg.into()));
}

fn compact_seg_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    p: theme::Palette,
) -> egui::Response {
    let fill = if active {
        p.selection
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        p.ink_on(p.accent, fill)
    } else {
        p.muted
    };
    let mut rt = RichText::new(label).size(11.5_f32).color(fg);
    if active {
        rt = rt.strong();
    }
    let mut btn = egui::Button::new(rt)
        .small()
        .corner_radius(4)
        .wrap_mode(egui::TextWrapMode::Extend);
    if active {
        btn = btn
            .fill(fill)
            .stroke(Stroke::new(0.75_f32, p.accent.gamma_multiply(0.45_f32)));
    } else {
        btn = btn.frame_when_inactive(false);
    }
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn compact_tinted_seg_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let fill = if active {
        tone.gamma_multiply(if dark { 0.22_f32 } else { 0.14_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        p.ink_on(tone, fill)
    } else {
        p.ink(tone)
    };
    let mut rt = RichText::new(label).size(11.5_f32).color(fg);
    if active {
        rt = rt.strong();
    }
    let mut btn = egui::Button::new(rt)
        .small()
        .corner_radius(4)
        .wrap_mode(egui::TextWrapMode::Extend);
    if active {
        btn = btn
            .fill(fill)
            .stroke(Stroke::new(0.75_f32, tone.gamma_multiply(0.48_f32)));
    } else {
        btn = btn.frame_when_inactive(false);
    }
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn compact_action_button(ui: &mut Ui, label: &str, p: theme::Palette) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5_f32).color(p.muted))
            .small()
            .corner_radius(4)
            .frame_when_inactive(false)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn clickable_path_pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    p: theme::Palette,
    max_w: f32,
    hover_suffix: &str,
) -> egui::Response {
    let pad_x = 6.0_f32;
    let avail = max_w.max(28.0_f32);
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::monospace(11.0_f32),
        fg,
    );
    job.wrap.max_width = (avail - pad_x * 2.0_f32).max(12.0_f32);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let pill_w = (galley.size().x + pad_x * 2.0_f32).min(avail);
    let pill_h = 20.0_f32;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(pill_w, pill_h), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let fill = if hovered { p.hover } else { p.plinth };
        let stroke = if hovered {
            p.accent.gamma_multiply(0.45_f32)
        } else {
            p.hairline
        };
        ui.painter().rect_filled(rect, 4, fill);
        ui.painter()
            .rect_stroke(rect, 4, Stroke::new(0.75_f32, stroke), egui::StrokeKind::Inside);
        let text_pos = Pos2::new(
            rect.left() + pad_x,
            rect.center().y - galley.size().y * 0.5_f32,
        );
        ui.painter().galley(text_pos, galley, fg);
    }
    lazy_hover_text(
        resp.on_hover_cursor(egui::CursorIcon::PointingHand),
        || format!("{text}\n{hover_suffix}"),
    )
}

fn hairline_bar_28(
    ui: &mut Ui,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0_f32;
        ui.add_space(2.0_f32);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 2.0_f32);
            egui::Sides::new()
                .height(24.0_f32)
                .spacing(8.0_f32)
                .shrink_left()
                .show(ui, add_left, add_right);
        });
        ui.add_space(1.0_f32);
        design::divider_h(ui);
    });
}

fn hairline_bar_26(
    ui: &mut Ui,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0_f32;
        ui.add_space(1.0_f32);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 20.0_f32;
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 1.5_f32);
            egui::Sides::new()
                .height(22.0_f32)
                .spacing(8.0_f32)
                .shrink_left()
                .show(ui, add_left, add_right);
        });
        ui.add_space(2.0_f32);
        design::divider_h(ui);
    });
}

fn jsonl_record_entry(
    ui: &mut Ui,
    key: &str,
    value: &serde_json::Value,
    depth: usize,
    needle: &str,
    key_col_base: f32,
) {
    let p = theme::palette(ui);
    let key_w = (key_col_base - (depth as f32) * 10.0_f32)
        .clamp(72.0_f32, key_col_base)
        .min((ui.available_width() * 0.40_f32).max(56.0_f32));

    let render_leaf = |ui: &mut Ui, val_text: &str, val_color: Color32, italic: bool| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0_f32;
            let key_job = highlighted_job(
                key,
                needle,
                FontId::proportional(theme::SMALL_TEXT),
                p.muted,
                p.selection,
                key_w,
            );
            ui.allocate_ui_with_layout(
                egui::vec2(key_w, 18.0_f32),
                egui::Layout::left_to_right(Align::Min),
                |ui| {
                    ui.add(egui::Label::new(key_job).truncate());
                },
            );
            ui.label(
                RichText::new(":")
                    .monospace()
                    .size(theme::SMALL_TEXT)
                    .color(p.hairline.lerp_to_gamma(p.muted, 0.45_f32)),
            );
            if italic {
                ui.add(
                    egui::Label::new(
                        RichText::new(val_text)
                            .monospace()
                            .italics()
                            .size(theme::SMALL_TEXT)
                            .color(val_color),
                    )
                    .selectable(true)
                    .wrap(),
                );
            } else {
                let mut val_job = egui::text::LayoutJob::default();
                let base = egui::TextFormat {
                    font_id: FontId::monospace(theme::SMALL_TEXT),
                    color: val_color,
                    ..Default::default()
                };
                append_highlighted(&mut val_job, val_text, needle, base, p.selection);
                ui.add(egui::Label::new(val_job).selectable(true).wrap());
            }
        });
    };

    match value {
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                render_leaf(ui, "{}", p.muted, false);
            } else if depth == 0 {
                for (k, v) in map {
                    ui.push_id(k, |ui| {
                        jsonl_record_entry(ui, k, v, depth + 1, needle, key_col_base);
                    });
                }
            } else {
                egui::CollapsingHeader::new(
                    RichText::new(format!("{key}  ·  {}", counted(map.len(), "field", "fields")))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                )
                .id_salt(("jsonl-obj", depth, key))
                .default_open(depth < 2 || !needle.is_empty())
                .show(ui, |ui| {
                    for (k, v) in map {
                        ui.push_id(k, |ui| {
                            jsonl_record_entry(ui, k, v, depth + 1, needle, key_col_base);
                        });
                    }
                });
            }
        }
        serde_json::Value::Array(items) => {
            if items.is_empty() {
                render_leaf(ui, "[]", p.muted, false);
            } else if depth == 0 {
                for (i, v) in items.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        jsonl_record_entry(
                            ui,
                            &format!("[{i}]"),
                            v,
                            depth + 1,
                            needle,
                            key_col_base,
                        );
                    });
                }
            } else {
                egui::CollapsingHeader::new(
                    RichText::new(format!("{key}  ·  {}", counted(items.len(), "item", "items")))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                )
                .id_salt(("jsonl-arr", depth, key))
                .default_open(depth < 2 || !needle.is_empty())
                .show(ui, |ui| {
                    for (i, v) in items.iter().enumerate() {
                        ui.push_id(i, |ui| {
                            jsonl_record_entry(
                                ui,
                                &format!("[{i}]"),
                                v,
                                depth + 1,
                                needle,
                                key_col_base,
                            );
                        });
                    }
                });
            }
        }
        serde_json::Value::Null => render_leaf(ui, "null", p.muted, true),
        serde_json::Value::Bool(b) => {
            render_leaf(ui, if *b { "true" } else { "false" }, p.ink(theme::BLUE), false)
        }
        serde_json::Value::Number(n) => {
            let s = n.to_string();
            render_leaf(ui, &s, p.ink(p.amber), false);
        }
        serde_json::Value::String(s) => {
            render_leaf(ui, s.as_str(), p.ink(theme::GREEN), false);
        }
    }
}

fn render_jsonl_record_body(ui: &mut Ui, value: &serde_json::Value, needle: &str) {
    let key_col_base = (ui.available_width() * 0.26_f32).clamp(96.0_f32, 184.0_f32);
    jsonl_record_entry(ui, "Value", value, 0, needle, key_col_base);
}

// ============================================================================
// 1. JsonTreeRenderer & JsonTableRenderer
// ============================================================================

pub struct JsonTreeRenderer {
    descriptor: RendererDescriptor,
}

impl JsonTreeRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.json_tree",
                "Tree",
                RendererGroup::Structured,
                88,
                Some(24 * 1024 * 1024),
                true,
                "Virtualized searchable JSON tree with type badges and JSON Pointer copy",
            ),
        }
    }
}

impl Default for JsonTreeRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for JsonTreeRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if ext == "ipynb" || fmt == "ipynb" || fmt == "jupyter_notebook" {
            return Some(70);
        }
        if matches!(ext, "jsonl" | "ndjson") || matches!(fmt, "jsonl" | "ndjson") {
            return None;
        }
        if matches!(ext, "json" | "gbrjob" | "kicad_pro" | "geojson")
            || matches!(fmt, "json" | "gbrjob" | "kicad_pro" | "geojson")
            || probe.declared_mime == "application/json"
            || probe.declared_mime == "application/geo+json"
            || probe.declared_mime.ends_with("+json")
        {
            return Some(88);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        if truncated {
            return Err("JSON file exceeds the structured tree parse limit.".into());
        }
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Invalid JSON: {e}"))?;
        let (nodes, max_depth, capped) = flatten_json_tree(&value);
        let root_summary = match &value {
            serde_json::Value::Object(m) => format!("Object · {}", counted(m.len(), "key", "keys")),
            serde_json::Value::Array(a) => format!("Array · {}", counted(a.len(), "item", "items")),
            serde_json::Value::String(_) => "String".into(),
            serde_json::Value::Number(_) => "Number".into(),
            serde_json::Value::Bool(_) => "Boolean".into(),
            serde_json::Value::Null => "Null".into(),
        };
        let mut cached_chips = vec![
            MetadataChip::plain(root_summary),
            MetadataChip::plain(counted(nodes.len(), "node", "nodes")),
            MetadataChip::plain(format!("depth {max_depth}")),
        ];
        if capped {
            cached_chips.push(MetadataChip::tinted("tree capped at 250k nodes", theme::ACCENT));
        }
        let mut view = JsonTreeView {
            nodes,
            visible: Vec::new(),
            matched: Vec::new(),
            match_indices: Vec::new(),
            match_count: 0,
            search: String::new(),
            needle_lower: String::new(),
            dirty: true,
            selected: None,
            cached_chips,
        };
        view.rebuild_visible();
        Ok(Box::new(view))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

impl JsonKind {
    fn tag(self) -> &'static str {
        match self {
            Self::Object => "obj",
            Self::Array => "arr",
            Self::String => "str",
            Self::Number => "num",
            Self::Bool => "bool",
            Self::Null => "null",
        }
    }

    fn is_container(self) -> bool {
        matches!(self, Self::Object | Self::Array)
    }
}

struct JsonNode {
    parent: Option<usize>,
    depth: u16,
    key: String,
    pointer: String,
    kind: JsonKind,
    preview: String,
    copy_value: String,
    child_count: usize,
    subtree_end: usize,
    expanded: bool,
    search_haystack: String,
}

fn escape_json_pointer_token(token: &str) -> String {
    if token.contains('~') || token.contains('/') {
        token.replace('~', "~0").replace('/', "~1")
    } else {
        token.to_owned()
    }
}

fn flatten_json_tree(root: &serde_json::Value) -> (Vec<JsonNode>, u16, bool) {
    enum Work<'a> {
        Enter {
            parent: Option<usize>,
            depth: u16,
            key: String,
            pointer: String,
            val: &'a serde_json::Value,
        },
        Exit(usize),
    }

    let mut nodes: Vec<JsonNode> = Vec::with_capacity(256);
    let mut stack: Vec<Work<'_>> = vec![Work::Enter {
        parent: None,
        depth: 0,
        key: "$".to_owned(),
        pointer: String::new(),
        val: root,
    }];
    let mut max_depth = 0_u16;
    let mut capped = false;

    while let Some(item) = stack.pop() {
        match item {
            Work::Exit(idx) => {
                nodes[idx].subtree_end = nodes.len();
            }
            Work::Enter {
                parent,
                depth,
                key,
                pointer,
                val,
            } => {
                if nodes.len() >= MAX_TREE_NODES {
                    capped = true;
                    continue;
                }
                max_depth = max_depth.max(depth);
                let idx = nodes.len();
                let (kind, preview, copy_value, child_count) = match val {
                    serde_json::Value::Object(map) => (
                        JsonKind::Object,
                        format!("{{ {} }}", counted(map.len(), "key", "keys")),
                        if map.len() <= 32 {
                            serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
                        } else {
                            val.to_string()
                        },
                        map.len(),
                    ),
                    serde_json::Value::Array(items) => (
                        JsonKind::Array,
                        format!("[ {} ]", counted(items.len(), "item", "items")),
                        if items.len() <= 32 {
                            serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
                        } else {
                            val.to_string()
                        },
                        items.len(),
                    ),
                    serde_json::Value::String(s) => (
                        JsonKind::String,
                        format!("\"{}\"", single_line_excerpt(s, 140)),
                        s.clone(),
                        0,
                    ),
                    serde_json::Value::Number(n) => {
                        let s = n.to_string();
                        (JsonKind::Number, s.clone(), s, 0)
                    }
                    serde_json::Value::Bool(b) => {
                        let s = if *b { "true" } else { "false" }.to_owned();
                        (JsonKind::Bool, s.clone(), s, 0)
                    }
                    serde_json::Value::Null => {
                        (JsonKind::Null, "null".to_owned(), "null".to_owned(), 0)
                    }
                };
                let haystack = if kind.is_container() {
                    format!("{}\n{}", key.to_lowercase(), pointer.to_lowercase())
                } else {
                    format!(
                        "{}\n{}\n{}",
                        key.to_lowercase(),
                        preview.to_lowercase(),
                        pointer.to_lowercase()
                    )
                };
                nodes.push(JsonNode {
                    parent,
                    depth,
                    key,
                    pointer: pointer.clone(),
                    kind,
                    preview,
                    copy_value,
                    child_count,
                    subtree_end: idx + 1,
                    expanded: depth < 2 && child_count > 0,
                    search_haystack: haystack,
                });
                stack.push(Work::Exit(idx));
                let next_depth = depth.saturating_add(1);
                match val {
                    serde_json::Value::Object(map) => {
                        for (k, child) in map.iter().rev() {
                            let seg = escape_json_pointer_token(k);
                            stack.push(Work::Enter {
                                parent: Some(idx),
                                depth: next_depth,
                                key: k.clone(),
                                pointer: format!("{pointer}/{seg}"),
                                val: child,
                            });
                        }
                    }
                    serde_json::Value::Array(items) => {
                        for (i, child) in items.iter().enumerate().rev() {
                            stack.push(Work::Enter {
                                parent: Some(idx),
                                depth: next_depth,
                                key: format!("[{i}]"),
                                pointer: format!("{pointer}/{i}"),
                                val: child,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    (nodes, max_depth, capped)
}

struct JsonTreeView {
    nodes: Vec<JsonNode>,
    visible: Vec<usize>,
    matched: Vec<bool>,
    match_indices: Vec<usize>,
    match_count: usize,
    search: String,
    needle_lower: String,
    dirty: bool,
    selected: Option<usize>,
    cached_chips: Vec<MetadataChip>,
}

impl JsonTreeView {
    fn set_depth(&mut self, max_open_depth: u16) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = node.depth < max_open_depth;
            }
        }
        self.dirty = true;
    }

    fn expand_all(&mut self) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = true;
            }
        }
        self.dirty = true;
    }

    fn collapse_all(&mut self) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = node.depth == 0;
            }
        }
        self.dirty = true;
    }

    fn rebuild_visible(&mut self) {
        self.visible.clear();
        self.matched.clear();
        self.match_indices.clear();
        self.match_count = 0;
        self.needle_lower = self.search.trim().to_lowercase();
        if self.needle_lower.is_empty() {
            let mut i = 0_usize;
            while i < self.nodes.len() {
                self.visible.push(i);
                let node = &self.nodes[i];
                if node.child_count > 0 && !node.expanded {
                    i = node.subtree_end.max(i + 1);
                } else {
                    i += 1;
                }
            }
        } else {
            self.matched.resize(self.nodes.len(), false);
            let mut show = vec![false; self.nodes.len()];
            for (i, node) in self.nodes.iter().enumerate() {
                if node.search_haystack.contains(&self.needle_lower) {
                    self.matched[i] = true;
                    self.match_indices.push(i);
                    show[i] = true;
                    let mut cur = node.parent;
                    while let Some(p_idx) = cur {
                        if show[p_idx] {
                            break;
                        }
                        show[p_idx] = true;
                        cur = self.nodes[p_idx].parent;
                    }
                }
            }
            self.match_count = self.match_indices.len();
            for (i, &vis) in show.iter().enumerate() {
                if vis {
                    self.visible.push(i);
                }
            }
        }
        self.dirty = false;
    }

    fn step_match(&mut self, forward: bool) {
        if self.dirty {
            self.rebuild_visible();
        }
        if self.match_indices.is_empty() {
            return;
        }
        let len = self.match_indices.len();
        let next_pos = match self
            .selected
            .and_then(|sel| self.match_indices.binary_search(&sel).ok())
        {
            Some(pos) if forward => (pos + 1) % len,
            Some(0) => len.saturating_sub(1),
            Some(pos) => pos.saturating_sub(1),
            None => 0,
        };
        self.selected = Some(self.match_indices[next_pos]);
    }
}

impl RenderedView for JsonTreeView {
    fn renderer_id(&self) -> &str {
        "builtin.json_tree"
    }

    fn label(&self) -> &str {
        "Tree"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(q) => {
                if self.search != q {
                    self.search = q;
                    self.rebuild_visible();
                    if !self.match_indices.is_empty() {
                        let cur_matched = self
                            .selected
                            .and_then(|i| self.matched.get(i).copied())
                            .unwrap_or(false);
                        if !cur_matched {
                            self.selected = self.match_indices.first().copied();
                        }
                    }
                }
            }
            ViewCommand::Copy => {
                if let Some(idx) = self.selected.filter(|&i| i < self.nodes.len()) {
                    ctx.copy_text(self.nodes[idx].copy_value.clone());
                } else if let Some(root) = self.nodes.first() {
                    ctx.copy_text(root.copy_value.clone());
                }
            }
            ViewCommand::ResetZoom | ViewCommand::ToggleWrap => {}
        }
    }

    fn find_next(&mut self) {
        self.step_match(true);
    }

    fn find_prev(&mut self) {
        self.step_match(false);
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.search.trim().is_empty() {
            return None;
        }
        if self.match_indices.is_empty() {
            return Some((0, 0));
        }
        let cur = self
            .selected
            .and_then(|sel| self.match_indices.binary_search(&sel).ok().map(|p| p + 1))
            .unwrap_or(1);
        Some((cur, self.match_indices.len()))
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if self.dirty {
            self.rebuild_visible();
        }

        // ONE frameless 28px hairline top bar: tree actions left + live click-to-copy pointer right
        let filtering = !self.needle_lower.is_empty();
        let bar_w = ui.available_width().max(1.0_f32);
        let left_reserve = if filtering { 285.0_f32 } else { 200.0_f32 };
        let right_max_w = (bar_w - left_reserve).max(48.0_f32);
        let focus_ptr: Option<&str> = self
            .nodes
            .get(self.selected.unwrap_or(0))
            .map(|n| if n.pointer.is_empty() { "/" } else { n.pointer.as_str() });
        let mut copy_req: Option<(String, String)> = None;
        let mut action_cmd: Option<u8> = None;

        hairline_bar_28(
            ui,
            |ui| {
                if compact_action_button(ui, "+All", p)
                    .on_hover_text("Expand all objects and arrays")
                    .clicked()
                {
                    action_cmd = Some(10);
                }
                if compact_action_button(ui, "−All", p)
                    .on_hover_text("Collapse back to top level")
                    .clicked()
                {
                    action_cmd = Some(11);
                }
                design::divider_v(ui, 14.0_f32);
                for (d, lbl, tip) in [
                    (1_u8, "D1", "Expand nodes up to depth 1"),
                    (2_u8, "D2", "Expand nodes up to depth 2"),
                    (3_u8, "D3", "Expand nodes up to depth 3"),
                ] {
                    if compact_action_button(ui, lbl, p)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        action_cmd = Some(d);
                    }
                }
                if filtering {
                    let stat = counted(self.match_count, "match", "matches");
                    let stat_fg = if self.match_count > 0 {
                        p.ink(p.accent)
                    } else {
                        p.muted
                    };
                    chip_pill(ui, &stat, p.plinth, p.hairline, stat_fg);
                }
            },
            |ui| {
                if let Some(ptr) = focus_ptr {
                    if clickable_path_pill(
                        ui,
                        ptr,
                        p.ink(p.accent),
                        p,
                        right_max_w,
                        "Click to copy JSON Pointer",
                    )
                    .clicked()
                    {
                        copy_req = Some((ptr.to_owned(), format!("Copied JSON Pointer {ptr}")));
                    }
                }
            },
        );

        match action_cmd {
            Some(10) => self.expand_all(),
            Some(11) => self.collapse_all(),
            Some(d @ 1..=3) => self.set_depth(u16::from(d)),
            _ => {}
        }

        if self.dirty {
            self.rebuild_visible();
        }

        let needle = self.needle_lower.as_str();
        let row_h = 25.0_f32;
        let tree_h = (ui.available_height() - 10.0_f32).max(100.0_f32);
        let mut toggle_idx: Option<usize> = None;

        let zebra_fill = if dark {
            p.panel.lerp_to_gamma(p.field, 0.45_f32)
        } else {
            p.panel.lerp_to_gamma(p.header, 0.30_f32)
        };
        let hover_fill = p.hover.gamma_multiply(if dark { 0.55_f32 } else { 0.48_f32 });
        let sel_fill = p.panel.lerp_to_gamma(p.selection, 0.54_f32);
        let hit_fill = p.accent.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 });

        let tree_card = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                if self.visible.is_empty() {
                    ui.add_space(16.0_f32);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No matching JSON nodes")
                                .size(theme::BODY_TEXT)
                                .strong()
                                .color(p.text),
                        );
                        if filtering && ui.small_button("Clear filter").clicked() {
                            self.search.clear();
                            self.dirty = true;
                        }
                    });
                    ui.add_space(16.0_f32);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("json-tree-vscroll")
                        .max_height(tree_h)
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, self.visible.len(), |ui, range| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            let full_w = ui.available_width().max(220.0_f32);
                            for vis_pos in range {
                                let node_idx = self.visible[vis_pos];
                                let node = &self.nodes[node_idx];
                                let is_sel = self.selected == Some(node_idx);
                                let is_hit = filtering
                                    && self.matched.get(node_idx).copied().unwrap_or(false);

                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(full_w, row_h),
                                    egui::Sense::click(),
                                );
                                let hovered = resp.hovered();
                                if is_sel {
                                    ui.painter().rect_filled(rect, 0, sel_fill);
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            rect.left_top(),
                                            egui::vec2(2.5_f32, row_h),
                                        ),
                                        0,
                                        p.accent,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(rect, 0, hover_fill);
                                } else if is_hit {
                                    ui.painter().rect_filled(rect, 0, hit_fill);
                                } else if vis_pos % 2 == 1 {
                                    ui.painter().rect_filled(rect, 0, zebra_fill);
                                }

                                // Subtle vertical indent guide rails
                                let indent_step = 16.0_f32;
                                let base_x = rect.left() + 8.0_f32;
                                let guide_stroke =
                                    Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32));
                                for d in 0..node.depth.min(24) {
                                    let gx = base_x + (d as f32) * indent_step + 6.0_f32;
                                    ui.painter().line_segment(
                                        [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
                                        guide_stroke,
                                    );
                                }

                                let mut x = base_x + (node.depth.min(24) as f32) * indent_step;
                                let cy = rect.center().y;

                                // Expand/collapse chevron for non-empty containers
                                if node.child_count > 0 {
                                    let chev_rect = Rect::from_min_size(
                                        Pos2::new(x, rect.top()),
                                        egui::vec2(16.0_f32, row_h),
                                    );
                                    let chev_resp = ui
                                        .interact(
                                            chev_rect,
                                            ui.id().with(("json-chev", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let arrow = if filtering || node.expanded {
                                        "▾"
                                    } else {
                                        "▸"
                                    };
                                    ui.painter().text(
                                        chev_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        arrow,
                                        FontId::monospace(12.0_f32),
                                        if chev_resp.hovered() { p.accent } else { p.muted },
                                    );
                                    if chev_resp.clicked() && !filtering {
                                        toggle_idx = Some(node_idx);
                                    }
                                }
                                x += 17.0_f32;

                                // Crisp type badge pill
                                let (badge_base, badge_alpha) = match node.kind {
                                    JsonKind::Object => (p.accent, if dark { 0.16 } else { 0.12 }),
                                    JsonKind::Array => (theme::BLUE, if dark { 0.18 } else { 0.11 }),
                                    JsonKind::String => (theme::GREEN, if dark { 0.15 } else { 0.11 }),
                                    JsonKind::Number => (p.amber, if dark { 0.16 } else { 0.12 }),
                                    JsonKind::Bool => (theme::BLUE, if dark { 0.15 } else { 0.10 }),
                                    JsonKind::Null => (p.muted, if dark { 0.14 } else { 0.10 }),
                                };
                                let badge_fill = badge_base.gamma_multiply(badge_alpha);
                                let badge_stroke = badge_base.gamma_multiply(0.38_f32);
                                let badge_fg = p.ink_on(badge_base, badge_fill);
                                let right_reserve = if hovered || is_sel { 92.0_f32 } else { 10.0_f32 };
                                let badge_w = paint_badge_in_row(
                                    ui.painter(),
                                    x,
                                    cy,
                                    node.kind.tag(),
                                    badge_fill,
                                    badge_stroke,
                                    badge_fg,
                                    (rect.right() - x - right_reserve).max(0.0_f32),
                                );
                                x += badge_w + 7.0_f32;

                                // Key label
                                let remaining_w = (rect.right() - x - right_reserve).max(20.0_f32);
                                let key_fg = if node.kind.is_container() {
                                    p.text
                                } else {
                                    p.text.gamma_multiply(0.92_f32)
                                };
                                let key_job = highlighted_job(
                                    &node.key,
                                    &needle,
                                    FontId::monospace(12.0_f32),
                                    key_fg,
                                    p.selection,
                                    (remaining_w * 0.45_f32).max(48.0_f32),
                                );
                                let key_galley = ui.painter().layout_job(key_job);
                                let key_w = key_galley.size().x;
                                ui.painter().galley(
                                    Pos2::new(x, cy - key_galley.size().y * 0.5_f32),
                                    key_galley,
                                    key_fg,
                                );
                                x += key_w + 6.0_f32;

                                // Colon + Value preview (or exact item count badge)
                                let val_max_w = (rect.right() - x - right_reserve).max(0.0_f32);
                                if val_max_w > 16.0_f32 {
                                    if node.kind.is_container() {
                                        paint_badge_in_row(
                                            ui.painter(),
                                            x,
                                            cy,
                                            &node.preview,
                                            p.plinth,
                                            p.hairline,
                                            p.muted,
                                            val_max_w,
                                        );
                                    } else {
                                        ui.painter().text(
                                            Pos2::new(x, cy),
                                            egui::Align2::LEFT_CENTER,
                                            ":",
                                            FontId::monospace(12.0_f32),
                                            p.muted,
                                        );
                                        x += 10.0_f32;
                                        let v_max = (rect.right() - x - right_reserve).max(8.0_f32);
                                        let val_color = match node.kind {
                                            JsonKind::String => p.ink(theme::GREEN),
                                            JsonKind::Number => p.ink(p.amber),
                                            JsonKind::Bool => p.ink(theme::BLUE),
                                            JsonKind::Null => p.muted,
                                            _ => p.text,
                                        };
                                        let val_job = highlighted_job(
                                            &node.preview,
                                            &needle,
                                            FontId::monospace(12.0_f32),
                                            val_color,
                                            p.selection,
                                            v_max,
                                        );
                                        let val_galley = ui.painter().layout_job(val_job);
                                        ui.painter().galley(
                                            Pos2::new(x, cy - val_galley.size().y * 0.5_f32),
                                            val_galley,
                                            val_color,
                                        );
                                    }
                                }

                                // Quick inline Copy Value / Copy Pointer pills on hovered or selected row
                                let ptr_display = if node.pointer.is_empty() {
                                    "/"
                                } else {
                                    node.pointer.as_str()
                                };
                                if hovered || is_sel {
                                    let btn_h = 18.0_f32;
                                    let ptr_rect = Rect::from_min_size(
                                        Pos2::new(rect.right() - 42.0_f32, cy - btn_h * 0.5_f32),
                                        egui::vec2(36.0_f32, btn_h),
                                    );
                                    let val_rect = Rect::from_min_size(
                                        Pos2::new(ptr_rect.left() - 42.0_f32, cy - btn_h * 0.5_f32),
                                        egui::vec2(38.0_f32, btn_h),
                                    );
                                    let val_resp = ui
                                        .interact(
                                            val_rect,
                                            ui.id().with(("json-copy-val", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Copy value");
                                    let ptr_resp = lazy_hover_text(
                                        ui.interact(
                                            ptr_rect,
                                            ui.id().with(("json-copy-ptr", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand),
                                        || format!("Copy JSON Pointer: {ptr_display}"),
                                    );
                                    for (r, lbl, active) in [
                                        (val_rect, "Val", val_resp.hovered()),
                                        (ptr_rect, "Ptr", ptr_resp.hovered()),
                                    ] {
                                        ui.painter().rect_filled(
                                            r,
                                            3,
                                            if active { p.hover } else { p.plinth },
                                        );
                                        ui.painter().rect_stroke(
                                            r,
                                            3,
                                            Stroke::new(
                                                0.75_f32,
                                                if active { p.accent } else { p.hairline },
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            r.center(),
                                            egui::Align2::CENTER_CENTER,
                                            lbl,
                                            FontId::monospace(10.0_f32),
                                            if active { p.ink(p.accent) } else { p.muted },
                                        );
                                    }
                                    if val_resp.clicked() {
                                        copy_req = Some((
                                            node.copy_value.clone(),
                                            format!("Copied value for {}", node.key),
                                        ));
                                    } else if ptr_resp.clicked() {
                                        copy_req = Some((
                                            ptr_display.to_owned(),
                                            format!("Copied JSON Pointer {ptr_display}"),
                                        ));
                                    }
                                }

                                let resp = lazy_hover_text(
                                    resp.on_hover_cursor(egui::CursorIcon::PointingHand),
                                    || {
                                        if node.kind.is_container() {
                                            format!(
                                                "{ptr_display}\n{} · {}\nClick to select · Double-click to toggle",
                                                node.kind.tag(),
                                                node.preview
                                            )
                                        } else {
                                            format!(
                                                "{ptr_display}\n{}\nClick to select · Double-click to copy value",
                                                single_line_excerpt(&node.copy_value, 400)
                                            )
                                        }
                                    },
                                );
                                if resp.double_clicked() {
                                    if node.child_count > 0 && !filtering {
                                        toggle_idx = Some(node_idx);
                                    } else {
                                        copy_req = Some((
                                            node.copy_value.clone(),
                                            format!("Copied value for {}", node.key),
                                        ));
                                    }
                                } else if resp.clicked() {
                                    self.selected = Some(node_idx);
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Copy value").clicked() {
                                        copy_req = Some((
                                            node.copy_value.clone(),
                                            format!("Copied value for {}", node.key),
                                        ));
                                        ui.close();
                                    }
                                    if ui.button("Copy JSON Pointer").clicked() {
                                        copy_req = Some((
                                            ptr_display.to_owned(),
                                            format!("Copied JSON Pointer {ptr_display}"),
                                        ));
                                        ui.close();
                                    }
                                    if node.child_count > 0 && !filtering {
                                        let label = if node.expanded {
                                            "Collapse subtree"
                                        } else {
                                            "Expand subtree"
                                        };
                                        if ui.button(label).clicked() {
                                            toggle_idx = Some(node_idx);
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        });
                }
            });
        design::specimen_card_chrome(ui.painter(), tree_card.response.rect, 6.0_f32, None, p, dark);

        if let Some(idx) = toggle_idx {
            if let Some(node) = self.nodes.get_mut(idx) {
                node.expanded = !node.expanded;
                self.dirty = true;
            }
        }
        if let Some((text, toast)) = copy_req {
            copy_with_toast(ui.ctx(), actions, text, toast);
        }
    }
}

pub struct JsonTableRenderer {
    descriptor: RendererDescriptor,
}

impl JsonTableRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.json_table",
                "Table",
                RendererGroup::Structured,
                84,
                Some(24 * 1024 * 1024),
                true,
                "Tabular and plot view for JSON arrays of objects and structured datasets",
            ),
        }
    }
}

impl Default for JsonTableRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for JsonTableRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if matches!(ext, "ipynb" | "jsonl" | "ndjson")
            || matches!(fmt, "ipynb" | "jupyter_notebook" | "jsonl" | "ndjson")
        {
            return None;
        }
        if matches!(ext, "json" | "geojson" | "gbrjob" | "kicad_pro")
            || matches!(fmt, "json" | "geojson" | "gbrjob" | "kicad_pro")
            || probe.declared_mime == "application/json"
            || probe.declared_mime == "application/geo+json"
        {
            return Some(84);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        if truncated {
            return Err("JSON file exceeds the table projection size limit.".into());
        }
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Invalid JSON: {e}"))?;

        let mut datasets: Vec<data_view::Dataset> = Vec::new();
        // Bonus: unpack GeoJSON FeatureCollection properties cleanly into columns.
        if let Some(features) = value.get("features").and_then(|v| v.as_array()) {
            if !features.is_empty()
                && features.iter().all(|f| {
                    f.get("type").and_then(|t| t.as_str()) == Some("Feature")
                        && f.get("properties").is_some()
                })
            {
                let mut prop_keys: BTreeSet<String> = BTreeSet::new();
                for f in features {
                    if let Some(props) = f.get("properties").and_then(|v| v.as_object()) {
                        prop_keys.extend(props.keys().cloned());
                    }
                }
                let mut header = vec!["id".to_owned(), "geometry".to_owned()];
                header.extend(prop_keys.iter().cloned());
                let mut rows = vec![header];
                for (idx, f) in features.iter().enumerate() {
                    let id_str = f
                        .get("id")
                        .map(json_scalar_cell)
                        .unwrap_or_else(|| (idx + 1).to_string());
                    let geom_str = f
                        .get("geometry")
                        .and_then(|g| g.get("type"))
                        .and_then(|t| t.as_str())
                        .unwrap_or("—")
                        .to_owned();
                    let props = f.get("properties").and_then(|v| v.as_object());
                    let mut row = Vec::with_capacity(2 + prop_keys.len());
                    row.push(id_str);
                    row.push(geom_str);
                    for k in &prop_keys {
                        let cell = props
                            .and_then(|m| m.get(k))
                            .map(json_scalar_cell)
                            .unwrap_or_default();
                        row.push(cell);
                    }
                    rows.push(row);
                }
                datasets.push(data_view::Dataset {
                    pointer: "/features (properties)".to_owned(),
                    rows,
                    header: Some(true),
                });
            }
        }

        let discovered = data_view::json_datasets(&value);
        // Prioritize root array of objects and top-level array-of-objects fields first.
        let is_top_level_ptr = |ptr: &str| ptr.is_empty() || ptr.matches('/').count() == 1;
        for ds in discovered
            .iter()
            .filter(|d| is_top_level_ptr(&d.pointer))
            .chain(discovered.iter().filter(|d| !is_top_level_ptr(&d.pointer)))
        {
            datasets.push(data_view::Dataset {
                pointer: ds.pointer.clone(),
                rows: ds.rows.clone(),
                header: ds.header,
            });
        }

        if datasets.is_empty() {
            return Err("JSON document contains no array of objects or tabular dataset.".into());
        }
        let dataset_count = datasets.len();
        let mut dataset_chips: Vec<Vec<MetadataChip>> = Vec::with_capacity(dataset_count);
        let mut dataset_combo_labels: Vec<String> = Vec::with_capacity(dataset_count);
        for ds in &datasets {
            let hdr = usize::from(ds.header.unwrap_or(true)).min(ds.rows.len());
            let data_rows = ds.rows.len().saturating_sub(hdr);
            let cols = ds.rows.iter().map(Vec::len).max().unwrap_or(0);
            let mut chips = vec![
                MetadataChip::plain(counted(data_rows, "row", "rows")),
                MetadataChip::plain(counted(cols, "col", "cols")),
            ];
            if dataset_count > 1 {
                chips.push(MetadataChip::plain(counted(
                    dataset_count,
                    "dataset",
                    "datasets",
                )));
            }
            dataset_chips.push(chips);
            let name = if ds.pointer.is_empty() {
                "Root"
            } else {
                ds.pointer.as_str()
            };
            dataset_combo_labels.push(format!("{name} ({})", format_count(data_rows)));
        }
        let table = data_view::TableView::with_header(datasets[0].header);
        Ok(Box::new(JsonTableView {
            datasets,
            dataset_chips,
            dataset_combo_labels,
            active: 0,
            table,
            search: String::new(),
        }))
    }
}

fn json_scalar_cell(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}

struct JsonTableView {
    datasets: Vec<data_view::Dataset>,
    dataset_chips: Vec<Vec<MetadataChip>>,
    dataset_combo_labels: Vec<String>,
    active: usize,
    table: data_view::TableView,
    search: String,
}

impl RenderedView for JsonTableView {
    fn renderer_id(&self) -> &str {
        "builtin.json_table"
    }

    fn label(&self) -> &str {
        "Table"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: false,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, _ctx: &egui::Context) {
        if let ViewCommand::Find(q) = cmd {
            self.search = q.clone();
            self.table.set_filter(q);
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.dataset_chips[self.active].clone()
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);
        if self.datasets.len() > 1 {
            let bar_w = ui.available_width().max(1.0_f32);
            let combo_w = 240.0_f32.min((bar_w - 150.0_f32).max(96.0_f32));
            let mut next = self.active;
            hairline_bar_26(
                ui,
                |ui| {
                    ui.label(
                        RichText::new("Dataset")
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    egui::ComboBox::from_id_salt("json-table-dataset")
                        .width(combo_w)
                        .truncate()
                        .selected_text(
                            RichText::new(&self.dataset_combo_labels[self.active]).size(11.5_f32),
                        )
                        .show_ui(ui, |ui| {
                            for (i, label) in self.dataset_combo_labels.iter().enumerate() {
                                ui.selectable_value(&mut next, i, label.as_str());
                            }
                        });
                },
                |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            format_count(self.active + 1),
                            counted(self.datasets.len(), "dataset", "datasets")
                        ))
                        .monospace()
                        .size(11.0_f32)
                        .color(p.muted),
                    );
                },
            );
            if next != self.active {
                self.active = next;
                self.table = data_view::TableView::with_header(self.datasets[next].header);
                if !self.search.is_empty() {
                    self.table.set_filter(self.search.clone());
                }
            }
        }
        self.table.ui(ui, &self.datasets[self.active].rows);
    }
}

// ============================================================================
// 2. JsonlRenderer (JSON Lines / NDJSON)
// ============================================================================

pub struct JsonlRenderer {
    descriptor: RendererDescriptor,
}

impl JsonlRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.jsonl",
                "Records",
                RendererGroup::Structured,
                90,
                Some(24 * 1024 * 1024),
                true,
                "Tabular union-of-keys view and structured record inspector for JSONL / NDJSON",
            ),
        }
    }
}

impl Default for JsonlRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for JsonlRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if matches!(ext, "jsonl" | "ndjson")
            || matches!(fmt, "jsonl" | "ndjson")
            || matches!(
                probe.declared_mime.as_str(),
                "application/jsonl" | "application/x-ndjson" | "application/ndjson"
            )
        {
            return Some(90);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        let mut records: Vec<(usize, serde_json::Value)> = Vec::new();
        let mut parse_errors: Vec<(usize, String, String)> = Vec::new();
        let mut key_order: Vec<String> = Vec::new();
        let mut seen_keys: BTreeSet<String> = BTreeSet::new();
        let mut has_non_object = false;

        for (idx, raw_line) in text.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<serde_json::Value>(trimmed) {
                Ok(val) => {
                    if let Some(map) = val.as_object() {
                        for k in map.keys() {
                            if seen_keys.insert(k.clone()) {
                                key_order.push(k.clone());
                            }
                        }
                    } else {
                        has_non_object = true;
                    }
                    records.push((idx + 1, val));
                }
                Err(err) => {
                    if parse_errors.len() < 100 {
                        parse_errors.push((
                            idx + 1,
                            err.to_string(),
                            single_line_excerpt(trimmed, 80),
                        ));
                    }
                }
            }
        }

        if records.is_empty() {
            return Err("No valid JSON records found in JSONL stream.".into());
        }
        if has_non_object && seen_keys.insert("_value".to_owned()) {
            key_order.push("_value".to_owned());
        }
        if key_order.is_empty() {
            key_order.push("_value".to_owned());
        }

        let mut rows: Vec<Vec<String>> = Vec::with_capacity(records.len() + 1);
        rows.push(key_order.clone());
        for (_, val) in &records {
            let mut row = Vec::with_capacity(key_order.len());
            match val {
                serde_json::Value::Object(map) => {
                    for k in &key_order {
                        let cell = map.get(k).map(json_scalar_cell).unwrap_or_default();
                        row.push(cell);
                    }
                }
                other => {
                    for k in &key_order {
                        if k == "_value" {
                            row.push(json_scalar_cell(other));
                        } else {
                            row.push(String::new());
                        }
                    }
                }
            }
            rows.push(row);
        }

        let mut cached_chips = vec![
            MetadataChip::plain(counted(records.len(), "record", "records")),
            MetadataChip::plain(counted(key_order.len(), "key", "keys")),
        ];
        if !parse_errors.is_empty() {
            cached_chips.push(MetadataChip::tinted(
                counted(parse_errors.len(), "malformed line", "malformed lines"),
                theme::ACCENT,
            ));
        }
        if truncated {
            cached_chips.push(MetadataChip::tinted("truncated at 16 MB", theme::ACCENT));
        }

        Ok(Box::new(JsonlView {
            rows,
            records,
            parse_errors,
            cached_chips,
            mode: JsonlMode::Table,
            inspector_index: 0,
            inspector_filter: String::new(),
            inspector_needle_lower: String::new(),
            inspector_filtered_indices: Vec::new(),
            inspector_filter_dirty: false,
            record_haystacks: None,
            show_errors: false,
            table: data_view::TableView::with_header(Some(true)),
        }))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonlMode {
    Table,
    Inspect,
}

struct JsonlView {
    rows: Vec<Vec<String>>,
    records: Vec<(usize, serde_json::Value)>,
    parse_errors: Vec<(usize, String, String)>,
    cached_chips: Vec<MetadataChip>,
    mode: JsonlMode,
    inspector_index: usize,
    inspector_filter: String,
    inspector_needle_lower: String,
    inspector_filtered_indices: Vec<usize>,
    inspector_filter_dirty: bool,
    record_haystacks: Option<Vec<String>>,
    show_errors: bool,
    table: data_view::TableView,
}

impl JsonlView {
    fn ensure_inspector_filter(&mut self) {
        if !self.inspector_filter_dirty {
            return;
        }
        self.inspector_filtered_indices.clear();
        if !self.inspector_needle_lower.is_empty() {
            let haystacks = self.record_haystacks.get_or_insert_with(|| {
                self.records
                    .iter()
                    .map(|(_, val)| val.to_string().to_lowercase())
                    .collect()
            });
            for (i, hay) in haystacks.iter().enumerate() {
                if hay.contains(&self.inspector_needle_lower) {
                    self.inspector_filtered_indices.push(i);
                }
            }
        }
        self.inspector_filter_dirty = false;
    }

    fn filtered_record_count(&self) -> usize {
        if self.inspector_needle_lower.is_empty() {
            self.records.len()
        } else {
            self.inspector_filtered_indices.len()
        }
    }

    fn filtered_record_at(&self, pos: usize) -> Option<usize> {
        if self.inspector_needle_lower.is_empty() {
            (pos < self.records.len()).then_some(pos)
        } else {
            self.inspector_filtered_indices.get(pos).copied()
        }
    }
}

impl RenderedView for JsonlView {
    fn renderer_id(&self) -> &str {
        "builtin.jsonl"
    }

    fn label(&self) -> &str {
        "Records"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(q) => {
                self.table.set_filter(q.clone());
                if self.inspector_filter != q {
                    self.inspector_filter = q;
                    self.inspector_needle_lower = self.inspector_filter.trim().to_lowercase();
                    self.inspector_index = 0;
                    self.inspector_filter_dirty = true;
                    if self.mode == JsonlMode::Inspect {
                        self.ensure_inspector_filter();
                    }
                }
            }
            ViewCommand::Copy => {
                self.ensure_inspector_filter();
                let total = self.filtered_record_count();
                let rec_idx = self.filtered_record_at(self.inspector_index.min(total.saturating_sub(1)));
                if let Some((_, val)) = rec_idx.and_then(|i| self.records.get(i)) {
                    if let Ok(pretty) = serde_json::to_string_pretty(val) {
                        ctx.copy_text(pretty);
                    }
                }
            }
            ViewCommand::ResetZoom | ViewCommand::ToggleWrap => {}
        }
    }

    fn find_next(&mut self) {
        if self.mode == JsonlMode::Inspect && !self.inspector_needle_lower.is_empty() {
            self.ensure_inspector_filter();
            let total = self.filtered_record_count();
            if total > 0 {
                self.inspector_index = (self.inspector_index + 1) % total;
            }
        }
    }

    fn find_prev(&mut self) {
        if self.mode == JsonlMode::Inspect && !self.inspector_needle_lower.is_empty() {
            self.ensure_inspector_filter();
            let total = self.filtered_record_count();
            if total > 0 {
                self.inspector_index = if self.inspector_index == 0 {
                    total.saturating_sub(1)
                } else {
                    self.inspector_index.saturating_sub(1)
                };
            }
        }
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.mode != JsonlMode::Inspect || self.inspector_needle_lower.is_empty() {
            return None;
        }
        let total = self.filtered_record_count();
        if total == 0 {
            Some((0, 0))
        } else {
            let cur = self.inspector_index.min(total.saturating_sub(1)) + 1;
            Some((cur, total))
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);

        // ONE sleek 26px hairline mode switcher row (with inline parse-warning toggle when present)
        hairline_bar_26(
            ui,
            |ui| {
                if compact_seg_button(
                    ui,
                    "Table & Plot",
                    self.mode == JsonlMode::Table,
                    p,
                )
                .clicked()
                {
                    self.mode = JsonlMode::Table;
                }
                if compact_seg_button(
                    ui,
                    "Record Inspector",
                    self.mode == JsonlMode::Inspect,
                    p,
                )
                .clicked()
                {
                    self.mode = JsonlMode::Inspect;
                }
            },
            |ui| {
                if !self.parse_errors.is_empty() {
                    let err_lbl = format!(
                        "{} {}",
                        counted(
                            self.parse_errors.len(),
                            "parse warning",
                            "parse warnings"
                        ),
                        if self.show_errors { "▾" } else { "▸" }
                    );
                    if compact_tinted_seg_button(
                        ui,
                        &err_lbl,
                        self.show_errors,
                        theme::ACCENT,
                        p,
                    )
                    .clicked()
                    {
                        self.show_errors = !self.show_errors;
                    }
                }
            },
        );
        if self.show_errors && !self.parse_errors.is_empty() {
            ui.add_space(4.0_f32);
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, theme::ACCENT.gamma_multiply(0.45_f32)))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    egui::ScrollArea::vertical()
                        .id_salt("jsonl-parse-errors")
                        .max_height(110.0_f32)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (line, err, excerpt) in &self.parse_errors {
                                ui.horizontal_wrapped(|ui| {
                                    chip_pill(
                                        ui,
                                        &format!("L{line}"),
                                        p.plinth,
                                        p.hairline,
                                        p.ink(theme::ACCENT),
                                    );
                                    ui.label(
                                        RichText::new(err)
                                            .size(11.5_f32)
                                            .color(p.text),
                                    );
                                    ui.label(
                                        RichText::new(excerpt)
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                });
                            }
                        });
                });
        }

        match self.mode {
            JsonlMode::Table => {
                self.table.ui(ui, &self.rows);
            }
            JsonlMode::Inspect => {
                self.ensure_inspector_filter();
                let total = self.filtered_record_count();

                if total == 0 {
                    ui.add_space(12.0_f32);
                    ui.label(
                        RichText::new("No JSONL records match the current filter.")
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    );
                    return;
                }

                self.inspector_index = self.inspector_index.min(total.saturating_sub(1));
                let rec_idx = self.filtered_record_at(self.inspector_index).unwrap_or(0);
                let (line_no, val) = &self.records[rec_idx];
                let line_no = *line_no;
                let filtering_inspector = !self.inspector_needle_lower.is_empty();
                let total_records = self.records.len();
                let mut copy_req: Option<(String, String)> = None;

                // ONE clean 28px record navigation strip collapsing filter + record header + parameters bar
                hairline_bar_28(
                    ui,
                    |ui| {
                        let prev_resp = ui.add_enabled(
                            self.inspector_index > 0,
                            egui::Button::new(RichText::new("◀").size(11.5_f32).color(p.muted))
                                .small()
                                .corner_radius(4)
                                .frame_when_inactive(false),
                        );
                        if prev_resp.on_hover_text("Previous record").clicked() {
                            self.inspector_index = self.inspector_index.saturating_sub(1);
                        }
                        ui.label(
                            RichText::new("Record")
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                        let mut pos = self.inspector_index + 1;
                        ui.add(egui::DragValue::new(&mut pos).range(1..=total));
                        self.inspector_index = pos.saturating_sub(1).min(total.saturating_sub(1));
                        ui.label(
                            RichText::new(format!("/ {}", format_count(total)))
                                .monospace()
                                .size(11.5_f32)
                                .color(p.muted),
                        );
                        let next_resp = ui.add_enabled(
                            self.inspector_index + 1 < total,
                            egui::Button::new(RichText::new("▶").size(11.5_f32).color(p.muted))
                                .small()
                                .corner_radius(4)
                                .frame_when_inactive(false),
                        );
                        if next_resp.on_hover_text("Next record").clicked() {
                            self.inspector_index += 1;
                        }
                        design::divider_v(ui, 14.0_f32);
                        ui.label(
                            RichText::new(format!("L{}", format_count(line_no)))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        );
                        if filtering_inspector {
                            chip_pill(
                                ui,
                                &format!(
                                    "{} / {}",
                                    format_count(total),
                                    format_count(total_records)
                                ),
                                p.plinth,
                                p.hairline,
                                p.ink(p.accent),
                            );
                        }
                    },
                    |ui| {
                        let copy_btn = compact_action_button(ui, "Copy JSON", p)
                            .on_hover_text("Copy pretty JSON (Shift+click for compact line)");
                        if copy_btn.clicked() {
                            let shift = ui.input(|i| i.modifiers.shift);
                            if shift {
                                copy_req = Some((
                                    val.to_string(),
                                    format!("Copied JSON line {line_no}"),
                                ));
                            } else {
                                let pretty = serde_json::to_string_pretty(val)
                                    .unwrap_or_else(|_| val.to_string());
                                copy_req = Some((
                                    pretty,
                                    format!("Copied record #{}", rec_idx + 1),
                                ));
                            }
                        }
                    },
                );

                if let Some((txt, toast)) = copy_req {
                    copy_with_toast(ui.ctx(), actions, txt, toast);
                }

                let active_idx = self
                    .filtered_record_at(self.inspector_index.min(total.saturating_sub(1)))
                    .unwrap_or(rec_idx);
                let (_, active_val) = &self.records[active_idx];
                let needle = self.inspector_needle_lower.as_str();
                egui::ScrollArea::vertical()
                    .id_salt(("jsonl-inspector-body", active_idx))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .fill(p.panel)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(1.0_f32));
                                ui.push_id(("jsonl-record-body", active_idx), |ui| {
                                    render_jsonl_record_body(ui, active_val, needle);
                                });
                            });
                    });
            }
        }
    }
}

// ============================================================================
// 3. CsvTableRenderer (CSV / TSV / whitespace-or-comma `.dat` tables)
// ============================================================================

pub struct CsvTableRenderer {
    descriptor: RendererDescriptor,
}

impl CsvTableRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.csv_table",
                "Table",
                RendererGroup::Primary,
                92,
                Some(24 * 1024 * 1024),
                true,
                "Interactive table, record inspector, and pan/zoom plot for delimited and columnar data",
            ),
        }
    }
}

impl Default for CsvTableRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for CsvTableRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if matches!(ext, "csv" | "tsv" | "dat")
            || matches!(fmt, "csv" | "tsv" | "dat")
            || matches!(
                probe.declared_mime.as_str(),
                "text/csv" | "text/tab-separated-values"
            )
        {
            return Some(92);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        let ext = input.probe.ext.as_str();
        let fmt = input.probe.format_id.as_str();
        let (rows, delimiter_label) = if ext == "tsv" || fmt == "tsv" {
            let r = data_view::delimited_rows(&text, true).map_err(|e| e.to_string())?;
            (r, "TSV")
        } else if ext == "dat" || fmt == "dat" {
            parse_dat_table(&text)?
        } else {
            let mut r = data_view::delimited_rows(&text, false).map_err(|e| e.to_string())?;
            let mut kind = "CSV";
            let max_cols = r.iter().map(Vec::len).max().unwrap_or(0);
            if max_cols == 1 && text.lines().take(20).any(|l| l.contains(';')) {
                if let Ok(semi) = csv::ReaderBuilder::new()
                    .has_headers(false)
                    .flexible(true)
                    .delimiter(b';')
                    .from_reader(text.strip_prefix('\u{feff}').unwrap_or(&text).as_bytes())
                    .records()
                    .map(|rec| rec.map(|rec| rec.iter().map(str::to_owned).collect::<Vec<_>>()))
                    .collect::<Result<Vec<_>, _>>()
                {
                    let semi_cols = semi.iter().map(Vec::len).max().unwrap_or(0);
                    if semi_cols > 1 {
                        r = semi;
                        kind = "CSV (;)";
                    }
                }
            }
            (r, kind)
        };

        if rows.is_empty() {
            return Err("Tabular file contains no rows.".into());
        }
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut cached_chips = vec![
            MetadataChip::plain(delimiter_label),
            MetadataChip::plain(counted(rows.len(), "row", "rows")),
            MetadataChip::plain(counted(cols, "col", "cols")),
        ];
        if truncated {
            cached_chips.push(MetadataChip::tinted("truncated at 16 MB", theme::ACCENT));
        }
        Ok(Box::new(CsvTableView {
            rows,
            cached_chips,
            table: data_view::TableView::default(),
        }))
    }
}

fn parse_dat_table(text: &str) -> Result<(Vec<Vec<String>>, &'static str), String> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let data_lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('%'))
        .collect();
    if data_lines.len() < 2 {
        return Err("`.dat` file does not contain enough rows for a table.".into());
    }
    let cleaned = data_lines.join("\n");
    if cleaned.contains('\t') {
        if let Ok(rows) = data_view::delimited_rows(&cleaned, true) {
            if is_consistent_table(&rows) {
                return Ok((rows, "TSV (.dat)"));
            }
        }
    }
    if cleaned.contains(',') {
        if let Ok(rows) = data_view::delimited_rows(&cleaned, false) {
            if is_consistent_table(&rows) {
                return Ok((rows, "CSV (.dat)"));
            }
        }
    }
    let ws_rows: Vec<Vec<String>> = data_lines
        .iter()
        .map(|l| l.split_ascii_whitespace().map(str::to_owned).collect())
        .collect();
    if is_consistent_table(&ws_rows) {
        return Ok((ws_rows, "Columnar (.dat)"));
    }
    Err("`.dat` file is not a consistent whitespace- or comma-delimited table.".into())
}

fn is_consistent_table(rows: &[Vec<String>]) -> bool {
    if rows.len() < 2 {
        return false;
    }
    let target_cols = rows[0].len();
    if target_cols < 2 {
        return false;
    }
    let matching = rows
        .iter()
        .take(64)
        .filter(|r| r.len() == target_cols)
        .count();
    let sample_n = rows.len().min(64);
    matching * 5 >= sample_n * 4
}

struct CsvTableView {
    rows: Vec<Vec<String>>,
    cached_chips: Vec<MetadataChip>,
    table: data_view::TableView,
}

impl RenderedView for CsvTableView {
    fn renderer_id(&self) -> &str {
        "builtin.csv_table"
    }

    fn label(&self) -> &str {
        "Table"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: false,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, _ctx: &egui::Context) {
        if let ViewCommand::Find(q) = cmd {
            self.table.set_filter(q);
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        self.table.ui(ui, &self.rows);
    }
}

// ============================================================================
// 4. XmlTreeRenderer (XML / net.xml / plist / XSD / XHTML / SVG DOM)
// ============================================================================

pub struct XmlTreeRenderer {
    descriptor: RendererDescriptor,
}

impl XmlTreeRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.xml_tree",
                "XML Tree",
                RendererGroup::Structured,
                86,
                Some(24 * 1024 * 1024),
                true,
                "Virtualized searchable XML/SVG DOM tree with tag pills, attribute pills, and XPath copy",
            ),
        }
    }
}

impl Default for XmlTreeRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for XmlTreeRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        let compound = probe.compound_ext.as_str();
        let lower_name = lower_basename(probe);
        if ext == "svg" || fmt == "svg" || probe.declared_mime == "image/svg+xml" {
            return Some(62);
        }
        if matches!(
            ext,
            "xml" | "plist" | "xsd" | "xhtml" | "xsl" | "xslt" | "wsdl" | "kml" | "gpx" | "rss"
                | "atom" | "urdf" | "sdf" | "xacro"
        ) || matches!(
            fmt,
            "xml" | "net.xml" | "kicad_netlist" | "plist" | "xsd" | "xhtml"
        ) || compound == "net.xml"
            || lower_name.ends_with(".net.xml")
            || matches!(
                probe.declared_mime.as_str(),
                "text/xml" | "application/xml" | "application/xhtml+xml"
            )
            || (probe.declared_mime.ends_with("+xml")
                && !probe.declared_mime.contains("openxmlformats"))
        {
            return Some(86);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        if truncated {
            return Err("XML document exceeds the structured tree parse limit.".into());
        }
        let doc = roxmltree::Document::parse_with_options(
            &text,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 500_000,
            },
        )
        .map_err(|e| format!("Invalid XML: {e}"))?;
        let (nodes, element_count, attr_count, max_depth, capped) = flatten_xml_doc(&doc);
        let root_tag = doc.root_element().tag_name().name().to_owned();
        let mut cached_chips = vec![
            MetadataChip::plain(format!("<{root_tag}>")),
            MetadataChip::plain(counted(element_count, "element", "elements")),
            MetadataChip::plain(counted(attr_count, "attr", "attrs")),
            MetadataChip::plain(format!("depth {max_depth}")),
        ];
        if capped {
            cached_chips.push(MetadataChip::tinted("tree capped at 250k nodes", theme::ACCENT));
        }
        let mut view = XmlTreeView {
            nodes,
            visible: Vec::new(),
            matched: Vec::new(),
            match_indices: Vec::new(),
            match_count: 0,
            search: String::new(),
            needle_lower: String::new(),
            show_comments: false,
            dirty: true,
            selected: None,
            cached_chips,
        };
        view.rebuild_visible();
        Ok(Box::new(view))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlKind {
    Element,
    Text,
    Comment,
    Pi,
}

struct XmlNode {
    parent: Option<usize>,
    depth: u16,
    kind: XmlKind,
    tag: String,
    attrs: Vec<(String, String)>,
    inline_text: Option<String>,
    copy_value: String,
    xpath: String,
    element_children: usize,
    child_count: usize,
    subtree_end: usize,
    expanded: bool,
    search_haystack: String,
}

fn flatten_xml_doc(doc: &roxmltree::Document<'_>) -> (Vec<XmlNode>, usize, usize, u16, bool) {
    enum Work<'a, 'input> {
        Enter {
            parent: Option<usize>,
            depth: u16,
            xpath: String,
            node: roxmltree::Node<'a, 'input>,
        },
        Exit(usize),
    }

    let mut nodes: Vec<XmlNode> = Vec::with_capacity(256);
    let mut stack: Vec<Work<'_, '_>> = Vec::new();
    let root = doc.root_element();
    stack.push(Work::Enter {
        parent: None,
        depth: 0,
        xpath: format!("/{}", root.tag_name().name()),
        node: root,
    });

    let mut element_count = 0_usize;
    let mut attr_count = 0_usize;
    let mut max_depth = 0_u16;
    let mut capped = false;

    while let Some(item) = stack.pop() {
        match item {
            Work::Exit(idx) => {
                nodes[idx].subtree_end = nodes.len();
            }
            Work::Enter {
                parent,
                depth,
                xpath,
                node,
            } => {
                if nodes.len() >= MAX_TREE_NODES {
                    capped = true;
                    continue;
                }
                max_depth = max_depth.max(depth);
                let idx = nodes.len();
                if node.is_element() {
                    element_count += 1;
                    let tag = node.tag_name().name().to_owned();
                    let attrs: Vec<(String, String)> = node
                        .attributes()
                        .map(|a| (a.name().to_owned(), a.value().to_owned()))
                        .collect();
                    attr_count += attrs.len();

                    // Inspect meaningful children (elements, non-whitespace text, comments, PIs).
                    let mut elem_children = 0_usize;
                    let mut text_parts: Vec<&str> = Vec::new();
                    let mut visible_children: Vec<roxmltree::Node<'_, '_>> = Vec::new();
                    for ch in node.children() {
                        if ch.is_element() {
                            elem_children += 1;
                            visible_children.push(ch);
                        } else if ch.is_text() {
                            if let Some(t) = ch.text() {
                                let trimmed = t.trim();
                                if !trimmed.is_empty() {
                                    text_parts.push(trimmed);
                                    visible_children.push(ch);
                                }
                            }
                        } else if ch.is_comment() || ch.is_pi() {
                            visible_children.push(ch);
                        }
                    }

                    // Fold single text child cleanly inline on leaf elements.
                    let fold_inline_text =
                        elem_children == 0 && visible_children.len() == 1 && text_parts.len() == 1;
                    let inline_text = if fold_inline_text {
                        Some(text_parts[0].to_owned())
                    } else {
                        None
                    };
                    let copy_value = if let Some(ref t) = inline_text {
                        t.clone()
                    } else if !text_parts.is_empty() {
                        text_parts.join(" ")
                    } else {
                        format!("<{tag}>")
                    };

                    let mut haystack = format!("{}\n{}", tag.to_lowercase(), xpath.to_lowercase());
                    for (ak, av) in &attrs {
                        haystack.push('\n');
                        haystack.push_str(&ak.to_lowercase());
                        haystack.push('=');
                        haystack.push_str(&av.to_lowercase());
                    }
                    if let Some(ref t) = inline_text {
                        haystack.push('\n');
                        haystack.push_str(&t.to_lowercase());
                    }

                    let actual_children = if fold_inline_text {
                        Vec::new()
                    } else {
                        visible_children
                    };
                    let child_count = actual_children.len();

                    nodes.push(XmlNode {
                        parent,
                        depth,
                        kind: XmlKind::Element,
                        tag,
                        attrs,
                        inline_text,
                        copy_value,
                        xpath: xpath.clone(),
                        element_children: elem_children,
                        child_count,
                        subtree_end: idx + 1,
                        expanded: depth < 2 && child_count > 0,
                        search_haystack: haystack,
                    });
                    stack.push(Work::Exit(idx));

                    if !actual_children.is_empty() {
                        // Compute per-tag sibling totals for standard 1-based XPath indices.
                        let mut tag_totals: HashMap<&str, usize> = HashMap::new();
                        for ch in &actual_children {
                            if ch.is_element() {
                                *tag_totals.entry(ch.tag_name().name()).or_insert(0) += 1;
                            }
                        }
                        let mut tag_seen: HashMap<&str, usize> = HashMap::new();
                        let mut child_xpaths: Vec<(roxmltree::Node<'_, '_>, String)> =
                            Vec::with_capacity(actual_children.len());
                        let mut text_ord = 0_usize;
                        let mut comment_ord = 0_usize;
                        for ch in actual_children {
                            let child_xp = if ch.is_element() {
                                let name = ch.tag_name().name();
                                let ord = tag_seen.entry(name).or_insert(0);
                                *ord += 1;
                                if tag_totals.get(name).copied().unwrap_or(0) > 1 {
                                    format!("{xpath}/{name}[{}]", *ord)
                                } else {
                                    format!("{xpath}/{name}")
                                }
                            } else if ch.is_text() {
                                text_ord += 1;
                                format!("{xpath}/text()[{text_ord}]")
                            } else if ch.is_comment() {
                                comment_ord += 1;
                                format!("{xpath}/comment()[{comment_ord}]")
                            } else {
                                format!("{xpath}/processing-instruction()")
                            };
                            child_xpaths.push((ch, child_xp));
                        }
                        let next_depth = depth.saturating_add(1);
                        for (ch, ch_xp) in child_xpaths.into_iter().rev() {
                            stack.push(Work::Enter {
                                parent: Some(idx),
                                depth: next_depth,
                                xpath: ch_xp,
                                node: ch,
                            });
                        }
                    }
                } else if node.is_text() {
                    let body = node.text().unwrap_or("").trim().to_owned();
                    let haystack = body.to_lowercase();
                    nodes.push(XmlNode {
                        parent,
                        depth,
                        kind: XmlKind::Text,
                        tag: "#text".to_owned(),
                        attrs: Vec::new(),
                        inline_text: Some(body.clone()),
                        copy_value: body,
                        xpath,
                        element_children: 0,
                        child_count: 0,
                        subtree_end: idx + 1,
                        expanded: false,
                        search_haystack: haystack,
                    });
                } else if node.is_comment() {
                    let body = node.text().unwrap_or("").trim().to_owned();
                    let haystack = body.to_lowercase();
                    nodes.push(XmlNode {
                        parent,
                        depth,
                        kind: XmlKind::Comment,
                        tag: "comment".to_owned(),
                        attrs: Vec::new(),
                        inline_text: Some(body.clone()),
                        copy_value: body,
                        xpath,
                        element_children: 0,
                        child_count: 0,
                        subtree_end: idx + 1,
                        expanded: false,
                        search_haystack: haystack,
                    });
                } else if node.is_pi() {
                    let (target, val) = node
                        .pi()
                        .map(|pi| (pi.target.to_owned(), pi.value.unwrap_or("").to_owned()))
                        .unwrap_or_else(|| ("pi".to_owned(), String::new()));
                    let haystack = format!("{} {}", target.to_lowercase(), val.to_lowercase());
                    nodes.push(XmlNode {
                        parent,
                        depth,
                        kind: XmlKind::Pi,
                        tag: format!("?{target}?"),
                        attrs: Vec::new(),
                        inline_text: (!val.is_empty()).then_some(val.clone()),
                        copy_value: val,
                        xpath,
                        element_children: 0,
                        child_count: 0,
                        subtree_end: idx + 1,
                        expanded: false,
                        search_haystack: haystack,
                    });
                }
            }
        }
    }

    (nodes, element_count, attr_count, max_depth, capped)
}

struct XmlTreeView {
    nodes: Vec<XmlNode>,
    visible: Vec<usize>,
    matched: Vec<bool>,
    match_indices: Vec<usize>,
    match_count: usize,
    search: String,
    needle_lower: String,
    show_comments: bool,
    dirty: bool,
    selected: Option<usize>,
    cached_chips: Vec<MetadataChip>,
}

impl XmlTreeView {
    fn set_depth(&mut self, max_open_depth: u16) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = node.depth < max_open_depth;
            }
        }
        self.dirty = true;
    }

    fn expand_all(&mut self) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = true;
            }
        }
        self.dirty = true;
    }

    fn collapse_all(&mut self) {
        for node in &mut self.nodes {
            if node.child_count > 0 {
                node.expanded = node.depth == 0;
            }
        }
        self.dirty = true;
    }

    fn rebuild_visible(&mut self) {
        self.visible.clear();
        self.matched.clear();
        self.match_indices.clear();
        self.match_count = 0;
        self.needle_lower = self.search.trim().to_lowercase();
        if self.needle_lower.is_empty() {
            let mut i = 0_usize;
            while i < self.nodes.len() {
                let node = &self.nodes[i];
                let skip_comment = !self.show_comments && node.kind == XmlKind::Comment;
                if !skip_comment {
                    self.visible.push(i);
                }
                if node.child_count > 0 && !node.expanded {
                    i = node.subtree_end.max(i + 1);
                } else {
                    i += 1;
                }
            }
        } else {
            self.matched.resize(self.nodes.len(), false);
            let mut show = vec![false; self.nodes.len()];
            for (i, node) in self.nodes.iter().enumerate() {
                if !self.show_comments && node.kind == XmlKind::Comment {
                    continue;
                }
                if node.search_haystack.contains(&self.needle_lower) {
                    self.matched[i] = true;
                    self.match_indices.push(i);
                    show[i] = true;
                    let mut cur = node.parent;
                    while let Some(p_idx) = cur {
                        if show[p_idx] {
                            break;
                        }
                        show[p_idx] = true;
                        cur = self.nodes[p_idx].parent;
                    }
                }
            }
            self.match_count = self.match_indices.len();
            for (i, &vis) in show.iter().enumerate() {
                if vis {
                    self.visible.push(i);
                }
            }
        }
        self.dirty = false;
    }

    fn step_match(&mut self, forward: bool) {
        if self.dirty {
            self.rebuild_visible();
        }
        if self.match_indices.is_empty() {
            return;
        }
        let len = self.match_indices.len();
        let next_pos = match self
            .selected
            .and_then(|sel| self.match_indices.binary_search(&sel).ok())
        {
            Some(pos) if forward => (pos + 1) % len,
            Some(0) => len.saturating_sub(1),
            Some(pos) => pos.saturating_sub(1),
            None => 0,
        };
        self.selected = Some(self.match_indices[next_pos]);
    }
}

impl RenderedView for XmlTreeView {
    fn renderer_id(&self) -> &str {
        "builtin.xml_tree"
    }

    fn label(&self) -> &str {
        "XML Tree"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(q) => {
                if self.search != q {
                    self.search = q;
                    self.rebuild_visible();
                    if !self.match_indices.is_empty() {
                        let cur_matched = self
                            .selected
                            .and_then(|i| self.matched.get(i).copied())
                            .unwrap_or(false);
                        if !cur_matched {
                            self.selected = self.match_indices.first().copied();
                        }
                    }
                }
            }
            ViewCommand::Copy => {
                if let Some(node) = self.selected.and_then(|i| self.nodes.get(i)) {
                    ctx.copy_text(node.xpath.clone());
                }
            }
            ViewCommand::ResetZoom | ViewCommand::ToggleWrap => {}
        }
    }

    fn find_next(&mut self) {
        self.step_match(true);
    }

    fn find_prev(&mut self) {
        self.step_match(false);
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.search.trim().is_empty() {
            return None;
        }
        if self.match_indices.is_empty() {
            return Some((0, 0));
        }
        let cur = self
            .selected
            .and_then(|sel| self.match_indices.binary_search(&sel).ok().map(|p| p + 1))
            .unwrap_or(1);
        Some((cur, self.match_indices.len()))
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if self.dirty {
            self.rebuild_visible();
        }

        // ONE frameless 28px hairline top bar: tree actions + Comments left, live XPath right
        let filtering = !self.needle_lower.is_empty();
        let bar_w = ui.available_width().max(1.0_f32);
        let left_reserve = if filtering { 365.0_f32 } else { 285.0_f32 };
        let right_max_w = (bar_w - left_reserve).max(48.0_f32);
        let focus_xpath: Option<&str> = self
            .nodes
            .get(self.selected.unwrap_or(0))
            .map(|n| n.xpath.as_str());
        let mut copy_req: Option<(String, String)> = None;
        let mut action_cmd: Option<u8> = None;

        hairline_bar_28(
            ui,
            |ui| {
                if compact_action_button(ui, "+All", p)
                    .on_hover_text("Expand all XML elements")
                    .clicked()
                {
                    action_cmd = Some(10);
                }
                if compact_action_button(ui, "−All", p)
                    .on_hover_text("Collapse back to root element")
                    .clicked()
                {
                    action_cmd = Some(11);
                }
                design::divider_v(ui, 14.0_f32);
                for (d, lbl, tip) in [
                    (1_u8, "D1", "Expand elements up to depth 1"),
                    (2_u8, "D2", "Expand elements up to depth 2"),
                    (3_u8, "D3", "Expand elements up to depth 3"),
                ] {
                    if compact_action_button(ui, lbl, p)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        action_cmd = Some(d);
                    }
                }
                design::divider_v(ui, 14.0_f32);
                if compact_seg_button(ui, "Comments", self.show_comments, p)
                    .on_hover_text("Show or hide XML comment nodes")
                    .clicked()
                {
                    action_cmd = Some(12);
                }
                if filtering {
                    let stat = counted(self.match_count, "match", "matches");
                    let stat_fg = if self.match_count > 0 {
                        p.ink(p.accent)
                    } else {
                        p.muted
                    };
                    chip_pill(ui, &stat, p.plinth, p.hairline, stat_fg);
                }
            },
            |ui| {
                if let Some(xpath) = focus_xpath {
                    if clickable_path_pill(
                        ui,
                        xpath,
                        p.ink(theme::BLUE),
                        p,
                        right_max_w,
                        "Click to copy XPath",
                    )
                    .clicked()
                    {
                        copy_req = Some((xpath.to_owned(), format!("Copied XPath {xpath}")));
                    }
                }
            },
        );

        match action_cmd {
            Some(10) => self.expand_all(),
            Some(11) => self.collapse_all(),
            Some(12) => {
                self.show_comments = !self.show_comments;
                self.dirty = true;
            }
            Some(d @ 1..=3) => self.set_depth(u16::from(d)),
            _ => {}
        }

        if self.dirty {
            self.rebuild_visible();
        }

        let needle = self.needle_lower.as_str();
        let row_h = 26.0_f32;
        let tree_h = (ui.available_height() - 10.0_f32).max(100.0_f32);
        let mut toggle_idx: Option<usize> = None;

        let zebra_fill = if dark {
            p.panel.lerp_to_gamma(p.field, 0.45_f32)
        } else {
            p.panel.lerp_to_gamma(p.header, 0.30_f32)
        };
        let hover_fill = p.hover.gamma_multiply(if dark { 0.55_f32 } else { 0.48_f32 });
        let sel_fill = p.panel.lerp_to_gamma(p.selection, 0.54_f32);
        let hit_fill = p.accent.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 });

        let tag_fill = theme::BLUE.gamma_multiply(if dark { 0.18_f32 } else { 0.11_f32 });
        let tag_stroke = theme::BLUE.gamma_multiply(0.42_f32);
        let tag_fg = p.ink_on(theme::BLUE, tag_fill);
        let attr_fill = p.amber.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 });
        let attr_stroke = p.amber.gamma_multiply(0.36_f32);
        let attr_fg = p.ink_on(p.amber, attr_fill);

        let tree_card = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                if self.visible.is_empty() {
                    ui.add_space(16.0_f32);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No matching XML nodes")
                                .size(theme::BODY_TEXT)
                                .strong()
                                .color(p.text),
                        );
                        if filtering && ui.small_button("Clear filter").clicked() {
                            self.search.clear();
                            self.dirty = true;
                        }
                    });
                    ui.add_space(16.0_f32);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("xml-tree-vscroll")
                        .max_height(tree_h)
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, self.visible.len(), |ui, range| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            let full_w = ui.available_width().max(220.0_f32);
                            for vis_pos in range {
                                let node_idx = self.visible[vis_pos];
                                let node = &self.nodes[node_idx];
                                let is_sel = self.selected == Some(node_idx);
                                let is_hit = filtering
                                    && self.matched.get(node_idx).copied().unwrap_or(false);

                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(full_w, row_h),
                                    egui::Sense::click(),
                                );
                                let hovered = resp.hovered();
                                if is_sel {
                                    ui.painter().rect_filled(rect, 0, sel_fill);
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            rect.left_top(),
                                            egui::vec2(2.5_f32, row_h),
                                        ),
                                        0,
                                        theme::BLUE,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(rect, 0, hover_fill);
                                } else if is_hit {
                                    ui.painter().rect_filled(rect, 0, hit_fill);
                                } else if vis_pos % 2 == 1 {
                                    ui.painter().rect_filled(rect, 0, zebra_fill);
                                }

                                let indent_step = 16.0_f32;
                                let base_x = rect.left() + 8.0_f32;
                                let guide_stroke =
                                    Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32));
                                for d in 0..node.depth.min(24) {
                                    let gx = base_x + (d as f32) * indent_step + 6.0_f32;
                                    ui.painter().line_segment(
                                        [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
                                        guide_stroke,
                                    );
                                }

                                let mut x = base_x + (node.depth.min(24) as f32) * indent_step;
                                let cy = rect.center().y;
                                let right_reserve = if hovered || is_sel { 104.0_f32 } else { 10.0_f32 };

                                if node.child_count > 0 {
                                    let chev_rect = Rect::from_min_size(
                                        Pos2::new(x, rect.top()),
                                        egui::vec2(16.0_f32, row_h),
                                    );
                                    let chev_resp = ui
                                        .interact(
                                            chev_rect,
                                            ui.id().with(("xml-chev", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let arrow = if filtering || node.expanded {
                                        "▾"
                                    } else {
                                        "▸"
                                    };
                                    ui.painter().text(
                                        chev_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        arrow,
                                        FontId::monospace(12.0_f32),
                                        if chev_resp.hovered() { p.accent } else { p.muted },
                                    );
                                    if chev_resp.clicked() && !filtering {
                                        toggle_idx = Some(node_idx);
                                    }
                                }
                                x += 17.0_f32;

                                match node.kind {
                                    XmlKind::Element => {
                                        let tag_pill = format!("<{}>", node.tag);
                                        let w = paint_badge_in_row(
                                            ui.painter(),
                                            x,
                                            cy,
                                            &tag_pill,
                                            tag_fill,
                                            tag_stroke,
                                            tag_fg,
                                            (rect.right() - x - right_reserve).min(200.0_f32),
                                        );
                                        x += w + 6.0_f32;

                                        // Colored @attr="val" pills
                                        let max_attrs_inline = 4_usize;
                                        let mut rendered_attrs = 0_usize;
                                        for (ak, av) in node.attrs.iter().take(max_attrs_inline) {
                                            let avail = rect.right() - x - right_reserve;
                                            if avail < 44.0_f32 {
                                                break;
                                            }
                                            let pill_text = format!(
                                                "@{ak}=\"{}\"",
                                                single_line_excerpt(av, 26)
                                            );
                                            let aw = paint_badge_in_row(
                                                ui.painter(),
                                                x,
                                                cy,
                                                &pill_text,
                                                attr_fill,
                                                attr_stroke,
                                                attr_fg,
                                                avail.min(210.0_f32),
                                            );
                                            x += aw + 5.0_f32;
                                            rendered_attrs += 1;
                                        }
                                        if node.attrs.len() > rendered_attrs {
                                            let avail = rect.right() - x - right_reserve;
                                            if avail >= 32.0_f32 {
                                                let extra = format!(
                                                    "+{} attr",
                                                    node.attrs.len() - rendered_attrs
                                                );
                                                let ew = paint_badge_in_row(
                                                    ui.painter(),
                                                    x,
                                                    cy,
                                                    &extra,
                                                    p.plinth,
                                                    p.hairline,
                                                    p.muted,
                                                    avail,
                                                );
                                                x += ew + 5.0_f32;
                                            }
                                        }

                                        // Element count chip OR inline leaf text
                                        let avail = rect.right() - x - right_reserve;
                                        if avail > 20.0_f32 {
                                            if let Some(ref txt) = node.inline_text {
                                                let excerpt = single_line_excerpt(txt, 100);
                                                let job = highlighted_job(
                                                    &excerpt,
                                                    &needle,
                                                    FontId::proportional(theme::SMALL_TEXT),
                                                    p.ink(theme::GREEN),
                                                    p.selection,
                                                    avail,
                                                );
                                                let g = ui.painter().layout_job(job);
                                                ui.painter().galley(
                                                    Pos2::new(x, cy - g.size().y * 0.5_f32),
                                                    g,
                                                    p.ink(theme::GREEN),
                                                );
                                            } else if node.element_children > 0 {
                                                let count_str = counted(
                                                    node.element_children,
                                                    "el",
                                                    "els",
                                                );
                                                paint_badge_in_row(
                                                    ui.painter(),
                                                    x,
                                                    cy,
                                                    &count_str,
                                                    p.plinth,
                                                    p.hairline,
                                                    p.muted,
                                                    avail,
                                                );
                                            }
                                        }
                                    }
                                    XmlKind::Text => {
                                        let w = paint_badge_in_row(
                                            ui.painter(),
                                            x,
                                            cy,
                                            "text",
                                            theme::GREEN.gamma_multiply(0.14_f32),
                                            theme::GREEN.gamma_multiply(0.35_f32),
                                            p.ink(theme::GREEN),
                                            60.0_f32,
                                        );
                                        x += w + 6.0_f32;
                                        let avail = (rect.right() - x - right_reserve).max(8.0_f32);
                                        let excerpt = single_line_excerpt(&node.copy_value, 120);
                                        let job = highlighted_job(
                                            &excerpt,
                                            &needle,
                                            FontId::proportional(theme::SMALL_TEXT),
                                            p.text,
                                            p.selection,
                                            avail,
                                        );
                                        let g = ui.painter().layout_job(job);
                                        ui.painter().galley(
                                            Pos2::new(x, cy - g.size().y * 0.5_f32),
                                            g,
                                            p.text,
                                        );
                                    }
                                    XmlKind::Comment => {
                                        let w = paint_badge_in_row(
                                            ui.painter(),
                                            x,
                                            cy,
                                            "<!-- -->",
                                            p.plinth,
                                            p.hairline,
                                            p.muted,
                                            70.0_f32,
                                        );
                                        x += w + 6.0_f32;
                                        let avail = (rect.right() - x - right_reserve).max(8.0_f32);
                                        let excerpt = single_line_excerpt(&node.copy_value, 120);
                                        let job = highlighted_job(
                                            &excerpt,
                                            &needle,
                                            FontId::monospace(11.5_f32),
                                            p.muted,
                                            p.selection,
                                            avail,
                                        );
                                        let g = ui.painter().layout_job(job);
                                        ui.painter().galley(
                                            Pos2::new(x, cy - g.size().y * 0.5_f32),
                                            g,
                                            p.muted,
                                        );
                                    }
                                    XmlKind::Pi => {
                                        let w = paint_badge_in_row(
                                            ui.painter(),
                                            x,
                                            cy,
                                            &format!("<{}>", node.tag),
                                            p.plinth,
                                            p.hairline,
                                            p.ink(p.accent),
                                            120.0_f32,
                                        );
                                        x += w + 6.0_f32;
                                        let avail = (rect.right() - x - right_reserve).max(8.0_f32);
                                        let excerpt = single_line_excerpt(&node.copy_value, 100);
                                        let job = highlighted_job(
                                            &excerpt,
                                            &needle,
                                            FontId::monospace(11.5_f32),
                                            p.muted,
                                            p.selection,
                                            avail,
                                        );
                                        let g = ui.painter().layout_job(job);
                                        ui.painter().galley(
                                            Pos2::new(x, cy - g.size().y * 0.5_f32),
                                            g,
                                            p.muted,
                                        );
                                    }
                                }

                                // Quick inline XPath & Value copy buttons on hovered / selected row
                                if hovered || is_sel {
                                    let btn_h = 18.0_f32;
                                    let xp_rect = Rect::from_min_size(
                                        Pos2::new(rect.right() - 52.0_f32, cy - btn_h * 0.5_f32),
                                        egui::vec2(46.0_f32, btn_h),
                                    );
                                    let val_rect = Rect::from_min_size(
                                        Pos2::new(xp_rect.left() - 42.0_f32, cy - btn_h * 0.5_f32),
                                        egui::vec2(38.0_f32, btn_h),
                                    );
                                    let val_resp = ui
                                        .interact(
                                            val_rect,
                                            ui.id().with(("xml-copy-val", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Copy element text/value");
                                    let xp_resp = lazy_hover_text(
                                        ui.interact(
                                            xp_rect,
                                            ui.id().with(("xml-copy-xp", node_idx)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand),
                                        || format!("Copy XPath: {}", node.xpath),
                                    );
                                    for (r, lbl, active) in [
                                        (val_rect, "Val", val_resp.hovered()),
                                        (xp_rect, "XPath", xp_resp.hovered()),
                                    ] {
                                        ui.painter().rect_filled(
                                            r,
                                            3,
                                            if active { p.hover } else { p.plinth },
                                        );
                                        ui.painter().rect_stroke(
                                            r,
                                            3,
                                            Stroke::new(
                                                0.75_f32,
                                                if active { p.accent } else { p.hairline },
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            r.center(),
                                            egui::Align2::CENTER_CENTER,
                                            lbl,
                                            FontId::monospace(10.0_f32),
                                            if active { p.ink(p.accent) } else { p.muted },
                                        );
                                    }
                                    if val_resp.clicked() {
                                        copy_req = Some((
                                            node.copy_value.clone(),
                                            format!("Copied value for <{}>", node.tag),
                                        ));
                                    } else if xp_resp.clicked() {
                                        copy_req = Some((
                                            node.xpath.clone(),
                                            format!("Copied XPath {}", node.xpath),
                                        ));
                                    }
                                }

                                let resp = lazy_hover_text(
                                    resp.on_hover_cursor(egui::CursorIcon::PointingHand),
                                    || {
                                        let mut tip = node.xpath.clone();
                                        if !node.attrs.is_empty() {
                                            tip.push('\n');
                                            for (ak, av) in node.attrs.iter().take(12) {
                                                tip.push_str(&format!(
                                                    "@{ak}=\"{}\"\n",
                                                    single_line_excerpt(av, 120)
                                                ));
                                            }
                                            if node.attrs.len() > 12 {
                                                tip.push_str(&format!(
                                                    "… +{} more attributes\n",
                                                    node.attrs.len().saturating_sub(12)
                                                ));
                                            }
                                        }
                                        if let Some(ref txt) = node.inline_text {
                                            tip.push_str(&format!(
                                                "\n{}",
                                                single_line_excerpt(txt, 320)
                                            ));
                                        }
                                        tip
                                    },
                                );
                                if resp.double_clicked() {
                                    if node.child_count > 0 && !filtering {
                                        toggle_idx = Some(node_idx);
                                    } else {
                                        copy_req = Some((
                                            node.xpath.clone(),
                                            format!("Copied XPath {}", node.xpath),
                                        ));
                                    }
                                } else if resp.clicked() {
                                    self.selected = Some(node_idx);
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Copy XPath").clicked() {
                                        copy_req = Some((
                                            node.xpath.clone(),
                                            format!("Copied XPath {}", node.xpath),
                                        ));
                                        ui.close();
                                    }
                                    if ui.button("Copy value").clicked() {
                                        copy_req = Some((
                                            node.copy_value.clone(),
                                            format!("Copied value for <{}>", node.tag),
                                        ));
                                        ui.close();
                                    }
                                    for (ak, av) in node.attrs.iter().take(8) {
                                        if ui.button(format!("Copy @{ak}")).clicked() {
                                            copy_req = Some((
                                                av.clone(),
                                                format!("Copied @{ak} value"),
                                            ));
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        });
                }
            });
        design::specimen_card_chrome(ui.painter(), tree_card.response.rect, 6.0_f32, None, p, dark);

        if let Some(idx) = toggle_idx {
            if let Some(node) = self.nodes.get_mut(idx) {
                node.expanded = !node.expanded;
                self.dirty = true;
            }
        }
        if let Some((text, toast)) = copy_req {
            copy_with_toast(ui.ctx(), actions, text, toast);
        }
    }
}

// ============================================================================
// 5. ConfigOutlineRenderer (YAML / TOML / INI / CFG / CONF / ENV / KiCad .rpt)
// ============================================================================

pub struct ConfigOutlineRenderer {
    descriptor: RendererDescriptor,
}

impl ConfigOutlineRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.config_outline",
                "Outline",
                RendererGroup::Structured,
                85,
                Some(12 * 1024 * 1024),
                true,
                "Searchable section/key-value outline for YAML/TOML/INI/ENV and violation cards for KiCad DRC/ERC reports",
            ),
        }
    }
}

impl Default for ConfigOutlineRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for ConfigOutlineRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        let name = lower_basename(probe);
        if matches!(
            ext,
            "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "env" | "rpt"
        ) || matches!(
            fmt,
            "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "env" | "dotenv" | "rpt"
                | "kicad_drc" | "kicad_erc" | "kicad_rpt"
        ) || name == ".env"
            || name.starts_with(".env.")
        {
            return Some(85);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_STRUCTURED_BYTES)?;
        let ext = input.probe.ext.as_str();
        let fmt = input.probe.format_id.as_str();
        let name = lower_basename(&input.probe);

        if ext == "rpt" || matches!(fmt, "rpt" | "kicad_drc" | "kicad_erc" | "kicad_rpt") {
            if let Some(report) = parse_kicad_report(&text) {
                return Ok(Box::new(ConfigOutlineView::from_kicad_report(
                    report, truncated,
                )));
            }
            let sections = parse_ini_like(&text, "Report");
            return Ok(Box::new(ConfigOutlineView::from_sections(
                sections, "RPT", truncated,
            )));
        }

        let (format_badge, sections) = if matches!(ext, "yaml" | "yml") || matches!(fmt, "yaml" | "yml")
        {
            ("YAML", parse_yaml_outline(&text))
        } else if ext == "toml" || fmt == "toml" {
            ("TOML", parse_toml_outline(&text))
        } else if ext == "env" || fmt == "env" || fmt == "dotenv" || name == ".env" || name.starts_with(".env.") {
            ("ENV", parse_env_outline(&text))
        } else {
            ("INI", parse_ini_like(&text, "General"))
        };

        Ok(Box::new(ConfigOutlineView::from_sections(
            sections,
            format_badge,
            truncated,
        )))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigValKind {
    String,
    Number,
    Bool,
    Null,
    List,
    InlineMap,
}

impl ConfigValKind {
    fn tag(self) -> &'static str {
        match self {
            Self::String => "str",
            Self::Number => "num",
            Self::Bool => "bool",
            Self::Null => "null",
            Self::List => "list",
            Self::InlineMap => "map",
        }
    }
}

fn classify_config_value(raw: &str) -> ConfigValKind {
    let s = raw.trim();
    if s.is_empty() || matches!(s, "null" | "~" | "None" | "NULL") {
        ConfigValKind::Null
    } else if matches!(s, "true" | "false" | "True" | "False" | "yes" | "no" | "on" | "off") {
        ConfigValKind::Bool
    } else if s.starts_with('[') && s.ends_with(']') {
        ConfigValKind::List
    } else if s.starts_with('{') && s.ends_with('}') {
        ConfigValKind::InlineMap
    } else if s.replace('_', "").parse::<f64>().is_ok() {
        ConfigValKind::Number
    } else {
        ConfigValKind::String
    }
}

fn strip_inline_comment<'a>(s: &'a str, comment_chars: &[char]) -> &'a str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if !in_single && !in_double && comment_chars.contains(&ch) {
            return s[..idx].trim_end();
        }
    }
    s.trim_end()
}

fn unquote_scalar(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_owned()
    } else {
        t.to_owned()
    }
}

struct ConfigEntry {
    key: String,
    value: String,
    kind: ConfigValKind,
    line: usize,
    is_secret: bool,
}

impl ConfigEntry {
    fn new(key: String, value: String, kind: ConfigValKind, line: usize) -> Self {
        let is_secret = is_secret_key(&key);
        Self {
            key,
            value,
            kind,
            line,
            is_secret,
        }
    }
}

struct ConfigSection {
    title: String,
    line: usize,
    entries: Vec<ConfigEntry>,
}

fn parse_toml_outline(text: &str) -> Vec<ConfigSection> {
    let mut sections: Vec<ConfigSection> = Vec::new();
    let mut current = ConfigSection {
        title: "Root".to_owned(),
        line: 1,
        entries: Vec::new(),
    };
    let mut array_counts: HashMap<String, usize> = HashMap::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0_usize;
    while i < lines.len() {
        let line_no = i + 1;
        let raw = lines[i].trim();
        i += 1;
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        let cleaned = strip_inline_comment(raw, &['#']).trim();
        if cleaned.is_empty() {
            continue;
        }
        if cleaned.starts_with("[[") && cleaned.ends_with("]]") && cleaned.len() > 4 {
            if !current.entries.is_empty() || current.title != "Root" {
                sections.push(current);
            }
            let base = cleaned[2..cleaned.len() - 2].trim().to_owned();
            let ord = array_counts.entry(base.clone()).or_insert(0);
            *ord += 1;
            current = ConfigSection {
                title: format!("{base} #{ord}"),
                line: line_no,
                entries: Vec::new(),
            };
            continue;
        }
        if cleaned.starts_with('[') && cleaned.ends_with(']') && cleaned.len() > 2 {
            if !current.entries.is_empty() || current.title != "Root" {
                sections.push(current);
            }
            current = ConfigSection {
                title: cleaned[1..cleaned.len() - 1].trim().to_owned(),
                line: line_no,
                entries: Vec::new(),
            };
            continue;
        }
        if let Some((k, v)) = cleaned.split_once('=') {
            let key = unquote_scalar(k);
            let mut val = v.trim().to_owned();
            // Gather multiline array or triple-quoted string continuations cleanly.
            if val.starts_with('[') && !val.ends_with(']') {
                let mut depth = bracket_balance(&val);
                while depth > 0 && i < lines.len() {
                    let next = strip_inline_comment(lines[i].trim(), &['#']).trim();
                    if !next.is_empty() {
                        val.push(' ');
                        val.push_str(next);
                        depth += bracket_balance(next);
                    }
                    i += 1;
                }
            } else if val
                .strip_prefix("\"\"\"")
                .is_some_and(|rest| !rest.contains("\"\"\""))
                || val
                    .strip_prefix("'''")
                    .is_some_and(|rest| !rest.contains("'''"))
            {
                let delim = if val.starts_with("\"\"\"") { "\"\"\"" } else { "'''" };
                while i < lines.len() {
                    let next = lines[i];
                    i += 1;
                    val.push('\n');
                    val.push_str(next);
                    if next.contains(delim) {
                        break;
                    }
                }
            }
            let kind = classify_config_value(&val);
            let display_val = if kind == ConfigValKind::String {
                unquote_scalar(&val)
            } else {
                val
            };
            current.entries.push(ConfigEntry::new(key, display_val, kind, line_no));
        }
    }
    if !current.entries.is_empty() || sections.is_empty() {
        sections.push(current);
    }
    sections
}

fn bracket_balance(s: &str) -> isize {
    let mut bal = 0_isize;
    let mut in_single = false;
    let mut in_double = false;
    for ch in s.chars() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            match ch {
                '[' => bal += 1,
                ']' => bal -= 1,
                _ => {}
            }
        }
    }
    bal
}

fn parse_ini_like(text: &str, default_title: &str) -> Vec<ConfigSection> {
    let mut sections: Vec<ConfigSection> = Vec::new();
    let mut current = ConfigSection {
        title: default_title.to_owned(),
        line: 1,
        entries: Vec::new(),
    };
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() > 2 {
            if !current.entries.is_empty() || current.title != default_title {
                sections.push(current);
            }
            current = ConfigSection {
                title: trimmed[1..trimmed.len() - 1].trim().to_owned(),
                line: line_no,
                entries: Vec::new(),
            };
            continue;
        }
        let cleaned = strip_inline_comment(trimmed, &['#', ';']).trim();
        let split = cleaned.split_once('=').or_else(|| cleaned.split_once(':'));
        if let Some((k, v)) = split {
            let key = k.trim().to_owned();
            let val_raw = v.trim();
            let kind = classify_config_value(val_raw);
            let value = if kind == ConfigValKind::String {
                unquote_scalar(val_raw)
            } else {
                val_raw.to_owned()
            };
            current.entries.push(ConfigEntry::new(key, value, kind, line_no));
        }
    }
    if !current.entries.is_empty() || sections.is_empty() {
        sections.push(current);
    }
    sections
}

fn parse_env_outline(text: &str) -> Vec<ConfigSection> {
    let mut entries = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        if let Some((k, v)) = body.split_once('=') {
            let key = k.trim().to_owned();
            let cleaned = strip_inline_comment(v.trim(), &['#']).trim();
            let kind = classify_config_value(cleaned);
            let value = if kind == ConfigValKind::String {
                unquote_scalar(cleaned)
            } else {
                cleaned.to_owned()
            };
            entries.push(ConfigEntry::new(key, value, kind, line_no));
        }
    }
    vec![ConfigSection {
        title: "Environment".to_owned(),
        line: 1,
        entries,
    }]
}

fn parse_yaml_outline(text: &str) -> Vec<ConfigSection> {
    let mut sections: Vec<ConfigSection> = Vec::new();
    let mut root_section = ConfigSection {
        title: "Root".to_owned(),
        line: 1,
        entries: Vec::new(),
    };
    let mut current: Option<ConfigSection> = None;
    let mut key_stack: Vec<(usize, String)> = Vec::new();
    let mut list_counters: HashMap<usize, usize> = HashMap::new();
    let mut doc_index = 1_usize;

    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0_usize;
    while i < lines.len() {
        let line_no = i + 1;
        let raw = lines[i];
        i += 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "---" || trimmed == "..." {
            if let Some(sec) = current.take() {
                sections.push(sec);
            }
            key_stack.clear();
            list_counters.clear();
            if trimmed == "---" && (!sections.is_empty() || !root_section.entries.is_empty()) {
                doc_index += 1;
                current = Some(ConfigSection {
                    title: format!("Document #{doc_index}"),
                    line: line_no,
                    entries: Vec::new(),
                });
            }
            continue;
        }

        let indent = raw.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
        let cleaned = strip_inline_comment(trimmed, &['#']).trim();
        if cleaned.is_empty() {
            continue;
        }

        // Sequence item `- ...`
        if let Some(rest) = cleaned.strip_prefix("- ").or_else(|| (cleaned == "-").then_some("")) {
            while key_stack.last().is_some_and(|(ind, _)| *ind >= indent) {
                key_stack.pop();
            }
            let ord = list_counters.entry(indent).or_insert(0);
            let idx_label = format!("[{}]", *ord);
            *ord += 1;
            let rest = rest.trim();
            if rest.is_empty() {
                key_stack.push((indent, idx_label));
                continue;
            }
            if let Some((k, v)) = split_yaml_kv(rest) {
                let item_prefix = join_yaml_path(&key_stack, &idx_label);
                key_stack.push((indent, idx_label));
                let full_key = format!("{item_prefix}.{}", unquote_scalar(k));
                let val_trimmed = v.trim();
                let target = current.as_mut().unwrap_or(&mut root_section);
                if val_trimmed.is_empty() {
                    key_stack.push((indent + 2, unquote_scalar(k)));
                } else {
                    let (val_str, kind) = consume_yaml_value(val_trimmed, indent, &lines, &mut i);
                    target
                        .entries
                        .push(ConfigEntry::new(full_key, val_str, kind, line_no));
                }
            } else {
                let full_key = join_yaml_path(&key_stack, &idx_label);
                let (val_str, kind) = consume_yaml_value(rest, indent, &lines, &mut i);
                let target = current.as_mut().unwrap_or(&mut root_section);
                target
                    .entries
                    .push(ConfigEntry::new(full_key, val_str, kind, line_no));
            }
            continue;
        }

        list_counters.retain(|&k, _| k < indent);
        while key_stack.last().is_some_and(|(ind, _)| *ind >= indent) {
            key_stack.pop();
        }

        if let Some((k, v)) = split_yaml_kv(cleaned) {
            let key_clean = unquote_scalar(k);
            let val_trimmed = v.trim();
            if indent == 0 && val_trimmed.is_empty() {
                // Top-level YAML section header!
                if let Some(sec) = current.take() {
                    sections.push(sec);
                }
                current = Some(ConfigSection {
                    title: key_clean,
                    line: line_no,
                    entries: Vec::new(),
                });
                key_stack.clear();
                list_counters.clear();
            } else if val_trimmed.is_empty() {
                key_stack.push((indent, key_clean));
            } else {
                let full_key = if indent == 0 {
                    if let Some(sec) = current.take() {
                        sections.push(sec);
                    }
                    key_clean
                } else {
                    join_yaml_path(&key_stack, &key_clean)
                };
                let (val_str, kind) = consume_yaml_value(val_trimmed, indent, &lines, &mut i);
                let target = if indent == 0 {
                    &mut root_section
                } else {
                    current.as_mut().unwrap_or(&mut root_section)
                };
                target
                    .entries
                    .push(ConfigEntry::new(full_key, val_str, kind, line_no));
            }
        }
    }

    if let Some(sec) = current {
        sections.push(sec);
    }
    if !root_section.entries.is_empty() {
        sections.insert(0, root_section);
    }
    if sections.is_empty() {
        sections.push(ConfigSection {
            title: "Document".to_owned(),
            line: 1,
            entries: Vec::new(),
        });
    }
    sections
}

fn split_yaml_kv(s: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = s.as_bytes();
    for (idx, ch) in s.char_indices() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double && ch == ':' {
            let next = bytes.get(idx + 1).copied();
            if next.is_none() || matches!(next, Some(b' ' | b'\t')) {
                return Some((&s[..idx], s.get(idx + 1..).unwrap_or("")));
            }
        }
    }
    None
}

fn join_yaml_path(stack: &[(usize, String)], leaf: &str) -> String {
    if stack.is_empty() {
        return leaf.to_owned();
    }
    let mut out = String::new();
    for (_, seg) in stack {
        if !out.is_empty() && !seg.starts_with('[') {
            out.push('.');
        }
        out.push_str(seg);
    }
    if !leaf.starts_with('[') {
        out.push('.');
    }
    out.push_str(leaf);
    out
}

fn consume_yaml_value(
    val_trimmed: &str,
    parent_indent: usize,
    lines: &[&str],
    cursor: &mut usize,
) -> (String, ConfigValKind) {
    if matches!(val_trimmed, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
        let mut block = Vec::new();
        while *cursor < lines.len() {
            let next_raw = lines[*cursor];
            let next_trim = next_raw.trim();
            if next_trim.is_empty() {
                block.push(String::new());
                *cursor += 1;
                continue;
            }
            let next_indent = next_raw.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
            if next_indent <= parent_indent {
                break;
            }
            block.push(next_trim.to_owned());
            *cursor += 1;
        }
        let joined = block.join(if val_trimmed.starts_with('>') { " " } else { "\n" });
        return (joined.trim().to_owned(), ConfigValKind::String);
    }
    let kind = classify_config_value(val_trimmed);
    let val = if kind == ConfigValKind::String {
        unquote_scalar(val_trimmed)
    } else {
        val_trimmed.to_owned()
    };
    (val, kind)
}

fn is_secret_key(key: &str) -> bool {
    contains_ascii_ignore_case(key, "secret")
        || contains_ascii_ignore_case(key, "token")
        || contains_ascii_ignore_case(key, "password")
        || contains_ascii_ignore_case(key, "passwd")
        || contains_ascii_ignore_case(key, "api_key")
        || contains_ascii_ignore_case(key, "private_key")
        || contains_ascii_ignore_case(key, "credential")
}

// --- KiCad DRC / ERC .rpt parser ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViolationSeverity {
    Error,
    Warning,
    Unconnected,
    Info,
}

impl ViolationSeverity {
    fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Unconnected => "UNCONNECTED",
            Self::Info => "INFO",
        }
    }
}

struct KicadViolation {
    code: String,
    title: String,
    severity: ViolationSeverity,
    sheet: Option<String>,
    rule: Option<String>,
    locations: Vec<String>,
    line: usize,
}

struct KicadReport {
    kind: String,
    target: String,
    created: String,
    violations: Vec<KicadViolation>,
    errors: usize,
    warnings: usize,
    unconnected: usize,
}

fn parse_kicad_report(text: &str) -> Option<KicadReport> {
    let head = safe_prefix(text, 2048);
    let head_lower = head.to_ascii_lowercase();
    let looks_kicad = head_lower.contains("drc report")
        || head_lower.contains("erc report")
        || (head_lower.contains("found ")
            && (head_lower.contains("drc violations") || head_lower.contains("unconnected")))
        || text.lines().take(80).any(|l| {
            let t = l.trim();
            t.starts_with('[') && t.contains("]: ")
        });
    if !looks_kicad {
        return None;
    }

    let mut kind = if head_lower.contains("erc report") {
        "ERC Report".to_owned()
    } else if head_lower.contains("drc report") {
        "DRC Report".to_owned()
    } else {
        "KiCad Report".to_owned()
    };
    let mut target = String::new();
    let mut created = String::new();
    let mut current_sheet: Option<String> = None;
    let mut in_unconnected_section = false;
    let mut violations: Vec<KicadViolation> = Vec::new();

    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("** ") && trimmed.ends_with(" **") && trimmed.len() > 6 {
            let inner = trimmed[3..trimmed.len() - 3].trim();
            let low = inner.to_ascii_lowercase();
            if let Some(rest) = inner.strip_prefix("Drc report for ").or_else(|| inner.strip_prefix("DRC report for ")) {
                kind = "DRC Report".to_owned();
                target = rest.trim().to_owned();
            } else if let Some(rest) = inner.strip_prefix("Created on ") {
                created = rest.trim().to_owned();
            } else if low.contains("unconnected") {
                in_unconnected_section = true;
            } else if low.contains("drc violations") || low.contains("footprint errors") || low.contains("end of report") {
                in_unconnected_section = false;
            }
            continue;
        }
        if trimmed.starts_with("ERC report") {
            kind = "ERC Report".to_owned();
            if let Some(inner) = trimmed
                .strip_prefix("ERC report")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                created = inner.trim_matches(['(', ')']).to_owned();
            }
            continue;
        }
        if let Some(sheet) = trimmed.strip_prefix("***** Sheet ") {
            current_sheet = Some(sheet.trim().to_owned());
            continue;
        }
        if trimmed.starts_with('[') {
            if let Some(close) = trimmed.find("]:") {
                let code = trimmed[1..close].trim().to_owned();
                let title = trimmed[close + 2..].trim().to_owned();
                let default_sev = if in_unconnected_section
                    || code.contains("unconnected")
                    || title.to_ascii_lowercase().contains("unconnected")
                {
                    ViolationSeverity::Unconnected
                } else {
                    ViolationSeverity::Warning
                };
                violations.push(KicadViolation {
                    code,
                    title,
                    severity: default_sev,
                    sheet: current_sheet.clone(),
                    rule: None,
                    locations: Vec::new(),
                    line: line_no,
                });
                continue;
            }
        }
        // Indented metadata lines belonging to the latest violation
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if let Some(last) = violations.last_mut() {
                let low = trimmed.to_ascii_lowercase();
                if let Some(rule_rest) = trimmed.strip_prefix("Rule:") {
                    last.rule = Some(rule_rest.trim().to_owned());
                    if last.severity != ViolationSeverity::Unconnected {
                        if low.contains("error") {
                            last.severity = ViolationSeverity::Error;
                        } else if low.contains("warning") {
                            last.severity = ViolationSeverity::Warning;
                        } else if low.contains("info") || low.contains("exclusion") {
                            last.severity = ViolationSeverity::Info;
                        }
                    }
                } else if let Some(sev_rest) = trimmed.strip_prefix("Severity:").or_else(|| trimmed.strip_prefix(';')) {
                    let s_low = sev_rest.trim().to_ascii_lowercase();
                    if last.severity != ViolationSeverity::Unconnected {
                        if s_low.contains("error") {
                            last.severity = ViolationSeverity::Error;
                        } else if s_low.contains("warning") {
                            last.severity = ViolationSeverity::Warning;
                        } else if s_low.contains("info") || s_low.contains("ignore") {
                            last.severity = ViolationSeverity::Info;
                        }
                    }
                } else {
                    last.locations.push(trimmed.to_owned());
                }
            }
        }
    }

    let errors = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Error)
        .count();
    let warnings = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Warning)
        .count();
    let unconnected = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Unconnected)
        .count();

    Some(KicadReport {
        kind,
        target,
        created,
        violations,
        errors,
        warnings,
        unconnected,
    })
}

struct KicadReportCache {
    all_label: String,
    err_label: String,
    warn_label: String,
    unconn_label: String,
    filtered: Vec<usize>,
    heights: Vec<f32>,
    prefix_y: Vec<f32>,
    measured_width: f32,
    prefix_dirty: bool,
}

impl KicadReportCache {
    fn new(rep: &KicadReport) -> Self {
        let mut cache = Self {
            all_label: format!("All ({})", format_count(rep.violations.len())),
            err_label: format!("Errors ({})", format_count(rep.errors)),
            warn_label: format!("Warnings ({})", format_count(rep.warnings)),
            unconn_label: format!("Unconnected ({})", format_count(rep.unconnected)),
            filtered: Vec::with_capacity(rep.violations.len()),
            heights: Vec::new(),
            prefix_y: Vec::new(),
            measured_width: 0.0_f32,
            prefix_dirty: true,
        };
        cache.rebuild_filter(rep, None, "");
        cache
    }

    fn rebuild_filter(
        &mut self,
        rep: &KicadReport,
        severity_filter: Option<ViolationSeverity>,
        needle_lower: &str,
    ) {
        self.filtered.clear();
        let filtering = !needle_lower.is_empty();
        for (idx, v) in rep.violations.iter().enumerate() {
            if let Some(sev) = severity_filter {
                if v.severity != sev {
                    continue;
                }
            }
            if filtering {
                let matched = contains_ignore_case(&v.code, needle_lower)
                    || contains_ignore_case(&v.title, needle_lower)
                    || v.rule
                        .as_deref()
                        .is_some_and(|r| contains_ignore_case(r, needle_lower))
                    || v.sheet
                        .as_deref()
                        .is_some_and(|s| contains_ignore_case(s, needle_lower))
                    || v.locations
                        .iter()
                        .any(|l| contains_ignore_case(l, needle_lower));
                if !matched {
                    continue;
                }
            }
            self.filtered.push(idx);
        }
        self.prefix_dirty = true;
    }

    fn ensure_layout(&mut self, rep: &KicadReport, avail_w: f32, card_gap: f32) {
        if self.heights.len() != rep.violations.len()
            || (avail_w - self.measured_width).abs() > 1.0_f32
        {
            let inner_w = (avail_w - 26.0_f32).max(80.0_f32);
            self.heights.clear();
            self.heights.reserve(rep.violations.len());
            for v in &rep.violations {
                let title_lines = ((v.title.len() as f32 * 7.2_f32) / inner_w)
                    .ceil()
                    .max(1.0_f32);
                let rule_h = if v.rule.is_some() { 18.0_f32 } else { 0.0_f32 };
                let loc_h: f32 = v
                    .locations
                    .iter()
                    .map(|l| {
                        ((l.len() as f32 * 7.0_f32) / inner_w)
                            .ceil()
                            .max(1.0_f32)
                            * 16.0_f32
                            + 2.0_f32
                    })
                    .sum();
                let est = 46.0_f32 + title_lines * 17.0_f32 + rule_h + loc_h + card_gap;
                self.heights.push(est);
            }
            self.measured_width = avail_w;
            self.prefix_dirty = true;
        }
        if self.prefix_dirty || self.prefix_y.len() != self.filtered.len() + 1 {
            self.prefix_y.clear();
            self.prefix_y.reserve(self.filtered.len() + 1);
            let mut acc = 0.0_f32;
            self.prefix_y.push(acc);
            for &v_idx in &self.filtered {
                acc += self.heights[v_idx];
                self.prefix_y.push(acc);
            }
            self.prefix_dirty = false;
        }
    }
}

struct FilteredSection {
    sec_idx: usize,
    /// `None` means all entries in `sections[sec_idx]` are visible.
    entry_indices: Option<Vec<usize>>,
    visible_count: usize,
}

struct SectionsCache {
    has_secrets: bool,
    section_open: Vec<bool>,
    section_synced_epoch: Vec<u64>,
    sync_epoch: u64,
    filter_force_open: bool,
    was_filtering: bool,
    filtered: Vec<FilteredSection>,
    filtered_match_count: usize,
    heights: Vec<f32>,
    prefix_y: Vec<f32>,
    closed_card_h: f32,
    empty_card_h: f32,
    open_overhead_h: f32,
    entry_stride: f32,
    closed_calibrated: bool,
    empty_calibrated: bool,
    open_calibrated: bool,
    stride_calibrated: bool,
    measured_width: f32,
    prefix_dirty: bool,
}

impl SectionsCache {
    fn new(sections: &[ConfigSection]) -> Self {
        let has_secrets = sections
            .iter()
            .any(|sec| sec.entries.iter().any(|e| e.is_secret));
        let section_open = (0..sections.len()).map(|i| i < 8).collect();
        let section_synced_epoch = vec![0_u64; sections.len()];
        let mut cache = Self {
            has_secrets,
            section_open,
            section_synced_epoch,
            sync_epoch: 0,
            filter_force_open: true,
            was_filtering: false,
            filtered: Vec::with_capacity(sections.len()),
            filtered_match_count: 0,
            heights: Vec::new(),
            prefix_y: Vec::new(),
            closed_card_h: 40.0_f32,
            empty_card_h: 58.0_f32,
            open_overhead_h: 44.0_f32,
            entry_stride: 25.0_f32,
            closed_calibrated: false,
            empty_calibrated: false,
            open_calibrated: false,
            stride_calibrated: false,
            measured_width: 0.0_f32,
            prefix_dirty: true,
        };
        cache.rebuild_filter(sections, "");
        cache
    }

    fn estimate_section_height(&self, is_open: bool, visible_count: usize) -> f32 {
        if !is_open {
            self.closed_card_h
        } else if visible_count == 0 {
            self.empty_card_h
        } else {
            self.open_overhead_h + (visible_count as f32) * self.entry_stride
        }
    }

    fn rebuild_filter(&mut self, sections: &[ConfigSection], needle_lower: &str) {
        let filtering = !needle_lower.is_empty();
        if filtering && !self.was_filtering {
            self.filter_force_open = true;
        } else if !filtering && self.was_filtering {
            self.sync_epoch = self.sync_epoch.wrapping_add(1);
        }
        self.was_filtering = filtering;

        self.filtered.clear();
        self.filtered_match_count = 0;

        if !filtering {
            for (sec_idx, sec) in sections.iter().enumerate() {
                self.filtered.push(FilteredSection {
                    sec_idx,
                    entry_indices: None,
                    visible_count: sec.entries.len(),
                });
            }
        } else {
            for (sec_idx, sec) in sections.iter().enumerate() {
                if contains_ignore_case(&sec.title, needle_lower) {
                    self.filtered_match_count += sec.entries.len().max(1);
                    self.filtered.push(FilteredSection {
                        sec_idx,
                        entry_indices: None,
                        visible_count: sec.entries.len(),
                    });
                } else {
                    let mut indices: Vec<usize> = Vec::new();
                    for (entry_idx, e) in sec.entries.iter().enumerate() {
                        if contains_ignore_case(&e.key, needle_lower)
                            || contains_ignore_case(&e.value, needle_lower)
                        {
                            indices.push(entry_idx);
                        }
                    }
                    if !indices.is_empty() {
                        let visible_count = indices.len();
                        self.filtered_match_count += visible_count;
                        self.filtered.push(FilteredSection {
                            sec_idx,
                            entry_indices: Some(indices),
                            visible_count,
                        });
                    }
                }
            }
        }
        self.heights.clear();
        self.prefix_dirty = true;
    }

    fn ensure_layout(&mut self, avail_w: f32, filtering: bool) {
        if (avail_w - self.measured_width).abs() > 1.0_f32 {
            self.measured_width = avail_w;
            self.closed_calibrated = false;
            self.empty_calibrated = false;
            self.open_calibrated = false;
            self.heights.clear();
            self.prefix_dirty = true;
        }
        if self.heights.len() != self.filtered.len() {
            self.heights.clear();
            self.heights.reserve(self.filtered.len());
            for fs in &self.filtered {
                let is_open = if filtering {
                    self.filter_force_open
                } else {
                    self.section_open[fs.sec_idx]
                };
                self.heights
                    .push(self.estimate_section_height(is_open, fs.visible_count));
            }
            self.prefix_dirty = true;
        }
        if self.prefix_dirty || self.prefix_y.len() != self.filtered.len() + 1 {
            self.prefix_y.clear();
            self.prefix_y.reserve(self.filtered.len() + 1);
            let mut acc = 0.0_f32;
            self.prefix_y.push(acc);
            for &h in &self.heights {
                acc += h;
                self.prefix_y.push(acc);
            }
            self.prefix_dirty = false;
        }
    }
}

enum OutlineBody {
    Sections {
        sections: Vec<ConfigSection>,
        cache: SectionsCache,
    },
    KicadReport {
        report: KicadReport,
        cache: KicadReportCache,
    },
}

struct ConfigOutlineView {
    body: OutlineBody,
    search: String,
    needle_lower: String,
    severity_filter: Option<ViolationSeverity>,
    mask_secrets: bool,
    cached_chips: Vec<MetadataChip>,
}

impl ConfigOutlineView {
    fn from_kicad_report(report: KicadReport, truncated: bool) -> Self {
        let mut chips = Vec::new();
        chips.push(MetadataChip::plain(report.kind.clone()));
        if !report.target.is_empty() {
            chips.push(MetadataChip::plain(report.target.clone()));
        }
        if !report.created.is_empty() {
            chips.push(MetadataChip::plain(report.created.clone()));
        }
        if report.errors > 0 {
            chips.push(MetadataChip::tinted(
                counted(report.errors, "error", "errors"),
                theme::ACCENT,
            ));
        }
        if report.warnings > 0 {
            chips.push(MetadataChip::plain(counted(
                report.warnings,
                "warning",
                "warnings",
            )));
        }
        if report.unconnected > 0 {
            chips.push(MetadataChip::tinted(
                format!("{} unconnected", format_count(report.unconnected)),
                theme::BLUE,
            ));
        }
        if report.violations.is_empty() {
            chips.push(MetadataChip::tinted("Clean · 0 violations", theme::GREEN));
        }
        if truncated {
            chips.push(MetadataChip::tinted("truncated at 16 MB", theme::ACCENT));
        }
        let cache = KicadReportCache::new(&report);
        Self {
            body: OutlineBody::KicadReport { report, cache },
            search: String::new(),
            needle_lower: String::new(),
            severity_filter: None,
            mask_secrets: false,
            cached_chips: chips,
        }
    }

    fn from_sections(
        sections: Vec<ConfigSection>,
        format_badge: &'static str,
        truncated: bool,
    ) -> Self {
        let total_entries: usize = sections.iter().map(|s| s.entries.len()).sum();
        let mut chips = vec![
            MetadataChip::plain(format_badge),
            MetadataChip::plain(counted(sections.len(), "section", "sections")),
            MetadataChip::plain(counted(total_entries, "entry", "entries")),
        ];
        if truncated {
            chips.push(MetadataChip::tinted("truncated at 16 MB", theme::ACCENT));
        }
        let cache = SectionsCache::new(&sections);
        Self {
            body: OutlineBody::Sections { sections, cache },
            search: String::new(),
            needle_lower: String::new(),
            severity_filter: None,
            mask_secrets: false,
            cached_chips: chips,
        }
    }

    fn rebuild_filter(&mut self) {
        match &mut self.body {
            OutlineBody::KicadReport { report, cache } => {
                cache.rebuild_filter(report, self.severity_filter, &self.needle_lower);
            }
            OutlineBody::Sections { sections, cache } => {
                cache.rebuild_filter(sections, &self.needle_lower);
            }
        }
    }
}

impl RenderedView for ConfigOutlineView {
    fn renderer_id(&self) -> &str {
        "builtin.config_outline"
    }

    fn label(&self) -> &str {
        "Outline"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: false,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, _ctx: &egui::Context) {
        if let ViewCommand::Find(q) = cmd {
            if self.search != q {
                self.search = q;
                self.needle_lower = self.search.trim().to_lowercase();
                self.rebuild_filter();
            }
        }
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.needle_lower.is_empty() {
            return None;
        }
        let count = match &self.body {
            OutlineBody::KicadReport { cache, .. } => cache.filtered.len(),
            OutlineBody::Sections { cache, .. } => cache.filtered_match_count,
        };
        Some((usize::from(count > 0), count))
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        match &mut self.body {
            OutlineBody::KicadReport {
                report: rep,
                cache,
            } => {
                let needle = self.needle_lower.as_str();
                let filtering = !needle.is_empty();
                let filtered_count = if filtering { cache.filtered.len() } else { 0 };
                let mut next_sev = self.severity_filter;

                // ONE frameless 28px hairline bar with severity counts embedded in filter tabs
                hairline_bar_28(
                    ui,
                    |ui| {
                        if compact_seg_button(
                            ui,
                            &cache.all_label,
                            self.severity_filter.is_none(),
                            p,
                        )
                        .clicked()
                        {
                            next_sev = None;
                        }
                        design::divider_v(ui, 14.0_f32);
                        if compact_tinted_seg_button(
                            ui,
                            &cache.err_label,
                            self.severity_filter == Some(ViolationSeverity::Error),
                            theme::ACCENT,
                            p,
                        )
                        .clicked()
                        {
                            next_sev = Some(ViolationSeverity::Error);
                        }
                        if compact_tinted_seg_button(
                            ui,
                            &cache.warn_label,
                            self.severity_filter == Some(ViolationSeverity::Warning),
                            p.amber,
                            p,
                        )
                        .clicked()
                        {
                            next_sev = Some(ViolationSeverity::Warning);
                        }
                        if compact_tinted_seg_button(
                            ui,
                            &cache.unconn_label,
                            self.severity_filter == Some(ViolationSeverity::Unconnected),
                            theme::BLUE,
                            p,
                        )
                        .clicked()
                        {
                            next_sev = Some(ViolationSeverity::Unconnected);
                        }
                    },
                    |ui| {
                        if filtering {
                            let stat_fg = if filtered_count > 0 {
                                p.ink(p.accent)
                            } else {
                                p.muted
                            };
                            chip_pill(
                                ui,
                                &counted(filtered_count, "match", "matches"),
                                p.plinth,
                                p.hairline,
                                stat_fg,
                            );
                        }
                    },
                );

                if next_sev != self.severity_filter {
                    self.severity_filter = next_sev;
                    cache.rebuild_filter(rep, self.severity_filter, needle);
                }

                if rep.violations.is_empty() {
                    let pass = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, theme::GREEN.gamma_multiply(0.5_f32)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(18))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Clean Report · 0 Violations")
                                        .size(theme::BODY_TEXT)
                                        .strong()
                                        .color(p.ink(theme::GREEN)),
                                );
                                ui.label(
                                    RichText::new(
                                        "No DRC/ERC errors, warnings, or unconnected items were reported.",
                                    )
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                                );
                            });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        pass.response.rect,
                        6.0_f32,
                        Some(theme::GREEN),
                        p,
                        dark,
                    );
                    return;
                }

                let mut copy_req: Option<(String, String)> = None;
                egui::ScrollArea::vertical()
                    .id_salt("kicad-rpt-violations")
                    .auto_shrink([false, false])
                    .show_viewport(ui, |ui, viewport| {
                        if cache.filtered.is_empty() {
                            ui.label(
                                RichText::new(
                                    "No violations match the current severity/search filter.",
                                )
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                            );
                            return;
                        }
                        let avail_w = ui.available_width().max(120.0_f32);
                        let base_spacing_y = ui.spacing().item_spacing.y;
                        let card_gap = 5.0_f32 + base_spacing_y;
                        cache.ensure_layout(rep, avail_w, card_gap);

                        let total = cache.filtered.len();
                        let total_h = cache.prefix_y[total];
                        ui.set_height(total_h);

                        let overscan = 160.0_f32;
                        let vis_top = (viewport.min.y - overscan).max(0.0_f32);
                        let vis_bot = (viewport.max.y + overscan).min(total_h);
                        let vis_start = cache.prefix_y[1..=total]
                            .partition_point(|&bot| bot <= vis_top)
                            .min(total);
                        let vis_end = cache.prefix_y[..total]
                            .partition_point(|&top| top < vis_bot)
                            .max(vis_start)
                            .min(total);

                        if vis_start >= vis_end {
                            return;
                        }

                        let content_top = ui.max_rect().top();
                        let y_min = content_top + cache.prefix_y[vis_start];
                        let y_max = (content_top + cache.prefix_y[vis_end])
                            .max(content_top + viewport.max.y);
                        let sub_rect =
                            Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);

                        ui.scope_builder(egui::UiBuilder::new().max_rect(sub_rect), |viewport_ui| {
                            viewport_ui.spacing_mut().item_spacing.y = 0.0_f32;
                            for pos in vis_start..vis_end {
                                let v_idx = cache.filtered[pos];
                                let v = &rep.violations[v_idx];
                                let before_y = viewport_ui.cursor().top();
                                let rail_color = match v.severity {
                                    ViolationSeverity::Error => theme::ACCENT,
                                    ViolationSeverity::Warning => p.amber,
                                    ViolationSeverity::Unconnected => theme::BLUE,
                                    ViolationSeverity::Info => p.muted,
                                };
                                let sev_fill =
                                    rail_color.gamma_multiply(if dark { 0.16 } else { 0.11 });
                                let card = viewport_ui
                                    .push_id(v_idx, |ui| {
                                        egui::Frame::new()
                                            .fill(p.panel)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(12, 8))
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.y = base_spacing_y;
                                                ui.set_width(ui.available_width().max(1.0_f32));
                                                egui::Sides::new()
                                                    .height(24.0_f32)
                                                    .spacing(8.0_f32)
                                                    .shrink_left()
                                                    .show(
                                                        ui,
                                                        |ui| {
                                                            ui.allocate_ui_with_layout(
                                                                egui::vec2(
                                                                    ui.available_width()
                                                                        .max(1.0_f32),
                                                                    24.0_f32,
                                                                ),
                                                                egui::Layout::left_to_right(
                                                                    Align::Center,
                                                                )
                                                                .with_main_wrap(true),
                                                                |ui| {
                                                                    chip_pill(
                                                                        ui,
                                                                        v.severity.label(),
                                                                        sev_fill,
                                                                        rail_color.gamma_multiply(
                                                                            0.45_f32,
                                                                        ),
                                                                        p.ink_on(
                                                                            rail_color, sev_fill,
                                                                        ),
                                                                    );
                                                                    chip_pill(
                                                                        ui,
                                                                        &format!("[{}]", v.code),
                                                                        p.plinth,
                                                                        p.hairline,
                                                                        p.text,
                                                                    );
                                                                    if let Some(sheet) = &v.sheet {
                                                                        chip_pill(
                                                                            ui,
                                                                            &format!(
                                                                                "Sheet {sheet}"
                                                                            ),
                                                                            p.plinth,
                                                                            p.hairline,
                                                                            p.muted,
                                                                        );
                                                                    }
                                                                },
                                                            );
                                                        },
                                                        |ui| {
                                                            ui.spacing_mut().item_spacing.x =
                                                                6.0_f32;
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("Copy")
                                                                            .size(11.5_f32),
                                                                    )
                                                                    .small(),
                                                                )
                                                                .clicked()
                                                            {
                                                                let mut full = format!(
                                                                    "[{}]: {}",
                                                                    v.code, v.title
                                                                );
                                                                if let Some(rule) = &v.rule {
                                                                    full.push_str(&format!(
                                                                        "\n  Rule: {rule}"
                                                                    ));
                                                                }
                                                                for loc in &v.locations {
                                                                    full.push_str(&format!(
                                                                        "\n  {loc}"
                                                                    ));
                                                                }
                                                                copy_req = Some((
                                                                    full,
                                                                    format!(
                                                                        "Copied [{}] violation",
                                                                        v.code
                                                                    ),
                                                                ));
                                                            }
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "L{}",
                                                                    v.line
                                                                ))
                                                                .monospace()
                                                                .size(11.0_f32)
                                                                .color(p.muted),
                                                            );
                                                        },
                                                    );
                                                ui.add_space(3.0_f32);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&v.title)
                                                            .size(theme::SMALL_TEXT)
                                                            .strong()
                                                            .color(p.text),
                                                    )
                                                    .wrap(),
                                                );
                                                if let Some(rule) = &v.rule {
                                                    ui.label(
                                                        RichText::new(format!("Rule: {rule}"))
                                                            .size(11.5_f32)
                                                            .color(p.muted),
                                                    );
                                                }
                                                for loc in &v.locations {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(loc)
                                                                .monospace()
                                                                .size(11.5_f32)
                                                                .color(
                                                                    p.text.gamma_multiply(0.88_f32),
                                                                ),
                                                        )
                                                        .selectable(true)
                                                        .wrap(),
                                                    );
                                                }
                                            })
                                    })
                                    .inner;
                                // Left severity rail accent
                                let r = card.response.rect;
                                let rail = Rect::from_min_max(
                                    Pos2::new(r.left() + 1.0_f32, r.top() + 4.0_f32),
                                    Pos2::new(r.left() + 3.5_f32, r.bottom() - 4.0_f32),
                                );
                                if rail.height() > 1.0_f32 {
                                    viewport_ui.painter().rect_filled(rail, 1, rail_color);
                                }
                                viewport_ui.add_space(card_gap);
                                let actual_h =
                                    (viewport_ui.cursor().top() - before_y).max(20.0_f32);
                                if (actual_h - cache.heights[v_idx]).abs() > 0.5_f32 {
                                    cache.heights[v_idx] = actual_h;
                                    cache.prefix_dirty = true;
                                }
                            }
                        });
                    });
                if let Some((txt, toast)) = copy_req {
                    copy_with_toast(ui.ctx(), actions, txt, toast);
                }
            }
            OutlineBody::Sections { sections, cache } => {
                let mut cmd_open: Option<bool> = None;
                let needle = self.needle_lower.as_str();
                let filtering = !needle.is_empty();
                let has_secrets = cache.has_secrets;
                let filtered_count = cache.filtered_match_count;

                // ONE frameless 28px hairline bar: +All / −All (+ Mask secrets when secrets exist)
                hairline_bar_28(
                    ui,
                    |ui| {
                        if compact_action_button(ui, "+All", p)
                            .on_hover_text("Expand all sections")
                            .clicked()
                        {
                            cmd_open = Some(true);
                        }
                        if compact_action_button(ui, "−All", p)
                            .on_hover_text("Collapse all sections")
                            .clicked()
                        {
                            cmd_open = Some(false);
                        }
                        if has_secrets {
                            design::divider_v(ui, 14.0_f32);
                            if compact_seg_button(ui, "Mask secrets", self.mask_secrets, p)
                                .on_hover_text(
                                    "Mask values of keys matching secret/token/password patterns",
                                )
                                .clicked()
                            {
                                self.mask_secrets = !self.mask_secrets;
                            }
                        }
                    },
                    |ui| {
                        if filtering {
                            let stat_fg = if filtered_count > 0 {
                                p.ink(p.accent)
                            } else {
                                p.muted
                            };
                            chip_pill(
                                ui,
                                &counted(filtered_count, "match", "matches"),
                                p.plinth,
                                p.hairline,
                                stat_fg,
                            );
                        }
                    },
                );

                if let Some(open) = cmd_open {
                    if filtering {
                        cache.filter_force_open = open;
                    } else {
                        cache.section_open.fill(open);
                    }
                    cache.sync_epoch = cache.sync_epoch.wrapping_add(1);
                    cache.heights.clear();
                    cache.prefix_dirty = true;
                }

                let mask_secrets = self.mask_secrets;
                let mut copy_req: Option<(String, String)> = None;
                let zebra_fill = if dark {
                    p.panel.lerp_to_gamma(p.field, 0.45_f32)
                } else {
                    p.panel.lerp_to_gamma(p.header, 0.32_f32)
                };

                egui::ScrollArea::vertical()
                    .id_salt("config-outline-scroll")
                    .auto_shrink([false, false])
                    .show_viewport(ui, |ui, viewport| {
                        if cache.filtered.is_empty() {
                            ui.label(
                                RichText::new("No config sections or keys match the current filter.")
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                            );
                            return;
                        }

                        let avail_w = ui.available_width().max(120.0_f32);
                        let base_spacing_y = ui.spacing().item_spacing.y;
                        let card_gap = 5.0_f32 + base_spacing_y;
                        cache.ensure_layout(avail_w, filtering);

                        let total = cache.filtered.len();
                        let total_h = cache.prefix_y[total];
                        ui.set_height(total_h);

                        let overscan = 160.0_f32;
                        let vis_top = (viewport.min.y - overscan).max(0.0_f32);
                        let vis_bot = (viewport.max.y + overscan).min(total_h);
                        let vis_start = cache.prefix_y[1..=total]
                            .partition_point(|&bot| bot <= vis_top)
                            .min(total);
                        let vis_end = cache.prefix_y[..total]
                            .partition_point(|&top| top < vis_bot)
                            .max(vis_start)
                            .min(total);

                        if vis_start >= vis_end {
                            return;
                        }

                        let content_top = ui.max_rect().top();
                        let vis_screen_top = content_top + viewport.min.y - overscan;
                        let vis_screen_bot = content_top + viewport.max.y + overscan;
                        let y_min = content_top + cache.prefix_y[vis_start];
                        let y_max = (content_top + cache.prefix_y[vis_end])
                            .max(content_top + viewport.max.y);
                        let sub_rect =
                            Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);

                        let entry_stride = cache.entry_stride;
                        let stride_calibrated = cache.stride_calibrated;
                        let mut calibrated_stride: Option<f32> = None;
                        let mut need_reestimate_all = false;

                        ui.scope_builder(egui::UiBuilder::new().max_rect(sub_rect), |viewport_ui| {
                            viewport_ui.spacing_mut().item_spacing.y = 0.0_f32;
                            for pos in vis_start..vis_end {
                                let sec_idx = cache.filtered[pos].sec_idx;
                                let visible_count = cache.filtered[pos].visible_count;
                                let sec = &sections[sec_idx];
                                let explicit_open = if filtering {
                                    Some(cache.filter_force_open)
                                } else if cache.section_synced_epoch[sec_idx] != cache.sync_epoch {
                                    cache.section_synced_epoch[sec_idx] = cache.sync_epoch;
                                    Some(cache.section_open[sec_idx])
                                } else {
                                    None
                                };
                                let entry_indices = cache.filtered[pos].entry_indices.as_deref();
                                let before_y = viewport_ui.cursor().top();
                                let mut hdr_clicked = false;
                                let mut hdr_openness = 0.0_f32;

                                let card = viewport_ui
                                    .push_id(sec_idx, |ui| {
                                        egui::Frame::new()
                                            .fill(p.panel)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .corner_radius(6)
                                            .inner_margin(egui::Margin::symmetric(10, 7))
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.y = base_spacing_y;
                                                ui.set_width(ui.available_width().max(1.0_f32));
                                                let header_text = format!(
                                                    "{}  ·  {}  ·  L{}",
                                                    sec.title,
                                                    counted(visible_count, "key", "keys"),
                                                    sec.line
                                                );
                                                let mut hdr = egui::CollapsingHeader::new(
                                                    RichText::new(header_text)
                                                        .size(theme::SMALL_TEXT)
                                                        .strong()
                                                        .color(p.text),
                                                )
                                                .id_salt(("cfg-sec", sec_idx, &sec.title))
                                                .default_open(sec_idx < 8);
                                                if let Some(open) = explicit_open {
                                                    hdr = hdr.open(Some(open));
                                                }
                                                let resp = hdr.show(ui, |ui| {
                                                    if visible_count == 0 {
                                                        ui.label(
                                                            RichText::new("(empty section)")
                                                                .size(11.5_f32)
                                                                .italics()
                                                                .color(p.muted),
                                                        );
                                                        return;
                                                    }
                                                    ui.spacing_mut().item_spacing.y = 1.0_f32;
                                                    let body_w = ui.available_width().max(1.0_f32);
                                                    let key_avail_w = body_w.max(160.0_f32);
                                                    let key_w = (key_avail_w * 0.28_f32)
                                                        .clamp(96.0_f32, 220.0_f32)
                                                        .min(
                                                            (key_avail_w - 200.0_f32).max(64.0_f32),
                                                        );
                                                    let badge_col_w = 44.0_f32;
                                                    let row_h = 22.0_f32;

                                                    let total_rows_h = ((visible_count as f32)
                                                        * entry_stride
                                                        - 1.0_f32)
                                                        .max(0.0_f32);
                                                    let (_rows_id, rows_rect) = ui.allocate_space(
                                                        egui::vec2(body_w, total_rows_h),
                                                    );
                                                    let rel_top =
                                                        (vis_screen_top - rows_rect.top())
                                                            .max(0.0_f32);
                                                    let rel_bot =
                                                        (vis_screen_bot - rows_rect.top())
                                                            .max(0.0_f32);
                                                    let row_start =
                                                        ((rel_top / entry_stride).floor() as usize)
                                                            .min(visible_count);
                                                    let row_end =
                                                        ((rel_bot / entry_stride).ceil() as usize)
                                                            .min(visible_count);

                                                    if row_start < row_end {
                                                        let r_min_y = rows_rect.top()
                                                            + (row_start as f32) * entry_stride;
                                                        let r_max_y = rows_rect.top()
                                                            + (row_end as f32) * entry_stride;
                                                        let row_sub_rect = Rect::from_x_y_ranges(
                                                            rows_rect.x_range(),
                                                            r_min_y..=r_max_y,
                                                        );
                                                        ui.scope_builder(
                                                            egui::UiBuilder::new()
                                                                .max_rect(row_sub_rect),
                                                            |row_ui| {
                                                                row_ui
                                                                    .spacing_mut()
                                                                    .item_spacing
                                                                    .y = 1.0_f32;
                                                                for row_i in row_start..row_end {
                                                                    let entry_idx =
                                                                        match entry_indices {
                                                                            Some(indices) => {
                                                                                indices[row_i]
                                                                            }
                                                                            None => row_i,
                                                                        };
                                                                    let entry =
                                                                        &sec.entries[entry_idx];
                                                                    let row_fill =
                                                                        if row_i % 2 == 1 {
                                                                            zebra_fill
                                                                        } else {
                                                                            Color32::TRANSPARENT
                                                                        };
                                                                    let r_before =
                                                                        row_ui.cursor().top();
                                                                    row_ui.push_id(
                                                                        entry_idx,
                                                                        |ui| {
                                                                            egui::Frame::new()
                                                                                .fill(row_fill)
                                                                                .corner_radius(3)
                                                                                .inner_margin(
                                                                                    egui::Margin::symmetric(
                                                                                        6, 1,
                                                                                    ),
                                                                                )
                                                                                .show(ui, |ui| {
                                                                                    ui.set_width(
                                                                                        ui.available_width()
                                                                                            .max(1.0_f32),
                                                                                    );
                                                                                    egui::Sides::new()
                                                                                        .height(row_h)
                                                                                        .spacing(8.0_f32)
                                                                                        .shrink_left()
                                                                                        .show(
                                                                                            ui,
                                                                                            |ui| {
                                                                                                ui.spacing_mut()
                                                                                                    .item_spacing
                                                                                                    .x = 8.0_f32;
                                                                                                let kjob = highlighted_job(
                                                                                                    &entry.key,
                                                                                                    needle,
                                                                                                    FontId::monospace(12.0_f32),
                                                                                                    p.text,
                                                                                                    p.selection,
                                                                                                    key_w,
                                                                                                );
                                                                                                ui.allocate_ui_with_layout(
                                                                                                    egui::vec2(key_w, row_h),
                                                                                                    egui::Layout::left_to_right(
                                                                                                        Align::Center,
                                                                                                    ),
                                                                                                    |ui| {
                                                                                                        ui.set_min_width(key_w);
                                                                                                        let kresp = ui.add(
                                                                                                            egui::Label::new(kjob)
                                                                                                                .truncate(),
                                                                                                        );
                                                                                                        if entry.key.len() > 22 {
                                                                                                            let _ = lazy_hover_text(
                                                                                                                kresp,
                                                                                                                || entry.key.clone(),
                                                                                                            );
                                                                                                        }
                                                                                                    },
                                                                                                );
                                                                                                let (badge_col, val_col) =
                                                                                                    match entry.kind {
                                                                                                        ConfigValKind::String => (
                                                                                                            theme::GREEN,
                                                                                                            p.ink(theme::GREEN),
                                                                                                        ),
                                                                                                        ConfigValKind::Number => (
                                                                                                            p.amber,
                                                                                                            p.ink(p.amber),
                                                                                                        ),
                                                                                                        ConfigValKind::Bool => (
                                                                                                            theme::BLUE,
                                                                                                            p.ink(theme::BLUE),
                                                                                                        ),
                                                                                                        ConfigValKind::List
                                                                                                        | ConfigValKind::InlineMap => (
                                                                                                            p.accent,
                                                                                                            p.ink(p.accent),
                                                                                                        ),
                                                                                                        ConfigValKind::Null => (
                                                                                                            p.muted,
                                                                                                            p.muted,
                                                                                                        ),
                                                                                                    };
                                                                                                let bfill = badge_col
                                                                                                    .gamma_multiply(0.12_f32);
                                                                                                ui.allocate_ui_with_layout(
                                                                                                    egui::vec2(badge_col_w, row_h),
                                                                                                    egui::Layout::left_to_right(
                                                                                                        Align::Center,
                                                                                                    ),
                                                                                                    |ui| {
                                                                                                        ui.set_min_width(
                                                                                                            badge_col_w,
                                                                                                        );
                                                                                                        chip_pill(
                                                                                                            ui,
                                                                                                            entry.kind.tag(),
                                                                                                            bfill,
                                                                                                            badge_col
                                                                                                                .gamma_multiply(
                                                                                                                    0.35_f32,
                                                                                                                ),
                                                                                                            p.ink_on(
                                                                                                                badge_col, bfill,
                                                                                                            ),
                                                                                                        );
                                                                                                    },
                                                                                                );
                                                                                                let is_masked =
                                                                                                    mask_secrets && entry.is_secret;
                                                                                                let display_val = if is_masked {
                                                                                                    "••••••••".to_owned()
                                                                                                } else {
                                                                                                    single_line_excerpt(
                                                                                                        &entry.value,
                                                                                                        240,
                                                                                                    )
                                                                                                };
                                                                                                let val_w = ui
                                                                                                    .available_width()
                                                                                                    .max(24.0_f32);
                                                                                                let vjob = highlighted_job(
                                                                                                    &display_val,
                                                                                                    if is_masked { "" } else { needle },
                                                                                                    FontId::monospace(12.0_f32),
                                                                                                    val_col,
                                                                                                    p.selection,
                                                                                                    val_w,
                                                                                                );
                                                                                                let vresp = ui.add(
                                                                                                    egui::Label::new(vjob)
                                                                                                        .selectable(true)
                                                                                                        .truncate(),
                                                                                                );
                                                                                                if !is_masked
                                                                                                    && entry.value.len() > 48
                                                                                                {
                                                                                                    let _ = lazy_hover_text(
                                                                                                        vresp,
                                                                                                        || {
                                                                                                            single_line_excerpt(
                                                                                                                &entry.value,
                                                                                                                400,
                                                                                                            )
                                                                                                        },
                                                                                                    );
                                                                                                }
                                                                                            },
                                                                                            |ui| {
                                                                                                ui.spacing_mut()
                                                                                                    .item_spacing
                                                                                                    .x = 6.0_f32;
                                                                                                if ui
                                                                                                    .add(
                                                                                                        egui::Button::new(
                                                                                                            RichText::new("Copy")
                                                                                                                .size(11.5_f32),
                                                                                                        )
                                                                                                        .small(),
                                                                                                    )
                                                                                                    .clicked()
                                                                                                {
                                                                                                    copy_req = Some((
                                                                                                        entry.value.clone(),
                                                                                                        format!(
                                                                                                            "Copied {}",
                                                                                                            entry.key
                                                                                                        ),
                                                                                                    ));
                                                                                                }
                                                                                                ui.label(
                                                                                                    RichText::new(format!(
                                                                                                        "L{}",
                                                                                                        entry.line
                                                                                                    ))
                                                                                                    .monospace()
                                                                                                    .size(10.5_f32)
                                                                                                    .color(p.muted),
                                                                                                );
                                                                                            },
                                                                                        );
                                                                                });
                                                                        },
                                                                    );
                                                                    if !stride_calibrated
                                                                        && calibrated_stride
                                                                            .is_none()
                                                                    {
                                                                        let measured =
                                                                            (row_ui.cursor().top()
                                                                                - r_before)
                                                                                .max(18.0_f32);
                                                                        calibrated_stride =
                                                                            Some(measured);
                                                                    }
                                                                }
                                                            },
                                                        );
                                                    }
                                                });
                                                hdr_clicked = resp.header_response.clicked();
                                                hdr_openness = resp.openness;
                                            })
                                    })
                                    .inner;
                                design::specimen_card_chrome(
                                    viewport_ui.painter(),
                                    card.response.rect,
                                    6.0_f32,
                                    None,
                                    p,
                                    dark,
                                );
                                viewport_ui.add_space(card_gap);
                                let actual_h =
                                    (viewport_ui.cursor().top() - before_y).max(20.0_f32);
                                if !filtering && hdr_clicked {
                                    cache.section_open[sec_idx] = !cache.section_open[sec_idx];
                                    cache.heights[pos] = cache.estimate_section_height(
                                        cache.section_open[sec_idx],
                                        visible_count,
                                    );
                                    cache.prefix_dirty = true;
                                } else if hdr_openness == 0.0_f32 {
                                    if !cache.closed_calibrated {
                                        cache.closed_calibrated = true;
                                        if (actual_h - cache.closed_card_h).abs() > 0.5_f32 {
                                            cache.closed_card_h = actual_h;
                                            need_reestimate_all = true;
                                        }
                                    }
                                    if (actual_h - cache.heights[pos]).abs() > 0.5_f32 {
                                        cache.heights[pos] = actual_h;
                                        cache.prefix_dirty = true;
                                    }
                                } else if hdr_openness == 1.0_f32 {
                                    if visible_count == 0 {
                                        if !cache.empty_calibrated {
                                            cache.empty_calibrated = true;
                                            if (actual_h - cache.empty_card_h).abs() > 0.5_f32 {
                                                cache.empty_card_h = actual_h;
                                                need_reestimate_all = true;
                                            }
                                        }
                                    } else if !cache.open_calibrated {
                                        cache.open_calibrated = true;
                                        let overhead = (actual_h
                                            - (visible_count as f32) * entry_stride)
                                            .max(24.0_f32);
                                        if (overhead - cache.open_overhead_h).abs() > 0.5_f32 {
                                            cache.open_overhead_h = overhead;
                                            need_reestimate_all = true;
                                        }
                                    }
                                    if (actual_h - cache.heights[pos]).abs() > 0.5_f32 {
                                        cache.heights[pos] = actual_h;
                                        cache.prefix_dirty = true;
                                    }
                                }
                            }
                        });

                        if let Some(stride) = calibrated_stride {
                            cache.stride_calibrated = true;
                            if (stride - cache.entry_stride).abs() > 0.25_f32 {
                                cache.entry_stride = stride;
                                need_reestimate_all = true;
                            }
                        }
                        if need_reestimate_all {
                            cache.heights.clear();
                            cache.prefix_dirty = true;
                        }
                    });

                if let Some((txt, toast)) = copy_req {
                    copy_with_toast(ui.ctx(), actions, txt, toast);
                }
            }
        }
    }
}

// ============================================================================
// 6. KicadSexprRenderer (Pure-Rust S-Expression EDA Structure Inspector)
// ============================================================================

pub struct KicadSexprRenderer {
    descriptor: RendererDescriptor,
}

impl KicadSexprRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.kicad_structure",
                "EDA Structure",
                RendererGroup::Structured,
                78,
                Some(32 * 1024 * 1024),
                true,
                "Pure-Rust KiCad S-expression inspector extracting board/sheet metadata, layers, counts, and schedules",
            ),
        }
    }
}

impl Default for KicadSexprRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for KicadSexprRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        let name = lower_basename(probe);
        if matches!(
            ext,
            "kicad_pcb" | "kicad_sch" | "kicad_mod" | "kicad_sym" | "kicad_wks"
        ) || matches!(
            fmt,
            "kicad_pcb"
                | "kicad_sch"
                | "kicad_mod"
                | "kicad_sym"
                | "kicad_wks"
                | "fp-lib-table"
                | "sym-lib-table"
                | "kicad_lib_table"
        ) || matches!(name.as_str(), "fp-lib-table" | "sym-lib-table")
        {
            return Some(78);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(24 * 1024 * 1024)?;
        let root = parse_sexpr_root(&text)?;
        let summary = analyze_kicad_sexpr(&root, &input.display_name)?;
        let tables: Vec<data_view::TableView> = summary
            .schedules
            .iter()
            .map(|_| data_view::TableView::with_header(Some(true)))
            .collect();
        let inline_summary = summary.inline_summary();
        let tab_labels: Vec<String> = summary
            .schedules
            .iter()
            .map(|s| format!("{} ({})", s.title, format_count(s.count)))
            .collect();
        let copper_layers_text = if summary.copper_layers.is_empty() {
            String::new()
        } else {
            format!(
                "Cu ({}L): {}",
                summary.copper_layers.len(),
                summary.copper_layers.join(", ")
            )
        };
        let mut cached_chips = vec![MetadataChip::plain(summary.kind_label)];
        if !summary.version.is_empty() && summary.version != "—" {
            cached_chips.push(MetadataChip::plain(format!("v{}", summary.version)));
        }
        if !summary.copper_layers.is_empty() {
            cached_chips.push(MetadataChip::tinted(
                format!("{}-layer Cu", summary.copper_layers.len()),
                theme::ACCENT,
            ));
        }
        if let Some(first) = summary.schedules.first() {
            cached_chips.push(MetadataChip::plain(format!(
                "{} {}",
                format_count(first.count),
                first.title.to_lowercase()
            )));
        }
        if truncated {
            cached_chips.push(MetadataChip::tinted("truncated at 24 MB", theme::ACCENT));
        }
        Ok(Box::new(KicadSexprView {
            summary,
            tables,
            active_tab: 0,
            inline_summary,
            tab_labels,
            copper_layers_text,
            cached_chips,
        }))
    }
}

// --- Zero-recursion borrowed-slice S-expression parser ---

const MAX_SEXPR_DEPTH: usize = 128;

enum Sexpr<'a> {
    Atom(Cow<'a, str>),
    List(Vec<Sexpr<'a>>),
}

impl Drop for Sexpr<'_> {
    fn drop(&mut self) {
        if let Self::List(items) = self {
            if items.is_empty() {
                return;
            }
            let mut stack = std::mem::take(items);
            while let Some(mut node) = stack.pop() {
                if let Self::List(children) = &mut node {
                    stack.append(children);
                }
            }
        }
    }
}

impl<'a> Sexpr<'a> {
    fn as_atom(&self) -> Option<&str> {
        match self {
            Self::Atom(s) => Some(s.as_ref()),
            Self::List(_) => None,
        }
    }

    fn as_list(&self) -> Option<&[Sexpr<'a>]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            Self::Atom(_) => None,
        }
    }

    fn tag(&self) -> Option<&str> {
        self.as_list().and_then(|l| l.first()).and_then(Self::as_atom)
    }

    fn child_by_tag(&self, name: &str) -> Option<&[Sexpr<'a>]> {
        self.as_list()?.iter().skip(1).find_map(|item| {
            let l = item.as_list()?;
            (l.first().and_then(Self::as_atom) == Some(name)).then_some(l)
        })
    }

    fn child_atom(&self, name: &str) -> Option<&str> {
        self.child_by_tag(name)
            .and_then(|l| l.get(1))
            .and_then(Self::as_atom)
    }
}

fn parse_sexpr_root(input: &str) -> Result<Sexpr<'_>, String> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut pos = 0_usize;
    let mut stack: Vec<Vec<Sexpr<'_>>> = Vec::new();
    let mut root: Option<Sexpr<'_>> = None;

    while pos < len {
        let b = bytes[pos];
        if b.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if b == b'#' {
            while pos < len && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        if b == b'(' {
            if stack.len() >= MAX_SEXPR_DEPTH {
                return Err(format!(
                    "KiCad S-expression nesting depth exceeds limit ({MAX_SEXPR_DEPTH})."
                ));
            }
            pos += 1;
            stack.push(Vec::new());
            continue;
        }
        if b == b')' {
            pos += 1;
            let Some(completed) = stack.pop() else {
                return Err("Unexpected closing `)` in KiCad S-expression.".into());
            };
            let node = Sexpr::List(completed);
            if let Some(parent) = stack.last_mut() {
                parent.push(node);
            } else {
                root = Some(node);
                break;
            }
            continue;
        }
        if b == b'"' {
            pos += 1;
            let start = pos;
            let mut has_escape = false;
            while pos < len {
                match bytes[pos] {
                    b'\\' => {
                        has_escape = true;
                        pos += 1;
                        if pos < len {
                            if let Some(ch) = input[pos..].chars().next() {
                                pos += ch.len_utf8();
                            } else {
                                pos = len;
                            }
                        }
                    }
                    b'"' => break,
                    b if b < 128 => pos += 1,
                    _ => {
                        if let Some(ch) = input[pos..].chars().next() {
                            pos += ch.len_utf8();
                        } else {
                            pos = len;
                        }
                    }
                }
            }
            let end = pos;
            if pos < len && bytes[pos] == b'"' {
                pos += 1;
            }
            let raw = &input[start..end];
            let atom = if !has_escape {
                Cow::Borrowed(raw)
            } else {
                let mut unescaped = String::with_capacity(raw.len());
                let mut chars = raw.chars();
                while let Some(ch) = chars.next() {
                    if ch == '\\' {
                        match chars.next() {
                            Some('n') => unescaped.push('\n'),
                            Some('r') => unescaped.push('\r'),
                            Some('t') => unescaped.push('\t'),
                            Some(other) => unescaped.push(other),
                            None => break,
                        }
                    } else {
                        unescaped.push(ch);
                    }
                }
                Cow::Owned(unescaped)
            };
            if let Some(parent) = stack.last_mut() {
                parent.push(Sexpr::Atom(atom));
            } else {
                root = Some(Sexpr::Atom(atom));
                break;
            }
            continue;
        }
        // Unquoted atom
        let start = pos;
        while pos < len && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'(' && bytes[pos] != b')'
        {
            pos += 1;
        }
        let atom = Sexpr::Atom(Cow::Borrowed(&input[start..pos]));
        if let Some(parent) = stack.last_mut() {
            parent.push(atom);
        } else {
            root = Some(atom);
            break;
        }
    }

    if let Some(r) = root {
        Ok(r)
    } else if let Some(first) = stack.into_iter().next() {
        // Gracefully handle truncated S-expressions (e.g. >24 MB files) by returning partial root!
        Ok(Sexpr::List(first))
    } else {
        Err("File does not contain a valid KiCad S-expression.".into())
    }
}

struct KicadMetric {
    label: String,
    value: String,
    accent: bool,
}

struct KicadSchedule {
    title: String,
    count: usize,
    rows: Vec<Vec<String>>,
}

struct KicadSummary {
    kind_label: &'static str,
    version: String,
    generator: String,
    paper: String,
    copper_layers: Vec<String>,
    meta_pairs: Vec<(String, String)>,
    metrics: Vec<KicadMetric>,
    schedules: Vec<KicadSchedule>,
}

fn extract_title_block(root: &Sexpr<'_>, meta_pairs: &mut Vec<(String, String)>) {
    if let Some(tb) = root.child_by_tag("title_block") {
        for item in tb.iter().skip(1) {
            if let Some(l) = item.as_list() {
                let Some(tag) = l.first().and_then(Sexpr::as_atom) else {
                    continue;
                };
                if let Some(val) = l.get(1).and_then(Sexpr::as_atom) {
                    if !val.trim().is_empty() && matches!(tag, "title" | "rev" | "date" | "company")
                    {
                        let cap = match tag {
                            "title" => "Title",
                            "rev" => "Revision",
                            "date" => "Date",
                            "company" => "Company",
                            _ => tag,
                        };
                        meta_pairs.push((cap.to_owned(), val.to_owned()));
                    }
                }
            }
        }
    }
}

fn extract_paper(root: &Sexpr<'_>) -> String {
    if let Some(paper) = root.child_by_tag("paper").or_else(|| root.child_by_tag("page")) {
        let parts: Vec<&str> = paper
            .iter()
            .skip(1)
            .filter_map(Sexpr::as_atom)
            .collect();
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    String::new()
}

fn extract_at(node: &Sexpr<'_>) -> (String, String, String) {
    if let Some(at) = node.child_by_tag("at") {
        let x = at.get(1).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
        let y = at.get(2).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
        let rot = at.get(3).and_then(Sexpr::as_atom).unwrap_or("0").to_owned();
        (x, y, rot)
    } else {
        (String::new(), String::new(), String::new())
    }
}

fn extract_property<'a, 'b>(node: &'a Sexpr<'b>, prop_name: &str) -> Option<&'a str> {
    for item in node.as_list()?.iter().skip(1) {
        let Some(l) = item.as_list() else {
            continue;
        };
        let tag = l.first().and_then(Sexpr::as_atom);
        if tag == Some("property")
            && l.get(1).and_then(Sexpr::as_atom) == Some(prop_name)
        {
            return l.get(2).and_then(Sexpr::as_atom);
        }
        // KiCad 6/7 footprint fp_text compatibility
        if tag == Some("fp_text")
            && l.get(1)
                .and_then(Sexpr::as_atom)
                .is_some_and(|k| k.eq_ignore_ascii_case(prop_name))
        {
            return l.get(2).and_then(Sexpr::as_atom);
        }
    }
    None
}

fn analyze_kicad_sexpr(root: &Sexpr<'_>, display_name: &str) -> Result<KicadSummary, String> {
    let root_tag = root
        .tag()
        .ok_or_else(|| "Root S-expression has no tag atom.".to_owned())?;
    let version = root.child_atom("version").unwrap_or("—").to_owned();
    let generator = match (
        root.child_atom("generator"),
        root.child_atom("generator_version"),
    ) {
        (Some(g), Some(v)) => format!("{g} {v}"),
        (Some(g), None) => g.to_owned(),
        _ => String::new(),
    };
    let paper = extract_paper(root);
    let mut meta_pairs: Vec<(String, String)> = Vec::new();
    extract_title_block(root, &mut meta_pairs);

    match root_tag {
        "kicad_pcb" => Ok(analyze_pcb(root, version, generator, paper, meta_pairs)),
        "kicad_sch" => Ok(analyze_sch(root, version, generator, paper, meta_pairs)),
        "footprint" | "module" => Ok(analyze_footprint(
            root,
            display_name,
            version,
            generator,
            meta_pairs,
        )),
        "kicad_symbol_lib" => Ok(analyze_symbol_lib(root, version, generator, meta_pairs)),
        "kicad_wks" | "page_layout" => {
            Ok(analyze_worksheet(root, version, generator, paper, meta_pairs))
        }
        "fp_lib_table" | "sym_lib_table" => {
            Ok(analyze_lib_table(root, root_tag, version, meta_pairs))
        }
        other => Err(format!("Unsupported KiCad S-expression root `({other} ...)`.",)),
    }
}

fn analyze_pcb(
    root: &Sexpr<'_>,
    version: String,
    generator: String,
    paper: String,
    mut meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    if let Some(gen_node) = root.child_by_tag("general") {
        for item in gen_node.iter().skip(1) {
            if item.tag() == Some("thickness") {
                if let Some(t) = item.as_list().and_then(|l| l.get(1)).and_then(Sexpr::as_atom) {
                    meta_pairs.push(("Board Thickness".to_owned(), format!("{t} mm")));
                }
            }
        }
    }

    // Layers
    let mut copper_layers: Vec<String> = Vec::new();
    let mut layer_rows: Vec<Vec<String>> = vec![vec![
        "ID".into(),
        "Layer".into(),
        "Type".into(),
        "Category".into(),
        "User Name".into(),
    ]];
    if let Some(layers) = root.child_by_tag("layers") {
        for item in layers.iter().skip(1) {
            if let Some(l) = item.as_list() {
                let id = l.first().and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                let name = l.get(1).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                let ltype = l.get(2).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                let alias = l.get(3).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                let is_cu = name.ends_with(".Cu");
                if is_cu {
                    copper_layers.push(name.clone());
                }
                layer_rows.push(vec![
                    id,
                    name,
                    ltype,
                    if is_cu { "Copper" } else { "Technical" }.to_owned(),
                    alias,
                ]);
            }
        }
    }

    // Nets & per-net usage stats
    let mut net_names: BTreeMap<usize, String> = BTreeMap::new();
    let mut net_pads: HashMap<usize, usize> = HashMap::new();
    let mut net_tracks: HashMap<usize, usize> = HashMap::new();
    let mut net_vias: HashMap<usize, usize> = HashMap::new();
    let mut net_zones: HashMap<usize, usize> = HashMap::new();

    let mut comp_rows: Vec<Vec<String>> = vec![vec![
        "Reference".into(),
        "Value".into(),
        "Footprint".into(),
        "Layer".into(),
        "X (mm)".into(),
        "Y (mm)".into(),
        "Rot".into(),
        "Pads".into(),
    ]];
    let mut footprint_count = 0_usize;
    let mut track_count = 0_usize;
    let mut via_count = 0_usize;
    let mut zone_count = 0_usize;
    let mut graphic_count = 0_usize;

    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            match item.tag() {
                Some("net") => {
                    if let Some(l) = item.as_list() {
                        if let Some(id) = l
                            .get(1)
                            .and_then(Sexpr::as_atom)
                            .and_then(|s| s.parse::<usize>().ok())
                        {
                            let name = l.get(2).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                            net_names.insert(id, name);
                        }
                    }
                }
                Some("footprint" | "module") => {
                    footprint_count += 1;
                    let fp_id = item
                        .as_list()
                        .and_then(|l| l.get(1))
                        .and_then(Sexpr::as_atom)
                        .unwrap_or("")
                        .to_owned();
                    let layer = item.child_atom("layer").unwrap_or("").to_owned();
                    let (x, y, rot) = extract_at(item);
                    let reference = extract_property(item, "Reference").unwrap_or("—").to_owned();
                    let value = extract_property(item, "Value").unwrap_or("").to_owned();
                    let mut pad_count = 0_usize;
                    if let Some(children) = item.as_list() {
                        for ch in children.iter().skip(1) {
                            if ch.tag() == Some("pad") {
                                pad_count += 1;
                                if let Some(net_id) = ch
                                    .child_atom("net")
                                    .and_then(|s| s.parse::<usize>().ok())
                                {
                                    *net_pads.entry(net_id).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                    comp_rows.push(vec![
                        reference,
                        value,
                        fp_id,
                        layer,
                        x,
                        y,
                        rot,
                        pad_count.to_string(),
                    ]);
                }
                Some("segment" | "arc") => {
                    track_count += 1;
                    if let Some(net_id) = item
                        .child_atom("net")
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        *net_tracks.entry(net_id).or_insert(0) += 1;
                    }
                }
                Some("via") => {
                    via_count += 1;
                    if let Some(net_id) = item
                        .child_atom("net")
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        *net_vias.entry(net_id).or_insert(0) += 1;
                    }
                }
                Some("zone") => {
                    zone_count += 1;
                    if let Some(net_id) = item
                        .child_atom("net")
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        *net_zones.entry(net_id).or_insert(0) += 1;
                    }
                }
                Some(
                    "gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" | "gr_text"
                    | "gr_curve" | "dimension",
                ) => {
                    graphic_count += 1;
                }
                _ => {}
            }
        }
    }

    let mut net_rows: Vec<Vec<String>> = vec![vec![
        "Net ID".into(),
        "Net Name".into(),
        "Pads".into(),
        "Tracks".into(),
        "Vias".into(),
        "Zones".into(),
    ]];
    for (&id, name) in &net_names {
        net_rows.push(vec![
            id.to_string(),
            if name.is_empty() {
                "<unconnected>".to_owned()
            } else {
                name.clone()
            },
            net_pads.get(&id).copied().unwrap_or(0).to_string(),
            net_tracks.get(&id).copied().unwrap_or(0).to_string(),
            net_vias.get(&id).copied().unwrap_or(0).to_string(),
            net_zones.get(&id).copied().unwrap_or(0).to_string(),
        ]);
    }

    let metrics = vec![
        KicadMetric {
            label: "Copper Layers".into(),
            value: format_count(copper_layers.len()),
            accent: true,
        },
        KicadMetric {
            label: "Footprints".into(),
            value: format_count(footprint_count),
            accent: false,
        },
        KicadMetric {
            label: "Nets".into(),
            value: format_count(net_names.len()),
            accent: false,
        },
        KicadMetric {
            label: "Tracks".into(),
            value: format_count(track_count),
            accent: false,
        },
        KicadMetric {
            label: "Vias".into(),
            value: format_count(via_count),
            accent: false,
        },
        KicadMetric {
            label: "Zones".into(),
            value: format_count(zone_count),
            accent: false,
        },
        KicadMetric {
            label: "Graphics".into(),
            value: format_count(graphic_count),
            accent: false,
        },
    ];

    let schedules = vec![
        KicadSchedule {
            title: "Components".into(),
            count: comp_rows.len().saturating_sub(1),
            rows: comp_rows,
        },
        KicadSchedule {
            title: "Nets".into(),
            count: net_rows.len().saturating_sub(1),
            rows: net_rows,
        },
        KicadSchedule {
            title: "Layers".into(),
            count: layer_rows.len().saturating_sub(1),
            rows: layer_rows,
        },
    ];

    KicadSummary {
        kind_label: "KiCad PCB Board",
        version,
        generator,
        paper,
        copper_layers,
        meta_pairs,
        metrics,
        schedules,
    }
}

fn analyze_sch(
    root: &Sexpr<'_>,
    version: String,
    generator: String,
    paper: String,
    meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    let mut symbol_rows: Vec<Vec<String>> = vec![vec![
        "Reference".into(),
        "Value".into(),
        "Lib ID".into(),
        "Footprint".into(),
        "Unit".into(),
        "X (mm)".into(),
        "Y (mm)".into(),
    ]];
    let mut label_rows: Vec<Vec<String>> = vec![vec![
        "Kind".into(),
        "Name".into(),
        "X (mm)".into(),
        "Y (mm)".into(),
        "Detail".into(),
    ]];

    let mut lib_sym_count = 0_usize;
    let mut symbol_count = 0_usize;
    let mut wire_count = 0_usize;
    let mut bus_count = 0_usize;
    let mut label_count = 0_usize;
    let mut junction_count = 0_usize;
    let mut no_connect_count = 0_usize;
    let mut sheet_count = 0_usize;

    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            match item.tag() {
                Some("lib_symbols") => {
                    if let Some(l) = item.as_list() {
                        lib_sym_count = l.iter().skip(1).filter(|c| c.tag() == Some("symbol")).count();
                    }
                }
                Some("symbol") => {
                    symbol_count += 1;
                    let lib_id = item.child_atom("lib_id").unwrap_or("").to_owned();
                    let unit = item.child_atom("unit").unwrap_or("1").to_owned();
                    let (x, y, _) = extract_at(item);
                    let reference = extract_property(item, "Reference").unwrap_or("—").to_owned();
                    let value = extract_property(item, "Value").unwrap_or("").to_owned();
                    let footprint = extract_property(item, "Footprint").unwrap_or("").to_owned();
                    symbol_rows.push(vec![reference, value, lib_id, footprint, unit, x, y]);
                }
                Some("wire") => wire_count += 1,
                Some("bus" | "bus_entry") => bus_count += 1,
                Some("junction") => junction_count += 1,
                Some("no_connect") => no_connect_count += 1,
                Some("label" | "global_label" | "hierarchical_label") => {
                    label_count += 1;
                    let kind = match item.tag() {
                        Some("global_label") => "Global Label",
                        Some("hierarchical_label") => "Hier. Label",
                        _ => "Net Label",
                    };
                    let name = item
                        .as_list()
                        .and_then(|l| l.get(1))
                        .and_then(Sexpr::as_atom)
                        .unwrap_or("")
                        .to_owned();
                    let shape = item.child_atom("shape").unwrap_or("").to_owned();
                    let (x, y, _) = extract_at(item);
                    label_rows.push(vec![kind.to_owned(), name, x, y, shape]);
                }
                Some("sheet") => {
                    sheet_count += 1;
                    let sname = extract_property(item, "Sheetname")
                        .or_else(|| extract_property(item, "Sheet name"))
                        .unwrap_or("Sheet")
                        .to_owned();
                    let sfile = extract_property(item, "Sheetfile")
                        .or_else(|| extract_property(item, "Sheet file"))
                        .unwrap_or("")
                        .to_owned();
                    let (x, y, _) = extract_at(item);
                    label_rows.push(vec!["Sub-sheet".to_owned(), sname, x, y, sfile]);
                }
                _ => {}
            }
        }
    }

    let metrics = vec![
        KicadMetric {
            label: "Symbols".into(),
            value: format_count(symbol_count),
            accent: true,
        },
        KicadMetric {
            label: "Wires".into(),
            value: format_count(wire_count),
            accent: false,
        },
        KicadMetric {
            label: "Labels".into(),
            value: format_count(label_count),
            accent: false,
        },
        KicadMetric {
            label: "Junctions".into(),
            value: format_count(junction_count),
            accent: false,
        },
        KicadMetric {
            label: "No-Connects".into(),
            value: format_count(no_connect_count),
            accent: false,
        },
        KicadMetric {
            label: "Sub-sheets".into(),
            value: format_count(sheet_count),
            accent: false,
        },
        KicadMetric {
            label: "Lib Defs".into(),
            value: format_count(lib_sym_count),
            accent: false,
        },
        KicadMetric {
            label: "Buses".into(),
            value: format_count(bus_count),
            accent: false,
        },
    ];

    let schedules = vec![
        KicadSchedule {
            title: "Symbols".into(),
            count: symbol_rows.len().saturating_sub(1),
            rows: symbol_rows,
        },
        KicadSchedule {
            title: "Labels & Sheets".into(),
            count: label_rows.len().saturating_sub(1),
            rows: label_rows,
        },
    ];

    KicadSummary {
        kind_label: "KiCad Schematic",
        version,
        generator,
        paper,
        copper_layers: Vec::new(),
        meta_pairs,
        metrics,
        schedules,
    }
}

fn analyze_footprint(
    root: &Sexpr<'_>,
    display_name: &str,
    version: String,
    generator: String,
    mut meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    let fp_name = root
        .as_list()
        .and_then(|l| l.get(1))
        .and_then(Sexpr::as_atom)
        .unwrap_or(display_name)
        .to_owned();
    meta_pairs.push(("Footprint".to_owned(), fp_name));
    if let Some(layer) = root.child_atom("layer") {
        meta_pairs.push(("Layer".to_owned(), layer.to_owned()));
    }
    if let Some(descr) = root.child_atom("descr") {
        meta_pairs.push(("Description".to_owned(), descr.to_owned()));
    }
    if let Some(tags) = root.child_atom("tags") {
        meta_pairs.push(("Tags".to_owned(), tags.to_owned()));
    }

    let mut pad_rows: Vec<Vec<String>> = vec![vec![
        "Pad".into(),
        "Type".into(),
        "Shape".into(),
        "X (mm)".into(),
        "Y (mm)".into(),
        "Size (mm)".into(),
        "Drill".into(),
        "Layers".into(),
    ]];
    let mut smd_pads = 0_usize;
    let mut tht_pads = 0_usize;
    let mut graphics = 0_usize;
    let mut models = 0_usize;

    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            match item.tag() {
                Some("pad") => {
                    let l = item.as_list().unwrap_or(&[]);
                    let num = l.get(1).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                    let ptype = l.get(2).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                    let shape = l.get(3).and_then(Sexpr::as_atom).unwrap_or("").to_owned();
                    if ptype == "smd" {
                        smd_pads += 1;
                    } else if ptype.contains("thru") {
                        tht_pads += 1;
                    }
                    let (x, y, _) = extract_at(item);
                    let size = item
                        .child_by_tag("size")
                        .map(|s| {
                            s.iter()
                                .skip(1)
                                .filter_map(Sexpr::as_atom)
                                .collect::<Vec<_>>()
                                .join(" × ")
                        })
                        .unwrap_or_default();
                    let drill = item
                        .child_by_tag("drill")
                        .map(|d| {
                            d.iter()
                                .skip(1)
                                .filter_map(Sexpr::as_atom)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let layers = item
                        .child_by_tag("layers")
                        .map(|ls| {
                            ls.iter()
                                .skip(1)
                                .filter_map(Sexpr::as_atom)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    pad_rows.push(vec![num, ptype, shape, x, y, size, drill, layers]);
                }
                Some("fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_text") => {
                    graphics += 1;
                }
                Some("model") => models += 1,
                _ => {}
            }
        }
    }

    let metrics = vec![
        KicadMetric {
            label: "Total Pads".into(),
            value: format_count(pad_rows.len().saturating_sub(1)),
            accent: true,
        },
        KicadMetric {
            label: "SMD Pads".into(),
            value: format_count(smd_pads),
            accent: false,
        },
        KicadMetric {
            label: "THT Pads".into(),
            value: format_count(tht_pads),
            accent: false,
        },
        KicadMetric {
            label: "Graphics".into(),
            value: format_count(graphics),
            accent: false,
        },
        KicadMetric {
            label: "3D Models".into(),
            value: format_count(models),
            accent: false,
        },
    ];

    KicadSummary {
        kind_label: "KiCad Footprint",
        version,
        generator,
        paper: String::new(),
        copper_layers: Vec::new(),
        meta_pairs,
        metrics,
        schedules: vec![KicadSchedule {
            title: "Pads".into(),
            count: pad_rows.len().saturating_sub(1),
            rows: pad_rows,
        }],
    }
}

fn count_pins_in_symbol(sym: &Sexpr<'_>) -> (usize, usize) {
    let mut pins = 0_usize;
    let mut units = 0_usize;
    let mut stack: Vec<&Sexpr<'_>> = vec![sym];
    while let Some(node) = stack.pop() {
        if let Some(items) = node.as_list() {
            for ch in items.iter().skip(1) {
                match ch.tag() {
                    Some("pin") => pins += 1,
                    Some("symbol") => {
                        units += 1;
                        stack.push(ch);
                    }
                    _ => {}
                }
            }
        }
    }
    (pins, units.max(1))
}

fn analyze_symbol_lib(
    root: &Sexpr<'_>,
    version: String,
    generator: String,
    meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    let mut rows: Vec<Vec<String>> = vec![vec![
        "Symbol".into(),
        "Ref".into(),
        "Value".into(),
        "Footprint".into(),
        "Pins".into(),
        "Units".into(),
        "Description".into(),
    ]];
    let mut total_pins = 0_usize;
    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            if item.tag() == Some("symbol") {
                let name = item
                    .as_list()
                    .and_then(|l| l.get(1))
                    .and_then(Sexpr::as_atom)
                    .unwrap_or("")
                    .to_owned();
                let reference = extract_property(item, "Reference").unwrap_or("").to_owned();
                let value = extract_property(item, "Value").unwrap_or("").to_owned();
                let fp = extract_property(item, "Footprint").unwrap_or("").to_owned();
                let descr = extract_property(item, "Description")
                    .or_else(|| extract_property(item, "ki_description"))
                    .unwrap_or("")
                    .to_owned();
                let (pins, units) = count_pins_in_symbol(item);
                total_pins += pins;
                rows.push(vec![
                    name,
                    reference,
                    value,
                    fp,
                    pins.to_string(),
                    units.to_string(),
                    descr,
                ]);
            }
        }
    }
    let sym_count = rows.len().saturating_sub(1);
    KicadSummary {
        kind_label: "KiCad Symbol Library",
        version,
        generator,
        paper: String::new(),
        copper_layers: Vec::new(),
        meta_pairs,
        metrics: vec![
            KicadMetric {
                label: "Symbols".into(),
                value: format_count(sym_count),
                accent: true,
            },
            KicadMetric {
                label: "Total Pins".into(),
                value: format_count(total_pins),
                accent: false,
            },
        ],
        schedules: vec![KicadSchedule {
            title: "Symbols".into(),
            count: sym_count,
            rows,
        }],
    }
}

fn analyze_lib_table(
    root: &Sexpr<'_>,
    root_tag: &str,
    version: String,
    meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    let mut rows: Vec<Vec<String>> = vec![vec![
        "Name".into(),
        "Type".into(),
        "URI".into(),
        "Options".into(),
        "Description".into(),
    ]];
    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            if item.tag() == Some("lib") {
                rows.push(vec![
                    item.child_atom("name").unwrap_or("").to_owned(),
                    item.child_atom("type").unwrap_or("").to_owned(),
                    item.child_atom("uri").unwrap_or("").to_owned(),
                    item.child_atom("options").unwrap_or("").to_owned(),
                    item.child_atom("descr").unwrap_or("").to_owned(),
                ]);
            }
        }
    }
    let count = rows.len().saturating_sub(1);
    let kind_label = if root_tag == "fp_lib_table" {
        "KiCad Footprint Lib Table"
    } else {
        "KiCad Symbol Lib Table"
    };
    KicadSummary {
        kind_label,
        version,
        generator: String::new(),
        paper: String::new(),
        copper_layers: Vec::new(),
        meta_pairs,
        metrics: vec![KicadMetric {
            label: "Libraries".into(),
            value: format_count(count),
            accent: true,
        }],
        schedules: vec![KicadSchedule {
            title: "Libraries".into(),
            count,
            rows,
        }],
    }
}

fn format_wks_point(node: Option<&[Sexpr<'_>]>) -> String {
    let Some(list) = node else {
        return String::new();
    };
    let x = list.get(1).and_then(Sexpr::as_atom).unwrap_or("");
    let y = list.get(2).and_then(Sexpr::as_atom).unwrap_or("");
    let corner = list.get(3).and_then(Sexpr::as_atom).unwrap_or("");
    if x.is_empty() && y.is_empty() {
        return String::new();
    }
    if corner.is_empty() {
        format!("{x}, {y}")
    } else {
        format!("{x}, {y} ({corner})")
    }
}

fn format_wks_span(start: Option<&[Sexpr<'_>]>, end: Option<&[Sexpr<'_>]>) -> String {
    let s = format_wks_point(start);
    let e = format_wks_point(end);
    match (s.is_empty(), e.is_empty()) {
        (false, false) => format!("{s} → {e}"),
        (false, true) => s,
        (true, false) => e,
        (true, true) => String::new(),
    }
}

fn format_wks_repeat(item: &Sexpr<'_>) -> String {
    let Some(rep) = item.child_atom("repeat") else {
        return String::new();
    };
    let dx = item.child_atom("incrx").unwrap_or("");
    let dy = item.child_atom("incry").unwrap_or("");
    if dx.is_empty() && dy.is_empty() {
        rep.to_owned()
    } else {
        let dx_s = if dx.is_empty() { "0" } else { dx };
        let dy_s = if dy.is_empty() { "0" } else { dy };
        format!("{rep}× ({dx_s}, {dy_s})")
    }
}

fn format_wks_detail(base: &str, option: &str, comment: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !base.is_empty() {
        parts.push(base);
    }
    if !option.is_empty() {
        parts.push(option);
    }
    if !comment.is_empty() {
        parts.push(comment);
    }
    parts.join(" · ")
}

fn format_wks_font(item: &Sexpr<'_>) -> String {
    let Some(font) = item.child_by_tag("font") else {
        return String::new();
    };
    let mut parts: Vec<String> = Vec::new();
    for ch in font.iter().skip(1) {
        if let Some(l) = ch.as_list() {
            if l.first().and_then(Sexpr::as_atom) == Some("size") {
                let dims: Vec<&str> = l.iter().skip(1).filter_map(Sexpr::as_atom).collect();
                if !dims.is_empty() {
                    parts.push(dims.join(" × "));
                }
            }
        } else if let Some(flag) = ch.as_atom() {
            parts.push(flag.to_owned());
        }
    }
    parts.join(" ")
}

fn count_wks_polygon_vertices(item: &Sexpr<'_>) -> usize {
    let Some(children) = item.as_list() else {
        return 0;
    };
    let mut count = 0_usize;
    for ch in children.iter().skip(1) {
        if ch.tag() == Some("pts") {
            if let Some(pts) = ch.as_list() {
                count += pts.iter().skip(1).filter(|p| p.tag() == Some("xy")).count();
            }
        }
    }
    count
}

fn analyze_worksheet(
    root: &Sexpr<'_>,
    version: String,
    generator: String,
    paper: String,
    mut meta_pairs: Vec<(String, String)>,
) -> KicadSummary {
    let mut setup_rows: Vec<Vec<String>> = vec![vec!["Parameter".into(), "Value".into()]];
    if let Some(setup) = root.child_by_tag("setup") {
        let mut left_m: Option<&str> = None;
        let mut right_m: Option<&str> = None;
        let mut top_m: Option<&str> = None;
        let mut bottom_m: Option<&str> = None;
        for entry in setup.iter().skip(1) {
            let Some(l) = entry.as_list() else {
                continue;
            };
            let Some(key) = l.first().and_then(Sexpr::as_atom) else {
                continue;
            };
            let vals: Vec<&str> = l.iter().skip(1).filter_map(Sexpr::as_atom).collect();
            let (label, formatted) = match key {
                "textsize" => {
                    let v = if vals.is_empty() {
                        String::new()
                    } else {
                        format!("{} mm", vals.join(" × "))
                    };
                    if !v.is_empty() {
                        meta_pairs.push(("Text Size".to_owned(), v.clone()));
                    }
                    ("Text Size".to_owned(), v)
                }
                "linewidth" => {
                    let v = vals
                        .first()
                        .map(|s| format!("{s} mm"))
                        .unwrap_or_default();
                    if !v.is_empty() {
                        meta_pairs.push(("Line Width".to_owned(), v.clone()));
                    }
                    ("Line Width".to_owned(), v)
                }
                "textlinewidth" => {
                    let v = vals
                        .first()
                        .map(|s| format!("{s} mm"))
                        .unwrap_or_default();
                    if !v.is_empty() {
                        meta_pairs.push(("Text Width".to_owned(), v.clone()));
                    }
                    ("Text Line Width".to_owned(), v)
                }
                "left_margin" => {
                    left_m = vals.first().copied();
                    (
                        "Left Margin".to_owned(),
                        left_m.map(|s| format!("{s} mm")).unwrap_or_default(),
                    )
                }
                "right_margin" => {
                    right_m = vals.first().copied();
                    (
                        "Right Margin".to_owned(),
                        right_m.map(|s| format!("{s} mm")).unwrap_or_default(),
                    )
                }
                "top_margin" => {
                    top_m = vals.first().copied();
                    (
                        "Top Margin".to_owned(),
                        top_m.map(|s| format!("{s} mm")).unwrap_or_default(),
                    )
                }
                "bottom_margin" => {
                    bottom_m = vals.first().copied();
                    (
                        "Bottom Margin".to_owned(),
                        bottom_m.map(|s| format!("{s} mm")).unwrap_or_default(),
                    )
                }
                other => (other.to_owned(), vals.join(" ")),
            };
            setup_rows.push(vec![label, formatted]);
        }
        if left_m.is_some() || right_m.is_some() || top_m.is_some() || bottom_m.is_some() {
            meta_pairs.push((
                "Margins".to_owned(),
                format!(
                    "L {} · R {} · T {} · B {} mm",
                    left_m.unwrap_or("—"),
                    right_m.unwrap_or("—"),
                    top_m.unwrap_or("—"),
                    bottom_m.unwrap_or("—"),
                ),
            ));
        }
    }

    let mut element_rows: Vec<Vec<String>> = vec![vec![
        "Kind".into(),
        "Name".into(),
        "Position / Bounds".into(),
        "Width / Scale".into(),
        "Repeat".into(),
        "Content / Detail".into(),
    ]];
    let mut text_rows: Vec<Vec<String>> = vec![vec![
        "Name".into(),
        "Text".into(),
        "Position".into(),
        "Font".into(),
        "Justify".into(),
        "Max Bounds".into(),
        "Option".into(),
    ]];

    let mut line_count = 0_usize;
    let mut rect_count = 0_usize;
    let mut polygon_count = 0_usize;
    let mut text_count = 0_usize;
    let mut bitmap_count = 0_usize;

    if let Some(items) = root.as_list() {
        for item in items.iter().skip(1) {
            match item.tag() {
                Some("line") => {
                    line_count += 1;
                    let name = item.child_atom("name").unwrap_or("").to_owned();
                    let span = format_wks_span(item.child_by_tag("start"), item.child_by_tag("end"));
                    let lw = item.child_atom("linewidth").unwrap_or("").to_owned();
                    let rep = format_wks_repeat(item);
                    let detail = format_wks_detail(
                        "",
                        item.child_atom("option").unwrap_or(""),
                        item.child_atom("comment").unwrap_or(""),
                    );
                    element_rows.push(vec!["Line".into(), name, span, lw, rep, detail]);
                }
                Some("rect") => {
                    rect_count += 1;
                    let name = item.child_atom("name").unwrap_or("").to_owned();
                    let span = format_wks_span(item.child_by_tag("start"), item.child_by_tag("end"));
                    let lw = item.child_atom("linewidth").unwrap_or("").to_owned();
                    let rep = format_wks_repeat(item);
                    let detail = format_wks_detail(
                        "",
                        item.child_atom("option").unwrap_or(""),
                        item.child_atom("comment").unwrap_or(""),
                    );
                    element_rows.push(vec!["Rect".into(), name, span, lw, rep, detail]);
                }
                Some("polygon") => {
                    polygon_count += 1;
                    let name = item.child_atom("name").unwrap_or("").to_owned();
                    let pos = format_wks_point(item.child_by_tag("pos"));
                    let lw = item.child_atom("linewidth").unwrap_or("").to_owned();
                    let rep = format_wks_repeat(item);
                    let verts = count_wks_polygon_vertices(item);
                    let mut base = format!("{} pts", format_count(verts));
                    if let Some(rot) = item.child_atom("rotate") {
                        if rot != "0" {
                            base.push_str(&format!(" · {rot}°"));
                        }
                    }
                    let detail = format_wks_detail(
                        &base,
                        item.child_atom("option").unwrap_or(""),
                        item.child_atom("comment").unwrap_or(""),
                    );
                    element_rows.push(vec!["Polygon".into(), name, pos, lw, rep, detail]);
                }
                Some("tbtext") => {
                    text_count += 1;
                    let raw_text = item
                        .as_list()
                        .and_then(|l| l.get(1))
                        .and_then(Sexpr::as_atom)
                        .unwrap_or("");
                    let clean_text = raw_text
                        .replace("\r\n", " ↵ ")
                        .replace(['\n', '\r'], " ↵ ");
                    let name = item.child_atom("name").unwrap_or("").to_owned();
                    let pos = format_wks_point(item.child_by_tag("pos"));
                    let lw = item.child_atom("linewidth").unwrap_or("").to_owned();
                    let rep = format_wks_repeat(item);
                    let font = format_wks_font(item);
                    let justify = item
                        .child_by_tag("justify")
                        .map(|j| {
                            j.iter()
                                .skip(1)
                                .filter_map(Sexpr::as_atom)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let max_bounds = match (
                        item.child_atom("maxlen"),
                        item.child_atom("maxheight"),
                    ) {
                        (Some(w), Some(h)) => format!("{w} × {h}"),
                        (Some(w), None) => format!("len {w}"),
                        (None, Some(h)) => format!("h {h}"),
                        (None, None) => String::new(),
                    };
                    let option = item.child_atom("option").unwrap_or("").to_owned();
                    let detail = format_wks_detail(
                        &clean_text,
                        &option,
                        item.child_atom("comment").unwrap_or(""),
                    );
                    element_rows.push(vec![
                        "Text".into(),
                        name.clone(),
                        pos.clone(),
                        if lw.is_empty() { font.clone() } else { lw },
                        rep,
                        detail,
                    ]);
                    text_rows.push(vec![
                        name,
                        clean_text,
                        pos,
                        font,
                        justify,
                        max_bounds,
                        option,
                    ]);
                }
                Some("bitmap") => {
                    bitmap_count += 1;
                    let name = item.child_atom("name").unwrap_or("").to_owned();
                    let pos = format_wks_point(item.child_by_tag("pos"));
                    let scale = item
                        .child_atom("scale")
                        .map(|s| format!("scale {s}"))
                        .unwrap_or_default();
                    let rep = format_wks_repeat(item);
                    let detail = format_wks_detail(
                        "Embedded image",
                        item.child_atom("option").unwrap_or(""),
                        item.child_atom("comment").unwrap_or(""),
                    );
                    element_rows.push(vec!["Bitmap".into(), name, pos, scale, rep, detail]);
                }
                _ => {}
            }
        }
    }

    let total_elements = line_count + rect_count + polygon_count + text_count + bitmap_count;
    let mut metrics = vec![
        KicadMetric {
            label: "Elements".into(),
            value: format_count(total_elements),
            accent: true,
        },
        KicadMetric {
            label: "Lines".into(),
            value: format_count(line_count),
            accent: false,
        },
        KicadMetric {
            label: "Rectangles".into(),
            value: format_count(rect_count),
            accent: false,
        },
        KicadMetric {
            label: "Polygons".into(),
            value: format_count(polygon_count),
            accent: false,
        },
        KicadMetric {
            label: "Text Items".into(),
            value: format_count(text_count),
            accent: false,
        },
    ];
    if bitmap_count > 0 {
        metrics.push(KicadMetric {
            label: "Bitmaps".into(),
            value: format_count(bitmap_count),
            accent: false,
        });
    }

    let schedules = vec![
        KicadSchedule {
            title: "Elements".into(),
            count: element_rows.len().saturating_sub(1),
            rows: element_rows,
        },
        KicadSchedule {
            title: "Text Items".into(),
            count: text_rows.len().saturating_sub(1),
            rows: text_rows,
        },
        KicadSchedule {
            title: "Page Setup".into(),
            count: setup_rows.len().saturating_sub(1),
            rows: setup_rows,
        },
    ];

    KicadSummary {
        kind_label: "KiCad Drawing Sheet",
        version,
        generator,
        paper,
        copper_layers: Vec::new(),
        meta_pairs,
        metrics,
        schedules,
    }
}

impl KicadSummary {
    fn inline_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.copper_layers.is_empty() {
            parts.push(format!("{}L Cu", self.copper_layers.len()));
        }
        let metric_val = |name: &str| -> Option<&str> {
            self.metrics
                .iter()
                .find(|m| m.label.eq_ignore_ascii_case(name))
                .map(|m| m.value.as_str())
        };
        if let Some(fp) = metric_val("Footprints") {
            parts.push(format!("{fp} parts"));
        }
        if let Some(nets) = metric_val("Nets") {
            parts.push(format!("{nets} nets"));
        }
        if parts.len() < 2 {
            for m in &self.metrics {
                if parts.len() >= 3 {
                    break;
                }
                if m.label.eq_ignore_ascii_case("Copper Layers")
                    || m.label.eq_ignore_ascii_case("Footprints")
                    || m.label.eq_ignore_ascii_case("Nets")
                {
                    continue;
                }
                parts.push(format!("{} {}", m.value, m.label.to_lowercase()));
            }
        }
        parts.join(" · ")
    }

    fn info_button_label(&self) -> &'static str {
        if !self.copper_layers.is_empty() || self.kind_label.contains("PCB") {
            "Board Info ▾"
        } else if self.kind_label.contains("Schematic") || self.kind_label.contains("Sheet") {
            "Sheet Info ▾"
        } else {
            "EDA Info ▾"
        }
    }
}

struct KicadSexprView {
    summary: KicadSummary,
    tables: Vec<data_view::TableView>,
    active_tab: usize,
    inline_summary: String,
    tab_labels: Vec<String>,
    copper_layers_text: String,
    cached_chips: Vec<MetadataChip>,
}

impl RenderedView for KicadSexprView {
    fn renderer_id(&self) -> &str {
        "builtin.kicad_structure"
    }

    fn label(&self) -> &str {
        "EDA Structure"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: false,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, _ctx: &egui::Context) {
        if let ViewCommand::Find(q) = cmd {
            for table in &mut self.tables {
                table.set_filter(q.clone());
            }
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if !self.summary.schedules.is_empty() {
            self.active_tab = self
                .active_tab
                .min(self.summary.schedules.len().saturating_sub(1));
        }

        let bar_w = ui.available_width().max(1.0_f32);
        let tabs_min_w = (self.summary.schedules.len().max(1) as f32) * 96.0_f32;
        let show_inline_summary =
            !self.inline_summary.is_empty() && bar_w >= tabs_min_w + 210.0_f32;
        let info_popup_id = ui.id().with("kicad-board-info-pop");
        let info_open = egui::Popup::is_id_open(ui.ctx(), info_popup_id);
        let info_label = self.summary.info_button_label();

        // ONE crisp 28px frameless hairline bar: schedule tabs left + inline summary & [Board Info ▾] popover right
        hairline_bar_28(
            ui,
            |ui| {
                if self.tab_labels.len() > 1 {
                    for (i, tab_lbl) in self.tab_labels.iter().enumerate() {
                        if compact_seg_button(ui, tab_lbl, i == self.active_tab, p).clicked() {
                            self.active_tab = i;
                        }
                    }
                } else if let Some(tab_lbl) = self.tab_labels.first() {
                    ui.label(
                        RichText::new(tab_lbl)
                            .size(11.5_f32)
                            .strong()
                            .color(p.text),
                    );
                } else {
                    ui.label(
                        RichText::new(self.summary.kind_label)
                            .size(11.5_f32)
                            .strong()
                            .color(p.text),
                    );
                }
            },
            |ui| {
                // Right-to-left closure: [Board Info ▾] at far right, concise inline summary to its left.
                let info_btn = compact_seg_button(ui, info_label, info_open, p)
                    .on_hover_text("Inspect board/sheet metadata, copper stackup, and full metrics");
                let pop_w = 380.0_f32
                    .min((ui.ctx().content_rect().width() - 24.0_f32).max(220.0_f32));
                egui::Popup::from_toggle_button_response(&info_btn)
                    .id(info_popup_id)
                    .gap(4.0_f32)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .width(pop_w)
                    .show(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            let accent_fill =
                                p.accent.gamma_multiply(if dark { 0.16 } else { 0.11 });
                            chip_pill(
                                ui,
                                self.summary.kind_label,
                                accent_fill,
                                p.accent.gamma_multiply(0.42_f32),
                                p.ink_on(p.accent, accent_fill),
                            );
                            if !self.summary.version.is_empty() && self.summary.version != "—" {
                                chip_pill(
                                    ui,
                                    &format!("Format {}", self.summary.version),
                                    p.plinth,
                                    p.hairline,
                                    p.muted,
                                );
                            }
                            if !self.summary.generator.is_empty() {
                                chip_pill(
                                    ui,
                                    &self.summary.generator,
                                    p.plinth,
                                    p.hairline,
                                    p.muted,
                                );
                            }
                            if !self.summary.paper.is_empty() {
                                chip_pill(
                                    ui,
                                    &format!("Page: {}", self.summary.paper),
                                    p.plinth,
                                    p.hairline,
                                    p.muted,
                                );
                            }
                        });
                        if !self.copper_layers_text.is_empty() {
                            let cu_fill =
                                theme::GREEN.gamma_multiply(if dark { 0.15 } else { 0.11 });
                            let cu_fg = p.ink_on(theme::GREEN, cu_fill);
                            egui::Frame::new()
                                .fill(cu_fill)
                                .stroke(Stroke::new(0.75_f32, theme::GREEN.gamma_multiply(0.38_f32)))
                                .corner_radius(4)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&self.copper_layers_text)
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(cu_fg),
                                        )
                                        .wrap(),
                                    );
                                });
                        }
                        if !self.summary.meta_pairs.is_empty() {
                            egui::Frame::new()
                                .fill(p.field)
                                .stroke(Stroke::new(0.75_f32, p.hairline))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width().max(1.0_f32));
                                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                                    for (k, v) in &self.summary.meta_pairs {
                                        let mut job = egui::text::LayoutJob::default();
                                        job.append(
                                            &format!("{k}: "),
                                            0.0_f32,
                                            egui::TextFormat {
                                                font_id: FontId::proportional(11.5_f32),
                                                color: p.muted,
                                                ..Default::default()
                                            },
                                        );
                                        job.append(
                                            v,
                                            0.0_f32,
                                            egui::TextFormat {
                                                font_id: FontId::proportional(11.5_f32),
                                                color: p.text,
                                                ..Default::default()
                                            },
                                        );
                                        ui.add(egui::Label::new(job).wrap());
                                    }
                                });
                        }
                        if !self.summary.metrics.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);
                                for m in &self.summary.metrics {
                                    let stroke_col = if m.accent {
                                        p.accent.gamma_multiply(0.45_f32)
                                    } else {
                                        p.hairline
                                    };
                                    egui::Frame::new()
                                        .fill(p.field)
                                        .stroke(Stroke::new(0.75_f32, stroke_col))
                                        .corner_radius(5)
                                        .inner_margin(egui::Margin::symmetric(8, 4))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 1.0_f32;
                                                ui.label(
                                                    RichText::new(&m.value)
                                                        .monospace()
                                                        .size(12.5_f32)
                                                        .strong()
                                                        .color(if m.accent {
                                                            p.ink(p.accent)
                                                        } else {
                                                            p.text
                                                        }),
                                                );
                                                ui.label(
                                                    RichText::new(&m.label)
                                                        .size(10.5_f32)
                                                        .color(p.muted),
                                                );
                                            });
                                        });
                                }
                            });
                        }
                    });
                if show_inline_summary {
                    chip_pill(ui, &self.inline_summary, p.plinth, p.hairline, p.muted);
                }
            },
        );

        if self.summary.schedules.is_empty() {
            return;
        }
        let sched = &self.summary.schedules[self.active_tab];
        self.tables[self.active_tab].ui(ui, &sched.rows);
    }
}
