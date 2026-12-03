//! Jupyter Notebook (`.ipynb`) renderer plus first-class `RendererRegistry`
//! registrations for passive HTML documents and Office containers.
use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{data_view, design, document, html_view, theme};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use eframe::egui::{self, Align, Color32, CornerRadius, Rect, RichText, Stroke, Ui};
use serde_json::Value;
use std::collections::HashSet;
use std::io::Cursor;
use std::sync::Arc;

#[path = "../office_view.rs"]
#[allow(dead_code)]
mod office_view;

const CORAL: Color32 = Color32::from_rgb(232, 114, 108);
const MAX_NOTEBOOK_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OFFICE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CELLS: usize = 2_000;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 1600;
const NOTEBOOK_MAX_W: f32 = 980.0;
const STREAM_COLLAPSE_LINES: usize = 60;

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(NotebookRenderer::new()));
    reg.register(html_view::renderer());
    reg.register(Arc::new(OfficeRenderer::new()));
}

// ---------------------------------------------------------------------------
// Jupyter Notebook (`.ipynb`) Renderer (`builtin.notebook`)
// ---------------------------------------------------------------------------

pub struct NotebookRenderer {
    descriptor: RendererDescriptor,
}

impl NotebookRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.notebook",
                "Notebook",
                RendererGroup::Primary,
                94,
                Some(MAX_NOTEBOOK_BYTES),
                true,
                "Interactive Jupyter Notebook viewer with Markdown, syntax-highlighted code, inline plots, and tracebacks",
            ),
        }
    }
}

impl Default for NotebookRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for NotebookRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let fmt = probe.format_id.to_ascii_lowercase();
        let ext = probe.ext.to_ascii_lowercase();
        let mime = probe.declared_mime.to_ascii_lowercase();
        if matches!(
            fmt.as_str(),
            "ipynb" | "jupyter" | "jupyter-notebook" | "notebook"
        ) || ext == "ipynb"
            || mime.contains("ipynb")
            || probe.filename.to_ascii_lowercase().ends_with(".ipynb")
        {
            return Some(94);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_NOTEBOOK_BYTES)?;
        if truncated {
            return Err("Notebook exceeds the 32 MiB preview limit.".into());
        }
        let notebook = ParsedNotebook::parse(&text)?;
        Ok(Box::new(NotebookView::new(notebook)))
    }
}

// ---------------------------------------------------------------------------
// Notebook Data Model & JSON Parser
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellKind {
    Markdown,
    Code,
    Raw,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Stdout,
    Stderr,
}

struct NotebookImage {
    format_label: &'static str,
    orig_w: u32,
    orig_h: u32,
    pixels: Option<egui::ColorImage>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
}

enum CellOutput {
    Stream {
        kind: StreamKind,
        text: String,
    },
    Error {
        ename: String,
        evalue: String,
        traceback: Vec<String>,
    },
    Display {
        execution_count: Option<i64>,
        images: Vec<NotebookImage>,
        markdown: Option<String>,
        html: Option<html_view::PassiveFragment>,
        plain: Option<String>,
    },
}

impl CellOutput {
    fn is_error(&self) -> bool {
        matches!(self, Self::Error { .. })
    }

    fn matches_query(&self, q_lower: &str) -> bool {
        match self {
            Self::Stream { text, .. } => text.to_lowercase().contains(q_lower),
            Self::Error {
                ename,
                evalue,
                traceback,
            } => {
                ename.to_lowercase().contains(q_lower)
                    || evalue.to_lowercase().contains(q_lower)
                    || traceback.iter().any(|l| l.to_lowercase().contains(q_lower))
            }
            Self::Display {
                markdown,
                html,
                plain,
                ..
            } => {
                markdown
                    .as_deref()
                    .is_some_and(|m| m.to_lowercase().contains(q_lower))
                    || html
                        .as_ref()
                        .is_some_and(|h| h.count_matches(q_lower) > 0)
                    || plain
                        .as_deref()
                        .is_some_and(|t| t.to_lowercase().contains(q_lower))
            }
        }
    }
}

struct NotebookCell {
    index: usize,
    kind: CellKind,
    execution_count: Option<i64>,
    source: String,
    outputs: Vec<CellOutput>,
}

impl NotebookCell {
    fn has_error(&self) -> bool {
        self.outputs.iter().any(CellOutput::is_error)
    }

    fn matches_query(&self, q_lower: &str) -> bool {
        if q_lower.is_empty() {
            return true;
        }
        self.source.to_lowercase().contains(q_lower)
            || self.outputs.iter().any(|o| o.matches_query(q_lower))
    }
}

struct ParsedNotebook {
    nbformat: String,
    kernel_name: String,
    language: String,
    language_version: Option<String>,
    cells: Vec<NotebookCell>,
    truncated_cells: usize,
    markdown_count: usize,
    code_count: usize,
    raw_count: usize,
    with_outputs_count: usize,
}

