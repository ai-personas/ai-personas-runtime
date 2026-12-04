//! A bounded in-page preview of a single immutable package member.
use super::{issued_document, *};
use crate::desktop::{
    data_view, design, document, html_view as html,
    neural::pdf_pages as pdf,
    renderers::{
        decode_text_bytes, probe_bytes, probe_path, RenderInput, RenderOutcome, RenderProfile,
        RendererGroup, RendererOffer, RendererRegistry, ShellAction, ViewCommand,
    },
};
use rusqlite::OptionalExtension;
use std::{
    collections::{HashMap, VecDeque},
    fmt::Write as _,
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "archive.rs"]
mod archive;
#[path = "straight_paths.rs"]
mod straight_paths;
pub(in crate::desktop::neural) use archive::Member as ZipFile;

// These bounds apply to the inline preview only. The original revision stays
// available in the full file viewer and in the package.
pub(super) const SOURCE_LIMIT: u64 = 24 * 1024 * 1024;
pub(super) const HEX_READ_LIMIT: u64 = 128 * 1024 * 1024;
const RASTER_PIXELS: u64 = 24_000_000;
const SOURCE_LINES_PER_PAGE: usize = 800;
const LARGE_MARKDOWN_READ_LIMIT: usize = 512 * 1024;
const HEX_PAGE_BYTES: u64 = 1024;
const MIN_IMAGE_ZOOM: f32 = 0.10_f32;
const MAX_IMAGE_ZOOM: f32 = 8.0_f32;
const IMAGE_ZOOM_STEP: f32 = 1.25_f32;
const DARK_PCB_BG: [u8; 3] = [15, 22, 27];
const CAM_BADGE_EMERALD: Color32 = Color32::from_rgb(82, 206, 152);
const ZOOM_GESTURE_HINT: &str =
    "Drag to pan · Ctrl+scroll to zoom · Double-click to toggle 100%/Fit";
const BUILTIN_SOURCE_ID: &str = "__builtin_source";
const BUILTIN_HEX_ID: &str = "__builtin_hex";
const VIEW_LRU_CAP: usize = 8;
const WORKER_PROVENANCE_CAP: usize = 32;
const WORKER_BLOB_CAP: usize = 8;
const WORKER_BLOB_MAX_BYTES: usize = 64 * 1024 * 1024;
const WORKER_MEMBER_CAP: usize = 8;
const WORKER_MEMBER_MAX_BYTES: usize = 32 * 1024 * 1024;
const WORKER_STUDIO_CAP: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pdf,
    Vector,
    Raster,
    Cam(bool), // true = Excellon drill, false = Gerber layer
    Html,
    Archive,
    Table(bool), // true for TSV
    Markdown,
    Registry,
    Other,
}

#[derive(Clone, Copy)]
struct TextMeta {
    bytes: usize,
    total_lines: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RasterMat {
    #[default]
    Checker,
    Paper,
    Dark,
}

impl RasterMat {
    fn label(self) -> &'static str {
        match self {
            Self::Checker => "Checker",
            Self::Paper => "Paper",
            Self::Dark => "Dark",
        }
    }

    fn hover(self) -> &'static str {
        match self {
            Self::Checker => "Theme-aware checkerboard transparency mat",
            Self::Paper => "Warm studio paper backdrop",
            Self::Dark => "Dark optical backdrop",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImageMode {
    Drawn,
    Centerlines,
    Source,
}

#[derive(Clone, Copy)]
struct ImageZoom {
    fit: bool,
    scale: f32,
    pan: egui::Vec2,
}

impl Default for ImageZoom {
    fn default() -> Self {
        Self {
            fit: true,
            scale: 1.0_f32,
            pan: egui::Vec2::ZERO,
        }
    }
}

impl ImageZoom {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn effective(&self, fit_scale: f32) -> f32 {
        if self.fit {
            fit_scale
        } else {
            self.scale
        }
    }

    fn set_actual(&mut self) {
        self.fit = false;
        self.scale = 1.0_f32;
        self.pan = egui::Vec2::ZERO;
    }

    fn zoom_by(&mut self, current_scale: f32, factor: f32, anchor: egui::Vec2) {
        let next = (current_scale * factor).clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM);
        let ratio = next / current_scale.max(1e-4_f32);
        self.pan = anchor * (1.0_f32 - ratio) + self.pan * ratio;
        self.scale = next;
        self.fit = false;
    }
}

pub(super) struct Format {
    pub label: String,
    kind: Kind,
    format_id: &'static str,
}

impl Format {
    pub fn identify(path: &str, media: &str) -> Self {
        let ext = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = media
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let kind = match (ext.as_str(), mime.as_str()) {
            ("zip", _) | (_, "application/zip") => Kind::Archive,
            ("pdf", _) | (_, "application/pdf") => Kind::Pdf,
            ("svg", _) | (_, "image/svg+xml") => Kind::Vector,
            ("csv", _) | (_, "text/csv") => Kind::Table(false),
            ("tsv", _) | (_, "text/tab-separated-values") => Kind::Table(true),
            ("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico", _)
            | (
                _,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/tiff"
                | "image/bmp" | "image/x-icon",
            ) => Kind::Raster,
            _ if print_preview::is_html(path, media) => Kind::Html,
            ("md" | "markdown", _) | (_, "text/markdown") => Kind::Markdown,
            (
                "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp"
                | "gbp" | "gko" | "gml" | "gm1" | "gm2" | "gm3",
                _,
            ) => Kind::Cam(false),
            ("drl" | "xln" | "exc", _) => Kind::Cam(true),
            (other, _) if widgets::is_numbered_gerber_ext(other) => Kind::Cam(false),
            // Geometry and trace formats handled by Studio's native decoders.
            ("stl" | "obj" | "gltf" | "glb" | "3mf" | "vcd" | "dxf", _) => Kind::Other,
            (
                "txt" | "json" | "jsonl" | "geojson" | "gbrjob" | "yaml" | "yml" | "xml"
                | "toml" | "ini" | "cfg" | "conf" | "net" | "kicad_pro" | "kicad_sch"
                | "kicad_pcb" | "kicad_mod" | "kicad_sym" | "kicad_wks" | "cir" | "sp"
                | "spice" | "ckt" | "py" | "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp"
                | "hh" | "v" | "sv" | "vh" | "sh" | "bash" | "zsh" | "js" | "jsx" | "mjs"
                | "cjs" | "ts" | "tsx" | "diff" | "patch" | "ipynb" | "dot" | "gv" | "mmd"
                | "mermaid" | "puml" | "plantuml" | "d2" | "scad" | "docx" | "xlsx" | "pptx"
                | "odt" | "ods" | "odp" | "epub" | "sql" | "css" | "scss" | "rst" | "log"
                | "sha256" | "go" | "java" | "kt" | "swift" | "zig" | "rb" | "pl" | "r"
                | "nix" | "tf" | "makefile" | "mk" | "cmake" | "dockerfile" | "glsl" | "wgsl"
                | "s" | "asm" | "ld",
                _,
            ) => Kind::Registry,
            (_, mime)
                if mime.starts_with("text/")
                    || mime == "application/json"
                    || mime == "application/xml"
                    || mime.ends_with("+json")
                    || mime.ends_with("+xml") =>
            {
                Kind::Registry
            }
            _ => Kind::Other,
        };
        let format_id: &'static str = match ext.as_str() {
            "kicad_sch" => "kicad_sch",
            "kicad_pcb" => "kicad_pcb",
            "kicad_mod" => "kicad_mod",
            "kicad_sym" => "kicad_sym",
            "cir" | "sp" | "spice" | "ckt" => "spice",
            _ => "",
        };
        let probed = probe_path(path, (!mime.is_empty()).then_some(mime.as_str()));
        let label = match (kind, ext.as_str()) {
            (Kind::Pdf, _) => "PDF document".into(),
            (Kind::Vector, _) => "SVG drawing".into(),
            (Kind::Raster, _) => "Raster image".into(),
            (Kind::Cam(false), _) => "Gerber layer".into(),
            (Kind::Cam(true), _) => "Excellon drill".into(),
            (Kind::Html, _) => "HTML document".into(),
            (Kind::Archive, _) => "ZIP archive".into(),
            (Kind::Table(false), _) => "CSV table".into(),
            (Kind::Table(true), _) => "TSV table".into(),
            (Kind::Markdown, _) => "Markdown".into(),
            (Kind::Registry, "json" | "jsonl" | "geojson") => "JSON document".into(),
            (Kind::Registry, "gbrjob") => "Gerber job".into(),
            (Kind::Registry, "kicad_pro") => "KiCad project".into(),
            (Kind::Registry, "kicad_sch") => "KiCad schematic".into(),
            (Kind::Registry, "kicad_pcb") => "KiCad PCB".into(),
            (Kind::Registry, "kicad_mod") => "KiCad footprint".into(),
            (Kind::Registry, "kicad_sym") => "KiCad symbol library".into(),
            (Kind::Registry, "ipynb") => "Jupyter notebook".into(),
            (Kind::Registry, "diff" | "patch") => "Diff / patch".into(),
            (Kind::Registry, "dot" | "gv") => "Graphviz diagram".into(),
            (Kind::Registry, "mmd" | "mermaid") => "Mermaid diagram".into(),
            (Kind::Registry, "scad") => "OpenSCAD model".into(),
            (Kind::Other, "3mf") => "3MF model".into(),
            (Kind::Registry, "py") => "Python source".into(),
            (Kind::Registry, "rs") => "Rust source".into(),
            (Kind::Registry, "c") => "C source".into(),
            (Kind::Registry, "h") => "C header".into(),
            (Kind::Registry, "v") => "Verilog source".into(),
            (Kind::Registry, "sv") => "SystemVerilog source".into(),
            (Kind::Registry, "cir" | "sp" | "spice" | "ckt") => "SPICE netlist".into(),
            (Kind::Registry, "xml") => "XML document".into(),
            (Kind::Registry, "yaml" | "yml") => "YAML document".into(),
            (Kind::Registry, "toml") => "TOML document".into(),
            (Kind::Registry, "txt" | "") => "Text file".into(),
            (Kind::Other, "vcd") => "Digital logic trace".into(),
            _ if probed.tag != "FILE" && !probed.display_name.is_empty() => {
                probed.display_name.into()
            }
            (_, "") => {
                if mime.is_empty() {
                    "File".into()
                } else {
                    mime
                }
            }
            (_, ext) => format!("{} file", ext.to_uppercase()),
        };
        Self {
            label,
            kind,
            format_id,
        }
    }

    pub fn visual(&self) -> bool {
        matches!(
            self.kind,
            Kind::Vector | Kind::Raster | Kind::Pdf | Kind::Cam(_)
        ) || matches!(
            self.format_id,
            "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym" | "spice"
        )
    }

    pub fn inline(&self) -> bool {
        !matches!(self.kind, Kind::Other)
            || matches!(
                self.format_id,
                "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym" | "spice"
            )
    }

    pub fn html(&self) -> bool {
        matches!(self.kind, Kind::Html)
    }

    pub fn markdown(&self) -> bool {
        matches!(self.kind, Kind::Markdown)
    }

    pub fn archive(&self) -> bool {
        matches!(self.kind, Kind::Archive)
    }
}

struct Job {
    root: PathBuf,
    edition: String,
    reference: String,
    file_path: String,
    file_digest: String,
    path: String,
    media: String,
    kind: Kind,
    page: u32,
    serial: u64,
    ctx: egui::Context,
    member: Option<archive::Member>,
    cam_cancel: Arc<artifacts::PreviewCancellation>,
    preferred_renderer: Option<String>,
    force_hex: bool,
    package_paths: Option<Arc<BTreeMap<PathBuf, String>>>,
}

struct CamMeta {
    excellon: bool,
    function: String,
    role: &'static str,
    negative: bool,
    tint: Color32,
    width_mm: f64,
    height_mm: f64,
    objects: usize,
    drill_hits: usize,
    drill_tools: usize,
}

enum HexBacking {
    Memory(Arc<[u8]>),
    TempFile {
        _dir: Arc<tempfile::TempDir>,
        path: PathBuf,
    },
}

struct HexData {
    backing: HexBacking,
    len: u64,
    page: u64,
    cached_page: Option<u64>,
    cached_empty: bool,
    cached_offsets: String,
    cached_hex: String,
    cached_ascii: String,
    cached_text: String,
    show_text: bool,
    reason: Option<String>,
    offers: Vec<RendererOffer>,
    has_source_fallback: bool,
}

impl HexData {
    fn from_arc(
        bytes: Arc<[u8]>,
        reason: Option<String>,
        offers: Vec<RendererOffer>,
        has_source_fallback: bool,
    ) -> ai_personas::neural::Result<Self> {
        let len = bytes.len() as u64;
        let backing = if len > SOURCE_LIMIT {
            let dir = Arc::new(tempfile::Builder::new().prefix("studio-hex-").tempdir()?);
            let path = dir.path().join("payload.bin");
            std::fs::write(&path, &bytes)?;
            HexBacking::TempFile { _dir: dir, path }
        } else {
            HexBacking::Memory(bytes)
        };
        let mut out = Self {
            backing,
            len,
            page: 0,
            cached_page: None,
            cached_empty: true,
            cached_offsets: String::new(),
            cached_hex: String::new(),
            cached_ascii: String::new(),
            cached_text: String::new(),
            show_text: false,
            reason,
            offers,
            has_source_fallback,
        };
        out.ensure_page(0);
        Ok(out)
    }

    fn read_slice(&self, offset: u64, count: usize) -> Vec<u8> {
        match &self.backing {
            HexBacking::Memory(buf) => {
                let start = (offset as usize).min(buf.len());
                let end = start.saturating_add(count).min(buf.len());
                buf[start..end].to_vec()
            }
            HexBacking::TempFile { path, .. } => {
                let Ok(mut f) = std::fs::File::open(path) else {
                    return Vec::new();
                };
                if f.seek(SeekFrom::Start(offset)).is_err() {
                    return Vec::new();
                }
                let mut out = vec![0u8; count];
                let mut total = 0usize;
                while total < count {
                    match f.read(&mut out[total..]) {
                        Ok(0) => break,
                        Ok(n) => total += n,
                        Err(_) => break,
                    }
                }
                out.truncate(total);
                out
            }
        }
    }

    fn ensure_page(&mut self, page: u64) {
        let max_page = self.len.saturating_sub(1) / HEX_PAGE_BYTES;
        let page = page.min(max_page);
        if self.cached_page == Some(page) {
            return;
        }
        let offset = page * HEX_PAGE_BYTES;
        let mut raw = self.read_slice(offset, HEX_PAGE_BYTES as usize + 3);
        let end = raw.len().min(HEX_PAGE_BYTES as usize);
        let bom = self.read_slice(0, 3);
        let text = hex_page_text(&raw, end, page, &bom);
        raw.truncate(end);

        let row_count = raw.len().div_ceil(16);
        let mut offsets = String::with_capacity(row_count * 9);
        let mut hex = String::with_capacity(row_count * 50);
        let mut ascii = String::with_capacity(row_count * 17);
        for (row, chunk) in raw.chunks(16).enumerate() {
            let _ = writeln!(offsets, "{:08X}", page * HEX_PAGE_BYTES + (row * 16) as u64);
            for (i, &byte) in chunk.iter().enumerate() {
                if i == 8 {
                    hex.push(' ');
                }
                let _ = write!(hex, "{byte:02X} ");
                ascii.push(if byte == b' ' || byte.is_ascii_graphic() {
                    byte as char
                } else {
                    '·'
                });
            }
            hex.push('\n');
            ascii.push('\n');
        }
        if offsets.ends_with('\n') {
            offsets.pop();
        }
        if hex.ends_with('\n') {
            hex.pop();
        }
        if ascii.ends_with('\n') {
            ascii.pop();
        }

        self.page = page;
        self.cached_page = Some(page);
        self.cached_empty = raw.is_empty();
        self.cached_offsets = offsets;
        self.cached_hex = hex;
        self.cached_ascii = ascii;
        self.cached_text = text;
    }

