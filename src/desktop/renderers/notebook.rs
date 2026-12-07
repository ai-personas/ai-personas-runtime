//! Jupyter Notebook (`.ipynb`) renderer plus first-class `RendererRegistry`
//! registrations for passive HTML documents and Office containers.
use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{data_view, design, document, html_view, theme};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Rect, RichText, Stroke, Ui};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AnsiColor {
    #[default]
    Default,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AnsiStyle {
    fg: AnsiColor,
    bold: bool,
    dim: bool,
}

#[derive(Clone, Debug)]
struct AnsiSpan {
    text: String,
    style: AnsiStyle,
}

enum CellOutput {
    Stream {
        kind: StreamKind,
        text: String,
        styled_lines: Vec<Vec<AnsiSpan>>,
    },
    Error {
        ename: String,
        evalue: String,
        traceback: Vec<String>,
        styled_traceback: Vec<Vec<AnsiSpan>>,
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
                ..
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
    let mut pending_stream: Option<(StreamKind, String)> = None;
    let flush_stream =
        |pending: &mut Option<(StreamKind, String)>, out: &mut Vec<CellOutput>| {
            if let Some((kind, raw)) = pending.take() {
                let (text, styled_lines) = parse_ansi_lines(&raw);
                if !text.is_empty() {
                    out.push(CellOutput::Stream {
                        kind,
                        text,
                        styled_lines,
                    });
                }
            }
        };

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
                let kind = match obj
                    .get("name")
                    .or_else(|| obj.get("stream"))
                    .and_then(Value::as_str)
                {
                    Some("stderr") => StreamKind::Stderr,
                    _ => StreamKind::Stdout,
                };
                let raw = obj.get("text").map(join_nb_strings).unwrap_or_default();
                if raw.is_empty() {
                    continue;
                }
                // Coalesce consecutive raw streams of identical kind before ANSI parsing
                // so SGR state and carriage-return overwrites work seamlessly across chunks.
                if let Some((prev_kind, prev_raw)) = pending_stream.as_mut() {
                    if *prev_kind == kind {
                        prev_raw.push_str(&raw);
                        continue;
                    }
                }
                flush_stream(&mut pending_stream, &mut parsed);
                pending_stream = Some((kind, raw));
            }
            "error" | "pyerr" => {
                flush_stream(&mut pending_stream, &mut parsed);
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
                let mut raw_tb = String::new();
                let mut any_tb = false;
                if let Some(arr) = obj.get("traceback").and_then(Value::as_array) {
                    for line in arr {
                        if let Some(s) = line.as_str() {
                            if any_tb {
                                raw_tb.push('\n');
                            }
                            raw_tb.push_str(s);
                            any_tb = true;
                        }
                    }
                }
                let (plain_tb, styled_traceback) = if raw_tb.is_empty() {
                    (String::new(), Vec::new())
                } else {
                    parse_ansi_lines(&raw_tb)
                };
                let traceback: Vec<String> =
                    if plain_tb.is_empty() && styled_traceback.is_empty() {
                        Vec::new()
                    } else {
                        plain_tb.split('\n').map(str::to_owned).collect()
                    };
                parsed.push(CellOutput::Error {
                    ename,
                    evalue,
                    traceback,
                    styled_traceback,
                });
            }
            "execute_result" | "display_data" | "pyout" => {
                flush_stream(&mut pending_stream, &mut parsed);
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
    flush_stream(&mut pending_stream, &mut parsed);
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
            let mut r = r.with_guessed_format().map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16_384);
            limits.max_image_height = Some(16_384);
            limits.max_alloc = Some(256 * 1024 * 1024);
            r.limits(limits);
            Ok::<_, String>(r)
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

fn advance_utf8_char(input: &str, i: usize) -> usize {
    if i >= input.len() {
        return input.len();
    }
    let b = input.as_bytes()[i];
    if b < 128 {
        i + 1
    } else if let Some(ch) = input[i..].chars().next() {
        i + ch.len_utf8()
    } else {
        input.len()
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
                    while i < len {
                        if (0x40..=0x7E).contains(&bytes[i]) {
                            i += 1;
                            break;
                        }
                        i = advance_utf8_char(input, i);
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
                        i = advance_utf8_char(input, i);
                    }
                }
                b'(' | b')' | b'*' | b'+' => {
                    // Character set selection (ESC ( B); advance by full UTF-8 char to stay on boundary.
                    i += 1;
                    i = advance_utf8_char(input, i);
                }
                _ => {
                    // Single-character ESC sequence; advance by full UTF-8 char if non-ASCII.
                    i = advance_utf8_char(input, i);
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
            break;
        }
    }
    cleaned
}

fn ansi_color_from_256_basic(n: u16) -> Option<AnsiColor> {
    Some(match n {
        0 => AnsiColor::Black,
        1 => AnsiColor::Red,
        2 => AnsiColor::Green,
        3 => AnsiColor::Yellow,
        4 => AnsiColor::Blue,
        5 => AnsiColor::Magenta,
        6 => AnsiColor::Cyan,
        7 => AnsiColor::White,
        8 => AnsiColor::BrightBlack,
        9 => AnsiColor::BrightRed,
        10 => AnsiColor::BrightGreen,
        11 => AnsiColor::BrightYellow,
        12 => AnsiColor::BrightBlue,
        13 => AnsiColor::BrightMagenta,
        14 => AnsiColor::BrightCyan,
        15 => AnsiColor::BrightWhite,
        _ => return None,
    })
}

fn apply_ansi_sgr(style: &mut AnsiStyle, params: &str) {
    if params.is_empty() {
        *style = AnsiStyle::default();
        return;
    }
    if !params
        .bytes()
        .all(|c| c.is_ascii_digit() || c == b';' || c == b':')
    {
        return;
    }
    let parts: Vec<&str> = params.split(';').collect();
    let mut idx = 0_usize;
    while idx < parts.len() {
        let part = parts[idx];
        if part.contains(':') {
            idx += 1;
            continue;
        }
        let code: u16 = if part.is_empty() {
            0
        } else if let Ok(v) = part.parse::<u16>() {
            v
        } else {
            idx += 1;
            continue;
        };
        match code {
            0 => *style = AnsiStyle::default(),
            1 => style.bold = true,
            2 => style.dim = true,
            22 => {
                style.bold = false;
                style.dim = false;
            }
            30 => style.fg = AnsiColor::Black,
            31 => style.fg = AnsiColor::Red,
            32 => style.fg = AnsiColor::Green,
            33 => style.fg = AnsiColor::Yellow,
            34 => style.fg = AnsiColor::Blue,
            35 => style.fg = AnsiColor::Magenta,
            36 => style.fg = AnsiColor::Cyan,
            37 => style.fg = AnsiColor::White,
            39 => style.fg = AnsiColor::Default,
            90 => style.fg = AnsiColor::BrightBlack,
            91 => style.fg = AnsiColor::BrightRed,
            92 => style.fg = AnsiColor::BrightGreen,
            93 => style.fg = AnsiColor::BrightYellow,
            94 => style.fg = AnsiColor::BrightBlue,
            95 => style.fg = AnsiColor::BrightMagenta,
            96 => style.fg = AnsiColor::BrightCyan,
            97 => style.fg = AnsiColor::BrightWhite,
            38 | 48 | 58 => {
                // Skip extended 256-color (`5;n`) or 24-bit RGB (`2;r;g;b`) payloads so
                // their arguments are never misinterpreted as bold/dim/color SGR flags.
                let next = parts.get(idx + 1).and_then(|s| s.parse::<u16>().ok());
                if next == Some(5) {
                    if code == 38 {
                        if let Some(n) = parts.get(idx + 2).and_then(|s| s.parse::<u16>().ok()) {
                            if let Some(c) = ansi_color_from_256_basic(n) {
                                style.fg = c;
                            }
                        }
                    }
                    idx += 3;
                    continue;
                } else if next == Some(2) {
                    idx += 5;
                    continue;
                }
            }
            _ => {}
        }
        idx += 1;
    }
}

fn push_ansi_span(lines: &mut [Vec<AnsiSpan>], text: &str, style: AnsiStyle) {
    if text.is_empty() {
        return;
    }
    let Some(line) = lines.last_mut() else {
        return;
    };
    if let Some(last) = line.last_mut() {
        if last.style == style {
            last.text.push_str(text);
            return;
        }
    }
    line.push(AnsiSpan {
        text: text.to_owned(),
        style,
    });
}

/// Parse ANSI SGR color/style sequences (`0`, `1`, `2`, `22`, `30-37`, `39`, `90-97`)
/// into per-line styled spans while safely stripping all other CSI/OSC/DCS/ESC sequences
/// and normalizing `\r\n` / `\r` carriage-return overwrites without any UTF-8 boundary panics.
fn parse_ansi_lines(input: &str) -> (String, Vec<Vec<AnsiSpan>>) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut lines: Vec<Vec<AnsiSpan>> = vec![Vec::new()];
    let mut style = AnsiStyle::default();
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
                    // CSI: ESC [ <params>* <interm>* <final 0x40..=0x7E>
                    i += 1;
                    let param_start = i;
                    let mut param_end = i;
                    let mut final_byte = None;
                    while i < len {
                        let c = bytes[i];
                        if (0x40..=0x7E).contains(&c) {
                            param_end = i;
                            final_byte = Some(c);
                            i += 1;
                            break;
                        }
                        i = advance_utf8_char(input, i);
                    }
                    if final_byte == Some(b'm')
                        && param_start <= param_end
                        && input.is_char_boundary(param_start)
                        && input.is_char_boundary(param_end)
                    {
                        apply_ansi_sgr(&mut style, &input[param_start..param_end]);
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
                        i = advance_utf8_char(input, i);
                    }
                }
                b'P' | b'X' | b'^' | b'_' => {
                    // DCS / SOS / PM / APC string terminated by ST (ESC \)
                    i += 1;
                    while i < len {
                        if bytes[i] == 0x1B && bytes.get(i + 1) == Some(&b'\\') {
                            i += 2;
                            break;
                        }
                        i = advance_utf8_char(input, i);
                    }
                }
                b'(' | b')' | b'*' | b'+' => {
                    // Character set selection (ESC ( B); advance by full UTF-8 char.
                    i += 1;
                    i = advance_utf8_char(input, i);
                }
                _ => {
                    // Single-character ESC sequence; advance by full UTF-8 char if non-ASCII.
                    i = advance_utf8_char(input, i);
                }
            }
            continue;
        }
        if b == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                lines.push(Vec::new());
                i += 2;
            } else {
                // Carriage return overwrite (e.g. tqdm progress bars): clear current line.
                if let Some(line) = lines.last_mut() {
                    line.clear();
                }
                i += 1;
            }
            continue;
        }
        if b == b'\n' {
            lines.push(Vec::new());
            i += 1;
            continue;
        }
        let run_start = i;
        while i < len {
            let c = bytes[i];
            if c == 0x1B || c == b'\r' || c == b'\n' {
                break;
            }
            i = advance_utf8_char(input, i);
        }
        if i > run_start {
            push_ansi_span(&mut lines, &input[run_start..i], style);
        }
    }

    let mut plain = String::with_capacity(len);
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            plain.push('\n');
        }
        for span in line {
            plain.push_str(&span.text);
        }
    }
    (plain, lines)
}