impl ParsedNotebook {
    fn parse(source: &str) -> Result<Self, String> {
        let root: Value = serde_json::from_str(source.strip_prefix('\u{feff}').unwrap_or(source))
            .map_err(|e| format!("Invalid notebook JSON: {e}"))?;
        let obj = root
            .as_object()
            .ok_or_else(|| "Notebook root must be a JSON object.".to_owned())?;
        let nb_major = obj
            .get("nbformat")
            .and_then(Value::as_u64)
            .ok_or_else(|| "JSON document does not declare a numeric `nbformat` field.".to_owned())?;
        let nb_minor = obj
            .get("nbformat_minor")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let nbformat = format!("{nb_major}.{nb_minor}");

        // Support standard nbformat v4 `cells` as well as legacy v3 `worksheets[*].cells`.
        let raw_cells: Vec<&Value> = if let Some(arr) = obj.get("cells").and_then(Value::as_array) {
            arr.iter().collect()
        } else if let Some(sheets) = obj.get("worksheets").and_then(Value::as_array) {
            sheets
                .iter()
                .filter_map(|s| s.get("cells").and_then(Value::as_array))
                .flat_map(|c| c.iter())
                .collect()
        } else {
            return Err("Notebook JSON does not contain a `cells` array.".into());
        };

        let meta = obj.get("metadata").and_then(Value::as_object);
        let kernelspec = meta
            .and_then(|m| m.get("kernelspec"))
            .and_then(Value::as_object);
        let lang_info = meta
            .and_then(|m| m.get("language_info"))
            .and_then(Value::as_object);

        let kernel_name = kernelspec
            .and_then(|k| k.get("display_name").and_then(Value::as_str))
            .or_else(|| kernelspec.and_then(|k| k.get("name").and_then(Value::as_str)))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Kernel unspecified")
            .to_owned();

        let language = lang_info
            .and_then(|l| l.get("name").and_then(Value::as_str))
            .or_else(|| kernelspec.and_then(|k| k.get("language").and_then(Value::as_str)))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if kernel_name.to_ascii_lowercase().contains("python") {
                    "python".to_owned()
                } else {
                    "text".to_owned()
                }
            });

        let language_version = lang_info
            .and_then(|l| l.get("version").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let total_raw = raw_cells.len();
        let truncated_cells = total_raw.saturating_sub(MAX_CELLS);
        let mut cells = Vec::with_capacity(total_raw.min(MAX_CELLS));
        let mut markdown_count = 0_usize;
        let mut code_count = 0_usize;
        let mut raw_count = 0_usize;
        let mut with_outputs_count = 0_usize;

        for (idx, cell_val) in raw_cells.into_iter().take(MAX_CELLS).enumerate() {
            let Some(cell_obj) = cell_val.as_object() else {
                continue;
            };
            let cell_type = cell_obj
                .get("cell_type")
                .and_then(Value::as_str)
                .unwrap_or("raw");
            let mut source = cell_obj
                .get("source")
                .or_else(|| cell_obj.get("input"))
                .map(join_nb_strings)
                .unwrap_or_default();
            let kind = match cell_type {
                "markdown" => {
                    markdown_count += 1;
                    CellKind::Markdown
                }
                "heading" => {
                    // Legacy nbformat v3 heading cells map cleanly to Markdown headings.
                    let level = cell_obj
                        .get("level")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .clamp(1, 6) as usize;
                    source = format!("{} {}", "#".repeat(level), source.trim());
                    markdown_count += 1;
                    CellKind::Markdown
                }
                "code" => {
                    code_count += 1;
                    CellKind::Code
                }
                _ => {
                    raw_count += 1;
                    CellKind::Raw
                }
            };
            let execution_count = if kind == CellKind::Code {
                cell_obj
                    .get("execution_count")
                    .or_else(|| cell_obj.get("prompt_number"))
                    .and_then(Value::as_i64)
            } else {
                None
            };
            let outputs = if kind == CellKind::Code {
                parse_cell_outputs(cell_obj.get("outputs"))
            } else {
                Vec::new()
            };
            if !outputs.is_empty() {
                with_outputs_count += 1;
            }
            cells.push(NotebookCell {
                index: idx + 1,
                kind,
                execution_count,
                source,
                outputs,
            });
        }

        Ok(Self {
            nbformat,
            kernel_name,
            language,
            language_version,
            cells,
            truncated_cells,
            markdown_count,
            code_count,
            raw_count,
            with_outputs_count,
        })
    }

    fn all_code_source(&self) -> String {
        let mut out = String::new();
        for cell in &self.cells {
            if cell.kind == CellKind::Code && !cell.source.trim().is_empty() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                if let Some(n) = cell.execution_count {
                    out.push_str(&format!("# In[{n}]:\n"));
                } else {
                    out.push_str(&format!("# Cell {}:\n", cell.index));
                }
                out.push_str(&cell.source);
            }
        }
        out
    }
}