    fn ui(&mut self, ui: &mut Ui, reference: &str, stage_height: Option<f32>) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let total_pages = self.len.div_ceil(HEX_PAGE_BYTES).max(1);
        let mut target = self.page.saturating_add(1);
        if let Some(reason) = &self.reason {
            let wash = widgets::dual_wash(p, dark, theme::ACCENT);
            let ink = p.ink_on(theme::ACCENT, wash);
            let banner = egui::Frame::new()
                .fill(wash)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(reason).small().color(ink)).wrap(),
                    );
                })
                .response;
            paint_bottom_hairline(ui, banner.rect, widgets::dual_border(p, dark, theme::ACCENT));
        }
        let bar_resp = egui::Frame::new()
            .fill(if dark { p.plinth } else { p.header })
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 20.0_f32;
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                egui::Sides::new().height(22.0_f32).shrink_left().show(
                    ui,
                    |ui| {
                        ui.selectable_value(&mut self.show_text, false, "Hex");
                        ui.selectable_value(&mut self.show_text, true, "Decoded text");
                        ui.label(
                            RichText::new(format!("·  {}", size(self.len)))
                                .monospace()
                                .small()
                                .color(p.muted),
                        )
                        .on_hover_text(counted(self.len, "byte", "bytes"));
                    },
                    |ui| {
                        if ui
                            .add_enabled(target < total_pages, egui::Button::new("›").small())
                            .on_hover_text("Next page")
                            .clicked()
                        {
                            target = target.saturating_add(1);
                        }
                        ui.small(format!("/ {total_pages}"));
                        ui.add(egui::DragValue::new(&mut target).range(1..=total_pages));
                        ui.small("Page");
                        if ui
                            .add_enabled(target > 1, egui::Button::new("‹").small())
                            .on_hover_text("Previous page")
                            .clicked()
                        {
                            target = target.saturating_sub(1);
                        }
                    },
                );
            })
            .response;
        paint_bottom_hairline(ui, bar_resp.rect, p.hairline);
        let next_page = target.saturating_sub(1);
        if next_page != self.page {
            self.ensure_page(next_page);
        }
        let chrome_deduct = if self.reason.is_some() { 54.0_f32 } else { 29.0_f32 };
        let height = stage_height
            .map(|h| (h - chrome_deduct).max(200.0_f32))
            .unwrap_or(360.0_f32);
        egui::Frame::new()
            .fill(p.field)
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::both()
                    .id_salt(("delivery-hex-preview", reference, self.page, self.show_text))
                    .min_scrolled_height((height - 12.0_f32).max(160.0_f32))
                    .max_height((height - 12.0_f32).max(160.0_f32))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.cached_empty {
                            ui.weak("Empty file");
                            return;
                        }
                        if self.show_text {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&self.cached_text).monospace().size(12.5_f32),
                                )
                                .selectable(true),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 18.0_f32;
                                for (label, body, color) in [
                                    ("Offset", self.cached_offsets.as_str(), p.accent),
                                    ("Bytes", self.cached_hex.as_str(), p.text),
                                    ("ASCII", self.cached_ascii.as_str(), p.muted),
                                ] {
                                    ui.vertical(|ui| {
                                        ui.label(design::caption(label, p.muted));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(body)
                                                    .monospace()
                                                    .size(12.5_f32)
                                                    .color(color),
                                            )
                                            .selectable(true),
                                        );
                                    });
                                }
                            });
                        }
                    });
            });
    }
}

fn hex_page_text(bytes: &[u8], end: usize, page: u64, bom: &[u8]) -> String {
    let little = bom.starts_with(&[0xff, 0xfe]);
    if little || bom.starts_with(&[0xfe, 0xff]) {
        let unit = |b: &[u8]| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        };
        let mut words: Vec<u16> = bytes[..end].chunks_exact(2).map(unit).collect();
        if matches!(words.last(), Some(0xd800..=0xdbff)) {
            if let Some(next) = bytes
                .get(end..end + 2)
                .map(unit)
                .filter(|v| (0xdc00..=0xdfff).contains(v))
            {
                words.push(next);
            }
        }
        let skip = usize::from(words.first().is_some_and(|n| {
            (page == 0 && *n == 0xfeff) || (page > 0 && (0xdc00..=0xdfff).contains(n))
        }));
        return String::from_utf16_lossy(&words[skip..]);
    }
    let start = if page == 0 && bom.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else if page > 0 {
        bytes[..end]
            .iter()
            .take(3)
            .take_while(|b| **b & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    let continuation = bytes[end..]
        .iter()
        .take_while(|b| **b & 0xc0 == 0x80)
        .count();
    String::from_utf8_lossy(&bytes[start.min(end)..end + continuation]).into_owned()
}

struct TextDoc {
    body: String,
    meta: TextMeta,
    offers: Vec<RendererOffer>,
    is_large_markdown: bool,
    markdown_reading: bool,
}

impl TextDoc {
    fn new(body: String, bytes: usize, offers: Vec<RendererOffer>, is_large_markdown: bool) -> Self {
        let total_lines = body.lines().count();
        let can_read_md = is_large_markdown && body.len() <= LARGE_MARKDOWN_READ_LIMIT;
        Self {
            body,
            meta: TextMeta { bytes, total_lines },
            offers,
            is_large_markdown,
            markdown_reading: can_read_md,
        }
    }
}

struct RegistryState {
    outcome: RenderOutcome,
    has_text_source: bool,
    find_query: String,
    find_open: bool,
    find_just_opened: bool,
    wrap_on: bool,
    toast: Option<(String, f64)>,
}

enum Content {
    Image {
        pixels: egui::ColorImage,
        note: Option<String>,
        drawing: Option<straight_paths::Drawing>,
        cam: Option<CamMeta>,
        source_text: Option<String>,
        source_meta: Option<TextMeta>,
    },
    Pdf(egui::ColorImage, u32),
    Html {
        preview: html::Preview,
        source_text: String,
        meta: TextMeta,
    },
    Archive(archive::Listing),
    Table {
        rows: Vec<Vec<String>>,
        source_text: String,
        meta: TextMeta,
    },
    Studio(Arc<tempfile::TempDir>, PathBuf, String),
    Text(TextDoc),
    Registry {
        outcome: RenderOutcome,
        has_text_source: bool,
    },
    Hex(HexData),
    Document(issued_document::Document),
}

#[derive(Clone)]
struct ProvenanceSummary {
    edition: String,
    issuing_decision: String,
    file: String,
    path: String,
    content_revision: String,
    content_author: String,
    content_decision: String,
    bytes: u64,
    sha256: String,
}

#[derive(Clone)]
struct Identity {
    source: ProvenanceSummary,
    member: Option<(String, usize, String)>,
}

impl Identity {
    fn details_text(&self) -> String {
        let s = &self.source;
        let mut details = format!(
            "Edition: {}\nIssue decision: {}\nFile: {}\nPath: {}\nContent revision: {}\nWriter: {}\nWrite decision: {}\nBytes: {}\nSHA-256: {}",
            s.edition,
            s.issuing_decision,
            s.file,
            s.path,
            s.content_revision,
            s.content_author,
            s.content_decision,
            s.bytes,
            s.sha256
        );
        if let Some((path, bytes, hash)) = &self.member {
            details.push_str(&format!(
                "\nZIP member: {path}\nMember bytes: {bytes}\nMember SHA-256: {hash}"
            ));
        }
        details
    }
}

type Answer = (u64, ai_personas::neural::Result<(Identity, Content)>);

struct LruCache<K, V> {
    entries: VecDeque<(K, V)>,
    cap: usize,
}

impl<K: PartialEq, V: Clone> LruCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(cap),
            cap,
        }
    }

    fn get_cloned(&mut self, key: &K) -> Option<V> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        let val = entry.1.clone();
        self.entries.push_back(entry);
        Some(val)
    }

    fn insert(&mut self, key: K, val: V) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        }
        while self.entries.len() >= self.cap {
            self.entries.pop_front();
        }
        self.entries.push_back((key, val));
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

struct ByteLru<K, V> {
    entries: VecDeque<(K, V, usize)>,
    cap: usize,
    max_bytes: usize,
    total_bytes: usize,
}