fn trim_trailing_empty_ansi_lines(lines: &[Vec<AnsiSpan>]) -> &[Vec<AnsiSpan>] {
    let mut end = lines.len();
    while end > 0 && lines[end - 1].iter().all(|s| s.text.is_empty()) {
        end -= 1;
    }
    &lines[..end]
}

fn ansi_fg_color(
    style: AnsiStyle,
    default_fg: Color32,
    bg: Color32,
    p: theme::Palette,
    dark: bool,
) -> Color32 {
    let base = match style.fg {
        AnsiColor::Default => default_fg,
        AnsiColor::Black => {
            if dark {
                p.ink(Color32::from_rgb(138, 142, 150))
            } else {
                p.ink(Color32::from_rgb(28, 30, 27))
            }
        }
        AnsiColor::Red => p.ink(p.coral),
        AnsiColor::Green => p.ink(p.green),
        AnsiColor::Yellow => p.ink(p.amber),
        AnsiColor::Blue => p.ink(p.blue),
        AnsiColor::Magenta => p.ink(p.purple),
        AnsiColor::Cyan => p.ink(p.teal),
        AnsiColor::White => {
            if dark {
                p.ink(Color32::from_rgb(228, 226, 220))
            } else {
                p.ink(Color32::from_rgb(64, 66, 62))
            }
        }
        AnsiColor::BrightBlack => p.ink(p.muted),
        AnsiColor::BrightRed => p.ink(if dark {
            Color32::from_rgb(252, 134, 128)
        } else {
            Color32::from_rgb(196, 42, 42)
        }),
        AnsiColor::BrightGreen => p.ink(if dark {
            Color32::from_rgb(126, 220, 166)
        } else {
            Color32::from_rgb(20, 128, 68)
        }),
        AnsiColor::BrightYellow => p.ink(if dark {
            Color32::from_rgb(248, 206, 110)
        } else {
            Color32::from_rgb(154, 92, 8)
        }),
        AnsiColor::BrightBlue => p.ink(if dark {
            Color32::from_rgb(148, 194, 250)
        } else {
            Color32::from_rgb(32, 92, 184)
        }),
        AnsiColor::BrightMagenta => p.ink(if dark {
            Color32::from_rgb(214, 164, 244)
        } else {
            Color32::from_rgb(136, 54, 170)
        }),
        AnsiColor::BrightCyan => p.ink(if dark {
            Color32::from_rgb(118, 222, 214)
        } else {
            Color32::from_rgb(14, 120, 118)
        }),
        AnsiColor::BrightWhite => {
            if dark {
                p.ink(Color32::from_rgb(252, 250, 245))
            } else {
                p.ink(Color32::from_rgb(14, 15, 12))
            }
        }
    };
    let adjusted = if style.bold {
        let peak = if dark {
            Color32::from_rgb(255, 253, 248)
        } else {
            Color32::from_rgb(12, 13, 10)
        };
        base.lerp_to_gamma(
            peak,
            if style.fg == AnsiColor::Default {
                0.45_f32
            } else {
                0.16_f32
            },
        )
    } else if style.dim {
        base.lerp_to_gamma(
            p.muted,
            if style.fg == AnsiColor::Default {
                0.70_f32
            } else {
                0.42_f32
            },
        )
    } else {
        base
    };
    p.ink_on(adjusted, bg)
}