fn join_nb_strings(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                if let Some(s) = item.as_str() {
                    out.push_str(s);
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn parse_cell_outputs(outputs_val: Option<&Value>) -> Vec<CellOutput> {
    let Some(items) = outputs_val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut parsed: Vec<CellOutput> = Vec::new();
    for out_val in items {
        let Some(obj) = out_val.as_object() else {
            continue;
        };
        let output_type = obj
            .get("output_type")
            .and_then(Value::as_str)
            .unwrap_or("");
        match output_type {
            "stream" => {
                let kind = match obj.get("name").or_else(|| obj.get("stream")).and_then(Value::as_str) {
                    Some("stderr") => StreamKind::Stderr,
                    _ => StreamKind::Stdout,
                };
                let raw = obj.get("text").map(join_nb_strings).unwrap_or_default();
                let cleaned = strip_ansi(&raw);
                if cleaned.is_empty() {
                    continue;
                }
                // Coalesce consecutive streams of identical kind into one clean output plate.
                if let Some(CellOutput::Stream {
                    kind: prev_kind,
                    text: prev_text,
                }) = parsed.last_mut()
                {
                    if *prev_kind == kind {
                        prev_text.push_str(&cleaned);
                        continue;
                    }
                }
                parsed.push(CellOutput::Stream {
                    kind,
                    text: cleaned,
                });
            }
            "error" | "pyerr" => {
                let ename = strip_ansi(
                    obj.get("ename")
                        .and_then(Value::as_str)
                        .unwrap_or("Error"),
                );
                let evalue = strip_ansi(
                    obj.get("evalue")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                let mut traceback = Vec::new();
                if let Some(arr) = obj.get("traceback").and_then(Value::as_array) {
                    for line in arr {
                        if let Some(s) = line.as_str() {
                            let stripped = strip_ansi(s);
                            for sub in stripped.split('\n') {
                                traceback.push(sub.to_owned());
                            }
                        }
                    }
                }
                parsed.push(CellOutput::Error {
                    ename,
                    evalue,
                    traceback,
                });
            }
            "execute_result" | "display_data" | "pyout" => {
                let execution_count = obj
                    .get("execution_count")
                    .or_else(|| obj.get("prompt_number"))
                    .and_then(Value::as_i64);
                let data = obj.get("data").and_then(Value::as_object).unwrap_or(obj);
                let mut images = Vec::new();

                if let Some(png_val) = data.get("image/png").or_else(|| data.get("png")) {
                    let b64 = join_nb_strings(png_val);
                    if !b64.trim().is_empty() {
                        images.push(decode_raster_image(&b64, image::ImageFormat::Png, "PNG"));
                    }
                }
                if let Some(jpg_val) = data
                    .get("image/jpeg")
                    .or_else(|| data.get("image/jpg"))
                    .or_else(|| data.get("jpeg"))
                {
                    let b64 = join_nb_strings(jpg_val);
                    if !b64.trim().is_empty() {
                        images.push(decode_raster_image(&b64, image::ImageFormat::Jpeg, "JPEG"));
                    }
                }
                if let Some(svg_val) = data.get("image/svg+xml").or_else(|| data.get("svg")) {
                    let raw = join_nb_strings(svg_val);
                    if !raw.trim().is_empty() {
                        images.push(decode_svg_image(&raw));
                    }
                }

                let markdown = data
                    .get("text/markdown")
                    .map(join_nb_strings)
                    .filter(|s| !s.trim().is_empty());

                let html = data
                    .get("text/html")
                    .or_else(|| data.get("html"))
                    .map(join_nb_strings)
                    .filter(|s| !s.trim().is_empty())
                    .map(|raw| html_view::PassiveFragment::parse(&raw))
                    .filter(|frag| !frag.is_empty());

                let mut plain = data
                    .get("text/plain")
                    .or_else(|| data.get("text"))
                    .map(join_nb_strings)
                    .map(|s| strip_ansi(&s))
                    .filter(|s| !s.trim().is_empty());

                if plain.is_none() && images.is_empty() && markdown.is_none() && html.is_none() {
                    if let Some(json_val) = data.get("application/json") {
                        if let Ok(pretty) = serde_json::to_string_pretty(json_val) {
                            plain = Some(pretty);
                        }
                    }
                }

                if !images.is_empty() || markdown.is_some() || html.is_some() || plain.is_some() {
                    parsed.push(CellOutput::Display {
                        execution_count,
                        images,
                        markdown,
                        html,
                        plain,
                    });
                }
            }
            _ => {}
        }
    }
    parsed
}

fn decode_base64_payload(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    let payload = if let Some((_, after)) = trimmed.split_once(";base64,") {
        after
    } else {
        trimmed
    };
    let cleaned: Vec<u8> = payload
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.len() > MAX_IMAGE_BYTES * 2 {
        return Err("Embedded image exceeds the 16 MiB preview budget.".into());
    }
    let decoded = STANDARD
        .decode(&cleaned)
        .map_err(|e| format!("Invalid base64 image payload: {e}"))?;
    if decoded.len() > MAX_IMAGE_BYTES {
        return Err("Decoded image exceeds the 16 MiB preview budget.".into());
    }
    Ok(decoded)
}

fn decode_raster_image(
    b64: &str,
    format: image::ImageFormat,
    label: &'static str,
) -> NotebookImage {
    let result = (|| -> Result<(u32, u32, egui::ColorImage), String> {
        let bytes = decode_base64_payload(b64)?;
        let make_reader = || {
            let mut r = image::ImageReader::new(Cursor::new(&bytes));
            r.set_format(format);
            r.with_guessed_format().map_err(|e| e.to_string())
        };
        let (w, h) = make_reader()?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
            return Err(format!("{w} × {h} px exceeds the inline image pixel budget."));
        }
        let decoded = make_reader()?.decode().map_err(|e| e.to_string())?;
        let display = if w.max(h) > MAX_IMAGE_SIDE {
            decoded.thumbnail(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE)
        } else {
            decoded
        }
        .into_rgba8();
        let img = egui::ColorImage::from_rgba_unmultiplied(
            [display.width() as usize, display.height() as usize],
            display.as_raw(),
        );
        Ok((w, h, img))
    })();
    match result {
        Ok((orig_w, orig_h, pixels)) => NotebookImage {
            format_label: label,
            orig_w,
            orig_h,
            pixels: Some(pixels),
            texture: None,
            error: None,
        },
        Err(err) => NotebookImage {
            format_label: label,
            orig_w: 0,
            orig_h: 0,
            pixels: None,
            texture: None,
            error: Some(err),
        },
    }
}

fn decode_svg_image(raw: &str) -> NotebookImage {
    let result = (|| -> Result<(u32, u32, egui::ColorImage), String> {
        let trimmed = raw.trim();
        let owned_bytes: Vec<u8>;
        let svg_bytes: &[u8] = if trimmed.starts_with('<') {
            trimmed.as_bytes()
        } else {
            owned_bytes = decode_base64_payload(trimmed)?;
            &owned_bytes
        };
        let preview = ai_personas::vector_preview::render(svg_bytes, 2.0_f32, None)?;
        let pixmap = preview.pixels;
        let (w, h) = (pixmap.width(), pixmap.height());
        let img = egui::ColorImage::from_rgba_premultiplied(
            [w as usize, h as usize],
            pixmap.data(),
        );
        Ok((w, h, img))
    })();
    match result {
        Ok((orig_w, orig_h, pixels)) => NotebookImage {
            format_label: "SVG",
            orig_w,
            orig_h,
            pixels: Some(pixels),
            texture: None,
            error: None,
        },
        Err(err) => NotebookImage {
            format_label: "SVG",
            orig_w: 0,
            orig_h: 0,
            pixels: None,
            texture: None,
            error: Some(err),
        },
    }
}

/// Strip ANSI CSI/OSC/ESC terminal control sequences and normalize `\r\n` / `\r`
/// carriage-return overwrites cleanly for notebook streams and tracebacks.
fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut cleaned = String::with_capacity(len);
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b == 0x1B {
            i += 1;
            if i >= len {
                break;
            }
            match bytes[i] {
                b'[' => {
                    // CSI: ESC [ <params 0x30..=0x3F>* <interm 0x20..=0x2F>* <final 0x40..=0x7E>
                    i += 1;
                    while i < len && !(0x40..=0x7E).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < len {
                        i += 1;
                    }
                }
                b']' => {
                    // OSC: ESC ] ... (BEL | ESC \)
                    i += 1;
                    while i < len {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1B && bytes.get(i + 1) == Some(&b'\\') {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'(' | b')' | b'*' | b'+' => {
                    // Character set selection (ESC ( B)
                    i = (i + 2).min(len);
                }
                _ => {
                    // Single-byte ESC sequence
                    i += 1;
                }
            }
            continue;
        }
        if b == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                cleaned.push('\n');
                i += 2;
            } else {
                // Carriage return overwrite (e.g. tqdm progress bars): drop current line content.
                if let Some(last_nl) = cleaned.rfind('\n') {
                    cleaned.truncate(last_nl + 1);
                } else {
                    cleaned.clear();
                }
                i += 1;
            }
            continue;
        }
        if b < 128 {
            cleaned.push(b as char);
            i += 1;
        } else if let Some(ch) = input[i..].chars().next() {
            cleaned.push(ch);
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    cleaned
}

// ---------------------------------------------------------------------------
// Notebook Interactive `RenderedView`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellFilter {
    All,
    Code,
    Markdown,
    WithOutputs,
}

struct NotebookView {
    nb: ParsedNotebook,
    filter: CellFilter,
    outputs_expanded: bool,
    cell_output_overrides: HashSet<usize>,
    expanded_long_streams: HashSet<(usize, usize)>,
    wrap_code: bool,
    search_query: String,
}

impl NotebookView {
    fn new(nb: ParsedNotebook) -> Self {
        Self {
            nb,
            filter: CellFilter::All,
            outputs_expanded: true,
            cell_output_overrides: HashSet::new(),
            expanded_long_streams: HashSet::new(),
            wrap_code: false,
            search_query: String::new(),
        }
    }

    fn toggle_cell_output(&mut self, cell_idx: usize) {
        if !self.cell_output_overrides.remove(&cell_idx) {
            self.cell_output_overrides.insert(cell_idx);
        }
    }
}

impl RenderedView for NotebookView {
    fn renderer_id(&self) -> &str {
        "builtin.notebook"
    }

    fn label(&self) -> &str {
        "Notebook"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: true,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(query) => {
                self.search_query = query;
            }
            ViewCommand::Copy => {
                ctx.copy_text(self.nb.all_code_source());
            }
            ViewCommand::ToggleWrap => {
                self.wrap_code = !self.wrap_code;
            }
            ViewCommand::ResetZoom => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![
            MetadataChip::tinted(self.nb.kernel_name.clone(), theme::BLUE),
            MetadataChip::tinted(document::language_label(&self.nb.language), theme::ACCENT),
            MetadataChip::plain(format!("nbformat {}", self.nb.nbformat)),
            MetadataChip::plain(format!(
                "{} cells · {} code · {} md",
                self.nb.cells.len(),
                self.nb.code_count,
                self.nb.markdown_count
            )),
        ];
        if self.nb.raw_count > 0 {
            chips.push(MetadataChip::plain(format!("{} raw", self.nb.raw_count)));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let lang_badge = document::language_label(&self.nb.language);
        let lang_text = if let Some(ver) = &self.nb.language_version {
            format!("{lang_badge} {ver}")
        } else {
            lang_badge
        };

        // Top summary & controls strip
        let top_bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                let bar_w = ui.available_width().max(1.0_f32);
                ui.vertical(|ui| {
                    ui.set_width(bar_w);

                    // Row 1: Kernel, Language, nbformat, cell breakdown + global actions
                    let nb_format_label = format!("nb {}", self.nb.nbformat);
                    let mut stats = format!(
                        "{} cells · {} code · {} md",
                        self.nb.cells.len(),
                        self.nb.code_count,
                        self.nb.markdown_count
                    );
                    if self.nb.raw_count > 0 {
                        stats.push_str(&format!(" · {} raw", self.nb.raw_count));
                    }
                    render_header_strip(
                        ui,
                        bar_w,
                        720.0_f32,
                        24.0_f32,
                        |ui| {
                            tinted_pill(ui, &self.nb.kernel_name, theme::BLUE, p);
                            tinted_pill(ui, &lang_text, p.accent, p);
                            neutral_pill(ui, &nb_format_label, p.muted, p);
                            neutral_pill(ui, &stats, p.muted, p);
                        },
                        |ui| {
                            let copy_all_id = ui.id().with("nb-copy-all-code");
                            copy_button_with_feedback(
                                ui,
                                copy_all_id,
                                "Copy code",
                                "Copy all code cells in notebook order",
                                || self.nb.all_code_source(),
                            );
                            let wrap_label = RichText::new("Wrap")
                                .size(theme::SMALL_TEXT)
                                .color(if self.wrap_code { p.ink(p.accent) } else { p.text });
                            if ui
                                .add(egui::Button::new(wrap_label).small().selected(self.wrap_code))
                                .on_hover_text("Toggle soft line wrapping in code cells")
                                .clicked()
                            {
                                self.wrap_code = !self.wrap_code;
                            }
                            if self.nb.with_outputs_count > 0 {
                                let toggle_text = if self.outputs_expanded {
                                    "Collapse outputs"
                                } else {
                                    "Expand outputs"
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(toggle_text).size(theme::SMALL_TEXT),
                                        )
                                        .small(),
                                    )
                                    .on_hover_text("Expand or collapse outputs for all code cells")
                                    .clicked()
                                {
                                    self.outputs_expanded = !self.outputs_expanded;
                                    self.cell_output_overrides.clear();
                                }
                            }
                        },
                    );

                    ui.add_space(4.0_f32);

                    // Row 2: Cell filter pills + inline Find
                    let filter_items = [
                        (CellFilter::All, format!("All ({})", self.nb.cells.len())),
                        (CellFilter::Code, format!("Code ({})", self.nb.code_count)),
                        (
                            CellFilter::Markdown,
                            format!("Markdown ({})", self.nb.markdown_count),
                        ),
                        (
                            CellFilter::WithOutputs,
                            format!("With outputs ({})", self.nb.with_outputs_count),
                        ),
                    ];
                    let find_w = if bar_w >= 580.0_f32 {
                        190.0_f32
                    } else {
                        (bar_w - 36.0_f32).clamp(110.0_f32, 220.0_f32)
                    };
                    render_header_strip(
                        ui,
                        bar_w,
                        580.0_f32,
                        28.0_f32,
                        |ui| {
                            for (kind, label) in filter_items {
                                let active = self.filter == kind;
                                let txt = RichText::new(label)
                                    .size(theme::SMALL_TEXT)
                                    .color(if active { p.ink(p.accent) } else { p.text });
                                if ui.add(egui::Button::new(txt).small().selected(active)).clicked() {
                                    self.filter = kind;
                                }
                            }
                        },
                        |ui| {
                            if !self.search_query.is_empty()
                                && ui.small_button("×").on_hover_text("Clear search").clicked()
                            {
                                self.search_query.clear();
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut self.search_query)
                                    .desired_width(find_w)
                                    .hint_text("Find in cells & outputs…"),
                            );
                        },
                    );
                });
            });
        design::specimen_card_chrome(ui.painter(), top_bar.response.rect, 6.0_f32, None, p, dark);

        ui.add_space(6.0_f32);

        if self.nb.truncated_cells > 0 {
            ui.label(
                RichText::new(format!(
                    "Showing the first {MAX_CELLS} cells ({} additional cells omitted from preview).",
                    self.nb.truncated_cells
                ))
                .size(theme::SMALL_TEXT)
                .color(p.ink(p.amber)),
            );
            ui.add_space(4.0_f32);
        }

        let q_lower = self.search_query.trim().to_lowercase();
        let visible_indices: Vec<usize> = self
            .nb
            .cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| {
                let kind_ok = match self.filter {
                    CellFilter::All => true,
                    CellFilter::Code => cell.kind == CellKind::Code,
                    CellFilter::Markdown => cell.kind == CellKind::Markdown,
                    CellFilter::WithOutputs => !cell.outputs.is_empty(),
                };
                kind_ok && cell.matches_query(&q_lower)
            })
            .map(|(i, _)| i)
            .collect();

        if !q_lower.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let tone = if visible_indices.is_empty() {
                    p.muted
                } else {
                    p.ink(p.amber)
                };
                neutral_pill(
                    ui,
                    &format!(
                        "{} matching {}",
                        visible_indices.len(),
                        if visible_indices.len() == 1 {
                            "cell"
                        } else {
                            "cells"
                        }
                    ),
                    tone,
                    p,
                );
            });
            ui.add_space(4.0_f32);
        }

        if visible_indices.is_empty() {
            render_notebook_notice(
                ui,
                if self.nb.cells.is_empty() {
                    "EMPTY"
                } else {
                    "FILTERED"
                },
                p.muted,
                if self.nb.cells.is_empty() {
                    "Empty notebook"
                } else {
                    "No cells match the active filter"
                },
                if self.nb.cells.is_empty() {
                    "This notebook contains no cells."
                } else {
                    "Switch back to All or clear the search query to see every cell."
                },
            );
            return;
        }

        let wrap = self.wrap_code;
        let lang = self.nb.language.clone();
        let lang_pill_text = document::language_label(&lang);
        let outputs_expanded = self.outputs_expanded;
        let cell_output_overrides = &self.cell_output_overrides;
        let cells = &mut self.nb.cells;
        let expanded_long_streams = &mut self.expanded_long_streams;
        let mut toggle_output_cell: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt(("notebook-scroll", self.filter as u8, &q_lower))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let outer_rect = ui.available_rect_before_wrap();
                let avail = outer_rect.width().max(1.0_f32);
                let col_w = avail.min(NOTEBOOK_MAX_W);
                let pad_x = ((avail - col_w) * 0.5_f32).max(0.0_f32);
                // Card Frame horizontal chrome: 14px inner margin + 1px stroke on each side (30px).
                let inner_w = (col_w - 30.0_f32).max(1.0_f32);
                let col_rect = Rect::from_min_max(
                    egui::pos2(outer_rect.left() + pad_x, outer_rect.top()),
                    egui::pos2(
                        outer_rect.left() + pad_x + col_w,
                        outer_rect.bottom().max(outer_rect.top()),
                    ),
                );

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(col_rect)
                        .layout(egui::Layout::top_down(Align::Min)),
                    |ui| {
                        ui.set_width(col_w);
                        for cell_idx in visible_indices {
                            let overridden = cell_output_overrides.contains(&cell_idx);
                            let output_open = if outputs_expanded {
                                !overridden
                            } else {
                                overridden
                            };
                            let cell = &mut cells[cell_idx];
                            let has_err = cell.has_error();
                            let accent = match cell.kind {
                                CellKind::Code if has_err => Some(CORAL),
                                CellKind::Code => Some(theme::BLUE),
                                CellKind::Markdown => None,
                                CellKind::Raw => None,
                            };

                            let card = egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8)
                                .inner_margin(egui::Margin::symmetric(14, 11))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(inner_w);
                                        match cell.kind {
                                            CellKind::Markdown => {
                                                let idx_label = format!("#{}", cell.index);
                                                let cell_index = cell.index;
                                                render_header_strip(
                                                    ui,
                                                    inner_w,
                                                    240.0_f32,
                                                    24.0_f32,
                                                    |ui| {
                                                        tinted_pill(ui, "MD", theme::GREEN, p);
                                                        neutral_pill(ui, &idx_label, p.muted, p);
                                                        if !q_lower.is_empty() {
                                                            tinted_pill(ui, "Match", p.amber, p);
                                                        }
                                                    },
                                                    |ui| {
                                                        let copy_id = ui
                                                            .id()
                                                            .with(("nb-copy-md", cell_index));
                                                        copy_button_with_feedback(
                                                            ui,
                                                            copy_id,
                                                            "Copy",
                                                            "Copy Markdown cell source",
                                                            || cell.source.clone(),
                                                        );
                                                    },
                                                );
                                                ui.add_space(1.0_f32);
                                                design::divider_h(ui);
                                                ui.add_space(3.0_f32);
                                                if cell.source.trim().is_empty() {
                                                    ui.label(
                                                        RichText::new("(Empty Markdown cell)")
                                                            .size(theme::SMALL_TEXT)
                                                            .italics()
                                                            .color(p.muted),
                                                    );
                                                } else {
                                                    document::markdown(ui, &cell.source);
                                                }
                                            }
                                            CellKind::Code => {
                                                let exec_label = match cell.execution_count {
                                                    Some(n) => format!("[In {n}]"),
                                                    None => "[ ]".to_owned(),
                                                };
                                                let line_count = cell
                                                    .source
                                                    .strip_suffix('\n')
                                                    .unwrap_or(&cell.source)
                                                    .split('\n')
                                                    .count()
                                                    .max(1);
                                                let lines_label = format!(
                                                    "{line_count} {}",
                                                    if line_count == 1 { "line" } else { "lines" }
                                                );
                                                let output_count = cell.outputs.len();
                                                let outputs_label = format!(
                                                    "{output_count} {}",
                                                    if output_count == 1 {
                                                        "output"
                                                    } else {
                                                        "outputs"
                                                    }
                                                );
                                                let has_exec = cell.execution_count.is_some();
                                                let cell_index = cell.index;
                                                render_header_strip(
                                                    ui,
                                                    inner_w,
                                                    500.0_f32,
                                                    24.0_f32,
                                                    |ui| {
                                                        if has_exec {
                                                            tinted_pill(
                                                                ui,
                                                                &exec_label,
                                                                theme::BLUE,
                                                                p,
                                                            );
                                                        } else {
                                                            neutral_pill(
                                                                ui,
                                                                &exec_label,
                                                                p.muted,
                                                                p,
                                                            );
                                                        }
                                                        tinted_pill(
                                                            ui,
                                                            &lang_pill_text,
                                                            p.accent,
                                                            p,
                                                        );
                                                        neutral_pill(ui, &lines_label, p.muted, p);
                                                        if has_err {
                                                            tinted_pill(ui, "ERROR", CORAL, p);
                                                        } else if output_count > 0 {
                                                            neutral_pill(
                                                                ui,
                                                                &outputs_label,
                                                                p.muted,
                                                                p,
                                                            );
                                                        }
                                                        if !q_lower.is_empty() {
                                                            tinted_pill(ui, "Match", p.amber, p);
                                                        }
                                                    },
                                                    |ui| {
                                                        let copy_id = ui
                                                            .id()
                                                            .with(("nb-copy-code", cell_index));
                                                        copy_button_with_feedback(
                                                            ui,
                                                            copy_id,
                                                            "Copy",
                                                            "Copy code cell",
                                                            || cell.source.clone(),
                                                        );
                                                        if output_count > 0 {
                                                            let lbl = if output_open {
                                                                "Hide output"
                                                            } else {
                                                                "Show output"
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(lbl).size(
                                                                            theme::SMALL_TEXT,
                                                                        ),
                                                                    )
                                                                    .small(),
                                                                )
                                                                .clicked()
                                                            {
                                                                toggle_output_cell =
                                                                    Some(cell_idx);
                                                            }
                                                        }
                                                    },
                                                );
                                                ui.add_space(1.0_f32);
                                                design::divider_h(ui);
                                                ui.add_space(3.0_f32);
                                                // Framed code block with syntax highlighting & line numbers
                                                egui::Frame::new()
                                                    .fill(p.field)
                                                    .stroke(Stroke::new(1.0_f32, p.hairline))
                                                    .corner_radius(6)
                                                    .inner_margin(0)
                                                    .show(ui, |ui| {
                                                        let code_w =
                                                            ui.available_width().max(1.0_f32);
                                                        ui.vertical(|ui| {
                                                            ui.set_width(code_w);
                                                            if cell.source.is_empty() {
                                                                egui::Frame::NONE
                                                                    .inner_margin(
                                                                        egui::Margin::symmetric(
                                                                            10, 8,
                                                                        ),
                                                                    )
                                                                    .show(ui, |ui| {
                                                                        ui.label(
                                                                            RichText::new(
                                                                                "(Empty code cell)",
                                                                            )
                                                                            .size(theme::SMALL_TEXT)
                                                                            .italics()
                                                                            .color(p.muted),
                                                                        );
                                                                    });
                                                            } else if wrap {
                                                                document::code_view(
                                                                    ui,
                                                                    &cell.source,
                                                                    &lang,
                                                                    true,
                                                                    1,
                                                                );
                                                            } else {
                                                                egui::ScrollArea::horizontal()
                                                                    .id_salt((
                                                                        "nb-code",
                                                                        cell.index,
                                                                    ))
                                                                    .auto_shrink([false, true])
                                                                    .show(ui, |ui| {
                                                                        document::code_view(
                                                                            ui,
                                                                            &cell.source,
                                                                            &lang,
                                                                            false,
                                                                            1,
                                                                        );
                                                                    });
                                                            }
                                                        });
                                                    });

                                                // Cell outputs
                                                if !cell.outputs.is_empty() && output_open {
                                                    ui.add_space(8.0_f32);
                                                    for (out_idx, output) in
                                                        cell.outputs.iter_mut().enumerate()
                                                    {
                                                        if out_idx > 0 {
                                                            ui.add_space(6.0_f32);
                                                        }
                                                        render_cell_output(
                                                            ui,
                                                            cell.index,
                                                            out_idx,
                                                            output,
                                                            &q_lower,
                                                            expanded_long_streams,
                                                            p,
                                                            dark,
                                                        );
                                                    }
                                                }
                                            }
                                            CellKind::Raw => {
                                                let idx_label = format!("#{}", cell.index);
                                                let cell_index = cell.index;
                                                render_header_strip(
                                                    ui,
                                                    inner_w,
                                                    240.0_f32,
                                                    24.0_f32,
                                                    |ui| {
                                                        neutral_pill(ui, "RAW", p.muted, p);
                                                        neutral_pill(ui, &idx_label, p.muted, p);
                                                        if !q_lower.is_empty() {
                                                            tinted_pill(ui, "Match", p.amber, p);
                                                        }
                                                    },
                                                    |ui| {
                                                        let copy_id = ui
                                                            .id()
                                                            .with(("nb-copy-raw", cell_index));
                                                        copy_button_with_feedback(
                                                            ui,
                                                            copy_id,
                                                            "Copy",
                                                            "Copy raw cell",
                                                            || cell.source.clone(),
                                                        );
                                                    },
                                                );
                                                ui.add_space(1.0_f32);
                                                design::divider_h(ui);
                                                ui.add_space(3.0_f32);
                                                egui::Frame::new()
                                                    .fill(p.field)
                                                    .stroke(Stroke::new(1.0_f32, p.hairline))
                                                    .corner_radius(6)
                                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                                    .show(ui, |ui| {
                                                        let raw_w =
                                                            ui.available_width().max(1.0_f32);
                                                        ui.vertical(|ui| {
                                                            ui.set_width(raw_w);
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(&cell.source)
                                                                        .monospace()
                                                                        .size(13.0_f32)
                                                                        .color(p.text),
                                                                )
                                                                .wrap()
                                                                .selectable(true),
                                                            );
                                                        });
                                                    });
                                            }
                                        }
                                    });
                                });
                            design::specimen_card_chrome(
                                ui.painter(),
                                card.response.rect,
                                8.0_f32,
                                accent,
                                p,
                                dark,
                            );
                            ui.add_space(8.0_f32);
                        }
                        ui.add_space(6.0_f32);
                    },
                );
            });

        if let Some(cell_idx) = toggle_output_cell {
            self.toggle_cell_output(cell_idx);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_cell_output(
    ui: &mut Ui,
    cell_index: usize,
    out_idx: usize,
    output: &mut CellOutput,
    q_lower: &str,
    expanded_streams: &mut HashSet<(usize, usize)>,
    p: theme::Palette,
    dark: bool,
) {
    match output {
        CellOutput::Stream { kind, text } => {
            let is_err = *kind == StreamKind::Stderr;
            let fill = if is_err {
                p.field.lerp_to_gamma(CORAL, if dark { 0.14 } else { 0.08 })
            } else {
                p.plinth
            };
            let stroke = if is_err {
                CORAL.gamma_multiply(0.48)
            } else {
                p.hairline
            };
            let trimmed = text.trim_end_matches('\n');
            let lines: Vec<&str> = trimmed.split('\n').collect();
            let key = (cell_index, out_idx);
            let is_long = lines.len() > STREAM_COLLAPSE_LINES;
            let expanded = !is_long || expanded_streams.contains(&key);

            let line_count = lines.len();
            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, stroke))
                .corner_radius(5)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    let out_w = ui.available_width().max(1.0_f32);
                    ui.vertical(|ui| {
                        ui.set_width(out_w);
                        render_header_strip(
                            ui,
                            out_w,
                            240.0_f32,
                            22.0_f32,
                            |ui| {
                                if is_err {
                                    tinted_pill(ui, "STDERR", CORAL, p);
                                } else {
                                    neutral_pill(ui, "STDOUT", p.muted, p);
                                }
                                if is_long {
                                    ui.label(
                                        RichText::new(format!("{line_count} lines"))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                }
                            },
                            |ui| {
                                let copy_id =
                                    ui.id().with(("nb-copy-stream", cell_index, out_idx));
                                copy_button_with_feedback(
                                    ui,
                                    copy_id,
                                    "Copy",
                                    "Copy stream output",
                                    || trimmed.to_owned(),
                                );
                            },
                        );
                        design::divider_h(ui);
                        ui.add_space(1.0_f32);
                        let fg = if is_err {
                            p.ink_on(CORAL.lerp_to_gamma(p.text, 0.35), fill)
                        } else {
                            p.ink_on(p.text, fill)
                        };
                        let shown = if expanded {
                            trimmed.to_owned()
                        } else {
                            lines[..STREAM_COLLAPSE_LINES].join("\n")
                        };
                        egui::ScrollArea::horizontal()
                            .id_salt(("nb-stream", cell_index, out_idx))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(shown)
                                            .monospace()
                                            .size(12.5_f32)
                                            .color(fg),
                                    )
                                    .selectable(true)
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            });
                        if is_long {
                            ui.add_space(4.0_f32);
                            let lbl = if expanded {
                                "Collapse output".to_owned()
                            } else {
                                format!(
                                    "Show all {line_count} lines (+{} hidden)",
                                    line_count - STREAM_COLLAPSE_LINES
                                )
                            };
                            if ui.small_button(lbl).clicked() {
                                if expanded {
                                    expanded_streams.remove(&key);
                                } else {
                                    expanded_streams.insert(key);
                                }
                            }
                        }
                    });
                });
        }
        CellOutput::Error {
            ename,
            evalue,
            traceback,
        } => {
            let fill = p.panel.lerp_to_gamma(CORAL, if dark { 0.13 } else { 0.07 });
            let stroke = CORAL.gamma_multiply(if dark { 0.55 } else { 0.50 });
            let card = egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, stroke))
                .corner_radius(CornerRadius {
                    nw: 2,
                    sw: 2,
                    ne: 6,
                    se: 6,
                })
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 11,
                    top: 8,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    let err_w = ui.available_width().max(1.0_f32);
                    ui.vertical(|ui| {
                        ui.set_width(err_w);
                        let headline = if evalue.is_empty() {
                            ename.clone()
                        } else {
                            format!("{ename}: {evalue}")
                        };
                        render_header_strip(
                            ui,
                            err_w,
                            260.0_f32,
                            24.0_f32,
                            |ui| {
                                tinted_pill(ui, "TRACEBACK", CORAL, p);
                            },
                            |ui| {
                                let copy_id =
                                    ui.id().with(("nb-copy-err", cell_index, out_idx));
                                copy_button_with_feedback(
                                    ui,
                                    copy_id,
                                    "Copy traceback",
                                    "Copy ANSI-stripped traceback",
                                    || {
                                        if traceback.is_empty() {
                                            headline.clone()
                                        } else {
                                            traceback.join("\n")
                                        }
                                    },
                                );
                            },
                        );
                        design::divider_h(ui);
                        ui.add_space(2.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&headline)
                                    .monospace()
                                    .strong()
                                    .size(13.5_f32)
                                    .color(p.ink_on(CORAL, fill)),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        if !traceback.is_empty() {
                            ui.add_space(4.0_f32);
                            egui::CollapsingHeader::new(
                                RichText::new(format!("Traceback ({} lines)", traceback.len()))
                                    .size(theme::SMALL_TEXT)
                                    .color(p.ink_on(p.text, fill)),
                            )
                            .id_salt(("nb-tb", cell_index, out_idx))
                            .default_open(traceback.len() <= 14)
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .fill(p.plinth)
                                    .stroke(Stroke::new(0.75_f32, p.hairline))
                                    .corner_radius(5)
                                    .inner_margin(egui::Margin::symmetric(9, 7))
                                    .show(ui, |ui| {
                                        let tb_w = ui.available_width().max(1.0_f32);
                                        ui.vertical(|ui| {
                                            ui.set_width(tb_w);
                                            egui::ScrollArea::horizontal()
                                                .id_salt(("nb-tb-scroll", cell_index, out_idx))
                                                .auto_shrink([false, true])
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(traceback.join("\n"))
                                                                .monospace()
                                                                .size(12.0_f32)
                                                                .color(p.text),
                                                        )
                                                        .selectable(true)
                                                        .wrap_mode(egui::TextWrapMode::Extend),
                                                    );
                                                });
                                        });
                                    });
                            });
                        }
                    });
                });
            let r = card.response.rect;
            let rail = Rect::from_min_max(
                r.min,
                egui::pos2((r.left() + 3.0_f32).min(r.right()), r.bottom()),
            );
            ui.painter()
                .rect_filled(rail, CornerRadius::same(2), CORAL);
        }
        CellOutput::Display {
            execution_count,
            images,
            markdown,
            html,
            plain,
        } => {
            let disp_w = ui.available_width().max(1.0_f32);
            ui.vertical(|ui| {
                ui.set_width(disp_w);
                if let Some(n) = execution_count {
                    ui.horizontal(|ui| {
                        tinted_pill(ui, &format!("[Out {n}]"), theme::GREEN, p);
                    });
                    ui.add_space(4.0_f32);
                }

                let mut rendered_rich = false;

                // 1. Cached inline images (PNG, JPEG, SVG)
                for (img_idx, img) in images.iter_mut().enumerate() {
                    rendered_rich = true;
                    if img.texture.is_none() {
                        if let Some(pixels) = img.pixels.take() {
                            let tex_name = format!("nb-img-{cell_index}-{out_idx}-{img_idx}");
                            img.texture = Some(ui.ctx().load_texture(
                                tex_name,
                                pixels,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                    if let Some(tex) = &img.texture {
                        let nat = tex.size_vec2();
                        let max_w = (disp_w - 20.0_f32).clamp(40.0_f32, 840.0_f32);
                        let max_h = 560.0_f32;
                        let scale = (max_w / nat.x.max(1.0_f32))
                            .min(max_h / nat.y.max(1.0_f32))
                            .min(1.0_f32);
                        let size = nat * scale;
                        // Paper backing ensures transparent matplotlib/seaborn charts stay legible in dark mode.
                        egui::Frame::new()
                            .fill(Color32::from_rgb(252, 251, 248))
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Image::new(tex)
                                        .fit_to_exact_size(size)
                                        .corner_radius(4.0_f32),
                                );
                            });
                        ui.add_space(2.0_f32);
                        ui.label(
                            RichText::new(format!(
                                "{} × {} px · {}",
                                img.orig_w, img.orig_h, img.format_label
                            ))
                            .monospace()
                            .size(11.0_f32)
                            .color(p.muted),
                        );
                        ui.add_space(4.0_f32);
                    } else if let Some(err) = &img.error {
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(1.0_f32, CORAL.gamma_multiply(0.5)))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                let w = ui.available_width().max(1.0_f32);
                                ui.vertical(|ui| {
                                    ui.set_width(w);
                                    ui.horizontal_wrapped(|ui| {
                                        tinted_pill(ui, img.format_label, CORAL, p);
                                        ui.label(
                                            RichText::new(format!(
                                                "Could not decode inline image: {err}"
                                            ))
                                            .size(theme::SMALL_TEXT)
                                            .color(p.muted),
                                        );
                                    });
                                });
                            });
                        ui.add_space(4.0_f32);
                    }
                }

                // 2. Markdown rich display
                if let Some(md) = markdown {
                    rendered_rich = true;
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(1.0_f32, p.hairline))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            let md_w = ui.available_width().max(1.0_f32);
                            ui.vertical(|ui| {
                                ui.set_width(md_w);
                                document::markdown(ui, md);
                            });
                        });
                    ui.add_space(4.0_f32);
                }

                // 3. Passive HTML rich display (DataFrames, tables, formatted HTML outputs)
                if let Some(frag) = html.as_ref() {
                    if !rendered_rich || images.is_empty() {
                        rendered_rich = true;
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(1.0_f32, p.hairline))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(11, 8))
                            .show(ui, |ui| {
                                let html_w = ui.available_width().max(1.0_f32);
                                ui.vertical(|ui| {
                                    ui.set_width(html_w);
                                    render_header_strip(
                                        ui,
                                        html_w,
                                        240.0_f32,
                                        22.0_f32,
                                        |ui| {
                                            neutral_pill(ui, "HTML OUTPUT", p.muted, p);
                                        },
                                        |ui| {
                                            let copy_id = ui
                                                .id()
                                                .with(("nb-copy-html", cell_index, out_idx));
                                            copy_button_with_feedback(
                                                ui,
                                                copy_id,
                                                "Copy text",
                                                "Copy extracted output text",
                                                || frag.plain_text(),
                                            );
                                        },
                                    );
                                    design::divider_h(ui);
                                    ui.add_space(1.0_f32);
                                    frag.show(
                                        ui,
                                        q_lower,
                                        cell_index.wrapping_mul(31) ^ out_idx,
                                    );
                                });
                            });
                        ui.add_space(4.0_f32);
                    }
                }

                // 4. Plain text fallback (or collapsible raw text when richer display was rendered)
                if let Some(text) = plain {
                    let trimmed = text.trim_end_matches('\n');
                    if !rendered_rich {
                        egui::Frame::new()
                            .fill(p.plinth)
                            .stroke(Stroke::new(1.0_f32, p.hairline))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                let plain_w = ui.available_width().max(1.0_f32);
                                ui.vertical(|ui| {
                                    ui.set_width(plain_w);
                                    egui::ScrollArea::horizontal()
                                        .id_salt(("nb-plain", cell_index, out_idx))
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(trimmed)
                                                        .monospace()
                                                        .size(12.5_f32)
                                                        .color(p.text),
                                                )
                                                .selectable(true)
                                                .wrap_mode(egui::TextWrapMode::Extend),
                                            );
                                        });
                                });
                            });
                    } else if !trimmed.starts_with('<') && trimmed.len() <= 4096 {
                        egui::CollapsingHeader::new(
                            RichText::new("text/plain representation")
                                .size(11.5_f32)
                                .color(p.muted),
                        )
                        .id_salt(("nb-plain-alt", cell_index, out_idx))
                        .default_open(false)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .fill(p.plinth)
                                .stroke(Stroke::new(0.75_f32, p.hairline))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(9, 6))
                                .show(ui, |ui| {
                                    let plain_w = ui.available_width().max(1.0_f32);
                                    ui.vertical(|ui| {
                                        ui.set_width(plain_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(trimmed)
                                                    .monospace()
                                                    .size(12.0_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    });
                                });
                        });
                    }
                }
            });
        }
    }
}