impl<K: PartialEq, V: Clone> ByteLru<K, V> {
    fn new(cap: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(cap),
            cap,
            max_bytes,
            total_bytes: 0,
        }
    }

    fn get_cloned(&mut self, key: &K) -> Option<V> {
        let pos = self.entries.iter().position(|(k, _, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        let val = entry.1.clone();
        self.entries.push_back(entry);
        Some(val)
    }

    fn insert(&mut self, key: K, val: V, byte_len: usize) {
        if byte_len > self.max_bytes {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _, _)| k == &key) {
            if let Some((_, _, old_len)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old_len);
            }
        }
        while self.entries.len() >= self.cap
            || self.total_bytes.saturating_add(byte_len) > self.max_bytes
        {
            if let Some((_, _, evicted_len)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted_len);
            } else {
                break;
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
        self.entries.push_back((key, val, byte_len));
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

struct CachedEdition {
    edition: String,
    rowid: i64,
    issuing_decision: String,
    members: BTreeSet<String>,
}

struct WorkerState {
    db: Option<rusqlite::Connection>,
    db_root: Option<PathBuf>,
    edition: Option<CachedEdition>,
    provenance: LruCache<(String, String), ProvenanceSummary>,
    blobs: ByteLru<String, Arc<[u8]>>,
    members: ByteLru<(String, usize, u32), (Arc<[u8]>, String)>,
    studio_snapshots: LruCache<(String, String), (Arc<tempfile::TempDir>, PathBuf)>,
}

impl Default for WorkerState {
    fn default() -> Self {
        Self {
            db: None,
            db_root: None,
            edition: None,
            provenance: LruCache::new(WORKER_PROVENANCE_CAP),
            blobs: ByteLru::new(WORKER_BLOB_CAP, WORKER_BLOB_MAX_BYTES),
            members: ByteLru::new(WORKER_MEMBER_CAP, WORKER_MEMBER_MAX_BYTES),
            studio_snapshots: LruCache::new(WORKER_STUDIO_CAP),
        }
    }
}

impl WorkerState {
    fn reset_for_root(&mut self, root: &Path) {
        self.db = None;
        self.db_root = Some(root.to_path_buf());
        self.edition = None;
        self.provenance.clear();
        self.blobs.clear();
        self.members.clear();
        self.studio_snapshots.clear();
    }
}

struct Worker {
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Answer>,
}

impl Worker {
    fn new(latest: Arc<AtomicU64>) -> Self {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (out, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut state = WorkerState::default();
            while let Ok(first) = jobs.recv() {
                let job = jobs.try_iter().last().unwrap_or(first);
                let cancelled = || {
                    latest.load(Ordering::Relaxed) != job.serial || job.cam_cancel.is_cancelled()
                };
                if cancelled() {
                    continue;
                }
                let answer = fast_load(&mut state, &job, cancelled);
                if cancelled() {
                    continue;
                }
                if out.send((job.serial, answer)).is_err() {
                    break;
                }
                job.ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }
}

#[derive(Default)]
enum View {
    #[default]
    Pending,
    Image {
        texture: egui::TextureHandle,
        note: Option<String>,
        drawing: Option<straight_paths::Drawing>,
        mode: ImageMode,
        cam: Option<CamMeta>,
        source_text: Option<String>,
        source_meta: Option<TextMeta>,
    },
    Pdf(egui::TextureHandle),
    Html {
        preview: html::Preview,
        source_text: String,
        meta: TextMeta,
    },
    Archive(archive::Listing),
    Table {
        rows: Vec<Vec<String>>,
        table: data_view::TableView,
        source_text: String,
        meta: TextMeta,
    },
    Text(TextDoc),
    Registry(RegistryState),
    Hex(HexData),
    Studio,
    Document(issued_document::Document),
    Note(String),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ViewKey {
    edition: String,
    reference: String,
    file_digest: String,
    member_index: Option<usize>,
    page: u32,
    preferred_renderer: Option<String>,
    force_hex: bool,
}

struct CachedView {
    view: View,
    identity: Option<Identity>,
    page_count: Option<u32>,
    resolved_renderer: Option<String>,
    is_default_renderer: bool,
    html_source: bool,
    doc_source: bool,
    table_source: bool,
    source_page: usize,
    image_zoom: ImageZoom,
}

fn matches_view_key(entry_key: &ViewKey, entry: &CachedView, want: &ViewKey) -> bool {
    if entry_key == want {
        return true;
    }
    if entry_key.edition != want.edition
        || entry_key.reference != want.reference
        || entry_key.file_digest != want.file_digest
        || entry_key.member_index != want.member_index
        || entry_key.page != want.page
    {
        return false;
    }
    match &want.preferred_renderer {
        Some(want_r) => {
            entry.resolved_renderer.as_deref() == Some(want_r.as_str())
                && (entry_key.force_hex == want.force_hex || matches!(entry.view, View::Hex(_)))
        }
        None => entry.is_default_renderer && entry_key.force_hex == want.force_hex,
    }
}

#[derive(Default)]
pub(super) struct Inline {
    gl: Option<Arc<eframe::glow::Context>>,
    studio: Option<artifacts::Viewer>,
    worker: Option<Worker>,
    root: PathBuf,
    latest: Arc<AtomicU64>,
    cam_cancel: Arc<artifacts::PreviewCancellation>,
    reference: String,
    edition: String,
    file_bytes: Option<u64>,
    identity: Option<Identity>,
    pages: pdf::Pages,
    html_source: bool,
    doc_source: bool,
    table_source: bool,
    source_wrap: bool,
    source_page: usize,
    raster_mat: RasterMat,
    image_grid: bool,
    prev_image_hud_rect: Option<egui::Rect>,
    preferred_renderer: Option<String>,
    resolved_renderer: Option<String>,
    is_default_renderer: bool,
    image_zoom: ImageZoom,
    view: View,
    active_key: Option<ViewKey>,
    pending_key: Option<(u64, ViewKey)>,
    view_cache: VecDeque<(ViewKey, CachedView)>,
    member: Option<archive::Member>,
    directory: Option<archive::Listing>,
    directory_identity: Option<Identity>,
    directory_key: Option<ViewKey>,
    archive_cam_by_digest: HashMap<String, bool>,
}

impl Drop for Inline {
    fn drop(&mut self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.cam_cancel.cancel();
        self.release();
    }
}

impl Inline {
    pub fn new(gl: Option<&Arc<eframe::glow::Context>>) -> Self {
        let mut s = Self::default();
        s.gl = gl.cloned();
        s.source_wrap = true;
        s
    }

    pub fn release(&mut self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.cam_cancel.cancel();
        self.cam_cancel = Arc::default();
        if let Some(mut viewer) = self.studio.take() {
            viewer.destroy();
        }
        self.worker = None;
        self.view_cache.clear();
        self.directory = None;
        self.directory_identity = None;
        self.directory_key = None;
        self.archive_cam_by_digest.clear();
        self.active_key = None;
        self.pending_key = None;
        self.resolved_renderer = None;
        self.is_default_renderer = false;
    }

    pub fn clear(&mut self) {
        self.stash_current_view();
        self.stash_pinned_directory();
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.cam_cancel.cancel();
        self.cam_cancel = Arc::default();
        self.reference.clear();
        self.edition.clear();
        self.file_bytes = None;
        self.identity = None;
        if let Some(viewer) = &mut self.studio {
            viewer.clear_selection();
        }
        self.pages = Default::default();
        self.html_source = false;
        self.doc_source = false;
        self.table_source = false;
        self.source_page = 0;
        self.preferred_renderer = None;
        self.resolved_renderer = None;
        self.is_default_renderer = false;
        self.image_zoom.reset();
        self.prev_image_hud_rect = None;
        self.view = View::Pending;
        self.active_key = None;
        self.pending_key = None;
        self.member = None;
        self.directory = None;
        self.directory_identity = None;
        self.directory_key = None;
    }

    pub fn archive_has_cam(&self, file: &File) -> bool {
        if !file.format.archive() {
            return false;
        }
        let Some(digest) = file.digest.as_deref() else {
            return false;
        };
        self.archive_cam_by_digest
            .get(digest)
            .copied()
            .unwrap_or(false)
    }

    fn current_view_key(&self, file: &File) -> Option<ViewKey> {
        let digest = file.digest.as_ref()?;
        let bytes = file.bytes?;
        if bytes > HEX_READ_LIMIT {
            return None;
        }
        let over_rich_limit = bytes > SOURCE_LIMIT;
        let force_hex =
            self.preferred_renderer.as_deref() == Some(BUILTIN_HEX_ID) || over_rich_limit;
        Some(ViewKey {
            edition: self.edition.clone(),
            reference: file.reference.clone(),
            file_digest: digest.clone(),
            member_index: self.member.as_ref().map(|m| m.index),
            page: self.pages.page,
            preferred_renderer: self.preferred_renderer.clone(),
            force_hex,
        })
    }

    fn push_view_cache(&mut self, key: ViewKey, cached: CachedView) {
        if let Some(pos) = self.view_cache.iter().position(|(k, _)| k == &key) {
            self.view_cache.remove(pos);
        }
        while self.view_cache.len() >= VIEW_LRU_CAP {
            self.view_cache.pop_front();
        }
        self.view_cache.push_back((key, cached));
    }

    fn stash_current_view(&mut self) {
        if matches!(self.view, View::Pending | View::Studio | View::Note(_)) {
            return;
        }
        let Some(key) = self.active_key.take() else {
            return;
        };
        let view = std::mem::take(&mut self.view);
        let cached = CachedView {
            view,
            identity: self.identity.take(),
            page_count: self.pages.count,
            resolved_renderer: self.resolved_renderer.take(),
            is_default_renderer: std::mem::take(&mut self.is_default_renderer),
            html_source: self.html_source,
            doc_source: self.doc_source,
            table_source: self.table_source,
            source_page: self.source_page,
            image_zoom: self.image_zoom,
        };
        self.push_view_cache(key, cached);
    }

    fn stash_pinned_directory(&mut self) {
        if let (Some(listing), Some(key)) = (self.directory.take(), self.directory_key.take()) {
            let identity = self.directory_identity.take();
            let cached = CachedView {
                view: View::Archive(listing),
                identity,
                page_count: None,
                resolved_renderer: None,
                is_default_renderer: true,
                html_source: false,
                doc_source: false,
                table_source: false,
                source_page: 0,
                image_zoom: ImageZoom::default(),
            };
            self.push_view_cache(key, cached);
        } else {
            self.directory = None;
            self.directory_identity = None;
            self.directory_key = None;
        }
    }

    fn activate_or_request(
        &mut self,
        ui: &Ui,
        root: &Path,
        file: &File,
        package_paths: Option<&Arc<BTreeMap<PathBuf, String>>>,
    ) {
        if let Some(want) = self.current_view_key(file) {
            let hit_pos = self
                .view_cache
                .iter()
                .rposition(|(k, _)| k == &want)
                .or_else(|| {
                    self.view_cache
                        .iter()
                        .rposition(|(k, v)| matches_view_key(k, v, &want))
                });
            if let Some(pos) = hit_pos {
                if let Some((entry_key, cached)) = self.view_cache.remove(pos) {
                    self.latest.fetch_add(1, Ordering::Relaxed);
                    self.cam_cancel.cancel();
                    self.cam_cancel = Arc::default();
                    self.pending_key = None;
                    if let Some(viewer) = &mut self.studio {
                        viewer.clear_selection();
                    }
                    if let View::Archive(ref listing) = cached.view {
                        if let Some(digest) = file.digest.as_deref() {
                            self.archive_cam_by_digest
                                .entry(digest.to_owned())
                                .or_insert_with(|| listing.has_cam());
                        }
                    }
                    self.view = cached.view;
                    self.identity = cached.identity;
                    self.active_key = Some(entry_key);
                    self.resolved_renderer = cached.resolved_renderer;
                    self.is_default_renderer = cached.is_default_renderer;
                    self.pages.count = cached.page_count.or(self.pages.count);
                    self.html_source = cached.html_source;
                    self.doc_source = cached.doc_source;
                    self.table_source = cached.table_source;
                    self.source_page = cached.source_page;
                    self.image_zoom = cached.image_zoom;
                    self.prev_image_hud_rect = None;
                    return;
                }
            }
        }
        self.request(ui, root, file, package_paths);
    }

    pub fn detected_pdf(&self, reference: &str) -> bool {
        self.reference == reference && self.member.is_none() && self.pages.count.is_some()
    }

    pub fn selected_member(&self) -> Option<&ZipFile> {
        self.member.as_ref()
    }

    pub fn self_scrolls(&self) -> bool {
        !matches!(self.view, View::Note(_))
    }

    /// Compact clickable `[✓ Verified]` provenance + qualifications popover button
    /// for the unified 32px file header bar.
    pub fn verified_popover_pill(
        &self,
        ui: &mut Ui,
        file: &File,
        author_label: Option<&str>,
    ) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let has_quals = !file.qualifications.is_empty();
        if self.identity.is_none() && !has_quals {
            return;
        }
        let inner_open = matches!(self.view, View::Studio)
            && self.studio.as_ref().is_some_and(|v| v.inside_archive());
        let (label, tone) = match (&self.identity, has_quals) {
            (Some(_), true) => (
                format!("✓ Verified · !{}", file.qualifications.len()),
                theme::GREEN,
            ),
            (Some(_), false) => (
                if inner_open {
                    "✓ Archive".to_owned()
                } else {
                    "✓ Verified".to_owned()
                },
                theme::GREEN,
            ),
            (None, true) => (
                format!("! {} qual", file.qualifications.len()),
                theme::ACCENT,
            ),
            (None, false) => return,
        };
        let wash = widgets::dual_wash(p, dark, tone);
        let ink = p.ink_on(tone, wash);
        let border = widgets::dual_border(p, dark, tone);
        let mut hover = if self.identity.is_some() {
            "Checked against the issuing decision, original write, and retained bytes.\nClick for verified provenance, metadata, and SHA-256.".to_owned()
        } else {
            "Click for recorded file qualifications and metadata.".to_owned()
        };
        if has_quals {
            hover.push_str(&format!(
                "\n{} recorded.",
                counted(file.qualifications.len() as u64, "qualification", "qualifications")
            ));
        }
        let btn = ui
            .add(
                egui::Button::new(
                    RichText::new(&label)
                        .monospace()
                        .size(10.5_f32)
                        .strong()
                        .color(ink),
                )
                .fill(wash)
                .stroke(Stroke::new(0.85_f32, border))
                .corner_radius(egui::CornerRadius::same(10))
                .min_size(egui::vec2(0.0_f32, 20.0_f32))
                .small(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover);

        let popup_w = 420.0_f32.min((ui.ctx().content_rect().width() - 24.0_f32).max(220.0_f32));
        egui::Popup::from_toggle_button_response(&btn)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(popup_w)
            .show(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(if self.identity.is_some() {
                            if inner_open {
                                "Verified enclosing archive"
                            } else {
                                "Verified file provenance"
                            }
                        } else {
                            "File metadata & qualifications"
                        })
                        .strong()
                        .color(p.text),
                    );
                    let mut meta_parts: Vec<String> = Vec::new();
                    meta_parts.push(if self.detected_pdf(&file.reference) {
                        "PDF document".to_owned()
                    } else {
                        file.format.label.clone()
                    });
                    if let Some(rev) = super::revision(&file.reference) {
                        meta_parts.push(format!("Rev {rev}"));
                    }
                    if let Some(n) = file.bytes {
                        meta_parts.push(size(n));
                    }
                    if let Some(author) = author_label {
                        meta_parts.push(author.to_owned());
                    }
                    ui.label(
                        RichText::new(meta_parts.join(" · "))
                            .small()
                            .color(p.muted),
                    );
                    if self.reference == file.reference {
                        if let View::Registry(state) = &self.view {
                            let chips = state.outcome.view.metadata_chips();
                            if !chips.is_empty() {
                                let summary = chips
                                    .iter()
                                    .map(|c| c.label.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(summary)
                                            .monospace()
                                            .small()
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    }
                    if has_quals {
                        ui.add_space(5.0_f32);
                        let q_wash = widgets::dual_wash(p, dark, theme::ACCENT);
                        let q_ink = p.ink_on(theme::ACCENT, q_wash);
                        egui::Frame::new()
                            .fill(q_wash)
                            .stroke(Stroke::new(
                                0.8_f32,
                                widgets::dual_border(p, dark, theme::ACCENT),
                            ))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(if file.qualifications.len() == 1 {
                                        "Recorded qualification"
                                    } else {
                                        "Recorded qualifications"
                                    })
                                    .small()
                                    .strong()
                                    .color(q_ink),
                                );
                                for q in &file.qualifications {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("• {q}"))
                                                .small()
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    }
                    if let Some(identity) = &self.identity {
                        ui.add_space(5.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Checked against the issuing decision, the original file write and the retained bytes. Not a quality verdict or physical receipt.",
                                )
                                .small()
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0_f32);
                        let details = identity.details_text();
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(0.75_f32, p.border))
                            .corner_radius(5)
                            .inner_margin(8)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&details).small().monospace(),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });
                        ui.add_space(5.0_f32);
                        if ui.small_button("Copy file identity").clicked() {
                            ui.ctx().copy_text(details);
                            ui.close();
                        }
                    }
                });
            });
    }

    /// The embedded reader can descend farther than the delivery’s first
    /// ZIP listing. Its actions must follow the visible file at every depth.
    pub fn viewed_member(&self) -> Result<Option<artifacts::ViewedMember>, String> {
        if !matches!(self.view, View::Studio) {
            return Ok(None);
        }
        let Some(entry) = self.studio.as_ref().and_then(|viewer| viewer.viewed_member()) else {
            return Ok(None);
        };
        let identity = self
            .identity
            .as_ref()
            .ok_or("Missing verified archive identity.")?;
        let original = &identity.source;
        match (&identity.member, &self.member) {
            (Some((path, _, digest)), Some(parent)) if path == &parent.path => entry
                .in_issued_zip(digest, &original.sha256, &original.path, parent.index, path)
                .map(Some),
            (None, None) => {
                entry.check_archive(&original.sha256)?;
                Ok(Some(entry))
            }
            _ => Err("The selected archive changed. Reopen the member.".into()),
        }
    }

    fn request(
        &mut self,
        ui: &Ui,
        root: &Path,
        file: &File,
        package_paths: Option<&Arc<BTreeMap<PathBuf, String>>>,
    ) {
        let serial = self.latest.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.cam_cancel.cancel();
        self.cam_cancel = Arc::default();
        ui.ctx().request_repaint();
        self.identity = None;
        self.active_key = None;
        self.pending_key = None;
        self.resolved_renderer = None;
        self.is_default_renderer = false;
        self.source_page = 0;
        let force_hex = self.preferred_renderer.as_deref() == Some(BUILTIN_HEX_ID);
        self.view = match (file.bytes, &file.digest) {
            (None, Some(digest)) => View::Note(format!(
                "Missing retained file bytes for {} (object:{digest})",
                file.path
            )),
            (_, None) => View::Note("The file metadata is unavailable.".into()),
            (Some(n), _) if n > HEX_READ_LIMIT => View::Note(format!(
                "This file ({}) exceeds the inline preview limit. Use Open full file or Save this file.",
                size(n)
            )),
            (Some(n), Some(digest)) => {
                let over_rich_limit = n > SOURCE_LIMIT;
                let effective_force_hex = force_hex || over_rich_limit;
                let view_key = ViewKey {
                    edition: self.edition.clone(),
                    reference: file.reference.clone(),
                    file_digest: digest.clone(),
                    member_index: self.member.as_ref().map(|m| m.index),
                    page: self.pages.page,
                    preferred_renderer: self.preferred_renderer.clone(),
                    force_hex: effective_force_hex,
                };
                let worker = self
                    .worker
                    .get_or_insert_with(|| Worker::new(self.latest.clone()));
                let markdown_paths = if self.member.is_none()
                    && matches!(file.format.kind, Kind::Markdown)
                {
                    package_paths.cloned()
                } else {
                    None
                };
                let job = Job {
                    root: root.into(),
                    edition: self.edition.clone(),
                    reference: file.reference.clone(),
                    file_path: file.path.clone(),
                    file_digest: digest.clone(),
                    path: self
                        .member
                        .as_ref()
                        .map_or_else(|| file.path.clone(), |m| m.path.clone()),
                    media: if self.member.is_some() {
                        String::new()
                    } else {
                        file.media.clone()
                    },
                    kind: self.member.as_ref().map_or(file.format.kind, |m| m.kind),
                    page: self.pages.page,
                    serial,
                    ctx: ui.ctx().clone(),
                    member: self.member.clone(),
                    cam_cancel: self.cam_cancel.clone(),
                    preferred_renderer: self.preferred_renderer.clone(),
                    force_hex: effective_force_hex,
                    package_paths: markdown_paths,
                };
                if worker.tx.send(job).is_ok() {
                    self.pending_key = Some((serial, view_key));
                    View::Pending
                } else {
                    View::Note("The file preview worker is unavailable.".into())
                }
            }
        };
    }

    pub fn sync_and_poll(
        &mut self,
        ui: &Ui,
        root: &Path,
        edition: &str,
        file: &File,
        package_paths: Option<Arc<BTreeMap<PathBuf, String>>>,
    ) {
        self.sync_and_poll_inner(ui, root, edition, file, package_paths.as_ref());
    }

    fn sync_and_poll_inner(
        &mut self,
        ui: &Ui,
        root: &Path,
        edition: &str,
        file: &File,
        package_paths: Option<&Arc<BTreeMap<PathBuf, String>>>,
    ) {
        if self.root.as_path() != root {
            self.release();
            self.clear();
            self.root = root.to_path_buf();
        }
        if self.reference != file.reference
            || self.edition != edition
            || self.file_bytes != file.bytes
        {
            self.clear();
            self.file_bytes = file.bytes;
            self.reference.clone_from(&file.reference);
            self.edition = edition.into();
            self.activate_or_request(ui, root, file, package_paths);
        }
        let member_key = self.member.as_ref().map(|m| m.key(&file.reference));
        let reference = member_key.as_deref().unwrap_or(&file.reference);
        let kind = self.member.as_ref().map_or(file.format.kind, |m| m.kind);
        if let Some(worker) = &self.worker {
            for (serial, result) in worker.rx.try_iter() {
                if serial != self.latest.load(Ordering::Relaxed) {
                    continue;
                }
                let arrived_key = self
                    .pending_key
                    .take()
                    .filter(|(s, _)| *s == serial)
                    .map(|(_, k)| k);
                self.view = match result.map(|(identity, content)| {
                    self.identity = Some(identity);
                    content
                }) {
                    Ok(Content::Image {
                        pixels,
                        note,
                        drawing,
                        cam,
                        source_text,
                        source_meta,
                    }) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Image {
                            texture: ui.ctx().load_texture(
                                format!("delivery-{reference}"),
                                pixels,
                                egui::TextureOptions::LINEAR,
                            ),
                            note,
                            drawing,
                            mode: ImageMode::Drawn,
                            cam,
                            source_text,
                            source_meta,
                        }
                    }
                    Ok(Content::Pdf(pixels, pages)) => {
                        if self.pages.count.is_none() && !matches!(kind, Kind::Pdf) {
                            ui.ctx().request_repaint();
                        }
                        self.pages.count = Some(pages);
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Pdf(ui.ctx().load_texture(
                            format!("delivery-{reference}-page-{}", self.pages.page),
                            pixels,
                            pdf::SAMPLING,
                        ))
                    }
                    Ok(Content::Html {
                        preview,
                        source_text,
                        meta,
                    }) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Html {
                            preview,
                            source_text,
                            meta,
                        }
                    }
                    Ok(Content::Archive(listing)) => {
                        if let Some(digest) = file.digest.as_deref() {
                            if self.archive_cam_by_digest.len() >= 256 {
                                self.archive_cam_by_digest.clear();
                            }
                            self.archive_cam_by_digest
                                .insert(digest.to_owned(), listing.has_cam());
                        }
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Archive(self.directory.take().unwrap_or(listing))
                    }
                    Ok(Content::Table {
                        rows,
                        source_text,
                        meta,
                    }) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Table {
                            rows,
                            table: Default::default(),
                            source_text,
                            meta,
                        }
                    }
                    Ok(Content::Text(doc)) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = Some(BUILTIN_SOURCE_ID.to_owned());
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Text(doc)
                    }
                    Ok(Content::Registry {
                        outcome,
                        has_text_source,
                    }) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = Some(outcome.active_id.clone());
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Registry(RegistryState {
                            outcome,
                            has_text_source,
                            find_query: String::new(),
                            find_open: false,
                            find_just_opened: false,
                            wrap_on: false,
                            toast: None,
                        })
                    }
                    Ok(Content::Hex(hex)) => {
                        let hex_id = hex
                            .offers
                            .iter()
                            .find(|o| o.group == RendererGroup::Binary)
                            .map_or(BUILTIN_HEX_ID, |o| o.id.as_str())
                            .to_owned();
                        self.active_key = arrived_key;
                        self.resolved_renderer = Some(hex_id);
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Hex(hex)
                    }
                    Ok(Content::Document(doc)) => {
                        self.active_key = arrived_key;
                        self.resolved_renderer = None;
                        self.is_default_renderer = self.preferred_renderer.is_none();
                        View::Document(doc)
                    }
                    Ok(Content::Studio(directory, path, sha256)) => {
                        // Never cache unit View::Studio in view_cache.
                        self.active_key = None;
                        self.resolved_renderer = None;
                        self.is_default_renderer = false;
                        let viewer = self
                            .studio
                            .get_or_insert_with(|| artifacts::Viewer::new(ui.ctx(), self.gl.as_ref()));
                        match viewer.open_snapshot(directory, path, sha256, None) {
                            Ok(()) => View::Studio,
                            Err(e) => View::Note(format!("Preview unavailable. {e}")),
                        }
                    }
                    Err(e) => {
                        self.active_key = None;
                        self.resolved_renderer = None;
                        self.is_default_renderer = false;
                        if let Some(total) = e
                            .downcast_ref::<ai_personas::pdf_preview::RenderError>()
                            .and_then(|e| e.page_count)
                        {
                            self.pages.count = Some(total);
                        }
                        View::Note(format!("Preview unavailable. {e}"))
                    }
                };
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        edition: &str,
        file: &File,
        stage_height: Option<f32>,
        package_paths: Option<Arc<BTreeMap<PathBuf, String>>>,
    ) -> Option<(String, String)> {
        self.sync_and_poll_inner(ui, root, edition, file, package_paths.as_ref());
        let mut back_to_archive = false;
        let studio_inside_archive = matches!(self.view, View::Studio)
            && self.studio.as_ref().is_some_and(|v| v.inside_archive());
        let mut member_key = self.member.as_ref().map(|m| m.key(&file.reference));
        let (mut path, mut kind, member_h) = match &self.member {
            Some(m) => {
                let p_col = theme::palette(ui);
                let dark = ui.visuals().dark_mode;
                let tag = super::classify_artifact(&m.path);
                let resp = egui::Frame::new()
                    .fill(if dark { p_col.plinth } else { p_col.header })
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().interact_size.y = 20.0_f32;
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.horizontal(|ui| {
                            // Avoid duplicate back button when embedded Studio viewer is already
                            // displaying its own "← Back to archive" for a nested archive.
                            if !studio_inside_archive
                                && ui
                                    .small_button("← Archive")
                                    .on_hover_text("Return to ZIP archive directory")
                                    .clicked()
                            {
                                back_to_archive = true;
                            }
                            super::file_tag_pill(ui, tag.label, tag.color, "");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&m.path)
                                        .monospace()
                                        .size(11.5_f32)
                                        .strong()
                                        .color(p_col.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&m.path);
                        });
                    })
                    .response;
                paint_bottom_hairline(ui, resp.rect, p_col.hairline);
                (m.path.clone(), m.kind, resp.rect.height())
            }
            None => (file.path.clone(), file.format.kind, 0.0_f32),
        };
        if back_to_archive {
            self.stash_current_view();
            self.latest.fetch_add(1, Ordering::Relaxed);
            self.cam_cancel.cancel();
            self.cam_cancel = Arc::default();
            self.pending_key = None;
            self.member = None;
            if let Some(viewer) = &mut self.studio {
                viewer.clear_selection();
            }
            self.pages = Default::default();
            self.html_source = false;
            self.doc_source = false;
            self.table_source = false;
            self.source_page = 0;
            self.preferred_renderer = None;
            self.resolved_renderer = None;
            self.is_default_renderer = false;
            self.image_zoom.reset();
            self.prev_image_hud_rect = None;
            let want_digest = file.digest.as_deref().unwrap_or("");
            let pinned_matches = self.directory_key.as_ref().is_some_and(|k| {
                k.edition == self.edition
                    && k.reference == file.reference
                    && k.file_digest == want_digest
                    && k.member_index.is_none()
            });
            if pinned_matches {
                if let Some(listing) = self.directory.take() {
                    self.view = View::Archive(listing);
                    self.identity = self.directory_identity.take();
                    self.active_key = self.directory_key.take();
                    self.is_default_renderer = true;
                } else {
                    self.activate_or_request(ui, root, file, package_paths.as_ref());
                }
            } else {
                self.directory = None;
                self.directory_identity = None;
                self.directory_key = None;
                self.activate_or_request(ui, root, file, package_paths.as_ref());
            }
            member_key = None;
            path = file.path.clone();
            kind = file.format.kind;
            ui.ctx().request_repaint();
        }
        let reference = member_key.as_deref().unwrap_or(&file.reference);

        let stage_height = stage_height.map(|h| (h - member_h).max(200.0_f32));
        let document = file.bytes.is_some_and(|n| n <= SOURCE_LIMIT)
            && (matches!(kind, Kind::Pdf) || self.pages.count.is_some());
        if document && self.pages.navigation(ui, reference) {
            self.stash_current_view();
            self.activate_or_request(ui, root, file, package_paths.as_ref());
        }
        // Pass live stage height into PDF viewport so PDFs fill the tall workbench pane.
        self.pages.height_limit = stage_height.map(|h| (h - 38.0_f32).max(240.0_f32));

        let p = theme::palette(ui);
        let mut selected = None;
        let mut follow = None;
        let mut switch_renderer: Option<String> = None;

        match &mut self.view {
            View::Pending if document => self.pages.loading(ui),
            View::Pending => {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            ui.weak("Loading exact file…");
                        });
                    });
            }
            View::Pdf(texture) => self.pages.show(ui, texture, &path, reference),
            View::Html {
                preview,
                source_text,
                meta,
            } => {
                let active_id = if self.html_source { "source" } else { "document" };
                let pills = [
                    ViewPill {
                        id: "document",
                        label: "Document",
                        description: "Rendered passive document text from HTML",
                        accent: TEAL,
                    },
                    ViewPill {
                        id: "source",
                        label: "Source",
                        description: "Syntax-highlighted HTML source with line numbers",
                        accent: theme::BLUE,
                    },
                ];
                let show_source = self.html_source;
                let mut copy_clicked = false;
                let picked = view_bar(ui, &pills, active_id, false, |ui| {
                    if show_source {
                        if !source_text.is_empty() && hairline_action_btn(ui, "Copy", false, "Copy full HTML source") {
                            copy_clicked = true;
                        }
                        if hairline_action_btn(ui, "Wrap", self.source_wrap, "Toggle soft line wrapping") {
                            self.source_wrap = !self.source_wrap;
                        }
                    }
                });
                if let Some(picked) = picked {
                    self.html_source = picked == "source";
                }
                if copy_clicked {
                    ui.ctx().copy_text(source_text.clone());
                }
                let inner_h = stage_height.map(|h| (h - 31.0_f32).max(200.0_f32));
                if self.html_source {
                    render_code_document(
                        ui,
                        reference,
                        source_text,
                        "html",
                        *meta,
                        self.source_wrap,
                        &mut self.source_page,
                        inner_h,
                    );
                } else {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            preview.show(ui, reference, &mut self.html_source);
                        });
                }
            }
            View::Archive(listing) => selected = listing.show(ui, stage_height),
            View::Table {
                rows,
                table,
                source_text,
                meta,
            } => {
                let active_id = if self.table_source { "source" } else { "table" };
                let pills = [
                    ViewPill {
                        id: "table",
                        label: "Table",
                        description: "Interactive delimited table with sorting and plots",
                        accent: TEAL,
                    },
                    ViewPill {
                        id: "source",
                        label: "Source",
                        description: "Raw delimited source with line numbers",
                        accent: theme::BLUE,
                    },
                ];
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                let dims = format!("{} × {}", number(rows.len() as u64), number(cols as u64));
                let show_source = self.table_source;
                let mut copy_clicked = false;
                let picked = view_bar(ui, &pills, active_id, false, |ui| {
                    if show_source {
                        if !source_text.is_empty() && hairline_action_btn(ui, "Copy", false, "Copy full delimited source") {
                            copy_clicked = true;
                        }
                        if hairline_action_btn(ui, "Wrap", self.source_wrap, "Toggle soft line wrapping") {
                            self.source_wrap = !self.source_wrap;
                        }
                    } else {
                        ui.label(
                            RichText::new(&dims)
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .on_hover_text(format!(
                            "{} · {}",
                            counted(rows.len() as u64, "row", "rows"),
                            counted(cols as u64, "column", "columns")
                        ));
                    }
                });
                if let Some(picked) = picked {
                    self.table_source = picked == "source";
                }
                if copy_clicked {
                    ui.ctx().copy_text(source_text.clone());
                }
                let inner_h = stage_height.map(|h| (h - 31.0_f32).max(200.0_f32));
                if self.table_source {
                    let lang = if matches!(kind, Kind::Table(true)) {
                        "tsv"
                    } else {
                        "csv"
                    };
                    render_code_document(
                        ui,
                        reference,
                        source_text,
                        lang,
                        *meta,
                        self.source_wrap,
                        &mut self.source_page,
                        inner_h,
                    );
                } else {
                    ui.push_id(("issued-table", reference), |ui| {
                        let height = inner_h
                            .map(|h| h.max(220.0_f32))
                            .unwrap_or_else(|| {
                                let viewport_h = ui.ctx().content_rect().height();
                                480.0_f32.min((viewport_h * 0.62_f32).max(1.0_f32))
                            });
                        let area = egui::vec2(ui.available_width(), height);
                        ui.allocate_ui(area, |ui| table.ui(ui, rows));
                    });
                }
            }
            View::Image {
                texture,
                note,
                drawing,
                mode,
                cam,
                source_text,
                source_meta,
            } => {
                // Multi-view switcher bar for SVG ([As drawn | Centerlines | Source])
                let mut switcher_h = 0.0_f32;
                let mut copy_svg_clicked = false;
                if source_text.is_some() || drawing.is_some() {
                    let mut pills = Vec::with_capacity(3);
                    pills.push(ViewPill {
                        id: "drawn",
                        label: "As drawn",
                        description: "Rendered vector drawing",
                        accent: TEAL,
                    });
                    if drawing.is_some() {
                        pills.push(ViewPill {
                            id: "centerlines",
                            label: "Centerlines",
                            description: "Resolved stroke centerlines in SVG page coordinates",
                            accent: theme::ACCENT,
                        });
                    }
                    if source_text.is_some() {
                        pills.push(ViewPill {
                            id: "source",
                            label: "Source",
                            description: "Syntax-highlighted SVG XML source",
                            accent: theme::BLUE,
                        });
                    }
                    let active_id = match *mode {
                        ImageMode::Drawn => "drawn",
                        ImageMode::Centerlines => "centerlines",
                        ImageMode::Source => "source",
                    };
                    let in_source = *mode == ImageMode::Source;
                    let has_src_text = source_text.as_deref().is_some_and(|s| !s.is_empty());
                    if let Some(picked) = view_bar(ui, &pills, active_id, false, |ui| {
                        if in_source {
                            if has_src_text && hairline_action_btn(ui, "Copy", false, "Copy full SVG source") {
                                copy_svg_clicked = true;
                            }
                            if hairline_action_btn(ui, "Wrap", self.source_wrap, "Toggle soft line wrapping") {
                                self.source_wrap = !self.source_wrap;
                            }
                        }
                    }) {
                        let next_mode = match picked.as_str() {
                            "centerlines" => ImageMode::Centerlines,
                            "source" => ImageMode::Source,
                            _ => ImageMode::Drawn,
                        };
                        if next_mode != *mode {
                            *mode = next_mode;
                            self.image_zoom.reset();
                            self.prev_image_hud_rect = None;
                        }
                    }
                    if copy_svg_clicked {
                        if let Some(src) = source_text.as_deref() {
                            ui.ctx().copy_text(src.to_owned());
                        }
                    }
                    switcher_h = 31.0_f32;
                }

                if *mode == ImageMode::Source {
                    if let (Some(src), Some(meta)) = (source_text.as_deref(), *source_meta) {
                        let inner_h = stage_height.map(|h| (h - switcher_h).max(200.0_f32));
                        render_code_document(
                            ui,
                            reference,
                            src,
                            "svg",
                            meta,
                            self.source_wrap,
                            &mut self.source_page,
                            inner_h,
                        );
                    }
                } else {
                    let centerlines_active = *mode == ImageMode::Centerlines && drawing.is_some();
                    let mut extra_bar_h = 0.0_f32;
                    if centerlines_active {
                        if let Some(drawing) = drawing.as_ref() {
                            let info_resp = egui::Frame::new()
                                .fill(if ui.visuals().dark_mode { p.plinth } else { p.header })
                                .inner_margin(egui::Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    drawing.info_bar(ui, &path);
                                })
                                .response;
                            paint_bottom_hairline(ui, info_resp.rect, p.hairline);
                            extra_bar_h += info_resp.rect.height();
                        }
                    }
                    if let Some(cam_meta) = cam.as_ref() {
                        extra_bar_h += cam_preview_header(ui, cam_meta);
                    }
                    let available = ui.available_width().max(1.0_f32);
                    let note_h = if note.is_some() { 20.0_f32 } else { 0.0_f32 };
                    let height = stage_height
                        .map(|h| (h - switcher_h - extra_bar_h - note_h).max(220.0_f32))
                        .unwrap_or_else(|| {
                            let viewport_h = ui.ctx().content_rect().height();
                            (available * 0.72_f32)
                                .clamp(220.0_f32, 540.0_f32)
                                .min((viewport_h * 0.62_f32).max(1.0_f32))
                        });
                    let resolution = texture.size_vec2();
                    let basis = if centerlines_active {
                        drawing.as_ref().map_or(resolution, |d| d.page_size())
                    } else {
                        resolution
                    };
                    let inner_w = (available - 16.0_f32).max(1.0_f32);
                    let inner_h = (height - 16.0_f32).max(1.0_f32);
                    let fit_scale = (inner_w / basis.x.max(1.0_f32))
                        .min(inner_h / basis.y.max(1.0_f32))
                        .max(0.01_f32);

                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(available, height),
                        egui::Sense::click_and_drag(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Image,
                            true,
                            format!("Preview of {path}"),
                        )
                    });
                    let pointer_in_hud = egui::Popup::is_any_open(ui.ctx())
                        || ui.input(|i| i.pointer.hover_pos()).is_some_and(|pos| {
                            self.prev_image_hud_rect.is_some_and(|r| r.expand(2.0_f32).contains(pos))
                        });
                    if response.dragged() && !pointer_in_hud {
                        if self.image_zoom.fit {
                            self.image_zoom.scale = fit_scale;
                            self.image_zoom.fit = false;
                        }
                        self.image_zoom.pan += response.drag_delta();
                    }
                    if response.hovered() && !pointer_in_hud {
                        let zoom_delta = ui.input(|i| i.zoom_delta());
                        if zoom_delta.is_finite() && (zoom_delta - 1.0_f32).abs() > 1e-3_f32 {
                            let cur = self.image_zoom.effective(fit_scale);
                            let anchor = response
                                .hover_pos()
                                .map_or(egui::Vec2::ZERO, |pos| pos - rect.center());
                            self.image_zoom.zoom_by(cur, zoom_delta, anchor);
                        }
                    }
                    if response.double_clicked() && !pointer_in_hud {
                        if self.image_zoom.fit {
                            let target =
                                1.0_f32.max((fit_scale * 2.0_f32).min(MAX_IMAGE_ZOOM));
                            let anchor = response
                                .interact_pointer_pos()
                                .map_or(egui::Vec2::ZERO, |pos| pos - rect.center());
                            let factor = target / fit_scale.max(1e-4_f32);
                            self.image_zoom.zoom_by(fit_scale, factor, anchor);
                        } else {
                            self.image_zoom.reset();
                        }
                    }
                    let scale = self.image_zoom.effective(fit_scale);
                    if self.image_zoom.fit {
                        self.image_zoom.pan = egui::Vec2::ZERO;
                    } else {
                        let display = basis * scale;
                        let max_x =
                            (display.x - rect.width()).max(0.0_f32) * 0.5_f32 + 32.0_f32;
                        let max_y =
                            (display.y - rect.height()).max(0.0_f32) * 0.5_f32 + 32.0_f32;
                        self.image_zoom.pan.x = self.image_zoom.pan.x.clamp(-max_x, max_x);
                        self.image_zoom.pan.y = self.image_zoom.pan.y.clamp(-max_y, max_y);
                    }
                    if response.dragged() && !pointer_in_hud {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else if response.hovered() && !pointer_in_hud && !self.image_zoom.fit {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                    if !pointer_in_hud {
                        response.on_hover_text(ZOOM_GESTURE_HINT);
                    }

                    let dark_canvas = cam.is_some();
                    let painter = ui.painter_at(rect);
                    if let Some(drawing) = drawing.as_ref().filter(|_| centerlines_active) {
                        drawing.paint(ui, rect, scale, self.image_zoom.pan);
                    } else {
                        if dark_canvas {
                            painter.rect_filled(
                                rect,
                                0.0_f32,
                                Color32::from_rgb(
                                    DARK_PCB_BG[0],
                                    DARK_PCB_BG[1],
                                    DARK_PCB_BG[2],
                                ),
                            );
                        } else {
                            paint_raster_mat(
                                &painter,
                                rect,
                                self.raster_mat,
                                p,
                                ui.visuals().dark_mode,
                            );
                        }
                        let bounds = egui::Rect::from_center_size(
                            rect.center() + self.image_zoom.pan,
                            resolution * scale,
                        );
                        let uv = egui::Rect::from_min_max(
                            egui::pos2(0.0_f32, 0.0_f32),
                            egui::pos2(1.0_f32, 1.0_f32),
                        );
                        painter.image(texture.id(), bounds, uv, Color32::WHITE);
                    }
                    if self.image_grid {
                        let grid_on_dark = dark_canvas
                            || matches!(self.raster_mat, RasterMat::Dark)
                            || (matches!(self.raster_mat, RasterMat::Checker)
                                && ui.visuals().dark_mode);
                        paint_image_grid(&painter, rect, grid_on_dark);
                    }

                    // Sleek 26px bottom-center translucent floating glass HUD inside canvas rect.
                    let show_mats = cam.is_none() && !centerlines_active;
                    if rect.width() >= 180.0_f32 && rect.height() >= 72.0_f32 {
                        let hud_on_dark = dark_canvas
                            || matches!(self.raster_mat, RasterMat::Dark)
                            || (matches!(self.raster_mat, RasterMat::Checker)
                                && ui.visuals().dark_mode);
                        let (hud_bg, hud_border, hud_text, hud_muted, hud_accent, hud_active_bg) =
                            if hud_on_dark {
                                (
                                    Color32::from_rgba_unmultiplied(24, 27, 32, 224),
                                    Color32::from_rgba_unmultiplied(116, 126, 138, 120),
                                    Color32::from_rgb(240, 238, 232),
                                    Color32::from_rgb(168, 174, 182),
                                    Color32::from_rgb(244, 174, 139),
                                    Color32::from_rgba_unmultiplied(244, 174, 139, 44),
                                )
                            } else {
                                (
                                    Color32::from_rgba_unmultiplied(252, 250, 245, 236),
                                    Color32::from_rgba_unmultiplied(172, 166, 154, 175),
                                    Color32::from_rgb(32, 34, 30),
                                    Color32::from_rgb(92, 94, 86),
                                    p.accent,
                                    Color32::from_rgba_unmultiplied(144, 63, 41, 32),
                                )
                            };
                        let hud_h = 26.0_f32;
                        let est_w = self
                            .prev_image_hud_rect
                            .map(|r| r.width())
                            .unwrap_or(if show_mats { 338.0_f32 } else { 196.0_f32 });
                        let max_hud_w = (rect.width() - 16.0_f32).max(120.0_f32);
                        let hud_w = est_w.min(max_hud_w);
                        let hud_left = (rect.center().x - hud_w * 0.5_f32)
                            .clamp(rect.left() + 8.0_f32, (rect.right() - 8.0_f32 - hud_w).max(rect.left() + 8.0_f32));
                        let hud_rect = egui::Rect::from_min_size(
                            egui::pos2(hud_left, rect.bottom() - 8.0_f32 - hud_h),
                            egui::vec2((rect.right() - 8.0_f32 - hud_left).max(120.0_f32), hud_h),
                        );
                        let current_scale = self.image_zoom.effective(fit_scale);
                        let pct = (current_scale * 100.0_f32).round().max(1.0_f32) as u32;
                        let at_actual = !self.image_zoom.fit
                            && (self.image_zoom.scale - 1.0_f32).abs() < 0.01_f32;
                        let px_info = format!(
                            "{} × {} px · Click for 100%",
                            resolution.x.round() as u32,
                            resolution.y.round() as u32
                        );
                        let dock_resp = ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt(("delivery-image-hud", reference))
                                .max_rect(hud_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                            |ui| {
                                egui::Frame::new()
                                    .fill(hud_bg)
                                    .stroke(Stroke::new(0.9_f32, hud_border))
                                    .corner_radius(egui::CornerRadius::same(13))
                                    .inner_margin(egui::Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.set_height(22.0_f32);
                                        ui.spacing_mut().item_spacing.x = 3.0_f32;
                                        if hud_pill_btn(
                                            ui,
                                            "−",
                                            current_scale > MIN_IMAGE_ZOOM + 1e-3_f32,
                                            false,
                                            hud_text,
                                            hud_muted,
                                            hud_accent,
                                            hud_active_bg,
                                            "Zoom out",
                                        ) {
                                            self.image_zoom.zoom_by(
                                                current_scale,
                                                1.0_f32 / IMAGE_ZOOM_STEP,
                                                egui::Vec2::ZERO,
                                            );
                                        }
                                        let pct_lbl = format!("{pct}%");
                                        if hud_pill_btn(
                                            ui,
                                            &pct_lbl,
                                            true,
                                            at_actual,
                                            hud_text,
                                            hud_muted,
                                            hud_accent,
                                            hud_active_bg,
                                            &px_info,
                                        ) {
                                            self.image_zoom.set_actual();
                                        }
                                        if hud_pill_btn(
                                            ui,
                                            "+",
                                            current_scale < MAX_IMAGE_ZOOM - 1e-3_f32,
                                            false,
                                            hud_text,
                                            hud_muted,
                                            hud_accent,
                                            hud_active_bg,
                                            "Zoom in",
                                        ) {
                                            self.image_zoom.zoom_by(
                                                current_scale,
                                                IMAGE_ZOOM_STEP,
                                                egui::Vec2::ZERO,
                                            );
                                        }
                                        if hud_pill_btn(
                                            ui,
                                            "Fit",
                                            true,
                                            self.image_zoom.fit,
                                            hud_text,
                                            hud_muted,
                                            hud_accent,
                                            hud_active_bg,
                                            "Fit to viewport",
                                        ) {
                                            self.image_zoom.reset();
                                        }
                                        if show_mats {
                                            ui.label(
                                                RichText::new("·")
                                                    .size(11.0_f32)
                                                    .color(hud_muted),
                                            );
                                            for mat in
                                                [RasterMat::Paper, RasterMat::Checker, RasterMat::Dark]
                                            {
                                                if hud_pill_btn(
                                                    ui,
                                                    mat.label(),
                                                    true,
                                                    self.raster_mat == mat,
                                                    hud_text,
                                                    hud_muted,
                                                    hud_accent,
                                                    hud_active_bg,
                                                    mat.hover(),
                                                ) {
                                                    self.raster_mat = mat;
                                                }
                                            }
                                        }
                                        ui.label(
                                            RichText::new("·")
                                                .size(11.0_f32)
                                                .color(hud_muted),
                                        );
                                        if hud_pill_btn(
                                            ui,
                                            "Grid",
                                            true,
                                            self.image_grid,
                                            hud_text,
                                            hud_muted,
                                            hud_accent,
                                            hud_active_bg,
                                            "Toggle reference alignment grid",
                                        ) {
                                            self.image_grid = !self.image_grid;
                                        }
                                    })
                                    .response
                            },
                        );
                        self.prev_image_hud_rect = Some(dock_resp.inner.rect);
                    } else {
                        self.prev_image_hud_rect = None;
                    }

                    if let Some(note) = note {
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(note.as_str()).small().color(p.muted));
                            });
                    }
                }
            }
            View::Document(doc) => {
                let active_id = if self.doc_source { "source" } else { "document" };
                let pills = [
                    ViewPill {
                        id: "document",
                        label: "Document",
                        description: "Formatted verified Markdown reading view",
                        accent: TEAL,
                    },
                    ViewPill {
                        id: "source",
                        label: "Source",
                        description: "Syntax-highlighted Markdown source with line numbers",
                        accent: theme::BLUE,
                    },
                ];
                if let Some(picked) = view_bar(ui, &pills, active_id, false, |_| {}) {
                    self.doc_source = picked == "source";
                }
                let inner_h = stage_height.map(|h| (h - 31.0_f32).max(200.0_f32));
                if let Some(identity) = &self.identity {
                    let hash = identity
                        .member
                        .as_ref()
                        .map_or(&identity.source.sha256, |m| &m.2);
                    follow = doc.show(ui, (edition, reference, hash), self.doc_source, inner_h);
                }
            }
            View::Registry(state) => {
                let now = ui.ctx().input(|i| i.time);
                if state.toast.as_ref().is_some_and(|(_, until)| now >= *until) {
                    state.toast = None;
                }
                if state.toast.is_some() {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(250));
                }
                let caps = state.outcome.view.capabilities();
                let active_toast = state.toast.as_ref().map(|(msg, _)| msg.clone());
                let fallback_note = state.outcome.fallback_note.clone();
                let chips_summary = if spatial_canvas_has_own_hud(state.outcome.active_id.as_str())
                {
                    None
                } else {
                    let chips = state.outcome.view.metadata_chips();
                    if chips.is_empty() {
                        None
                    } else {
                        Some(
                            chips
                                .iter()
                                .map(|c| c.label.as_str())
                                .collect::<Vec<_>>()
                                .join(" · "),
                        )
                    }
                };

                // Keyboard shortcuts for floating Find overlay: Ctrl/Cmd+F and Esc.
                let allow_find_shortcut =
                    caps.searchable && (state.find_open || ui.ui_contains_pointer());
                if allow_find_shortcut
                    && ui
                        .ctx()
                        .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
                {
                    state.find_open = true;
                    state.find_just_opened = true;
                }
                if state.find_open
                    && ui
                        .ctx()
                        .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    state.find_open = false;
                    if !state.find_query.is_empty() {
                        state.find_query.clear();
                        state
                            .outcome
                            .view
                            .on_command(ViewCommand::Find(String::new()), ui.ctx());
                    }
                }

                let mut pills: Vec<ViewPill<'_>> = state
                    .outcome
                    .offers
                    .iter()
                    .map(|offer| ViewPill {
                        id: offer.id.as_str(),
                        label: offer.label.as_str(),
                        description: offer.description.as_str(),
                        accent: group_accent(offer.group, p),
                    })
                    .collect();
                if state.has_text_source
                    && !state
                        .outcome
                        .offers
                        .iter()
                        .any(|o| o.group == RendererGroup::Source)
                {
                    pills.push(ViewPill {
                        id: BUILTIN_SOURCE_ID,
                        label: "Source",
                        description: "Syntax-highlighted source with line numbers",
                        accent: theme::BLUE,
                    });
                }
                if !state
                    .outcome
                    .offers
                    .iter()
                    .any(|o| o.group == RendererGroup::Binary)
                {
                    pills.push(ViewPill {
                        id: BUILTIN_HEX_ID,
                        label: "Hex",
                        description: "Paginated hexadecimal and decoded byte inspector",
                        accent: p.muted,
                    });
                }

                let has_right_actions = caps.searchable
                    || caps.copyable
                    || caps.zoomable
                    || caps.wrappable
                    || fallback_note.is_some()
                    || active_toast.is_some();
                let show_bar = pills.len() > 1 || has_right_actions;
                let find_open_now = state.find_open;
                let wrap_on_now = state.wrap_on;
                let mut toggle_find = false;
                let mut toggle_wrap = false;
                let mut click_fit = false;
                let mut click_copy = false;
                let mut chrome_h = 0.0_f32;

                if show_bar {
                    if let Some(picked) = view_bar(
                        ui,
                        &pills,
                        state.outcome.active_id.as_str(),
                        has_right_actions,
                        |ui| {
                            // Right side of egui::Sides lays out RTL (first = rightmost).
                            if caps.copyable
                                && hairline_action_btn(ui, "Copy", false, "Copy content")
                            {
                                click_copy = true;
                            }
                            if caps.zoomable
                                && hairline_action_btn(ui, "Fit", false, "Reset zoom / fit view")
                            {
                                click_fit = true;
                            }
                            if caps.wrappable
                                && hairline_action_btn(
                                    ui,
                                    "Wrap",
                                    wrap_on_now,
                                    "Toggle soft line wrapping",
                                )
                            {
                                toggle_wrap = true;
                            }
                            if caps.searchable
                                && hairline_icon_btn(
                                    ui,
                                    Icon::Search,
                                    find_open_now,
                                    "Find in view (Ctrl+F)",
                                )
                            {
                                toggle_find = true;
                            }
                            if let Some(note) = &fallback_note {
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(18.0_f32, 20.0_f32),
                                    egui::Sense::hover(),
                                );
                                paint_info_glyph(
                                    ui.painter(),
                                    rect.center(),
                                    p.ink(theme::ACCENT),
                                );
                                resp.on_hover_text(note.as_str());
                            } else if let Some(summary) = &chips_summary {
                                if ui.available_width() > 260.0_f32 {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(summary.as_str())
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(p.muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(summary.as_str());
                                }
                            }
                            if let Some(toast) = &active_toast {
                                ui.label(
                                    RichText::new(toast.as_str())
                                        .small()
                                        .strong()
                                        .color(p.ink(TEAL)),
                                );
                            }
                        },
                    ) {
                        if picked != state.outcome.active_id {
                            switch_renderer = Some(picked);
                        }
                    }
                    chrome_h = 31.0_f32;
                }
                drop(pills);

                if toggle_find {
                    state.find_open = !state.find_open;
                    if state.find_open {
                        state.find_just_opened = true;
                    } else if !state.find_query.is_empty() {
                        state.find_query.clear();
                        state
                            .outcome
                            .view
                            .on_command(ViewCommand::Find(String::new()), ui.ctx());
                    }
                }
                if toggle_wrap {
                    state.wrap_on = !state.wrap_on;
                    state
                        .outcome
                        .view
                        .on_command(ViewCommand::ToggleWrap, ui.ctx());
                }
                if click_fit {
                    state
                        .outcome
                        .view
                        .on_command(ViewCommand::ResetZoom, ui.ctx());
                }
                if click_copy {
                    state
                        .outcome
                        .view
                        .on_command(ViewCommand::Copy, ui.ctx());
                }

                let height = stage_height
                    .map(|h| (h - chrome_h).max(220.0_f32))
                    .unwrap_or_else(|| {
                        (ui.ctx().content_rect().height() * 0.58_f32).clamp(240.0_f32, 620.0_f32)
                    });
                let mut actions = Vec::new();
                let reg_view_id = egui::Id::new((
                    "delivery-registry-view",
                    reference,
                    state.outcome.active_id.as_str(),
                ));
                let inner_w = ui.available_width().max(1.0_f32);
                let view_rect = ui
                    .push_id(reg_view_id, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(inner_w, height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(inner_w);
                                ui.set_min_height(height);
                                state.outcome.view.ui(ui, &mut actions);
                            },
                        )
                        .response
                        .rect
                    })
                    .inner;

                // Floating top-right Find overlay inside view_rect (0px layout shift!).
                if caps.searchable && state.find_open && view_rect.width() >= 180.0_f32 {
                    let dark = ui.visuals().dark_mode;
                    let overlay_bg = if dark {
                        Color32::from_rgba_unmultiplied(30, 33, 38, 240)
                    } else {
                        Color32::from_rgba_unmultiplied(253, 251, 246, 244)
                    };
                    let overlay_w = 276.0_f32.min((view_rect.width() - 16.0_f32).max(168.0_f32));
                    let overlay_h = 30.0_f32;
                    let overlay_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            view_rect.right() - overlay_w - 8.0_f32,
                            view_rect.top() + 8.0_f32,
                        ),
                        egui::vec2(overlay_w, overlay_h),
                    );
                    let match_status = state.outcome.view.find_status();
                    let mut close_find = false;
                    let mut go_prev = false;
                    let mut go_next = false;
                    let mut query_changed = false;
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt(("delivery-reg-find-overlay", reference))
                            .max_rect(overlay_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            egui::Frame::new()
                                .fill(overlay_bg)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(egui::CornerRadius::same(7))
                                .inner_margin(egui::Margin::symmetric(7, 3))
                                .show(ui, |ui| {
                                    ui.set_height(24.0_f32);
                                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                                    ui.spacing_mut().interact_size.y = 20.0_f32;
                                    let (ic_r, _) = ui.allocate_exact_size(
                                        egui::vec2(12.0_f32, 12.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    theme::paint_icon(ui.painter(), ic_r, Icon::Search, p.muted);
                                    let edit_w = (overlay_w - 118.0_f32).max(64.0_f32);
                                    let edit = ui.add(
                                        egui::TextEdit::singleline(&mut state.find_query)
                                            .hint_text("Find…")
                                            .desired_width(edit_w),
                                    );
                                    if state.find_just_opened {
                                        edit.request_focus();
                                        state.find_just_opened = false;
                                    }
                                    if edit.changed() {
                                        query_changed = true;
                                    }
                                    if edit.has_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        if ui.input(|i| i.modifiers.shift) {
                                            go_prev = true;
                                        } else {
                                            go_next = true;
                                        }
                                    }
                                    if let Some((cur, total)) = match_status {
                                        let lbl = if total == 0 {
                                            "0/0".to_owned()
                                        } else {
                                            format!("{cur}/{total}")
                                        };
                                        ui.label(
                                            RichText::new(lbl)
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(p.muted),
                                        );
                                    }
                                    if hairline_action_btn(ui, "‹", false, "Previous match") {
                                        go_prev = true;
                                    }
                                    if hairline_action_btn(ui, "›", false, "Next match") {
                                        go_next = true;
                                    }
                                    if hairline_action_btn(ui, "×", false, "Close find (Esc)") {
                                        close_find = true;
                                    }
                                });
                        },
                    );
                    if query_changed {
                        state.outcome.view.on_command(
                            ViewCommand::Find(state.find_query.clone()),
                            ui.ctx(),
                        );
                    }
                    if go_prev {
                        state.outcome.view.find_prev();
                    }
                    if go_next {
                        state.outcome.view.find_next();
                    }
                    if close_find {
                        state.find_open = false;
                        if !state.find_query.is_empty() {
                            state.find_query.clear();
                            state
                                .outcome
                                .view
                                .on_command(ViewCommand::Find(String::new()), ui.ctx());
                        }
                    }
                }

                for action in actions {
                    match action {
                        ShellAction::SwitchRenderer(id) => {
                            switch_renderer = Some(id);
                        }
                        ShellAction::CopyText(text) => {
                            ui.ctx().copy_text(text);
                            state.toast = Some(("Copied".into(), now + 1.8_f64));
                        }
                        ShellAction::Toast(msg) => {
                            state.toast = Some((msg, now + 2.2_f64));
                        }
                        ShellAction::OpenMember { .. }
                        | ShellAction::OpenExternal
                        | ShellAction::NavigateLink(_) => {}
                    }
                }
            }
            View::Text(doc) => {
                let mut pills: Vec<ViewPill<'_>> = Vec::new();
                if doc.is_large_markdown {
                    pills.push(ViewPill {
                        id: "__large_md_doc",
                        label: "Document",
                        description: "Formatted Markdown document view",
                        accent: TEAL,
                    });
                    pills.push(ViewPill {
                        id: BUILTIN_SOURCE_ID,
                        label: "Source",
                        description: "Syntax-highlighted Markdown source with line numbers",
                        accent: theme::BLUE,
                    });
                } else {
                    for offer in &doc.offers {
                        pills.push(ViewPill {
                            id: offer.id.as_str(),
                            label: offer.label.as_str(),
                            description: offer.description.as_str(),
                            accent: group_accent(offer.group, p),
                        });
                    }
                    if !doc.offers.iter().any(|o| o.group == RendererGroup::Source) {
                        pills.push(ViewPill {
                            id: BUILTIN_SOURCE_ID,
                            label: "Source",
                            description: "Syntax-highlighted source with line numbers",
                            accent: theme::BLUE,
                        });
                    }
                }
                if !doc.offers.iter().any(|o| o.group == RendererGroup::Binary) {
                    pills.push(ViewPill {
                        id: BUILTIN_HEX_ID,
                        label: "Hex",
                        description: "Paginated hexadecimal and decoded byte inspector",
                        accent: p.muted,
                    });
                }
                let active_id = if doc.is_large_markdown && doc.markdown_reading {
                    "__large_md_doc"
                } else {
                    BUILTIN_SOURCE_ID
                };
                let in_source = !(doc.is_large_markdown && doc.markdown_reading);
                let has_body = !doc.body.is_empty();
                let mut copy_clicked = false;
                let picked = view_bar(ui, &pills, active_id, in_source, |ui| {
                    if in_source {
                        if has_body && hairline_action_btn(ui, "Copy", false, "Copy full file text") {
                            copy_clicked = true;
                        }
                        if hairline_action_btn(ui, "Wrap", self.source_wrap, "Toggle soft line wrapping") {
                            self.source_wrap = !self.source_wrap;
                        }
                    }
                });
                drop(pills);
                if copy_clicked {
                    ui.ctx().copy_text(doc.body.clone());
                }
                if let Some(picked) = picked {
                    if picked == "__large_md_doc" {
                        doc.markdown_reading = true;
                    } else if picked == BUILTIN_SOURCE_ID {
                        doc.markdown_reading = false;
                    } else {
                        switch_renderer = Some(picked);
                    }
                }
                let inner_h = stage_height.map(|h| (h - 31.0_f32).max(200.0_f32));
                if doc.is_large_markdown && doc.markdown_reading {
                    if doc.body.len() > LARGE_MARKDOWN_READ_LIMIT {
                        ui.small(
                            "Document exceeds 512 KiB formatted reading limit; showing source view.",
                        );
                        doc.markdown_reading = false;
                    } else {
                        let md_h = inner_h.map(|h| h.max(220.0_f32)).unwrap_or(420.0_f32);
                        egui::Frame::new()
                            .fill(p.canvas)
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt(("delivery-large-md", reference))
                                    .min_scrolled_height((md_h - 20.0_f32).max(160.0_f32))
                                    .max_height((md_h - 20.0_f32).max(160.0_f32))
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        document::markdown(ui, &doc.body);
                                    });
                            });
                    }
                }
                if !(doc.is_large_markdown && doc.markdown_reading) {
                    let lang = Path::new(&path)
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    render_code_document(
                        ui,
                        reference,
                        &doc.body,
                        lang,
                        doc.meta,
                        self.source_wrap,
                        &mut self.source_page,
                        inner_h,
                    );
                }
            }
            View::Hex(hex) => {
                let mut pills: Vec<ViewPill<'_>> = hex
                    .offers
                    .iter()
                    .map(|offer| ViewPill {
                        id: offer.id.as_str(),
                        label: offer.label.as_str(),
                        description: offer.description.as_str(),
                        accent: group_accent(offer.group, p),
                    })
                    .collect();
                if hex.has_source_fallback
                    && !hex.offers.iter().any(|o| o.group == RendererGroup::Source)
                {
                    pills.push(ViewPill {
                        id: BUILTIN_SOURCE_ID,
                        label: "Source",
                        description: "Syntax-highlighted source with line numbers",
                        accent: theme::BLUE,
                    });
                }
                let hex_pill_id = hex
                    .offers
                    .iter()
                    .find(|o| o.group == RendererGroup::Binary)
                    .map_or(BUILTIN_HEX_ID, |o| o.id.as_str());
                if !hex.offers.iter().any(|o| o.group == RendererGroup::Binary) {
                    pills.push(ViewPill {
                        id: BUILTIN_HEX_ID,
                        label: "Hex",
                        description: "Paginated hexadecimal and decoded byte inspector",
                        accent: p.muted,
                    });
                }
                let inner_h = if pills.len() > 1 {
                    if let Some(picked) = view_bar(ui, &pills, hex_pill_id, false, |_| {}) {
                        if picked != hex_pill_id {
                            switch_renderer = Some(picked);
                        }
                    }
                    stage_height.map(|h| (h - 31.0_f32).max(200.0_f32))
                } else {
                    stage_height
                };
                drop(pills);
                hex.ui(ui, reference, inner_h);
            }
            View::Studio => {
                if let Some(viewer) = &mut self.studio {
                    let height = stage_height
                        .map(|h| h.max(240.0_f32))
                        .unwrap_or_else(|| {
                            (ui.ctx().content_rect().height() * 0.56_f32)
                                .clamp(240.0_f32, 540.0_f32)
                        });
                    let area = egui::vec2(ui.available_width(), height);
                    ui.push_id(("delivery-studio-preview", reference), |ui| {
                        ui.allocate_ui(area, |ui| viewer.embedded_ui(ui));
                    });
                }
            }
            View::Note(text) => {
                let mut retry_clicked = false;
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.weak(text.as_str());
                        if file.digest.is_some()
                            && file.bytes.is_some_and(|n| n <= HEX_READ_LIMIT)
                            && ui
                                .small_button(if document {
                                    "Retry page"
                                } else {
                                    "Retry preview"
                                })
                                .clicked()
                        {
                            retry_clicked = true;
                        }
                    });
                if retry_clicked {
                    self.request(ui, root, file, package_paths.as_ref());
                }
            }
        }

        if let Some(next_id) = switch_renderer {
            self.stash_current_view();
            self.preferred_renderer = Some(next_id);
            self.activate_or_request(ui, root, file, package_paths.as_ref());
            ui.ctx().request_repaint();
        }
        if let Some(member) = selected {
            if let View::Archive(listing) = std::mem::take(&mut self.view) {
                self.directory = Some(listing);
                self.directory_identity = self.identity.take();
                self.directory_key = self.active_key.take();
            } else {
                self.stash_current_view();
            }
            self.member = Some(member);
            self.pages = Default::default();
            self.html_source = false;
            self.doc_source = false;
            self.table_source = false;
            self.source_page = 0;
            self.preferred_renderer = None;
            self.resolved_renderer = None;
            self.is_default_renderer = false;
            self.image_zoom.reset();
            self.prev_image_hud_rect = None;
            self.activate_or_request(ui, root, file, package_paths.as_ref());
            ui.ctx().request_repaint();
        }
        follow
    }
}