fn find_ci_spans(haystack: &str, needle_lower: &str) -> Vec<(usize, usize)> {
    if haystack.is_empty() || needle_lower.is_empty() {
        return Vec::new();
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        if nb.len() > hb.len() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 0_usize;
        while i + nb.len() <= hb.len() {
            if hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                out.push((i, i + nb.len()));
                i += nb.len();
            } else {
                i += 1;
            }
        }
        return out;
    }
    let needle_chars: Vec<char> = needle_lower.chars().collect();
    let h_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut out = Vec::new();
    let mut start_ci = 0_usize;
    while start_ci < h_chars.len() {
        let mut hi = start_ci;
        let mut ni = 0_usize;
        let mut matched = true;
        while ni < needle_chars.len() {
            if hi >= h_chars.len() {
                matched = false;
                break;
            }
            let (_, hc) = h_chars[hi];
            let mut ok = true;
            for lc in hc.to_lowercase() {
                if ni >= needle_chars.len() || lc != needle_chars[ni] {
                    ok = false;
                    break;
                }
                ni += 1;
            }
            if !ok {
                matched = false;
                break;
            }
            hi += 1;
        }
        if matched {
            let byte_start = h_chars[start_ci].0;
            let byte_end = if hi < h_chars.len() {
                h_chars[hi].0
            } else {
                haystack.len()
            };
            out.push((byte_start, byte_end));
            start_ci = hi.max(start_ci + 1);
        } else {
            start_ci += 1;
        }
    }
    out
}