// ---------------------------------------------------------------------------
// First-class `RendererRegistry` wrapper for Office Containers (`builtin.office`)
// ---------------------------------------------------------------------------

pub struct OfficeRenderer {
    descriptor: RendererDescriptor,
}

impl OfficeRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.office",
                "Office",
                RendererGroup::Primary,
                92,
                Some(MAX_OFFICE_BYTES),
                true,
                "Passive Office reader for spreadsheets (XLSX/XLS/ODS), documents (DOCX/ODT), and slide decks (PPTX/ODP)",
            ),
        }
    }
}

impl Default for OfficeRenderer {
    fn default() -> Self {
        Self::new()
    }
}

fn office_extension(probe: &FileProbe) -> Option<&'static str> {
    let candidates = [probe.format_id.as_str(), probe.ext.as_str()];
    for raw in candidates {
        match raw.to_ascii_lowercase().as_str() {
            "xlsx" => return Some("xlsx"),
            "xls" => return Some("xls"),
            "xlsb" => return Some("xlsb"),
            "xlsm" => return Some("xlsm"),
            "ods" => return Some("ods"),
            "docx" => return Some("docx"),
            "pptx" => return Some("pptx"),
            "odt" => return Some("odt"),
            "odp" => return Some("odp"),
            _ => {}
        }
    }
    let mime = probe.declared_mime.to_ascii_lowercase();
    if mime.contains("spreadsheetml") {
        Some("xlsx")
    } else if mime == "application/vnd.ms-excel" {
        Some("xls")
    } else if mime.contains("opendocument.spreadsheet") {
        Some("ods")
    } else if mime.contains("wordprocessingml") {
        Some("docx")
    } else if mime.contains("presentationml") {
        Some("pptx")
    } else if mime.contains("opendocument.text") {
        Some("odt")
    } else if mime.contains("opendocument.presentation") {
        Some("odp")
    } else {
        None
    }
}