struct ViewPill<'a> {
    id: &'a str,
    label: &'a str,
    description: &'a str,
    accent: Color32,
}

/// Spatial visual canvases paint their own floating summary HUD directly on the canvas,
/// so the 30px switcher bar skips duplicating `metadata_chips()` inline.
fn spatial_canvas_has_own_hud(active_id: &str) -> bool {
    matches!(
        active_id,
        "builtin.kicad_canvas" | "builtin.spice_circuit" | "builtin.diagram"
    )
}

fn paint_info_glyph(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    painter.circle_stroke(center, 5.2_f32, Stroke::new(1.1_f32, color));
    painter.circle_filled(egui::pos2(center.x, center.y - 2.3_f32), 0.9_f32, color);
    painter.line_segment(
        [
            egui::pos2(center.x, center.y - 0.5_f32),
            egui::pos2(center.x, center.y + 2.8_f32),
        ],
        Stroke::new(1.2_f32, color),
    );
}

fn group_accent(group: RendererGroup, p: theme::Palette) -> Color32 {
    match group {
        RendererGroup::Primary => TEAL,
        RendererGroup::Visual => theme::ACCENT,
        RendererGroup::Structured => PURPLE,
        RendererGroup::Source => theme::BLUE,
        RendererGroup::Binary => p.muted,
    }
}