fn append_ansi_span_with_query(
    job: &mut egui::text::LayoutJob,
    text: &str,
    base_fmt: egui::TextFormat,
    q_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    if q_lower.is_empty() || text.is_empty() {
        job.append(text, 0.0_f32, base_fmt);
        return;
    }
    let spans = find_ci_spans(text, q_lower);
    if spans.is_empty() {
        job.append(text, 0.0_f32, base_fmt);
        return;
    }
    let hl_bg = if dark {
        Color32::from_rgb(112, 84, 42)
    } else {
        Color32::from_rgb(248, 224, 152)
    };
    let hl_fg = if dark {
        p.ink_on(Color32::from_rgb(255, 249, 238), hl_bg)
    } else {
        p.ink_on(p.text, hl_bg)
    };
    let mut cursor = 0_usize;
    for (s, e) in spans {
        if s > cursor {
            job.append(&text[cursor..s], 0.0_f32, base_fmt.clone());
        }
        let mut hl_fmt = base_fmt.clone();
        hl_fmt.background = hl_bg;
        hl_fmt.color = hl_fg;
        hl_fmt.expand_bg = hl_fmt.expand_bg.max(1.5_f32);
        job.append(&text[s..e], 0.0_f32, hl_fmt);
        cursor = e;
    }
    if cursor < text.len() {
        job.append(&text[cursor..], 0.0_f32, base_fmt);
    }
}