impl FileRenderer for OfficeRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        office_extension(probe).map(|_| 92)
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let ext = office_extension(&input.probe)
            .ok_or_else(|| "Unsupported Office container format.".to_owned())?;
        let (bytes, truncated) = input.read_bytes_capped(MAX_OFFICE_BYTES)?;
        if truncated {
            return Err("Office file exceeds the 64 MiB preview limit.".into());
        }
        let book = if matches!(ext, "xlsx" | "xls" | "xlsb" | "xlsm" | "ods") {
            office_view::Book::workbook(&bytes)?
        } else {
            office_view::Book::document(&bytes, ext)?
        };
        Ok(Box::new(OfficeRenderedView {
            book,
            view: office_view::View::default(),
            table: data_view::TableView::default(),
        }))
    }
}

struct OfficeRenderedView {
    book: office_view::Book,
    view: office_view::View,
    table: data_view::TableView,
}

impl RenderedView for OfficeRenderedView {
    fn renderer_id(&self) -> &str {
        "builtin.office"
    }

    fn label(&self) -> &str {
        self.book.kind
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
            ViewCommand::Find(query) => self.view.set_search(query),
            ViewCommand::Copy => {
                if let Some(text) = self.book.active_plain_text(&self.view) {
                    ctx.copy_text(text);
                }
            }
            ViewCommand::ResetZoom | ViewCommand::ToggleWrap => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let count = self.book.page_count();
        let unit = match self.book.kind {
            "Spreadsheet" => if count == 1 { "sheet" } else { "sheets" },
            "Slide deck" => if count == 1 { "slide" } else { "slides" },
            _ => if count == 1 { "section" } else { "sections" },
        };
        vec![
            MetadataChip::tinted(self.book.format_badge(), theme::GREEN),
            MetadataChip::plain(format!("{count} {unit}")),
            MetadataChip::plain("Passive"),
        ]
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        self.book.ui(ui, &mut self.view, &mut self.table);
    }
}