fn paint_bottom_hairline(ui: &Ui, rect: egui::Rect, color: Color32) {
    let y = rect.bottom() - 0.5_f32;
    ui.painter()
        .line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], Stroke::new(1.0_f32, color));
}

fn paint_view_pill(ui: &mut Ui, pill: &ViewPill<'_>, active: bool) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let fill = if active {
        widgets::dual_wash(p, dark, pill.accent)
    } else {
        Color32::TRANSPARENT
    };
    let ink = if active {
        p.ink_on(pill.accent, fill)
    } else {
        p.muted
    };
    let rich = if active {
        RichText::new(pill.label).size(11.5_f32).strong()
    } else {
        RichText::new(pill.label).size(11.5_f32)
    };
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(7.0_f32, 2.0_f32);
    let size = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        (galley.size().y + pad.y * 2.0_f32).max(20.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            active,
            pill.label,
        )
    });
    let hovered = resp.hovered() || resp.has_focus();
    let (draw_fill, draw_stroke, draw_ink) = if active {
        (
            fill,
            Stroke::new(0.9_f32, widgets::dual_border(p, dark, pill.accent)),
            ink,
        )
    } else if hovered {
        (
            p.hover,
            Stroke::new(0.75_f32, p.border),
            p.ink_on(p.text, p.hover),
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.muted)
    };
    if draw_fill != Color32::TRANSPARENT || draw_stroke != Stroke::NONE {
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(4),
            draw_fill,
            draw_stroke,
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        draw_ink,
    );
    let mut resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !pill.description.is_empty() {
        resp = resp.on_hover_text(pill.description);
    }
    resp.clicked()
}