fn build_ansi_layout_job(
    lines: &[Vec<AnsiSpan>],
    font_size: f32,
    default_fg: Color32,
    bg_fill: Color32,
    q_lower: &str,
    p: theme::Palette,
    dark: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let nl_fmt = egui::TextFormat {
        font_id: FontId::monospace(font_size),
        color: default_fg,
        ..Default::default()
    };
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            job.append("\n", 0.0_f32, nl_fmt.clone());
        }
        for span in line {
            if span.text.is_empty() {
                continue;
            }
            let color = ansi_fg_color(span.style, default_fg, bg_fill, p, dark);
            let fmt = egui::TextFormat {
                font_id: FontId::monospace(if span.style.bold {
                    font_size + 0.25_f32
                } else {
                    font_size
                }),
                extra_letter_spacing: if span.style.bold { 0.2_f32 } else { 0.0_f32 },
                color,
                ..Default::default()
            };
            append_ansi_span_with_query(&mut job, &span.text, fmt, q_lower, p, dark);
        }
    }
    job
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

fn estimate_cell_height(cell: &NotebookCell, output_open: bool) -> f32 {
    let lines = cell.source.lines().count().clamp(1, 80) as f32;
    let body_h = match cell.kind {
        CellKind::Markdown => (lines * 21.0_f32).clamp(36.0_f32, 640.0_f32),
        CellKind::Code => (lines * 18.0_f32 + 16.0_f32).clamp(42.0_f32, 720.0_f32),
        CellKind::Raw => (lines * 18.0_f32 + 16.0_f32).clamp(40.0_f32, 480.0_f32),
    };
    let outputs_h = if output_open && !cell.outputs.is_empty() {
        (cell.outputs.len() as f32 * 96.0_f32).min(640.0_f32)
    } else {
        0.0_f32
    };
    // Card chrome + header strip + divider + body + outputs
    64.0_f32 + body_h + outputs_h
}

struct NotebookView {
    nb: ParsedNotebook,
    filter: CellFilter,
    outputs_expanded: bool,
    cell_output_overrides: HashSet<usize>,
    expanded_long_streams: HashSet<(usize, usize)>,
    wrap_code: bool,
    search_query: String,
    search_query_lower: String,
    visible_indices: Vec<usize>,
    match_indices: Vec<usize>,
    active_match: usize,
    pending_scroll_to_cell: Option<usize>,
    cell_heights: Vec<f32>,
    last_layout_key: (i32, bool, bool),
}

impl NotebookView {
    fn new(nb: ParsedNotebook) -> Self {
        let cell_heights = nb
            .cells
            .iter()
            .map(|c| estimate_cell_height(c, true))
            .collect();
        let visible_indices = (0..nb.cells.len()).collect();
        Self {
            nb,
            filter: CellFilter::All,
            outputs_expanded: true,
            cell_output_overrides: HashSet::new(),
            expanded_long_streams: HashSet::new(),
            wrap_code: false,
            search_query: String::new(),
            search_query_lower: String::new(),
            visible_indices,
            match_indices: Vec::new(),
            active_match: 0,
            pending_scroll_to_cell: None,
            cell_heights,
            last_layout_key: (0, false, true),
        }
    }

    fn cell_matches_filter(&self, cell: &NotebookCell) -> bool {
        match self.filter {
            CellFilter::All => true,
            CellFilter::Code => cell.kind == CellKind::Code,
            CellFilter::Markdown => cell.kind == CellKind::Markdown,
            CellFilter::WithOutputs => !cell.outputs.is_empty(),
        }
    }