// ---------------------------------------------------------------------------
// Shared Notebook UI Helpers
// ---------------------------------------------------------------------------

/// Single-row left/right header strip using `egui::Sides`, falling back to
/// stacked rows on very narrow panes so pills and action buttons never overlap.
fn render_header_strip(
    ui: &mut Ui,
    available_w: f32,
    stack_below_w: f32,
    height: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) {
    if available_w >= stack_below_w {
        egui::Sides::new()
            .shrink_left()
            .height(height)
            .spacing(8.0_f32)
            .show(ui, add_left, add_right);
    } else {
        ui.horizontal_wrapped(add_left);
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            ui.set_width(available_w.max(1.0_f32));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), add_right);
        });
    }
}

fn tinted_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.11_f32);
    let fg = p.ink_on(color, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.30_f32)))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0_f32).color(fg))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
}

fn neutral_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0_f32).color(color))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
}

fn copy_button_with_feedback(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    hover: &str,
    on_copy: impl FnOnce() -> String,
) {
    let now = ui.input(|i| i.time);
    let until = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(0.0);
    let copied = now < until;
    if copied {
        let remaining_ms = ((until - now) * 1000.0).clamp(50.0, 1500.0) as u64;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(remaining_ms));
    }
    let p = theme::palette(ui);
    let text = if copied {
        RichText::new("Copied ✓")
            .size(theme::SMALL_TEXT)
            .color(p.ink(theme::GREEN))
    } else {
        RichText::new(label).size(theme::SMALL_TEXT)
    };
    if ui
        .add(egui::Button::new(text).small())
        .on_hover_text(hover)
        .clicked()
    {
        ui.ctx().copy_text(on_copy());
        ui.data_mut(|d| d.insert_temp(id, now + 1.4_f64));
    }
}

fn render_notebook_notice(
    ui: &mut Ui,
    badge: &str,
    color: Color32,
    headline: &str,
    detail: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let plate = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(20, 16))
        .show(ui, |ui| {
            let notice_w = ui.available_width().min(NOTEBOOK_MAX_W).max(1.0_f32);
            ui.vertical(|ui| {
                ui.set_width(notice_w);
                ui.horizontal_wrapped(|ui| {
                    tinted_pill(ui, badge, color, p);
                    ui.label(RichText::new(headline).size(15.5_f32).strong().color(p.text));
                });
                ui.add_space(4.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(detail)
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            });
        });
    design::specimen_card_chrome(
        ui.painter(),
        plate.response.rect,
        8.0_f32,
        Some(color),
        p,
        dark,
    );
}