fn hairline_action_btn(ui: &mut Ui, label: &str, selected: bool, hover: &str) -> bool {
    let p = theme::palette(ui);
    let (fill, stroke, fg) = if selected {
        let ink = p.ink_on(p.accent, p.selection);
        (
            p.selection,
            Stroke::new(0.85_f32, p.border.lerp_to_gamma(p.accent, 0.55_f32)),
            ink,
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.muted)
    };
    let mut rich = RichText::new(label).size(11.5_f32).color(fg);
    if selected {
        rich = rich.strong();
    }
    let btn = egui::Button::new(rich)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(4))
        .min_size(egui::vec2(20.0_f32, 20.0_f32))
        .small();
    let mut resp = ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    resp.clicked()
}

fn hairline_icon_btn(ui: &mut Ui, icon: Icon, selected: bool, hover: &str) -> bool {
    let p = theme::palette(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0_f32, 20.0_f32), egui::Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let (fill, stroke, fg) = if selected {
        (
            p.selection,
            Stroke::new(0.85_f32, p.border.lerp_to_gamma(p.accent, 0.55_f32)),
            p.ink_on(p.accent, p.selection),
        )
    } else if hovered {
        (p.hover, Stroke::new(0.75_f32, p.border), p.text)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.muted)
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(4),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(12.0_f32, 12.0_f32));
    theme::paint_icon(ui.painter(), icon_rect, icon, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}

/// Unified 30px hairline view switcher + action bar (`Sides::new().height(24.0)`).
/// Shows up to 4 inline view pills + overflow `▾` on the left, capability actions on the right.
fn view_bar(
    ui: &mut Ui,
    pills: &[ViewPill<'_>],
    active_id: &str,
    show_if_single: bool,
    right_ui: impl FnOnce(&mut Ui),
) -> Option<String> {
    if pills.len() <= 1 && !show_if_single {
        return None;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let mut chosen = None;
    let bar_resp = egui::Frame::new()
        .fill(if dark { p.plinth } else { p.header })
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            egui::Sides::new().height(24.0_f32).shrink_left().show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                    if pills.len() <= 4 {
                        for pill in pills {
                            let active = pill.id == active_id;
                            if paint_view_pill(ui, pill, active) {
                                chosen = Some(pill.id.to_owned());
                            }
                        }
                    } else {
                        let active_idx = pills
                            .iter()
                            .position(|p| p.id == active_id)
                            .unwrap_or(0);
                        let inline_indices: [usize; 4] = if active_idx < 4 {
                            [0, 1, 2, 3]
                        } else {
                            [0, 1, 2, active_idx]
                        };
                        for idx in inline_indices {
                            if let Some(pill) = pills.get(idx) {
                                let active = pill.id == active_id;
                                if paint_view_pill(ui, pill, active) {
                                    chosen = Some(pill.id.to_owned());
                                }
                            }
                        }
                        let overflow_count = pills.len().saturating_sub(4);
                        ui.menu_button(
                            RichText::new(format!("+{overflow_count} ▾"))
                                .size(11.5_f32)
                                .color(p.muted),
                            |ui| {
                                for (idx, pill) in pills.iter().enumerate() {
                                    if inline_indices.contains(&idx) {
                                        continue;
                                    }
                                    let active = pill.id == active_id;
                                    let mut btn =
                                        ui.selectable_label(active, pill.label);
                                    if !pill.description.is_empty() {
                                        btn = btn.on_hover_text(pill.description);
                                    }
                                    if btn.clicked() {
                                        chosen = Some(pill.id.to_owned());
                                        ui.close();
                                    }
                                }
                            },
                        );
                    }
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    right_ui(ui);
                },
            );
        })
        .response;
    paint_bottom_hairline(ui, bar_resp.rect, p.hairline);
    chosen
}

#[allow(clippy::too_many_arguments)]
fn hud_pill_btn(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    active: bool,
    hud_text: Color32,
    hud_muted: Color32,
    hud_accent: Color32,
    hud_active_bg: Color32,
    hover: &str,
) -> bool {
    let fg = if !enabled {
        hud_muted.gamma_multiply(0.5_f32)
    } else if active {
        hud_accent
    } else {
        hud_text
    };
    let fill = if active && enabled {
        hud_active_bg
    } else {
        Color32::TRANSPARENT
    };
    let mut rich = RichText::new(label).monospace().size(11.0_f32).color(fg);
    if active && enabled {
        rich = rich.strong();
    }
    let btn = egui::Button::new(rich)
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(9))
        .min_size(egui::vec2(18.0_f32, 18.0_f32))
        .small();
    let mut resp = ui.add_enabled(enabled, btn);
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    if enabled {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn paint_image_grid(painter: &egui::Painter, rect: egui::Rect, on_dark: bool) {
    let step = 32.0_f32;
    let minor = if on_dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 20)
    };
    let major = if on_dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 48)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 44)
    };
    let cols = (rect.width() / step).ceil() as usize;
    for i in 1..cols {
        let x = rect.left() + (i as f32) * step;
        let col = if i % 4 == 0 { major } else { minor };
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            Stroke::new(1.0_f32, col),
        );
    }
    let rows = (rect.height() / step).ceil() as usize;
    for j in 1..rows {
        let y = rect.top() + (j as f32) * step;
        let col = if j % 4 == 0 { major } else { minor };
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            Stroke::new(1.0_f32, col),
        );
    }
}

fn paint_raster_mat(
    painter: &egui::Painter,
    rect: egui::Rect,
    mat: RasterMat,
    p: theme::Palette,
    dark: bool,
) {
    match mat {
        RasterMat::Paper => {
            painter.rect_filled(rect, 0.0_f32, Color32::from_rgb(248, 246, 240));
        }
        RasterMat::Dark => {
            painter.rect_filled(rect, 0.0_f32, Color32::from_rgb(20, 23, 27));
        }
        RasterMat::Checker => {
            let (c0, c1) = if dark {
                (p.plinth, p.panel)
            } else {
                (p.panel, p.header)
            };
            painter.rect_filled(rect, 0.0_f32, c0);
            if !(rect.width() > 0.0_f32 && rect.height() > 0.0_f32) {
                return;
            }
            let clip_painter = painter.with_clip_rect(rect);
            let tile = 16.0_f32;
            let cols = (rect.width() / tile).ceil() as usize;
            let rows = (rect.height() / tile).ceil() as usize;
            for r in 0..rows {
                let y0 = rect.top() + (r as f32) * tile;
                let y1 = (y0 + tile).min(rect.bottom());
                for c in 0..cols {
                    if (r + c) % 2 == 1 {
                        let x0 = rect.left() + (c as f32) * tile;
                        let x1 = (x0 + tile).min(rect.right());
                        clip_painter.rect_filled(
                            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
                            0.0_f32,
                            c1,
                        );
                    }
                }
            }
        }
    }
}

fn line_page_slice(text: &str, page: usize, per_page: usize) -> (&str, usize, usize) {
    let total_lines = text.split('\n').count().max(1);
    let total_pages = total_lines.div_ceil(per_page).max(1);
    let page = page.min(total_pages.saturating_sub(1));
    let start_line_idx = page * per_page;
    let end_line_idx = (start_line_idx + per_page).min(total_lines);
    let mut start_byte = 0usize;
    let mut end_byte = text.len();
    let mut line_idx = 0usize;
    if start_line_idx > 0 {
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_idx += 1;
                if line_idx == start_line_idx {
                    start_byte = idx + 1;
                    break;
                }
            }
        }
    }
    if end_line_idx < total_lines {
        let mut cur = start_line_idx;
        for (offset, b) in text[start_byte..].bytes().enumerate() {
            if b == b'\n' {
                cur += 1;
                if cur == end_line_idx {
                    end_byte = start_byte + offset;
                    break;
                }
            }
        }
    }
    (&text[start_byte..end_byte], start_line_idx + 1, total_pages)
}

#[allow(clippy::too_many_arguments)]
fn render_code_document(
    ui: &mut Ui,
    reference: &str,
    body: &str,
    language: &str,
    meta: TextMeta,
    wrap: bool,
    page: &mut usize,
    stage_height: Option<f32>,
) {
    let p = theme::palette(ui);
    let (chunk, start_line, total_pages) = line_page_slice(body, *page, SOURCE_LINES_PER_PAGE);
    *page = (*page).min(total_pages.saturating_sub(1));
    let pager_h = if total_pages > 1 { 26.0_f32 } else { 0.0_f32 };
    let code_max_h = stage_height
        .map(|h| (h - pager_h).max(200.0_f32))
        .unwrap_or(420.0_f32);
    egui::Frame::new()
        .fill(p.field)
        .inner_margin(0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if body.is_empty() {
                egui::Frame::NONE.inner_margin(10).show(ui, |ui| {
                    ui.weak("Empty file");
                });
            } else if wrap {
                egui::ScrollArea::vertical()
                    .id_salt(("delivery-code-preview", reference, *page, true))
                    .min_scrolled_height(code_max_h)
                    .max_height(code_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        document::code_view(ui, chunk, language, true, start_line);
                    });
            } else {
                egui::ScrollArea::both()
                    .id_salt(("delivery-code-preview", reference, *page, false))
                    .min_scrolled_height(code_max_h)
                    .max_height(code_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        document::code_view(ui, chunk, language, false, start_line);
                    });
            }
        });
    if total_pages > 1 {
        let lang_badge = document::language_label(language);
        egui::Frame::new()
            .fill(if ui.visuals().dark_mode { p.plinth } else { p.header })
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 20.0_f32;
                egui::Sides::new().height(22.0_f32).shrink_left().show(
                    ui,
                    |ui| {
                        let end_line = start_line
                            .saturating_add(SOURCE_LINES_PER_PAGE)
                            .saturating_sub(1)
                            .min(meta.total_lines.max(1));
                        ui.label(
                            RichText::new(format!(
                                "{lang_badge} · Lines {}–{} of {} · {}",
                                number(start_line as u64),
                                number(end_line as u64),
                                number(meta.total_lines.max(1) as u64),
                                size(meta.bytes as u64),
                            ))
                            .monospace()
                            .small()
                            .color(p.muted),
                        );
                    },
                    |ui| {
                        if ui
                            .add_enabled(*page + 1 < total_pages, egui::Button::new("Next").small())
                            .clicked()
                        {
                            *page = page.saturating_add(1);
                        }
                        if ui
                            .add_enabled(*page > 0, egui::Button::new("Previous").small())
                            .clicked()
                        {
                            *page = page.saturating_sub(1);
                        }
                    },
                );
            });
    }
}