    fn rebuild_visible_cache(&mut self) {
        self.visible_indices.clear();
        self.match_indices.clear();
        let has_query = !self.search_query_lower.is_empty();
        for (idx, cell) in self.nb.cells.iter().enumerate() {
            if !self.cell_matches_filter(cell) {
                continue;
            }
            if has_query {
                if cell.matches_query(&self.search_query_lower) {
                    self.visible_indices.push(idx);
                    self.match_indices.push(idx);
                }
            } else {
                self.visible_indices.push(idx);
            }
        }
        if self.match_indices.is_empty() {
            self.active_match = 0;
        } else if self.active_match >= self.match_indices.len() {
            self.active_match = 0;
        }
    }

    fn set_find_query(&mut self, query: String) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.search_query_lower = self.search_query.trim().to_lowercase();
        self.active_match = 0;
        self.rebuild_visible_cache();
        self.pending_scroll_to_cell = self.match_indices.first().copied();
    }

    fn set_filter(&mut self, filter: CellFilter) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.active_match = 0;
        self.rebuild_visible_cache();
        if !self.match_indices.is_empty() {
            self.pending_scroll_to_cell = self.match_indices.first().copied();
        }
    }

    fn reset_height_estimates(&mut self) {
        for (idx, cell) in self.nb.cells.iter().enumerate() {
            let overridden = self.cell_output_overrides.contains(&idx);
            let output_open = if self.outputs_expanded {
                !overridden
            } else {
                overridden
            };
            if let Some(slot) = self.cell_heights.get_mut(idx) {
                *slot = estimate_cell_height(cell, output_open);
            }
        }
    }

    fn toggle_cell_output(&mut self, cell_idx: usize) {
        if !self.cell_output_overrides.remove(&cell_idx) {
            self.cell_output_overrides.insert(cell_idx);
        }
        if let (Some(cell), Some(slot)) = (
            self.nb.cells.get(cell_idx),
            self.cell_heights.get_mut(cell_idx),
        ) {
            let overridden = self.cell_output_overrides.contains(&cell_idx);
            let output_open = if self.outputs_expanded {
                !overridden
            } else {
                overridden
            };
            *slot = estimate_cell_height(cell, output_open);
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
                self.set_find_query(query);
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

    fn find_next(&mut self) {
        if self.match_indices.is_empty() {
            return;
        }
        self.active_match = (self.active_match + 1) % self.match_indices.len();
        self.pending_scroll_to_cell = Some(self.match_indices[self.active_match]);
    }

    fn find_prev(&mut self) {
        if self.match_indices.is_empty() {
            return;
        }
        self.active_match = if self.active_match == 0 {
            self.match_indices.len() - 1
        } else {
            self.active_match - 1
        };
        self.pending_scroll_to_cell = Some(self.match_indices[self.active_match]);
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.search_query_lower.is_empty() {
            return None;
        }
        let total = self.match_indices.len();
        if total == 0 {
            Some((0, 0))
        } else {
            Some((self.active_match.min(total - 1) + 1, total))
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let lang_badge = document::language_label(&self.nb.language);
        let lang_text = if let Some(ver) = &self.nb.language_version {
            format!("{lang_badge} {ver}")
        } else {
            lang_badge
        };
        let mut chips = vec![
            MetadataChip::tinted(self.nb.kernel_name.clone(), theme::BLUE),
            MetadataChip::tinted(lang_text, theme::ACCENT),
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
        let match_count = self.match_indices.len();

        // ONE sleek 28px frameless hairline strip: cell filter pills left + Collapse outputs / match pill right.
        let filter_items = [
            (CellFilter::All, format!("All ({})", self.nb.cells.len())),
            (CellFilter::Code, format!("Code ({})", self.nb.code_count)),
            (
                CellFilter::Markdown,
                format!("Markdown ({})", self.nb.markdown_count),
            ),
            (
                CellFilter::WithOutputs,
                format!("Outputs ({})", self.nb.with_outputs_count),
            ),
        ];
        let mut next_filter: Option<CellFilter> = None;
        let mut toggled_all_outputs = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            ui.add_space(2.0_f32);
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 22.0_f32;
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                egui::Sides::new()
                    .shrink_left()
                    .height(24.0_f32)
                    .spacing(8.0_f32)
                    .show(
                        ui,
                        |ui| {
                            for (kind, label) in &filter_items {
                                let active = self.filter == *kind;
                                if compact_seg_button(ui, label, active, p).clicked() {
                                    next_filter = Some(*kind);
                                }
                            }
                        },
                        |ui| {
                            if self.nb.with_outputs_count > 0 {
                                let toggle_text = if self.outputs_expanded {
                                    "Collapse outputs"
                                } else {
                                    "Expand outputs"
                                };
                                if compact_seg_button(ui, toggle_text, !self.outputs_expanded, p)
                                    .on_hover_text("Expand or collapse outputs for all code cells")
                                    .clicked()
                                {
                                    toggled_all_outputs = true;
                                }
                            }
                            if !self.search_query_lower.is_empty() {
                                let tone = if match_count == 0 {
                                    p.muted
                                } else {
                                    p.ink(p.amber)
                                };
                                let label = if match_count > 0 {
                                    format!(
                                        "match {}/{match_count}",
                                        self.active_match.min(match_count - 1) + 1
                                    )
                                } else {
                                    "0 matches".to_owned()
                                };
                                neutral_pill(ui, &label, tone, p);
                            }
                        },
                    );
            });
            ui.add_space(1.0_f32);
            design::divider_h(ui);
        });

        if let Some(f) = next_filter {
            self.set_filter(f);
        }
        if toggled_all_outputs {
            self.outputs_expanded = !self.outputs_expanded;
            self.cell_output_overrides.clear();
            self.reset_height_estimates();
        }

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

        if self.visible_indices.is_empty() {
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

        let avail_w_hint = ui.available_width().max(1.0_f32).min(NOTEBOOK_MAX_W);
        let layout_key = (
            (avail_w_hint / 24.0_f32).round() as i32,
            self.wrap_code,
            self.outputs_expanded,
        );
        if layout_key != self.last_layout_key {
            self.last_layout_key = layout_key;
            self.reset_height_estimates();
        }

        let active_match_cell = self.match_indices.get(self.active_match).copied();
        let q_lower = self.search_query_lower.clone();
        let wrap = self.wrap_code;
        let lang = self.nb.language.clone();
        let lang_pill_text = document::language_label(&lang);
        let outputs_expanded = self.outputs_expanded;
        let cell_output_overrides = &self.cell_output_overrides;
        let visible_indices = &self.visible_indices;
        let cells = &mut self.nb.cells;
        let cell_heights = &mut self.cell_heights;
        let expanded_long_streams = &mut self.expanded_long_streams;
        let mut pending_scroll = self.pending_scroll_to_cell.take();
        let mut toggle_output_cell: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt(("notebook-scroll", self.filter as u8, q_lower.as_str()))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let outer_rect = ui.available_rect_before_wrap();
                let avail = outer_rect.width().max(1.0_f32);
                let col_w = avail.min(NOTEBOOK_MAX_W);
                let pad_x = ((avail - col_w) * 0.5_f32).max(0.0_f32);
                // Card Frame horizontal chrome: 14px inner margin + 1px stroke on each side (30px).
                let inner_w = (col_w - 30.0_f32).max(1.0_f32);
                let col_origin_y = outer_rect.top();
                let overscan = 450.0_f32;
                let vis_min_y = viewport.min.y - overscan;
                let vis_max_y = viewport.max.y + overscan;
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
                        for &cell_idx in visible_indices {
                            let est_h = cell_heights
                                .get(cell_idx)
                                .copied()
                                .unwrap_or(140.0_f32)
                                .max(36.0_f32);
                            let rel_y = ui.cursor().top() - col_origin_y;
                            let force_scroll = pending_scroll == Some(cell_idx);
                            let in_viewport = rel_y + est_h >= vis_min_y && rel_y <= vis_max_y;

                            if !in_viewport && !force_scroll {
                                ui.allocate_space(egui::vec2(col_w, est_h));
                                ui.add_space(8.0_f32);
                                continue;
                            }

                            let overridden = cell_output_overrides.contains(&cell_idx);
                            let output_open = if outputs_expanded {
                                !overridden
                            } else {
                                overridden
                            };
                            let cell = &mut cells[cell_idx];
                            let has_err = cell.has_error();
                            let is_active_match =
                                !q_lower.is_empty() && active_match_cell == Some(cell_idx);
                            let accent = if is_active_match {
                                Some(p.amber)
                            } else {
                                match cell.kind {
                                    CellKind::Code if has_err => Some(CORAL),
                                    CellKind::Code => Some(theme::BLUE),
                                    CellKind::Markdown => None,
                                    CellKind::Raw => None,
                                }
                            };
                            let border_stroke = if is_active_match {
                                Stroke::new(1.5_f32, p.amber)
                            } else {
                                Stroke::new(1.0_f32, p.border)
                            };

                            let card = egui::Frame::new()
                                .fill(p.panel)
                                .stroke(border_stroke)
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
                            if let Some(slot) = cell_heights.get_mut(cell_idx) {
                                *slot = card.response.rect.height().max(36.0_f32);
                            }
                            if force_scroll {
                                card.response.scroll_to_me(Some(Align::Center));
                                pending_scroll = None;
                            }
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

        if pending_scroll.is_some() {
            self.pending_scroll_to_cell = pending_scroll;
        }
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
        CellOutput::Stream {
            kind,
            text,
            styled_lines,
        } => {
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
            let effective_lines = trim_trailing_empty_ansi_lines(styled_lines);
            let line_count = effective_lines.len().max(1);
            let key = (cell_index, out_idx);
            let is_long = line_count > STREAM_COLLAPSE_LINES;
            let expanded = !is_long || expanded_streams.contains(&key);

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
                        let shown_lines = if expanded {
                            effective_lines
                        } else {
                            &effective_lines[..STREAM_COLLAPSE_LINES.min(effective_lines.len())]
                        };
                        let job = build_ansi_layout_job(
                            shown_lines,
                            12.5_f32,
                            fg,
                            fill,
                            q_lower,
                            p,
                            dark,
                        );
                        egui::ScrollArea::horizontal()
                            .id_salt(("nb-stream", cell_index, out_idx))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(job)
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
            styled_traceback,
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
                                                    let tb_job = build_ansi_layout_job(
                                                        styled_traceback,
                                                        12.0_f32,
                                                        p.ink_on(p.text, p.plinth),
                                                        p.plinth,
                                                        q_lower,
                                                        p,
                                                        dark,
                                                    );
                                                    ui.add(
                                                        egui::Label::new(tb_job)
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
        let mut view = office_view::View::default();
        view.set_hosted_chrome(true);
        Ok(Box::new(OfficeRenderedView {
            book,
            view,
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

    fn set_hosted_chrome(&mut self, hosted: bool) {
        self.view.set_hosted_chrome(hosted);
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        self.book
            .find_match_count(&self.view)
            .map(|count| (usize::from(count > 0), count))
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(query) => {
                self.view.set_search(query.clone());
                self.table.set_filter(query);
            }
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
        let badge_tone = match self.book.kind {
            "Spreadsheet" => theme::GREEN,
            "Slide deck" => theme::ACCENT,
            _ => theme::BLUE,
        };
        let mut chips = vec![MetadataChip::tinted(self.book.format_badge(), badge_tone)];
        match self.book.kind {
            "Spreadsheet" => {
                chips.push(MetadataChip::plain(format!(
                    "{count} {}",
                    if count == 1 { "sheet" } else { "sheets" }
                )));
                if let Some(cap) = self.book.active_caption(&self.view) {
                    chips.push(MetadataChip::plain(cap));
                }
            }
            "Slide deck" => {
                chips.push(MetadataChip::plain(format!(
                    "{count} {}",
                    if count == 1 { "slide" } else { "slides" }
                )));
            }
            _ => {
                if count > 1 {
                    chips.push(MetadataChip::plain(format!("{count} sections")));
                }
                if let Some((words, tables)) = self.book.document_stats(&self.view) {
                    chips.push(MetadataChip::plain(format!(
                        "{words} {}",
                        if words == 1 { "word" } else { "words" }
                    )));
                    if tables > 0 {
                        chips.push(MetadataChip::plain(format!(
                            "{tables} {}",
                            if tables == 1 { "table" } else { "tables" }
                        )));
                    }
                }
            }
        }
        chips.push(MetadataChip::plain("Passive"));
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        self.book.ui(ui, &mut self.view, &mut self.table);
    }
}

// ---------------------------------------------------------------------------
// Shared Notebook UI Helpers
// ---------------------------------------------------------------------------

fn compact_seg_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    p: theme::Palette,
) -> egui::Response {
    let fill = if active { p.selection } else { Color32::TRANSPARENT };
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
}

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