fn cam_layer_badge(ui: &mut Ui, label: &str, tint: Color32, hover: &str) {
    let p = theme::palette(ui);
    let bg = Color32::from_rgb(DARK_PCB_BG[0], DARK_PCB_BG[1], DARK_PCB_BG[2]);
    let text_col = p.ink_on(tint, bg);
    let max_text_w = (ui.max_rect().width() - 36.0_f32).max(48.0_f32);
    let galley = egui::WidgetText::from(RichText::new(label).size(11.5_f32).color(text_col))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_w,
            egui::TextStyle::Small,
        );
    let dot_d = 7.0_f32;
    let dot_gap = 5.5_f32;
    let pad = egui::vec2(7.0_f32, 2.5_f32);
    let size = egui::vec2(
        (pad.x * 2.0_f32 + dot_d + dot_gap + galley.size().x)
            .min(ui.max_rect().width().max(64.0_f32)),
        (galley.size().y + pad.y * 2.0_f32).max(20.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let border = if ui.visuals().dark_mode {
        tint.gamma_multiply(0.58_f32)
    } else {
        Color32::from_rgb(38, 52, 60)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(5),
        bg,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let dot_center = egui::pos2(rect.left() + pad.x + dot_d * 0.5_f32, rect.center().y);
    painter.circle_filled(dot_center, dot_d * 0.5_f32, tint);
    painter.galley(
        egui::pos2(
            rect.left() + pad.x + dot_d + dot_gap,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        text_col,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn cam_preview_header(ui: &mut Ui, cam: &CamMeta) -> f32 {
    let p = theme::palette(ui);
    let (format_tag, format_color) = if cam.excellon {
        ("EXCELLON", theme::BLUE)
    } else {
        ("GERBER", CAM_BADGE_EMERALD)
    };
    let badge_label = if cam.role == "Gerber Layer" && !cam.function.is_empty() {
        cam.function.as_str()
    } else {
        cam.role
    };
    let show_x2_detail =
        !cam.function.is_empty() && !cam.function.eq_ignore_ascii_case(badge_label);
    let badge_hover = if cam.function.is_empty() {
        format!("Detected layer role: {badge_label}")
    } else {
        format!(
            "Layer role: {badge_label}\nGerber X2 FileFunction: {}",
            cam.function
        )
    };

    let resp = egui::Frame::new()
        .fill(if ui.visuals().dark_mode { p.plinth } else { p.header })
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                theme::badge(ui, format_tag, format_color);
                cam_layer_badge(ui, badge_label, cam.tint, &badge_hover);
                if show_x2_detail {
                    ui.label(
                        RichText::new(cam.function.as_str())
                            .monospace()
                            .small()
                            .color(p.muted),
                    )
                    .on_hover_text("Gerber X2 FileFunction");
                }
                if cam.negative {
                    theme::badge(ui, "Negative film", theme::ACCENT);
                }
                ui.label(RichText::new("·").small().color(p.muted));
                let is_outline = cam.role == "Board Outline";
                let extent_prefix = if is_outline { "Outline" } else { "Extent" };
                let extent_hover = if is_outline {
                    "Board-outline layer extent (including stroke widths)"
                } else {
                    "Plotted layer extent including stroke widths (not physical board dimensions unless viewing an outline layer)"
                };
                ui.label(
                    RichText::new(format!(
                        "{extent_prefix} {:.2} × {:.2} mm",
                        cam.width_mm, cam.height_mm
                    ))
                    .monospace()
                    .small()
                    .color(p.text),
                )
                .on_hover_text(extent_hover);
                ui.label(RichText::new("·").small().color(p.muted));
                ui.label(
                    RichText::new(counted(cam.objects as u64, "object", "objects"))
                        .monospace()
                        .small()
                        .color(p.muted),
                );
                if cam.drill_hits > 0 {
                    ui.label(RichText::new("·").small().color(p.muted));
                    ui.label(
                        RichText::new(format!(
                            "{} ({} Ø)",
                            counted(cam.drill_hits as u64, "drill hit", "drill hits"),
                            cam.drill_tools
                        ))
                        .monospace()
                        .small()
                        .color(p.muted),
                    )
                    .on_hover_text("Total round drill hits and distinct tool diameters");
                }
            });
        })
        .response;
    paint_bottom_hairline(ui, resp.rect, p.hairline);
    resp.rect.height()
}

fn open_readonly(root: &Path) -> ai_personas::neural::Result<rusqlite::Connection> {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = rusqlite::Connection::open_with_flags(root.join("neural.sqlite"), flags)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16384; PRAGMA mmap_size=2147418112;",
    )?;
    let format: String =
        db.query_row("SELECT value FROM metadata WHERE key='format'", [], |r| {
            r.get(0)
        })?;
    if format != "neural-runtime-v2" {
        return Err(ai_personas::neural::failure("Unsupported workspace format"));
    }
    Ok(db)
}

fn parse_exact_handle<'a>(
    handle: &'a str,
    expected_kind: &str,
) -> ai_personas::neural::Result<(&'a str, i64)> {
    let (kind, rest) = handle
        .split_once(':')
        .ok_or_else(|| ai_personas::neural::failure("reference requires kind:id@revision"))?;
    if kind != expected_kind {
        return Err(ai_personas::neural::failure(format!(
            "Expected {expected_kind} reference, got {handle}"
        )));
    }
    let (id, rev_str) = rest
        .rsplit_once('@')
        .ok_or_else(|| ai_personas::neural::failure("reference requires an exact revision"))?;
    let rev: i64 = rev_str.parse()?;
    if format!("{kind}:{id}@{rev}") != handle {
        return Err(ai_personas::neural::failure(format!(
            "Non-canonical reference {handle}"
        )));
    }
    Ok((id, rev))
}

fn ensure_db<'a>(
    state: &'a mut WorkerState,
    root: &Path,
) -> ai_personas::neural::Result<&'a rusqlite::Connection> {
    if state.db_root.as_deref() != Some(root) {
        state.reset_for_root(root);
    }
    if state.db.is_none() {
        state.db = Some(open_readonly(root)?);
    }
    Ok(state.db.as_ref().unwrap())
}

fn fetch_edition(
    db: &rusqlite::Connection,
    edition: &str,
) -> ai_personas::neural::Result<CachedEdition> {
    let (id, rev) = parse_exact_handle(edition, "delivery")?;
    let mut stmt = db.prepare_cached(
        "SELECT v.rowid, v.digest, o.bytes, i.id, i.actor, i.work
         FROM versions v
         JOIN objects o ON o.digest = v.digest
         JOIN invocations i ON i.id = v.invocation AND i.state = 'accepted'
         WHERE v.kind = 'delivery' AND v.id = ?1 AND v.revision = ?2",
    )?;
    let (rowid, digest, raw, inv_id, actor, work): (i64, String, Vec<u8>, String, String, String) =
        stmt.query_row(rusqlite::params![id, rev], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .optional()?
        .ok_or_else(|| {
            ai_personas::neural::failure(format!(
                "Delivery {edition} has no accepted issuing decision."
            ))
        })?;
    if ai_personas::store::sha256_bytes(&raw) != digest {
        return Err(ai_personas::neural::failure(
            "retained object digest mismatch",
        ));
    }
    let body: Value = serde_json::from_slice(&raw)?;
    if body["owner"].as_str() != Some(actor.as_str())
        || body["work"].as_str() != Some(work.as_str())
    {
        return Err(ai_personas::neural::failure(
            "Delivery issuer differs from its accepted issuing decision.",
        ));
    }
    let members: BTreeSet<String> = body["artifacts"]
        .as_array()
        .ok_or_else(|| ai_personas::neural::failure("Delivery lacks its file list."))?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    Ok(CachedEdition {
        edition: edition.to_owned(),
        rowid,
        issuing_decision: format!("experience:{inv_id}@1"),
        members,
    })
}

fn fetch_provenance(
    db: &rusqlite::Connection,
    edition: &CachedEdition,
    reference: &str,
) -> ai_personas::neural::Result<ProvenanceSummary> {
    let (asset_id, asset_rev) = parse_exact_handle(reference, "asset")?;
    let mut asset_stmt = db.prepare_cached(
        "SELECT v.rowid, v.digest, o.bytes, i.id, i.actor
         FROM versions v
         JOIN objects o ON o.digest = v.digest
         JOIN invocations i ON i.id = v.invocation AND i.state = 'accepted'
         WHERE v.kind = 'asset' AND v.id = ?1 AND v.revision = ?2",
    )?;
    let (asset_rowid, digest, raw, inv_id, inv_actor): (i64, String, Vec<u8>, String, String) =
        asset_stmt
            .query_row(rusqlite::params![asset_id, asset_rev], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .optional()?
            .ok_or_else(|| {
                ai_personas::neural::failure(format!(
                    "Cannot verify the source of issued file {reference}"
                ))
            })?;
    if asset_rowid >= edition.rowid {
        return Err(ai_personas::neural::failure(format!(
            "The file {reference} was not committed before issue {}",
            edition.edition
        )));
    }
    if ai_personas::store::sha256_bytes(&raw) != digest {
        return Err(ai_personas::neural::failure(
            "retained object digest mismatch",
        ));
    }
    let body: Value = serde_json::from_slice(&raw)?;
    let path = body["path"]
        .as_str()
        .ok_or_else(|| ai_personas::neural::failure("Issued file has no recorded path."))?
        .to_owned();
    let blob = body["blob"]
        .as_str()
        .ok_or_else(|| ai_personas::neural::failure("Issued file has no content digest."))?
        .to_owned();

    let (content_revision, content_author, content_decision) = if body["organized_by"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        let mut found = None;
        for rev in (1..asset_rev).rev() {
            let row: Option<(String, Vec<u8>, String, String)> = asset_stmt
                .query_row(rusqlite::params![asset_id, rev], |r| {
                    Ok((r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?;
            let Some((p_digest, p_raw, p_inv, p_actor)) = row else {
                break;
            };
            if ai_personas::store::sha256_bytes(&p_raw) != p_digest {
                return Err(ai_personas::neural::failure(
                    "retained object digest mismatch",
                ));
            }
            let p_body: Value = serde_json::from_slice(&p_raw)?;
            if p_body["blob"].as_str() != Some(blob.as_str()) {
                return Err(ai_personas::neural::failure(format!(
                    "Cannot verify the source of issued file {reference}"
                )));
            }
            if !p_body["organized_by"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            {
                let author = p_body["last_content_author"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&p_actor)
                    .to_owned();
                found = Some((
                    format!("asset:{asset_id}@{rev}"),
                    author,
                    format!("experience:{p_inv}@1"),
                ));
                break;
            }
        }
        found.ok_or_else(|| {
            ai_personas::neural::failure(format!(
                "Cannot verify the source of issued file {reference}"
            ))
        })?
    } else {
        let author = body["last_content_author"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&inv_actor)
            .to_owned();
        (
            reference.to_owned(),
            author,
            format!("experience:{inv_id}@1"),
        )
    };

    let mut size_stmt = db.prepare_cached("SELECT length(bytes) FROM objects WHERE digest = ?1")?;
    let length: i64 = size_stmt
        .query_row([blob.as_str()], |r| r.get(0))
        .optional()?
        .ok_or_else(|| {
            ai_personas::neural::failure(format!(
                "Missing retained file bytes for {path} (object:{blob})"
            ))
        })?;
    let bytes: u64 = length.try_into()?;

    Ok(ProvenanceSummary {
        edition: edition.edition.clone(),
        issuing_decision: edition.issuing_decision.clone(),
        file: reference.to_owned(),
        path,
        content_revision,
        content_author,
        content_decision,
        bytes,
        sha256: blob,
    })
}

fn fetch_blob(db: &rusqlite::Connection, digest: &str) -> ai_personas::neural::Result<Arc<[u8]>> {
    let mut stmt = db.prepare_cached("SELECT bytes FROM objects WHERE digest = ?1")?;
    let raw: Vec<u8> = stmt
        .query_row([digest], |r| r.get(0))
        .optional()?
        .ok_or_else(|| {
            ai_personas::neural::failure(format!("Missing retained object: object:{digest}"))
        })?;
    if ai_personas::store::sha256_bytes(&raw) != digest {
        return Err(ai_personas::neural::failure(
            "retained object digest mismatch",
        ));
    }
    if ai_personas::neural::provider_evidence::historical_view(db, digest, &raw)?.is_some() {
        return Err(ai_personas::neural::failure(
            "Use asset.read to inspect the public metadata of this historical provider receipt",
        ));
    }
    Ok(Arc::from(raw))
}

fn fast_load(
    state: &mut WorkerState,
    job: &Job,
    cancelled: impl Fn() -> bool,
) -> ai_personas::neural::Result<(Identity, Content)> {
    if state.db_root.as_deref() != Some(job.root.as_path()) {
        state.reset_for_root(&job.root);
    }

    if state
        .edition
        .as_ref()
        .is_none_or(|e| e.edition != job.edition)
    {
        let db = ensure_db(state, &job.root)?;
        match fetch_edition(db, &job.edition) {
            Ok(ed) => state.edition = Some(ed),
            Err(e) => {
                state.db = None;
                return Err(e);
            }
        }
    }
    let is_member = state
        .edition
        .as_ref()
        .is_some_and(|e| e.members.contains(&job.reference));
    if !is_member {
        return Err(ai_personas::neural::failure(format!(
            "{} is not an issued file of {}",
            job.reference, job.edition
        )));
    }

    let prov_key = (job.edition.clone(), job.reference.clone());
    let source = if let Some(cached) = state.provenance.get_cloned(&prov_key) {
        cached
    } else {
        if state.db.is_none() {
            state.db = Some(open_readonly(&job.root)?);
        }
        let fetched = {
            let db = state.db.as_ref().unwrap();
            let ed = state.edition.as_ref().unwrap();
            fetch_provenance(db, ed, &job.reference)
        };
        match fetched {
            Ok(prov) => {
                state.provenance.insert(prov_key, prov.clone());
                prov
            }
            Err(e) => {
                state.db = None;
                return Err(e);
            }
        }
    };

    if source.path != job.file_path || source.sha256 != job.file_digest {
        return Err(ai_personas::neural::failure(
            "The file differs from the selection on the delivery desk.",
        ));
    }

    let limit = if job.force_hex {
        HEX_READ_LIMIT
    } else {
        SOURCE_LIMIT
    };
    if source.bytes > limit {
        return Err(ai_personas::neural::failure(
            "This file is too large for an inline preview.",
        ));
    }

    let blob_bytes = if let Some(cached) = state.blobs.get_cloned(&source.sha256) {
        cached
    } else {
        if cancelled() {
            return Err(ai_personas::neural::failure("Preview cancelled."));
        }
        let db = ensure_db(state, &job.root)?;
        match fetch_blob(db, &source.sha256) {
            Ok(arc) => {
                if (arc.len() as u64) <= SOURCE_LIMIT {
                    state
                        .blobs
                        .insert(source.sha256.clone(), Arc::clone(&arc), arc.len());
                }
                arc
            }
            Err(e) => {
                state.db = None;
                return Err(e);
            }
        }
    };

    if cancelled() {
        return Err(ai_personas::neural::failure("Preview cancelled."));
    }

    let (member, payload_bytes, payload_sha256) = match &job.member {
        Some(entry) => {
            let mkey = (source.sha256.clone(), entry.index, entry.crc);
            let (mbytes, mhash) = if let Some(cached) = state.members.get_cloned(&mkey) {
                cached
            } else {
                let extracted = entry.contents(&blob_bytes)?;
                let mhash = ai_personas::store::sha256_bytes(&extracted);
                let marc: Arc<[u8]> = Arc::from(extracted);
                if (marc.len() as u64) <= SOURCE_LIMIT {
                    state.members.insert(
                        mkey,
                        (Arc::clone(&marc), mhash.clone()),
                        marc.len(),
                    );
                }
                (marc, mhash)
            };
            (
                Some((entry.path.clone(), mbytes.len(), mhash.clone())),
                mbytes,
                mhash,
            )
        }
        None => (None, blob_bytes, source.sha256.clone()),
    };

    let paths = (!job.force_hex
        && matches!(job.kind, Kind::Markdown)
        && job.member.is_none()
        && payload_bytes.len() <= issued_document::LIMIT)
        .then(|| job.package_paths.as_deref())
        .flatten();

    let content = render(
        state,
        job,
        payload_bytes,
        &payload_sha256,
        paths,
        cancelled,
    )?;
    Ok((Identity { source, member }, content))
}

#[derive(Deserialize)]
struct CamLayerInfo {
    #[serde(default)]
    function: String,
    #[serde(default)]
    polarity: String,
    #[serde(default)]
    objects: usize,
    #[serde(default)]
    round_hits: Vec<(f64, usize)>,
}

#[derive(Deserialize)]
struct CamPlot {
    renderer: String,
    bounds: [[f64; 2]; 2],
    layers: Vec<CamLayerInfo>,
}

fn cam_layer_style(info: &CamLayerInfo, path: &str, excellon: bool) -> (&'static str, [u8; 3]) {
    if excellon {
        return ("Excellon Drill", [250, 251, 249]);
    }
    if !info.function.is_empty() {
        let parts: Vec<String> = info
            .function
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let kind = parts.first().map(String::as_str).unwrap_or("");
        let top = parts.iter().any(|s| s.as_str() == "top");
        let bot = parts.iter().any(|s| matches!(s.as_str(), "bot" | "bottom"));
        let inr = parts.iter().any(|s| matches!(s.as_str(), "inr" | "inner"));
        let x2 = match kind {
            "plated" | "nonplated" | "drill" | "drillmap" | "mixedplating" => {
                Some(("Drill", [250, 251, 249]))
            }
            "profile" | "outline" => Some(("Board Outline", [202, 218, 234])),
            "legend" | "silkscreen" if bot => Some(("Bottom Silk", [208, 224, 138])),
            "legend" | "silkscreen" if top => Some(("Top Silk", [242, 205, 105])),
            "legend" | "silkscreen" => Some(("Silkscreen", [242, 205, 105])),
            "paste" if top => Some(("Top Paste", [238, 122, 144])),
            "paste" if bot => Some(("Bottom Paste", [126, 176, 238])),
            "paste" => Some(("Solder Paste", [218, 152, 184])),
            "copper" if top => Some(("Top Copper", [245, 153, 101])),
            "copper" if bot => Some(("Bottom Copper", [92, 198, 221])),
            "copper" if inr => Some(("Inner Copper", [224, 188, 92])),
            "copper" => Some(("Copper", [245, 153, 101])),
            "soldermask" if top => Some(("Top Mask", [139, 204, 119])),
            "soldermask" if bot => Some(("Bottom Mask", [180, 149, 223])),
            "soldermask" => Some(("Soldermask", [139, 204, 119])),
            _ => None,
        };
        if let Some(style) = x2 {
            return style;
        }
    }

    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name.as_str(), ""), |(s, e)| (s, e));
    match ext {
        "drl" | "xln" | "exc" => return ("Excellon Drill", [250, 251, 249]),
        "gtl" => return ("Top Copper", [245, 153, 101]),
        "gbl" => return ("Bottom Copper", [92, 198, 221]),
        "gts" => return ("Top Mask", [139, 204, 119]),
        "gbs" => return ("Bottom Mask", [180, 149, 223]),
        "gto" => return ("Top Silk", [242, 205, 105]),
        "gbo" => return ("Bottom Silk", [208, 224, 138]),
        "gtp" => return ("Top Paste", [238, 122, 144]),
        "gbp" => return ("Bottom Paste", [126, 176, 238]),
        "gko" | "gml" | "gm1" | "gm2" | "gm3" => return ("Board Outline", [202, 218, 234]),
        _ if widgets::is_numbered_gerber_ext(ext) => {
            return ("Inner Copper", [224, 188, 92]);
        }
        _ => {}
    }

    #[derive(Clone, Copy)]
    enum Side {
        Top,
        Bottom,
        Inner,
    }
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_tok = |list: &[&str]| tokens.iter().any(|t| list.contains(t));
    let is_inner = |t: &str| {
        t == "inner"
            || t == "inr"
            || t.strip_prefix("in")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
            || t.strip_prefix("inner")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    };
    let is_layer_kw = |t: &str| {
        matches!(
            t,
            "cu" | "copper"
                | "mask"
                | "soldermask"
                | "silk"
                | "silks"
                | "silkscreen"
                | "legend"
                | "paste"
                | "solderpaste"
                | "overlay"
        )
    };
    let mut side = None;
    for pair in tokens.windows(2) {
        if is_layer_kw(pair[1]) {
            match pair[0] {
                "f" | "front" | "t" | "top" => {
                    side = Some(Side::Top);
                    break;
                }
                "b" | "back" | "bot" | "bottom" => {
                    side = Some(Side::Bottom);
                    break;
                }
                t if is_inner(t) => {
                    side = Some(Side::Inner);
                    break;
                }
                _ => {}
            }
        }
    }
    if side.is_none() {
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
            "cmp",
        ]) {
            Some(Side::Top)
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
            "sol",
        ]) {
            Some(Side::Bottom)
        } else if tokens.iter().any(|&t| is_inner(t)) {
            Some(Side::Inner)
        } else if stem.contains("bottom")
            || stem.contains("bstop")
            || stem.contains("bcream")
            || stem.contains("back")
        {
            Some(Side::Bottom)
        } else if stem.contains("front")
            || stem.contains("tstop")
            || stem.contains("tcream")
            || (stem.contains("top") && !stem.contains("stop"))
        {
            Some(Side::Top)
        } else {
            None
        };
    }

    if has_tok(&[
        "drl", "drill", "pth", "npth", "ncdrill", "excellon", "xln", "exc",
    ]) || stem.contains("drill")
        || stem.contains("npth")
        || (stem.contains("pth") && !stem.contains("depth"))
    {
        ("Drill", [250, 251, 249])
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
        "gm2",
        "gm3",
        "gko",
        "gml",
    ]) || stem.contains("edgecuts")
        || stem.contains("outline")
        || stem.contains("profile")
        || stem.contains("keepout")
    {
        ("Board Outline", [202, 218, 234])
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
        match side {
            Some(Side::Top) => ("Top Paste", [238, 122, 144]),
            Some(Side::Bottom) => ("Bottom Paste", [126, 176, 238]),
            _ => ("Solder Paste", [218, 152, 184]),
        }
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
        match side {
            Some(Side::Top) => ("Top Mask", [139, 204, 119]),
            Some(Side::Bottom) => ("Bottom Mask", [180, 149, 223]),
            _ => ("Soldermask", [139, 204, 119]),
        }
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
        match side {
            Some(Side::Top) => ("Top Silk", [242, 205, 105]),
            Some(Side::Bottom) => ("Bottom Silk", [208, 224, 138]),
            _ => ("Silkscreen", [242, 205, 105]),
        }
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
        match side {
            Some(Side::Top) => ("Top Copper", [245, 153, 101]),
            Some(Side::Bottom) => ("Bottom Copper", [92, 198, 221]),
            Some(Side::Inner) => ("Inner Copper", [224, 188, 92]),
            _ => ("Copper", [245, 153, 101]),
        }
    } else {
        ("Gerber Layer", [76, 209, 201])
    }
}

fn render_cam_layer(
    job: &Job,
    bytes: &[u8],
    excellon: bool,
    cancelled: &impl Fn() -> bool,
    cam_cancel: &artifacts::PreviewCancellation,
) -> Option<Content> {
    if cancelled() {
        return None;
    }
    let folder = tempfile::Builder::new()
        .prefix("studio-cam-preview-")
        .tempdir()
        .ok()?;
    std::fs::write(folder.path().join("0.cam"), bytes).ok()?;
    let inputs = serde_json::json!([{
        "path": job.path,
        "format": if excellon { "Excellon" } else { "Gerber" },
    }]);
    std::fs::write(
        folder.path().join("inputs.json"),
        serde_json::to_vec(&inputs).ok()?,
    )
    .ok()?;
    artifacts::cam_layers(folder.path(), cam_cancel).ok()?;
    if cancelled() {
        return None;
    }
    let parsed: CamPlot =
        serde_json::from_slice(&std::fs::read(folder.path().join("plots.json")).ok()?).ok()?;
    let info = parsed.layers.first()?;
    let [[l, b], [r, t]] = parsed.bounds;
    let (w, h) = (r - l, t - b);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><g transform="matrix(1 0 0 -1 {} {t})">"#,
        -l
    )
    .into_bytes();
    svg.extend_from_slice(&std::fs::read(folder.path().join("0.geometry")).ok()?);
    svg.extend_from_slice(b"</g></svg>");
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default()).ok()?;
    let max_side = f64::from(job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32);
    let scale = max_side / w.max(h);
    let pw = (w * scale).round().max(1.0) as u32;
    let ph = (h * scale).round().max(1.0) as u32;
    let mut pix = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        pw as f32 / tree.size().width(),
        ph as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut pix.as_mut());
    if cancelled() {
        return None;
    }
    let (role, fg) = cam_layer_style(info, &job.path, excellon);
    let bg = DARK_PCB_BG;
    let pixels = egui::ColorImage::new(
        [pw as usize, ph as usize],
        pix.data()
            .chunks_exact(4)
            .map(|px| {
                let a = f32::from(px[0]) / 255.0_f32;
                let inv = 1.0_f32 - a;
                Color32::from_rgb(
                    (f32::from(bg[0]) * inv + f32::from(fg[0]) * a).round() as u8,
                    (f32::from(bg[1]) * inv + f32::from(fg[1]) * a).round() as u8,
                    (f32::from(bg[2]) * inv + f32::from(fg[2]) * a).round() as u8,
                )
            })
            .collect(),
    );
    let drill_hits: usize = info.round_hits.iter().map(|(_, n)| *n).sum();
    let cam = CamMeta {
        excellon,
        function: info.function.clone(),
        role,
        negative: info.polarity == "Negative",
        tint: Color32::from_rgb(fg[0], fg[1], fg[2]),
        width_mm: w,
        height_mm: h,
        objects: info.objects,
        drill_hits,
        drill_tools: info.round_hits.len(),
    };
    let note = format!(
        "{} · Single-layer artwork in file coordinates (X right, Y up)",
        parsed.renderer
    );
    Some(Content::Image {
        pixels,
        note: Some(note),
        drawing: None,
        cam: Some(cam),
        source_text: None,
        source_meta: None,
    })
}

fn is_text_decodable(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return true;
    }
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    !body
        .iter()
        .take(4096)
        .any(|b| matches!(b, 0..=7 | 14..=26 | 28..=31 | 127))
}

fn studio_snapshot(
    state: &mut WorkerState,
    job: &Job,
    bytes: &Arc<[u8]>,
    sha256: &str,
) -> ai_personas::neural::Result<Content> {
    let name = Path::new(&job.path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("file")
        .to_owned();
    let key = (sha256.to_owned(), name.clone());
    if let Some((directory, path)) = state.studio_snapshots.get_cloned(&key) {
        if path.is_file() {
            return Ok(Content::Studio(directory, path, sha256.to_owned()));
        }
    }
    let directory = Arc::new(tempfile::tempdir()?);
    let path = directory.path().join(&name);
    std::fs::write(&path, bytes.as_ref())?;
    state
        .studio_snapshots
        .insert(key, (Arc::clone(&directory), path.clone()));
    Ok(Content::Studio(directory, path, sha256.to_owned()))
}

fn render_via_registry(
    job: &Job,
    bytes_arc: Arc<[u8]>,
    is_large_markdown: bool,
) -> ai_personas::neural::Result<Content> {
    let declared_mime = (!job.media.is_empty()).then_some(job.media.as_str());
    let probe = probe_bytes(&job.path, &bytes_arc, declared_mime);
    let profile = RenderProfile::InlineBounded {
        max_bytes: SOURCE_LIMIT,
    };
    let registry = RendererRegistry::standard();

    if job.force_hex || (bytes_arc.len() as u64) > SOURCE_LIMIT {
        let over_limit = (bytes_arc.len() as u64) > SOURCE_LIMIT;
        let offers = if over_limit {
            Vec::new()
        } else {
            registry.match_all(&probe, profile)
        };
        let has_source = !over_limit && is_text_decodable(&bytes_arc);
        let reason = over_limit.then(|| {
            format!(
                "File exceeds the {} rich-preview bound — showing paged byte / hex inspector.",
                size(SOURCE_LIMIT)
            )
        });
        return Ok(Content::Hex(HexData::from_arc(
            bytes_arc,
            reason,
            offers,
            has_source,
        )?));
    }

    if job.preferred_renderer.as_deref() == Some(BUILTIN_SOURCE_ID) {
        let offers = registry.match_all(&probe, profile);
        if let Some(text) = decode_text_bytes(&bytes_arc) {
            return Ok(Content::Text(TextDoc::new(
                text,
                bytes_arc.len(),
                offers,
                is_large_markdown,
            )));
        }
        return Ok(Content::Hex(HexData::from_arc(
            bytes_arc,
            Some("Binary or non-UTF-8 content — showing byte / hex inspector.".into()),
            offers,
            false,
        )?));
    }

    let input = RenderInput {
        path: None,
        display_name: job.path.clone(),
        probe,
        bytes: Some(Arc::clone(&bytes_arc)),
        allow_adjacent_resources: false,
    };
    if let Ok(mut outcome) =
        registry.render_with_fallback(&input, job.preferred_renderer.as_deref(), profile)
    {
        outcome.view.set_hosted_chrome(true);
        let has_text_source = is_text_decodable(&bytes_arc);
        return Ok(Content::Registry {
            outcome,
            has_text_source,
        });
    }

    // Graceful fallback when no registry renderer matches this file yet.
    if let Some(text) = decode_text_bytes(&bytes_arc) {
        return Ok(Content::Text(TextDoc::new(
            text,
            bytes_arc.len(),
            Vec::new(),
            is_large_markdown,
        )));
    }
    Ok(Content::Hex(HexData::from_arc(
        bytes_arc,
        Some("Binary or non-UTF-8 content — showing byte / hex inspector.".into()),
        Vec::new(),
        false,
    )?))
}

fn render(
    state: &mut WorkerState,
    job: &Job,
    bytes: Arc<[u8]>,
    sha256: &str,
    paths: Option<&BTreeMap<PathBuf, String>>,
    cancelled: impl Fn() -> bool,
) -> ai_personas::neural::Result<Content> {
    if job.force_hex || (bytes.len() as u64) > SOURCE_LIMIT {
        return render_via_registry(job, bytes, false);
    }
    let pdf_header = match job.kind {
        Kind::Other => ai_personas::pdf_preview::is_pdf(&bytes),
        Kind::Registry | Kind::Markdown | Kind::Html | Kind::Table(_) => bytes.starts_with(b"%PDF-"),
        _ => false,
    };
    let kind = if pdf_header {
        Kind::Pdf
    } else if job.member.is_some() && matches!(job.kind, Kind::Archive) {
        Kind::Other
    } else {
        job.kind
    };
    match kind {
        Kind::Pdf => {
            let max_side = job.ctx.input(|i| i.max_texture_side);
            let (image, count) = pdf::render(&bytes, job.page, max_side, cancelled)?;
            Ok(Content::Pdf(image, count))
        }
        Kind::Vector => {
            let (drawing, tree) =
                ai_personas::vector_preview::render_with_tree(&bytes, 1.5_f32, None)
                    .map_err(ai_personas::neural::failure)?;
            let pixmap = drawing.pixels;
            let (width, height) = (pixmap.width(), pixmap.height());
            let image = image::RgbaImage::from_raw(width, height, pixmap.take())
                .ok_or_else(|| ai_personas::neural::failure("Invalid SVG raster."))?;
            let max_side = job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32;
            let image = sized_thumbnail(image, max_side);
            let pixels = egui::ColorImage::from_rgba_premultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let omitted = drawing.omitted_external_images;
            let note = (omitted > 0).then(|| {
                format!(
                    "{} omitted from this standalone drawing.",
                    counted(omitted as u64, "external image", "external images")
                )
            });
            let source_text = decode_text_bytes(&bytes);
            let source_meta = source_text.as_ref().map(|t| TextMeta {
                bytes: bytes.len(),
                total_lines: t.lines().count(),
            });
            Ok(Content::Image {
                pixels,
                note,
                drawing: straight_paths::Drawing::inspect(&tree, &bytes),
                cam: None,
                source_text,
                source_meta,
            })
        }
        Kind::Raster => {
            let reader =
                || image::ImageReader::new(Cursor::new(bytes.as_ref())).with_guessed_format();
            let (w, h) = reader()?.into_dimensions()?;
            if u64::from(w) * u64::from(h) > RASTER_PIXELS {
                return Err(ai_personas::neural::failure(
                    "The image dimensions exceed the inline preview size.",
                ));
            }
            let reader = reader()?;
            let note = (reader.format() == Some(image::ImageFormat::Gif))
                .then(|| "First frame of the animation.".into());
            let max_side = job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32;
            let image = sized_thumbnail(reader.decode()?.to_rgba8(), max_side);
            Ok(Content::Image {
                pixels: egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                note,
                drawing: None,
                cam: None,
                source_text: None,
                source_meta: None,
            })
        }
        Kind::Cam(excellon) => {
            if let Some(content) =
                render_cam_layer(job, &bytes, excellon, &cancelled, &job.cam_cancel)
            {
                return Ok(content);
            }
            if cancelled() {
                return Err(ai_personas::neural::failure("Preview cancelled."));
            }
            studio_snapshot(state, job, &bytes, sha256)
        }
        Kind::Html => {
            let preview = html::Preview::read(&bytes)?;
            let source_text = decode_text_bytes(&bytes).unwrap_or_default();
            let meta = TextMeta {
                bytes: bytes.len(),
                total_lines: source_text.lines().count(),
            };
            Ok(Content::Html {
                preview,
                source_text,
                meta,
            })
        }
        Kind::Archive => Ok(Content::Archive(archive::Listing::read(&bytes)?)),
        Kind::Table(tsv) => {
            let text = match decode_text_bytes(&bytes) {
                Some(t) => t,
                None => return render_via_registry(job, bytes, false),
            };
            let meta = TextMeta {
                bytes: bytes.len(),
                total_lines: text.lines().count(),
            };
            let rows = data_view::delimited_rows(&text, tsv)?;
            Ok(Content::Table {
                rows,
                source_text: text,
                meta,
            })
        }
        Kind::Markdown => {
            if let Some(doc) = issued_document::Document::read(&bytes, &job.path, paths) {
                return Ok(Content::Document(doc));
            }
            // >64 KiB or complex Markdown routes through RendererRegistry / rich fallback,
            // never into a 65-line monochrome truncation cliff.
            render_via_registry(job, bytes, true)
        }
        Kind::Registry => render_via_registry(job, bytes, false),
        Kind::Other => studio_snapshot(state, job, &bytes, sha256),
    }
}

fn sized_thumbnail(image: image::RgbaImage, maximum: u32) -> image::RgbaImage {
    let (w, h) = image.dimensions();
    let longest = w.max(h);
    if longest <= maximum {
        return image;
    }
    let length = |n| ((u64::from(n) * u64::from(maximum)) / u64::from(longest)).max(1) as u32;
    image::imageops::thumbnail(&image, length(w), length(h))
}
