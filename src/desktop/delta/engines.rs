//! Universal off-thread visual diff computers for the Delta / Change Map engine.
//!
//! All work runs off the UI thread on a worker-owned read-only SQLite connection
//! with a strict stat-before-read guard and per-format byte caps.

use super::{
    ArchiveDeltaData, ChangeKind, CodeDeltaData, CodeHunkLine, DeltaKey, DeltaResult, DeltaVisual,
    DocumentDeltaData, ImageDeltaData, MetricDeltaRow, MetricsDeltaData,
};
use crate::desktop::renderers::kicad::diff::{compute_kicad_diff, KicadDiff};
use crate::desktop::renderers::probe::probe_path;
use crate::desktop::theme;
use eframe::egui::{Color32, ColorImage};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, OnceLock};

const CAP_KICAD: u64 = 24 * 1024 * 1024;
const CAP_IMAGE: u64 = 32 * 1024 * 1024;
const CAP_METRICS: u64 = 8 * 1024 * 1024;
const CAP_DOCUMENT: u64 = 6 * 1024 * 1024;
const CAP_ARCHIVE: u64 = 32 * 1024 * 1024;
const CAP_CODE: u64 = 4 * 1024 * 1024;

const IMAGE_MAX_PIXELS: u64 = 64 * 1024 * 1024;
const IMAGE_MAX_DIM: u32 = 8192;
const IMAGE_MAX_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
const IMAGE_THUMB_MAX_DIM: u32 = 512;
const HEATMAP_DELTA_THRESHOLD: i16 = 14;
const MAX_ZIP_ENTRIES: usize = 50_000;

const JSON_DEPTH_CAP: usize = 16;
const METRIC_MAX_ROWS: usize = 200;
const CSV_MAX_ROWS: usize = 100_000;
const JSONL_MAX_LINES: usize = 50_000;
const ARCHIVE_MAX_LISTED: usize = 1_000;

const MYERS_MAX_D: usize = 2048;
const CODE_HUNK_CONTEXT: usize = 2;
const CODE_MAX_HUNK_LINES: usize = 180;
const CODE_MAX_LINE_CHARS: usize = 240;
const MAX_CHANGED_SYMBOLS: usize = 8;

const CHIP_ADD: Color32 = theme::GREEN;
const CHIP_DEL: Color32 = theme::CORAL;
const CHIP_MOD: Color32 = Color32::from_rgb(232, 178, 94);
const CHIP_INFO: Color32 = theme::TEAL;
const CHIP_MUTED: Color32 = Color32::from_rgb(160, 166, 172);

#[derive(Clone, Debug)]
struct BlobStat {
    bytes: u64,
    media: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DispatchKind {
    Kicad,
    Image { is_svg: bool },
    Json,
    Jsonl,
    Csv { delimiter: u8 },
    Yaml,
    Toml,
    Report,
    Xml,
    Markdown,
    Notebook,
    Archive,
    Code,
    Binary,
    UnknownMaybeText,
}

/// Compute a visual/structural delta between `key.prev_digest` (if any) and `key.curr_digest`.
///
/// Performs a stat-before-read guard against `objects` before loading any blob bytes.
pub fn compute_delta(conn: &Connection, key: &DeltaKey) -> DeltaResult {
    match compute_delta_checked(conn, key) {
        Ok(res) => res,
        Err(err) => finish_result(
            key.clone(),
            "Read error".to_owned(),
            vec![("Error".to_owned(), CHIP_DEL)],
            DeltaVisual::SummaryOnly {
                detail: format!("Could not read object from workspace store: {err}"),
            },
        ),
    }
}

/// Like [`compute_delta`], but surfaces transient SQLite I/O or interruption errors as `Err`
/// so background workers can drop and reconnect without permanently caching transient failures.
pub(crate) fn compute_delta_checked(
    conn: &Connection,
    key: &DeltaKey,
) -> Result<DeltaResult, rusqlite::Error> {
    // Instant metadata-only fast path with 0 blob reads.
    if key.prev_digest.as_deref() == Some(key.curr_digest.as_str()) {
        return Ok(finish_result(
            key.clone(),
            "Unchanged".to_owned(),
            vec![("Metadata".to_owned(), CHIP_MUTED)],
            DeltaVisual::SummaryOnly {
                detail: "Content unchanged (metadata / path update)".to_owned(),
            },
        ));
    }

    // Stat-before-read guard: query length(bytes) and media first.
    let curr_stat = match stat_object(conn, &key.curr_digest)? {
        Some(stat) => stat,
        None => {
            return Ok(finish_result(
                key.clone(),
                "Blob unavailable".to_owned(),
                vec![("Missing".to_owned(), CHIP_MUTED)],
                DeltaVisual::SummaryOnly {
                    detail: "Current revision bytes are not retained in the object store."
                        .to_owned(),
                },
            ));
        }
    };

    let prev_stat = match key.prev_digest.as_deref() {
        Some(prev) => stat_object(conn, prev)?,
        None => None,
    };

    let prev_bytes_len = prev_stat.as_ref().map(|s| s.bytes);
    let max_blob_len = curr_stat.bytes.max(prev_bytes_len.unwrap_or(0));

    let media = if !curr_stat.media.trim().is_empty() {
        curr_stat.media.as_str()
    } else {
        prev_stat
            .as_ref()
            .map(|s| s.media.as_str())
            .unwrap_or_default()
    };

    let ext = extract_ext(&key.path);
    let kind = classify_dispatch(&key.path, &ext, media);

    let cap = match kind {
        DispatchKind::Kicad => CAP_KICAD,
        DispatchKind::Image { .. } => CAP_IMAGE,
        DispatchKind::Json
        | DispatchKind::Jsonl
        | DispatchKind::Csv { .. }
        | DispatchKind::Yaml
        | DispatchKind::Toml
        | DispatchKind::Report
        | DispatchKind::Xml => CAP_METRICS,
        DispatchKind::Markdown | DispatchKind::Notebook => CAP_DOCUMENT,
        DispatchKind::Archive => CAP_ARCHIVE,
        DispatchKind::Code | DispatchKind::UnknownMaybeText => CAP_CODE,
        DispatchKind::Binary => {
            return Ok(binary_summary_result(
                key,
                prev_bytes_len,
                curr_stat.bytes,
                None,
            ));
        }
    };

    if max_blob_len > cap {
        return Ok(binary_summary_result(
            key,
            prev_bytes_len,
            curr_stat.bytes,
            Some(format!(
                "Exceeds {} inline diff cap",
                format_bytes(cap)
            )),
        ));
    }

    let curr_bytes = match read_object_bytes(conn, &key.curr_digest)? {
        Some(b) => b,
        None => {
            return Ok(binary_summary_result(
                key,
                prev_bytes_len,
                curr_stat.bytes,
                Some("Current blob bytes unavailable".to_owned()),
            ));
        }
    };

    let prev_bytes = match (key.prev_digest.as_deref(), prev_stat.is_some()) {
        (Some(prev), true) => read_object_bytes(conn, prev)?,
        _ => None,
    };

    Ok(match kind {
        DispatchKind::Kicad => compute_kicad_result(
            key,
            &ext,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Image { is_svg } => compute_image_result(
            key,
            &ext,
            is_svg,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Json => compute_json_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Jsonl => compute_jsonl_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Csv { delimiter } => compute_csv_result(
            key,
            delimiter,
            &ext,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Yaml => compute_kv_structured_result(
            key,
            "YAML",
            KvSyntax::Yaml,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Toml => compute_kv_structured_result(
            key,
            "TOML",
            KvSyntax::Toml,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Report => compute_report_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Xml => compute_xml_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Markdown => compute_markdown_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Notebook => compute_notebook_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Archive => compute_archive_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Code | DispatchKind::UnknownMaybeText => compute_code_result(
            key,
            prev_bytes.as_deref(),
            &curr_bytes,
            prev_bytes_len,
            curr_stat.bytes,
        ),
        DispatchKind::Binary => binary_summary_result(key, prev_bytes_len, curr_stat.bytes, None),
    })
}

fn stat_object(conn: &Connection, digest: &str) -> Result<Option<BlobStat>, rusqlite::Error> {
    let mut stmt =
        conn.prepare_cached("SELECT length(bytes), media FROM objects WHERE digest = ?1")?;
    let row: Option<(i64, String)> = stmt
        .query_row([digest], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(row.map(|(len, media)| BlobStat {
        bytes: u64::try_from(len).unwrap_or(0),
        media,
    }))
}

fn read_object_bytes(conn: &Connection, digest: &str) -> Result<Option<Vec<u8>>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached("SELECT bytes FROM objects WHERE digest = ?1")?;
    stmt.query_row([digest], |r| r.get::<_, Vec<u8>>(0))
        .optional()
}

fn extract_ext(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    Path::new(base)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn classify_dispatch(path: &str, ext: &str, media: &str) -> DispatchKind {
    let media_lc = media.trim().to_ascii_lowercase();
    let media_base = media_lc.split(';').next().unwrap_or("").trim();

    // 1. KiCad
    if matches!(ext, "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym") {
        return DispatchKind::Kicad;
    }

    // 2. Images & SVGs
    if ext == "svg" || media_base == "image/svg+xml" {
        return DispatchKind::Image { is_svg: true };
    }
    if matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico")
        || (media_base.starts_with("image/") && !media_base.contains("svg"))
    {
        return DispatchKind::Image { is_svg: false };
    }

    // 4. Markdown & Jupyter Notebooks (checked before generic JSON so .ipynb routes here)
    if ext == "ipynb" || media_base == "application/x-ipynb+json" {
        return DispatchKind::Notebook;
    }
    if matches!(ext, "md" | "markdown" | "mdown" | "mkd") || media_base == "text/markdown" {
        return DispatchKind::Markdown;
    }

    // 3. Structured Data & Metrics
    if ext == "json" || media_base == "application/json" || media_base.ends_with("+json") {
        return DispatchKind::Json;
    }
    if matches!(ext, "jsonl" | "ndjson")
        || matches!(media_base, "application/x-ndjson" | "application/jsonl")
    {
        return DispatchKind::Jsonl;
    }
    if ext == "tsv" || media_base == "text/tab-separated-values" {
        return DispatchKind::Csv { delimiter: b'\t' };
    }
    if ext == "csv" || media_base == "text/csv" {
        return DispatchKind::Csv { delimiter: b',' };
    }
    if matches!(ext, "yaml" | "yml")
        || matches!(media_base, "application/yaml" | "text/yaml" | "application/x-yaml")
    {
        return DispatchKind::Yaml;
    }
    if ext == "toml" || matches!(media_base, "application/toml" | "text/toml") {
        return DispatchKind::Toml;
    }
    if ext == "rpt" {
        return DispatchKind::Report;
    }
    if ext == "xml" || matches!(media_base, "application/xml" | "text/xml") {
        return DispatchKind::Xml;
    }

    // 5. Archives (ZIP-based containers)
    if matches!(
        ext,
        "zip" | "3mf" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" | "jar" | "whl"
    ) || media_base == "application/zip"
    {
        return DispatchKind::Archive;
    }

    // Known non-ZIP binaries — avoid reading blob bytes at all.
    if matches!(
        ext,
        "pdf"
            | "stl"
            | "glb"
            | "wasm"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "mp3"
            | "wav"
            | "ogg"
            | "flac"
            | "m4a"
            | "mp4"
            | "mov"
            | "avi"
            | "mkv"
            | "webm"
            | "tar"
            | "gz"
            | "tgz"
            | "zst"
            | "xz"
            | "bz2"
            | "7z"
            | "rar"
            | "exe"
            | "so"
            | "dylib"
            | "dll"
            | "o"
            | "a"
            | "bin"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "mid"
            | "midi"
            | "psd"
            | "tif"
            | "tiff"
            | "parquet"
            | "arrow"
            | "npy"
            | "npz"
            | "h5"
            | "hdf5"
            | "pt"
            | "pth"
            | "onnx"
            | "safetensors"
    ) || media_base.starts_with("audio/")
        || media_base.starts_with("video/")
        || matches!(
            media_base,
            "application/pdf"
                | "application/wasm"
                | "application/gzip"
                | "application/x-tar"
                | "application/vnd.sqlite3"
                | "application/x-sqlite3"
        )
    {
        return DispatchKind::Binary;
    }

    // 6. Code / HDL / SPICE / Text
    if matches!(
        ext,
        "py" | "pyi"
            | "rs"
            | "c"
            | "h"
            | "cpp"
            | "cc"
            | "cxx"
            | "hpp"
            | "hh"
            | "hxx"
            | "v"
            | "sv"
            | "svh"
            | "vh"
            | "vhdl"
            | "vhd"
            | "cir"
            | "sp"
            | "spice"
            | "net"
            | "lib"
            | "mod"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "js"
            | "mjs"
            | "cjs"
            | "jsx"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "html"
            | "htm"
            | "sql"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "rb"
            | "php"
            | "lua"
            | "r"
            | "m"
            | "jl"
            | "pl"
            | "pm"
            | "scala"
            | "zig"
            | "nim"
            | "cs"
            | "fs"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "ml"
            | "mli"
            | "clj"
            | "dart"
            | "txt"
            | "log"
            | "cfg"
            | "ini"
            | "conf"
            | "env"
            | "cmake"
            | "mk"
            | "diff"
            | "patch"
            | "tex"
            | "bib"
            | "rst"
            | "adoc"
            | "dot"
            | "gv"
            | "mmd"
            | "mermaid"
            | "gbr"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gm1"
            | "drl"
            | "xln"
            | "gcode"
            | "nc"
            | "scad"
            | "step"
            | "stp"
            | "obj"
            | "kicad_pro"
            | "kicad_dru"
            | "kicad_prl"
            | "kicad_wks"
            | "gitignore"
            | "dockerignore"
    ) || media_base.starts_with("text/")
    {
        return DispatchKind::Code;
    }

    let pres = probe_path(path, (!media_base.is_empty()).then_some(media_base));
    match pres.discipline {
        "Code" | "Docs" | "Data" | "Logs" | "Diffs" | "Diagrams" | "EDA" | "CAM" => {
            DispatchKind::Code
        }
        "Media" | "Archives" | "Databases" => DispatchKind::Binary,
        _ => DispatchKind::UnknownMaybeText,
    }
}

fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    if let Some((rest, le)) = bytes
        .strip_prefix(&[0xFF, 0xFE])
        .map(|s| (s, true))
        .or_else(|| bytes.strip_prefix(&[0xFE, 0xFF]).map(|s| (s, false)))
    {
        let even = rest.len() - (rest.len() % 2);
        let units: Vec<u16> = rest[..even]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if body
        .iter()
        .take(4096)
        .any(|b| matches!(b, 0..=7 | 14..=26 | 28..=31 | 127))
    {
        return None;
    }
    match std::str::from_utf8(body) {
        Ok(s) => Some(s.to_owned()),
        Err(_) => Some(String::from_utf8_lossy(body).into_owned()),
    }
}

// ===========================================================================
// Engine 1: KiCad (.kicad_sch, .kicad_pcb, .kicad_mod, .kicad_sym)
// ===========================================================================

fn compute_kicad_result(
    key: &DeltaKey,
    ext: &str,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_str) = decode_text(curr_bytes) else {
        return binary_summary_result(
            key,
            prev_len,
            curr_len,
            Some("KiCad file is not valid UTF-8 text".to_owned()),
        );
    };
    let prev_str = match prev_bytes {
        Some(bytes) => match decode_text(bytes) {
            Some(s) => s,
            None => String::new(),
        },
        None => String::new(),
    };

    match compute_kicad_diff(ext, &prev_str, &curr_str) {
        Ok(diff) => {
            let headline = diff.summary_line();
            let chips = diff.summary_chips();
            finish_result(
                key.clone(),
                headline,
                chips,
                DeltaVisual::Kicad(Arc::new(diff)),
            )
        }
        Err(err) => binary_summary_result(
            key,
            prev_len,
            curr_len,
            Some(format!("KiCad diff fallback: {err}")),
        ),
    }
}

// ===========================================================================
// Engine 2: Images & SVGs
// ===========================================================================

fn svg_fontdb() -> &'static Arc<resvg::usvg::fontdb::Database> {
    static DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_font_data(include_bytes!("../fonts/Inter-Regular.ttf").to_vec());
        db.load_font_data(include_bytes!("../fonts/DejaVuSansMono.ttf").to_vec());
        db.set_sans_serif_family("Inter Variable");
        db.set_serif_family("Inter Variable");
        db.set_monospace_family("DejaVu Sans Mono");
        Arc::new(db)
    })
}

fn decode_svg_thumb(bytes: &[u8]) -> Result<([usize; 2], ColorImage), String> {
    let mut options = resvg::usvg::Options {
        font_family: "Inter Variable".into(),
        fontdb: Arc::clone(svg_fontdb()),
        ..Default::default()
    };
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);

    let tree = resvg::usvg::Tree::from_data(bytes, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let src_w = size.width().max(1.0);
    let src_h = size.height().max(1.0);
    let orig_dims = [src_w.ceil() as usize, src_h.ceil() as usize];

    let max_side = src_w.max(src_h);
    let scale = if max_side > IMAGE_THUMB_MAX_DIM as f32 {
        IMAGE_THUMB_MAX_DIM as f32 / max_side
    } else {
        (IMAGE_THUMB_MAX_DIM as f32 / max_side).min(2.0).max(1.0)
    };
    let target_w = (src_w * scale)
        .round()
        .clamp(1.0, IMAGE_THUMB_MAX_DIM as f32) as u32;
    let target_h = (src_h * scale)
        .round()
        .clamp(1.0, IMAGE_THUMB_MAX_DIM as f32) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h)
        .ok_or_else(|| "SVG dimensions are invalid".to_owned())?;
    let sx = target_w as f32 / src_w;
    let sy = target_h as f32 / src_h;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    let img = ColorImage::from_rgba_premultiplied(
        [target_w as usize, target_h as usize],
        pixmap.data(),
    );
    Ok((orig_dims, img))
}

fn image_decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(IMAGE_MAX_DIM);
    limits.max_image_height = Some(IMAGE_MAX_DIM);
    limits.max_alloc = Some(IMAGE_MAX_ALLOC_BYTES);
    limits
}

fn decode_raster_thumb(bytes: &[u8], ext: &str) -> Result<([usize; 2], ColorImage), String> {
    let make_reader = || {
        let mut r = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .unwrap_or_else(|_| image::ImageReader::new(Cursor::new(bytes)));
        if r.format().is_none() {
            if let Some(fmt) = image::ImageFormat::from_extension(ext) {
                r.set_format(fmt);
            }
        }
        r.limits(image_decode_limits());
        r
    };

    if let Ok((w, h)) = make_reader().into_dimensions() {
        if w > IMAGE_MAX_DIM || h > IMAGE_MAX_DIM {
            return Err(format!(
                "Image {w}\u{00d7}{h} exceeds {IMAGE_MAX_DIM}px safety limit"
            ));
        }
        let pixels = u64::from(w).saturating_mul(u64::from(h));
        if pixels > IMAGE_MAX_PIXELS {
            return Err(format!("Image {w}\u{00d7}{h} exceeds 64 MP safety limit"));
        }
    }

    let decoded = make_reader()
        .decode()
        .map_err(|e| format!("Image decode failed: {e}"))?;

    let orig_w = decoded.width().max(1);
    let orig_h = decoded.height().max(1);
    if orig_w > IMAGE_MAX_DIM || orig_h > IMAGE_MAX_DIM {
        return Err(format!(
            "Image {orig_w}\u{00d7}{orig_h} exceeds {IMAGE_MAX_DIM}px safety limit"
        ));
    }
    if u64::from(orig_w).saturating_mul(u64::from(orig_h)) > IMAGE_MAX_PIXELS {
        return Err(format!(
            "Image {orig_w}\u{00d7}{orig_h} exceeds 64 MP safety limit"
        ));
    }

    let resized = if orig_w > IMAGE_THUMB_MAX_DIM || orig_h > IMAGE_THUMB_MAX_DIM {
        decoded.resize(
            IMAGE_THUMB_MAX_DIM,
            IMAGE_THUMB_MAX_DIM,
            image::imageops::FilterType::Triangle,
        )
    } else {
        decoded
    };
    let rgba = resized.to_rgba8();
    let img = ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    Ok(([orig_w as usize, orig_h as usize], img))
}

fn resample_color_image(src: &ColorImage, target_w: usize, target_h: usize) -> ColorImage {
    let sw = src.size[0].max(1);
    let sh = src.size[1].max(1);
    if sw == target_w && sh == target_h {
        return src.clone();
    }
    let mut pixels = Vec::with_capacity(target_w.saturating_mul(target_h));
    let scale_x = sw as f32 / target_w as f32;
    let scale_y = sh as f32 / target_h as f32;

    for ty in 0..target_h {
        let fy = ((ty as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = fy - y0 as f32;

        for tx in 0..target_w {
            let fx = ((tx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = fx - x0 as f32;

            let p00 = src.pixels[y0 * sw + x0];
            let p10 = src.pixels[y0 * sw + x1];
            let p01 = src.pixels[y1 * sw + x0];
            let p11 = src.pixels[y1 * sw + x1];

            let bilerp = |c00: u8, c10: u8, c01: u8, c11: u8| -> u8 {
                let top = c00 as f32 + (c10 as f32 - c00 as f32) * wx;
                let bot = c01 as f32 + (c11 as f32 - c01 as f32) * wx;
                (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u8
            };

            pixels.push(Color32::from_rgba_premultiplied(
                bilerp(p00.r(), p10.r(), p01.r(), p11.r()),
                bilerp(p00.g(), p10.g(), p01.g(), p11.g()),
                bilerp(p00.b(), p10.b(), p01.b(), p11.b()),
                bilerp(p00.a(), p10.a(), p01.a(), p11.a()),
            ));
        }
    }

    ColorImage {
        size: [target_w, target_h],
        source_size: eframe::egui::vec2(target_w as f32, target_h as f32),
        pixels,
    }
}

fn compute_pixel_heatmap(
    before: &ColorImage,
    after: &ColorImage,
) -> (ColorImage, ColorImage, f32, Option<[f32; 4]>) {
    let w = after.size[0].max(1);
    let h = after.size[1].max(1);
    let aligned_before;
    let before_ref = if before.size == after.size {
        before
    } else {
        aligned_before = resample_color_image(before, w, h);
        &aligned_before
    };

    let total = w.saturating_mul(h);
    let mut dark_pixels = Vec::with_capacity(total);
    let mut light_pixels = Vec::with_capacity(total);
    let mut changed_count: usize = 0;
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;

    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let idx = row_off + x;
            let pb = before_ref.pixels[idx];
            let pa = after.pixels[idx];

            let dr = (pa.r() as i16 - pb.r() as i16).abs();
            let dg = (pa.g() as i16 - pb.g() as i16).abs();
            let db = (pa.b() as i16 - pb.b() as i16).abs();
            let da = (pa.a() as i16 - pb.a() as i16).abs();
            let max_delta = dr.max(dg).max(db).max(da);

            // Recover approximate unpremultiplied luminance for clean contrast on both themes.
            let lum = ((u32::from(pa.r()) * 77
                + u32::from(pa.g()) * 150
                + u32::from(pa.b()) * 29)
                >> 8) as u8;
            let dark_base = (lum / 3).saturating_add(22);
            let light_base = 224u8.saturating_sub((255u8.saturating_sub(lum)) / 4);

            if max_delta > HEATMAP_DELTA_THRESHOLD {
                changed_count += 1;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }

                let t = ((max_delta - HEATMAP_DELTA_THRESHOLD) as f32 / 140.0).clamp(0.42, 1.0);
                let is_added = if pa.a() > pb.a().saturating_add(16) {
                    true
                } else if pb.a() > pa.a().saturating_add(16) {
                    false
                } else {
                    let after_energy = i32::from(pa.r())
                        + i32::from(pa.g())
                        + i32::from(pa.b())
                        + i32::from(pa.a());
                    let before_energy = i32::from(pb.r())
                        + i32::from(pb.g())
                        + i32::from(pb.b())
                        + i32::from(pb.a());
                    after_energy >= before_energy
                };

                // Graphite Dark: luminous emerald (+) / glowing coral (−)
                let (dhr, dhg, dhb) = if is_added {
                    (74.0_f32, 232.0_f32, 162.0_f32)
                } else {
                    (248.0_f32, 106.0_f32, 100.0_f32)
                };
                let db_f = dark_base as f32;
                let dr_out = (db_f + (dhr - db_f) * t).round().clamp(0.0, 255.0) as u8;
                let dg_out = (db_f + (dhg - db_f) * t).round().clamp(0.0, 255.0) as u8;
                let db_out = (db_f + (dhb - db_f) * t).round().clamp(0.0, 255.0) as u8;
                let alpha_out = (180.0_f32 + 75.0_f32 * t).round().clamp(0.0, 255.0) as u8;
                dark_pixels.push(Color32::from_rgba_unmultiplied(
                    dr_out, dg_out, db_out, alpha_out,
                ));

                // Paper Light: crisp studio emerald (+) / deep vermilion-coral (−) on warm vellum
                let (lhr, lhg, lhb) = if is_added {
                    (18.0_f32, 144.0_f32, 92.0_f32)
                } else {
                    (204.0_f32, 52.0_f32, 58.0_f32)
                };
                let lb_f = light_base as f32;
                let lr_out = (lb_f + (lhr - lb_f) * t).round().clamp(0.0, 255.0) as u8;
                let lg_out = (lb_f + (lhg - lb_f) * t).round().clamp(0.0, 255.0) as u8;
                let lb_out = (lb_f + (lhb - lb_f) * t).round().clamp(0.0, 255.0) as u8;
                light_pixels.push(Color32::from_rgba_unmultiplied(
                    lr_out, lg_out, lb_out, alpha_out,
                ));
            } else {
                let alpha = pa.a().max(pb.a());
                if alpha < 12 {
                    // Keep transparent regions genuinely transparent so theme checkerboard shines through.
                    dark_pixels.push(Color32::TRANSPARENT);
                    light_pixels.push(Color32::TRANSPARENT);
                } else {
                    let ghost_a = ((u32::from(alpha) * 204) / 255) as u8;
                    dark_pixels.push(Color32::from_rgba_unmultiplied(
                        dark_base, dark_base, dark_base, ghost_a,
                    ));
                    light_pixels.push(Color32::from_rgba_unmultiplied(
                        light_base,
                        light_base.saturating_sub(2),
                        light_base.saturating_sub(6),
                        ghost_a,
                    ));
                }
            }
        }
    }

    let changed_pct = if total > 0 {
        (changed_count as f32 * 100.0) / (total as f32)
    } else {
        0.0
    };
    let bbox = if changed_count > 0 {
        Some([
            min_x as f32 / w as f32,
            min_y as f32 / h as f32,
            (max_x + 1) as f32 / w as f32,
            (max_y + 1) as f32 / h as f32,
        ])
    } else {
        None
    };

    let heatmap_dark = ColorImage {
        size: [w, h],
        source_size: eframe::egui::vec2(w as f32, h as f32),
        pixels: dark_pixels,
    };
    let heatmap_light = ColorImage {
        size: [w, h],
        source_size: eframe::egui::vec2(w as f32, h as f32),
        pixels: light_pixels,
    };
    (heatmap_dark, heatmap_light, changed_pct, bbox)
}

fn compute_image_result(
    key: &DeltaKey,
    ext: &str,
    is_svg: bool,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let decode = |bytes: &[u8]| {
        if is_svg {
            decode_svg_thumb(bytes)
        } else {
            decode_raster_thumb(bytes, ext)
        }
    };

    let (after_size, after_img) = match decode(curr_bytes) {
        Ok(pair) => pair,
        Err(err) => {
            return binary_summary_result(key, prev_len, curr_len, Some(err));
        }
    };

    let before_decoded = prev_bytes.and_then(|b| decode(b).ok());
    let (
        before_size,
        before_rgba,
        heatmap_rgba,
        heatmap_light_rgba,
        changed_pct,
        changed_bbox_norm,
        headline,
        chips,
    ) = match before_decoded {
        Some((b_size, b_img)) => {
            let (heatmap_dark, heatmap_light, pct, bbox) = compute_pixel_heatmap(&b_img, &after_img);
            let dims = if b_size == after_size {
                format!("{}\u{00d7}{}", after_size[0], after_size[1])
            } else {
                format!(
                    "{}\u{00d7}{} \u{2192} {}\u{00d7}{}",
                    b_size[0], b_size[1], after_size[0], after_size[1]
                )
            };
            let headline = format!("{pct:.1}% visual delta \u{00b7} {dims}");
            let mut chips = vec![
                (
                    format!("{pct:.1}% changed"),
                    if pct > 0.05 { CHIP_MOD } else { CHIP_MUTED },
                ),
                (
                    format!("{}\u{00d7}{}", after_size[0], after_size[1]),
                    CHIP_INFO,
                ),
            ];
            if is_svg {
                chips.push(("SVG".to_owned(), CHIP_INFO));
            }
            (
                Some(b_size),
                Some(Arc::new(b_img)),
                Some(Arc::new(heatmap_dark)),
                Some(Arc::new(heatmap_light)),
                Some(pct),
                bbox,
                headline,
                chips,
            )
        }
        None => {
            let dims = format!("{}\u{00d7}{}", after_size[0], after_size[1]);
            let label = if is_svg { "New SVG" } else { "New image" };
            let headline = format!("{label} \u{00b7} {dims}");
            let mut chips = vec![("New".to_owned(), CHIP_ADD), (dims, CHIP_INFO)];
            if is_svg {
                chips.push(("SVG".to_owned(), CHIP_INFO));
            }
            (None, None, None, None, None, None, headline, chips)
        }
    };

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Image(ImageDeltaData {
            before_size,
            after_size,
            before_rgba,
            after_rgba: Arc::new(after_img),
            heatmap_rgba,
            heatmap_light_rgba,
            changed_pct,
            changed_bbox_norm,
        }),
    )
}

// ===========================================================================
// Engine 3: Structured Data & Metrics (JSON, JSONL, CSV/TSV, YAML, TOML, RPT, XML)
// ===========================================================================

fn make_metric_row(
    key: String,
    before: String,
    after: String,
    numeric_before: Option<f64>,
    numeric_after: Option<f64>,
    kind: ChangeKind,
) -> MetricDeltaRow {
    let (numeric_delta, pct_delta) = match (numeric_before, numeric_after) {
        (Some(a), Some(b)) if a.is_finite() && b.is_finite() => {
            let delta = b - a;
            let pct = if a.abs() > 1e-12 {
                Some((delta / a.abs()) * 100.0)
            } else {
                None
            };
            (Some(delta), pct)
        }
        _ => (None, None),
    };
    MetricDeltaRow {
        key,
        before,
        after,
        numeric_before,
        numeric_after,
        numeric_delta,
        pct_delta,
        kind,
    }
}

fn format_num(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if v.abs() < 1e-12 {
        return "0".to_owned();
    }
    let rounded = v.round();
    if (v - rounded).abs() < 1e-9 && v.abs() < 1e13 {
        return format!("{:.0}", rounded);
    }
    let abs = v.abs();
    let s = if abs >= 1000.0 {
        format!("{v:.2}")
    } else if abs >= 1.0 {
        format!("{v:.3}")
    } else if abs >= 0.001 {
        format!("{v:.4}")
    } else {
        format!("{v:.3e}")
    };
    if s.contains('e') || s.contains('E') {
        s
    } else {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn format_signed_num(v: f64) -> String {
    if v > 0.0 {
        format!("+{}", format_num(v))
    } else {
        format_num(v)
    }
}

fn format_json_scalar(val: &Value) -> (String, Option<f64>) {
    match val {
        Value::Null => ("null".to_owned(), None),
        Value::Bool(b) => (b.to_string(), None),
        Value::Number(n) => {
            let num = n.as_f64();
            let text = num.map(format_num).unwrap_or_else(|| n.to_string());
            (text, num)
        }
        Value::String(s) => (truncate_str(s, 72), None),
        Value::Array(arr) => (format!("[{} items]", arr.len()), None),
        Value::Object(map) => (format!("{{{} keys}}", map.len()), None),
    }
}

fn metric_key_priority(key: &str) -> u8 {
    let lc = key.to_ascii_lowercase();
    if lc.contains("error")
        || lc.contains("violation")
        || lc.contains("drc")
        || lc.contains("erc")
        || lc.contains("unconnected")
        || lc.contains("fail")
    {
        0
    } else if lc.contains("warn")
        || lc.contains("efficiency")
        || lc.contains("margin")
        || lc.contains("temp")
        || lc.contains("loss")
        || lc.contains("power")
        || lc.contains("clearance")
        || lc.contains("score")
        || lc.contains("pass")
        || lc.contains("accuracy")
        || lc.contains("yield")
    {
        1
    } else {
        2
    }
}

fn prioritize_metric_rows(rows: &mut Vec<MetricDeltaRow>) {
    rows.sort_by(|a, b| {
        let rank = |r: &MetricDeltaRow| -> (u8, u8) {
            let has_num_delta = r.numeric_delta.is_some();
            let has_num = r.numeric_before.is_some() || r.numeric_after.is_some();
            let tier = match (has_num_delta, has_num, r.kind) {
                (true, _, ChangeKind::Modified) => 0,
                (true, _, _) => 1,
                (false, true, _) => 2,
                (false, false, ChangeKind::Modified) => 3,
                (false, false, ChangeKind::Created) => 4,
                _ => 5,
            };
            (tier, metric_key_priority(&r.key))
        };
        let ra = rank(a);
        let rb = rank(b);
        ra.cmp(&rb)
            .then_with(|| {
                let mag_a = a
                    .pct_delta
                    .map(f64::abs)
                    .or_else(|| a.numeric_delta.map(f64::abs))
                    .unwrap_or(0.0);
                let mag_b = b
                    .pct_delta
                    .map(f64::abs)
                    .or_else(|| b.numeric_delta.map(f64::abs))
                    .unwrap_or(0.0);
                mag_b
                    .partial_cmp(&mag_a)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.key.cmp(&b.key))
    });
    rows.truncate(METRIC_MAX_ROWS);
}

fn build_metrics_headline_and_chips(
    data: &MetricsDeltaData,
    is_created: bool,
) -> (String, Vec<(String, Color32)>) {
    let mut parts: Vec<String> = Vec::new();
    let mut chips: Vec<(String, Color32)> = Vec::new();

    if let Some((before_n, after_n)) = data.row_delta {
        if is_created {
            parts.push(format!("{after_n} rows"));
            chips.push((format!("{after_n} rows"), CHIP_ADD));
        } else if before_n != after_n {
            let diff = after_n as isize - before_n as isize;
            let txt = if diff > 0 {
                format!("+{diff} rows")
            } else {
                format!("\u{2212}{} rows", diff.unsigned_abs())
            };
            parts.push(txt.clone());
            chips.push((txt, if diff > 0 { CHIP_ADD } else { CHIP_DEL }));
        }
    }

    if let Some(top) = data
        .rows
        .iter()
        .find(|r| r.numeric_delta.is_some() && r.kind == ChangeKind::Modified)
    {
        if let (Some(b), Some(a), Some(d)) =
            (top.numeric_before, top.numeric_after, top.numeric_delta)
        {
            let short_key = top.key.rsplit('.').next().unwrap_or(&top.key);
            parts.push(format!(
                "{short_key}: {} \u{2192} {} ({})",
                format_num(b),
                format_num(a),
                format_signed_num(d)
            ));
        }
    } else if is_created {
        if let Some(top) = data.rows.iter().find(|r| r.numeric_after.is_some()) {
            let short_key = top.key.rsplit('.').next().unwrap_or(&top.key);
            parts.push(format!("{short_key}: {}", top.after));
        }
    }

    let mut key_summary = Vec::new();
    if data.added_keys > 0 {
        let s = format!("+{} {}", data.added_keys, plural(data.added_keys, "key", "keys"));
        key_summary.push(s);
        chips.push((format!("+{}", data.added_keys), CHIP_ADD));
    }
    if data.modified_keys > 0 {
        let s = format!(
            "~{} {}",
            data.modified_keys,
            plural(data.modified_keys, "key", "keys")
        );
        key_summary.push(s);
        chips.push((format!("~{}", data.modified_keys), CHIP_MOD));
    }
    if data.removed_keys > 0 {
        let s = format!(
            "\u{2212}{} {}",
            data.removed_keys,
            plural(data.removed_keys, "key", "keys")
        );
        key_summary.push(s);
        chips.push((format!("\u{2212}{}", data.removed_keys), CHIP_DEL));
    }
    if !key_summary.is_empty() && parts.len() < 2 {
        parts.push(key_summary.join(" \u{00b7} "));
    }

    if chips.is_empty() {
        chips.push((data.format_label.clone(), CHIP_INFO));
    } else if chips.len() < 3 {
        chips.push((data.format_label.clone(), CHIP_INFO));
    }

    let headline = if parts.is_empty() {
        if is_created {
            format!("New {} data", data.format_label)
        } else {
            format!("{} updated", data.format_label)
        }
    } else {
        parts.join(" \u{00b7} ")
    };

    (headline, chips)
}

fn diff_json_values(
    prefix: &str,
    before: Option<&Value>,
    after: Option<&Value>,
    depth: usize,
    rows: &mut Vec<MetricDeltaRow>,
    added_keys: &mut usize,
    removed_keys: &mut usize,
    modified_keys: &mut usize,
) {
    if depth > JSON_DEPTH_CAP || rows.len() >= METRIC_MAX_ROWS * 4 {
        return;
    }

    let label = if prefix.is_empty() {
        "(root)".to_owned()
    } else {
        prefix.to_owned()
    };

    match (before, after) {
        (None, Some(a)) => match a {
            Value::Object(map) if depth < JSON_DEPTH_CAP => {
                for (k, v) in map {
                    let next = join_path(prefix, k);
                    if matches!(v, Value::Object(_) | Value::Array(_)) && depth + 1 < JSON_DEPTH_CAP
                    {
                        diff_json_values(
                            &next,
                            None,
                            Some(v),
                            depth + 1,
                            rows,
                            added_keys,
                            removed_keys,
                            modified_keys,
                        );
                    } else {
                        *added_keys += 1;
                        let (s, num) = format_json_scalar(v);
                        rows.push(make_metric_row(
                            next,
                            String::new(),
                            s,
                            None,
                            num,
                            ChangeKind::Created,
                        ));
                    }
                }
            }
            _ => {
                *added_keys += 1;
                let (s, num) = format_json_scalar(a);
                rows.push(make_metric_row(
                    label,
                    String::new(),
                    s,
                    None,
                    num,
                    ChangeKind::Created,
                ));
            }
        },
        (Some(b), None) => match b {
            Value::Object(map) if depth < JSON_DEPTH_CAP => {
                for (k, v) in map {
                    let next = join_path(prefix, k);
                    if matches!(v, Value::Object(_)) && depth + 1 < JSON_DEPTH_CAP {
                        diff_json_values(
                            &next,
                            Some(v),
                            None,
                            depth + 1,
                            rows,
                            added_keys,
                            removed_keys,
                            modified_keys,
                        );
                    } else {
                        *removed_keys += 1;
                        let (s, num) = format_json_scalar(v);
                        rows.push(make_metric_row(
                            next,
                            s,
                            String::new(),
                            num,
                            None,
                            ChangeKind::Retired,
                        ));
                    }
                }
            }
            _ => {
                *removed_keys += 1;
                let (s, num) = format_json_scalar(b);
                rows.push(make_metric_row(
                    label,
                    s,
                    String::new(),
                    num,
                    None,
                    ChangeKind::Retired,
                ));
            }
        },
        (Some(b), Some(a)) => {
            if b == a {
                return;
            }
            match (b, a) {
                (Value::Object(bm), Value::Object(am)) => {
                    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
                    for k in bm.keys() {
                        all_keys.insert(k.as_str());
                    }
                    for k in am.keys() {
                        all_keys.insert(k.as_str());
                    }
                    for k in all_keys {
                        let next = join_path(prefix, k);
                        diff_json_values(
                            &next,
                            bm.get(k),
                            am.get(k),
                            depth + 1,
                            rows,
                            added_keys,
                            removed_keys,
                            modified_keys,
                        );
                    }
                }
                (Value::Array(ba), Value::Array(aa)) => {
                    if ba.len() != aa.len() {
                        *modified_keys += 1;
                        let len_key = if prefix.is_empty() {
                            "items".to_owned()
                        } else {
                            format!("{prefix}.length")
                        };
                        rows.push(make_metric_row(
                            len_key,
                            ba.len().to_string(),
                            aa.len().to_string(),
                            Some(ba.len() as f64),
                            Some(aa.len() as f64),
                            ChangeKind::Modified,
                        ));
                    }
                    // Try aligning object arrays by common ID key, otherwise compare by index.
                    if let Some(id_key) = find_array_id_key(ba, aa) {
                        let mut b_map: BTreeMap<String, &Value> = BTreeMap::new();
                        let mut a_map: BTreeMap<String, &Value> = BTreeMap::new();
                        for item in ba {
                            if let Some(id) = item.get(id_key).and_then(Value::as_str) {
                                b_map.insert(id.to_owned(), item);
                            }
                        }
                        for item in aa {
                            if let Some(id) = item.get(id_key).and_then(Value::as_str) {
                                a_map.insert(id.to_owned(), item);
                            }
                        }
                        let mut ids: BTreeSet<&str> = BTreeSet::new();
                        for k in b_map.keys() {
                            ids.insert(k.as_str());
                        }
                        for k in a_map.keys() {
                            ids.insert(k.as_str());
                        }
                        for id in ids.into_iter().take(64) {
                            let next = if prefix.is_empty() {
                                format!("[{id}]")
                            } else {
                                format!("{prefix}[{id}]")
                            };
                            diff_json_values(
                                &next,
                                b_map.get(id).copied(),
                                a_map.get(id).copied(),
                                depth + 1,
                                rows,
                                added_keys,
                                removed_keys,
                                modified_keys,
                            );
                        }
                    } else {
                        let max_idx = ba.len().max(aa.len()).min(32);
                        for i in 0..max_idx {
                            let next = if prefix.is_empty() {
                                format!("[{i}]")
                            } else {
                                format!("{prefix}[{i}]")
                            };
                            diff_json_values(
                                &next,
                                ba.get(i),
                                aa.get(i),
                                depth + 1,
                                rows,
                                added_keys,
                                removed_keys,
                                modified_keys,
                            );
                        }
                    }
                }
                (Value::Number(bn), Value::Number(an)) => {
                    let nb = bn.as_f64();
                    let na = an.as_f64();
                    if let (Some(fb), Some(fa)) = (nb, na) {
                        if (fa - fb).abs() <= 1e-12 {
                            return;
                        }
                    }
                    *modified_keys += 1;
                    let sb = nb.map(format_num).unwrap_or_else(|| bn.to_string());
                    let sa = na.map(format_num).unwrap_or_else(|| an.to_string());
                    rows.push(make_metric_row(
                        label,
                        sb,
                        sa,
                        nb,
                        na,
                        ChangeKind::Modified,
                    ));
                }
                _ => {
                    *modified_keys += 1;
                    let (sb, nb) = format_json_scalar(b);
                    let (sa, na) = format_json_scalar(a);
                    rows.push(make_metric_row(
                        label,
                        sb,
                        sa,
                        nb,
                        na,
                        ChangeKind::Modified,
                    ));
                }
            }
        }
        (None, None) => {}
    }
}

fn find_array_id_key(ba: &[Value], aa: &[Value]) -> Option<&'static str> {
    if ba.is_empty() && aa.is_empty() {
        return None;
    }
    for candidate in ["id", "name", "ref", "designator", "key"] {
        let mut seen = HashSet::new();
        let ok_b = ba.iter().all(|v| {
            v.get(candidate)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty() && seen.insert(s))
        });
        if !ok_b {
            continue;
        }
        seen.clear();
        let ok_a = aa.iter().all(|v| {
            v.get(candidate)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty() && seen.insert(s))
        });
        if ok_a {
            return Some(candidate);
        }
    }
    None
}

fn join_path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

fn compute_json_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let curr_val: Value = match serde_json::from_slice(curr_bytes) {
        Ok(v) => v,
        Err(_) => {
            return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
        }
    };
    let prev_val: Option<Value> = match prev_bytes {
        Some(bytes) => match serde_json::from_slice(bytes) {
            Ok(v) => Some(v),
            Err(_) => {
                return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
            }
        },
        None => None,
    };

    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;

    let row_delta = match (&prev_val, &curr_val) {
        (Some(Value::Array(ba)), Value::Array(aa)) => Some((ba.len(), aa.len())),
        (None, Value::Array(aa)) => Some((0, aa.len())),
        _ => None,
    };

    diff_json_values(
        "",
        prev_val.as_ref(),
        Some(&curr_val),
        0,
        &mut rows,
        &mut added_keys,
        &mut removed_keys,
        &mut modified_keys,
    );
    prioritize_metric_rows(&mut rows);

    let data = MetricsDeltaData {
        format_label: "JSON".to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta,
        rows,
    };
    let (headline, chips) = build_metrics_headline_and_chips(&data, prev_val.is_none());
    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

#[derive(Default)]
struct RunningStat {
    count: usize,
    sum: f64,
    max: f64,
    last: f64,
}

impl RunningStat {
    fn push(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        if self.count == 0 {
            self.max = v;
        } else if v > self.max {
            self.max = v;
        }
        self.count += 1;
        self.sum += v;
        self.last = v;
    }

    fn mean(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum / self.count as f64
        }
    }
}

fn scan_jsonl_stats(text: &str) -> (usize, BTreeMap<String, RunningStat>, Option<Value>) {
    let mut count = 0usize;
    let mut stats: BTreeMap<String, RunningStat> = BTreeMap::new();
    let mut last_obj: Option<Value> = None;
    for raw in text.lines().take(JSONL_MAX_LINES) {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        count += 1;
        if let Value::Object(map) = &val {
            for (k, v) in map {
                if let Some(num) = v.as_f64() {
                    stats.entry(k.clone()).or_default().push(num);
                }
            }
        }
        last_obj = Some(val);
    }
    (count, stats, last_obj)
}

fn compute_jsonl_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let prev_text = prev_bytes.and_then(decode_text);

    let (curr_n, curr_stats, curr_last) = scan_jsonl_stats(&curr_text);
    let (prev_n, prev_stats, prev_last) = match prev_text.as_deref() {
        Some(t) => scan_jsonl_stats(t),
        None => (0, BTreeMap::new(), None),
    };

    if curr_n == 0 && prev_n == 0 {
        return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
    }

    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;

    let mut all_cols: BTreeSet<&str> = BTreeSet::new();
    for k in prev_stats.keys() {
        all_cols.insert(k.as_str());
    }
    for k in curr_stats.keys() {
        all_cols.insert(k.as_str());
    }

    for col in all_cols {
        match (prev_stats.get(col), curr_stats.get(col)) {
            (Some(ps), Some(cs)) => {
                if (cs.last - ps.last).abs() > 1e-9 {
                    modified_keys += 1;
                    rows.push(make_metric_row(
                        format!("{col} (last)"),
                        format_num(ps.last),
                        format_num(cs.last),
                        Some(ps.last),
                        Some(cs.last),
                        ChangeKind::Modified,
                    ));
                }
                let pm = ps.mean();
                let cm = cs.mean();
                if (cm - pm).abs() > 1e-9 && (cm - cs.last).abs() > 1e-9 {
                    rows.push(make_metric_row(
                        format!("{col} (mean)"),
                        format_num(pm),
                        format_num(cm),
                        Some(pm),
                        Some(cm),
                        ChangeKind::Modified,
                    ));
                }
            }
            (None, Some(cs)) => {
                added_keys += 1;
                rows.push(make_metric_row(
                    col.to_owned(),
                    String::new(),
                    format_num(cs.last),
                    None,
                    Some(cs.last),
                    ChangeKind::Created,
                ));
            }
            (Some(ps), None) => {
                removed_keys += 1;
                rows.push(make_metric_row(
                    col.to_owned(),
                    format_num(ps.last),
                    String::new(),
                    Some(ps.last),
                    None,
                    ChangeKind::Retired,
                ));
            }
            (None, None) => {}
        }
    }

    if rows.is_empty() {
        if let (Some(pl), Some(cl)) = (prev_last.as_ref(), curr_last.as_ref()) {
            diff_json_values(
                "last",
                Some(pl),
                Some(cl),
                0,
                &mut rows,
                &mut added_keys,
                &mut removed_keys,
                &mut modified_keys,
            );
        }
    }

    prioritize_metric_rows(&mut rows);
    let data = MetricsDeltaData {
        format_label: "JSONL".to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta: Some((prev_n, curr_n)),
        rows,
    };
    let (headline, chips) = build_metrics_headline_and_chips(&data, prev_text.is_none());
    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

struct CsvProfile {
    headers: Vec<String>,
    row_count: usize,
    numeric: BTreeMap<String, RunningStat>,
    non_empty: BTreeMap<String, usize>,
}

fn detect_csv_delimiter(bytes: &[u8], default_delim: u8) -> u8 {
    if default_delim == b'\t' {
        return b'\t';
    }
    let first_line = bytes
        .split(|&b| b == b'\n')
        .next()
        .unwrap_or(bytes);
    let commas = first_line.iter().filter(|&&b| b == b',').count();
    let semis = first_line.iter().filter(|&&b| b == b';').count();
    let tabs = first_line.iter().filter(|&&b| b == b'\t').count();
    if tabs > commas && tabs > semis && tabs > 0 {
        b'\t'
    } else if semis > commas && semis > 0 {
        b';'
    } else {
        b','
    }
}

fn profile_csv(bytes: &[u8], default_delim: u8) -> Result<CsvProfile, String> {
    let delim = detect_csv_delimiter(bytes, default_delim);
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .has_headers(true)
        .from_reader(Cursor::new(body));

    let raw_headers = rdr.headers().map_err(|e| e.to_string())?.clone();
    let mut headers: Vec<String> = Vec::with_capacity(raw_headers.len());
    for (idx, h) in raw_headers.iter().enumerate() {
        let t = h.trim();
        if t.is_empty() {
            headers.push(format!("col_{}", idx + 1));
        } else {
            headers.push(t.to_owned());
        }
    }

    let mut row_count = 0usize;
    let mut numeric: BTreeMap<String, RunningStat> = BTreeMap::new();
    let mut non_empty: BTreeMap<String, usize> = BTreeMap::new();

    for rec in rdr.records().take(CSV_MAX_ROWS) {
        let Ok(record) = rec else {
            continue;
        };
        row_count += 1;
        for (i, field) in record.iter().enumerate() {
            let col_name = if let Some(name) = headers.get(i) {
                name.as_str()
            } else {
                continue;
            };
            let trimmed = field.trim();
            if trimmed.is_empty() {
                continue;
            }
            *non_empty.entry(col_name.to_owned()).or_insert(0) += 1;
            if let Some(val) = parse_loose_number(trimmed) {
                numeric.entry(col_name.to_owned()).or_default().push(val);
            }
        }
    }

    // Keep only columns where >= 50% of non-empty values parsed as numeric.
    numeric.retain(|col, stat| {
        let total = non_empty.get(col).copied().unwrap_or(0);
        total > 0 && stat.count * 2 >= total
    });

    Ok(CsvProfile {
        headers,
        row_count,
        numeric,
        non_empty,
    })
}

fn parse_loose_number(s: &str) -> Option<f64> {
    let trimmed = s.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.strip_suffix('%').unwrap_or(trimmed).trim();
    let no_sep: String = if cleaned.contains('_') {
        cleaned.chars().filter(|&c| c != '_').collect()
    } else {
        cleaned.to_owned()
    };
    no_sep.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn compute_csv_result(
    key: &DeltaKey,
    delimiter: u8,
    ext: &str,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let curr = match profile_csv(curr_bytes, delimiter) {
        Ok(p) => p,
        Err(_) => return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len),
    };
    let prev = match prev_bytes {
        Some(bytes) => profile_csv(bytes, delimiter).ok(),
        None => None,
    };

    let format_label = if ext == "tsv" || delimiter == b'\t' {
        "TSV"
    } else {
        "CSV"
    };

    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;
    let mut shifted_cols = 0usize;

    match &prev {
        Some(p) => {
            let prev_set: HashSet<&str> = p.headers.iter().map(String::as_str).collect();
            let curr_set: HashSet<&str> = curr.headers.iter().map(String::as_str).collect();

            for h in &curr.headers {
                if !prev_set.contains(h.as_str()) {
                    added_keys += 1;
                    let after_txt = curr
                        .numeric
                        .get(h)
                        .map(|s| format!("mean {}", format_num(s.mean())))
                        .unwrap_or_else(|| {
                            format!("{} values", curr.non_empty.get(h).copied().unwrap_or(0))
                        });
                    rows.push(make_metric_row(
                        format!("column:{h}"),
                        String::new(),
                        after_txt,
                        None,
                        curr.numeric.get(h).map(RunningStat::mean),
                        ChangeKind::Created,
                    ));
                }
            }
            for h in &p.headers {
                if !curr_set.contains(h.as_str()) {
                    removed_keys += 1;
                    let before_txt = p
                        .numeric
                        .get(h)
                        .map(|s| format!("mean {}", format_num(s.mean())))
                        .unwrap_or_else(|| {
                            format!("{} values", p.non_empty.get(h).copied().unwrap_or(0))
                        });
                    rows.push(make_metric_row(
                        format!("column:{h}"),
                        before_txt,
                        String::new(),
                        p.numeric.get(h).map(RunningStat::mean),
                        None,
                        ChangeKind::Retired,
                    ));
                }
            }

            for h in &curr.headers {
                if let (Some(ps), Some(cs)) = (p.numeric.get(h), curr.numeric.get(h)) {
                    let pm = ps.mean();
                    let cm = cs.mean();
                    let mean_changed = (cm - pm).abs() > 1e-9;
                    let max_changed = (cs.max - ps.max).abs() > 1e-9;
                    if mean_changed || max_changed {
                        shifted_cols += 1;
                        modified_keys += 1;
                    }
                    if mean_changed {
                        rows.push(make_metric_row(
                            format!("{h} (mean)"),
                            format_num(pm),
                            format_num(cm),
                            Some(pm),
                            Some(cm),
                            ChangeKind::Modified,
                        ));
                    }
                    if max_changed && (cs.max - cm).abs() > 1e-9 {
                        rows.push(make_metric_row(
                            format!("{h} (max)"),
                            format_num(ps.max),
                            format_num(cs.max),
                            Some(ps.max),
                            Some(cs.max),
                            ChangeKind::Modified,
                        ));
                    }
                }
            }
        }
        None => {
            for h in &curr.headers {
                added_keys += 1;
                if let Some(cs) = curr.numeric.get(h) {
                    rows.push(make_metric_row(
                        format!("{h} (mean)"),
                        String::new(),
                        format_num(cs.mean()),
                        None,
                        Some(cs.mean()),
                        ChangeKind::Created,
                    ));
                }
            }
        }
    }

    prioritize_metric_rows(&mut rows);
    let prev_rows = prev.as_ref().map(|p| p.row_count).unwrap_or(0);
    let data = MetricsDeltaData {
        format_label: format_label.to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta: Some((prev_rows, curr.row_count)),
        rows,
    };

    let mut chips = Vec::new();
    let headline = if prev.is_none() {
        chips.push((format!("{} rows", curr.row_count), CHIP_ADD));
        chips.push((format!("{} cols", curr.headers.len()), CHIP_INFO));
        format!(
            "New {format_label} \u{00b7} {} rows \u{00b7} {} columns",
            curr.row_count,
            curr.headers.len()
        )
    } else {
        let mut parts = Vec::new();
        let row_diff = curr.row_count as isize - prev_rows as isize;
        if row_diff != 0 {
            let txt = if row_diff > 0 {
                format!("+{row_diff} {}", plural(row_diff.unsigned_abs(), "row", "rows"))
            } else {
                format!(
                    "\u{2212}{} {}",
                    row_diff.unsigned_abs(),
                    plural(row_diff.unsigned_abs(), "row", "rows")
                )
            };
            chips.push((txt.clone(), if row_diff > 0 { CHIP_ADD } else { CHIP_DEL }));
            parts.push(txt);
        }
        if shifted_cols > 0 {
            let txt = format!(
                "{shifted_cols} {} shifted",
                plural(shifted_cols, "column", "columns")
            );
            chips.push((format!("~{shifted_cols} cols"), CHIP_MOD));
            parts.push(txt);
        }
        if added_keys > 0 {
            let txt = format!("+{added_keys} {}", plural(added_keys, "col", "cols"));
            chips.push((txt.clone(), CHIP_ADD));
            parts.push(txt);
        }
        if removed_keys > 0 {
            let txt = format!("\u{2212}{removed_keys} {}", plural(removed_keys, "col", "cols"));
            chips.push((txt.clone(), CHIP_DEL));
            parts.push(txt);
        }
        if chips.is_empty() {
            chips.push((format_label.to_owned(), CHIP_INFO));
        }
        if parts.is_empty() {
            format!("{format_label} values updated \u{00b7} {} rows", curr.row_count)
        } else {
            parts.join(" \u{00b7} ")
        }
    };

    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

#[derive(Clone, Copy)]
enum KvSyntax {
    Yaml,
    Toml,
}

fn parse_kv_map(text: &str, syntax: KvSyntax) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    match syntax {
        KvSyntax::Toml => {
            let mut section = String::new();
            for raw in text.lines() {
                let line = strip_hash_comment(raw).trim();
                if line.is_empty() {
                    continue;
                }
                if line.starts_with("[[") && line.ends_with("]]") {
                    section = line[2..line.len() - 2].trim().to_owned();
                    continue;
                }
                if line.starts_with('[') && line.ends_with(']') {
                    section = line[1..line.len() - 1].trim().to_owned();
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    let key_part = k.trim().trim_matches('"').trim_matches('\'');
                    let val_part = v.trim().trim_matches('"').trim_matches('\'');
                    if !key_part.is_empty() {
                        let full = join_path(&section, key_part);
                        out.insert(full, val_part.to_owned());
                    }
                }
            }
        }
        KvSyntax::Yaml => {
            let mut stack: Vec<(usize, String)> = Vec::new();
            for raw in text.lines() {
                let stripped = strip_hash_comment(raw);
                let trimmed = stripped.trim();
                if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
                    continue;
                }
                if trimmed.starts_with("- ") {
                    continue;
                }
                let indent = stripped.bytes().take_while(|&b| b == b' ').count();
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key_part = k.trim().trim_matches('"').trim_matches('\'');
                    if key_part.is_empty() || key_part.contains(' ') {
                        continue;
                    }
                    let val_part = v.trim().trim_matches('"').trim_matches('\'');
                    while stack.last().is_some_and(|(ind, _)| *ind >= indent) {
                        stack.pop();
                    }
                    let mut prefix = String::new();
                    for (_, seg) in &stack {
                        prefix = join_path(&prefix, seg);
                    }
                    let full = join_path(&prefix, key_part);
                    if val_part.is_empty() {
                        stack.push((indent, key_part.to_owned()));
                    } else {
                        out.insert(full, val_part.to_owned());
                    }
                }
            }
        }
    }
    out
}

fn strip_hash_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn diff_kv_maps(
    format_label: &str,
    prev: Option<&BTreeMap<String, String>>,
    curr: &BTreeMap<String, String>,
) -> MetricsDeltaData {
    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;

    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
    if let Some(pm) = prev {
        for k in pm.keys() {
            all_keys.insert(k.as_str());
        }
    }
    for k in curr.keys() {
        all_keys.insert(k.as_str());
    }

    for k in all_keys {
        let bv = prev.and_then(|m| m.get(k));
        let av = curr.get(k);
        match (bv, av) {
            (None, Some(a)) => {
                added_keys += 1;
                let na = parse_loose_number(a);
                rows.push(make_metric_row(
                    k.to_owned(),
                    String::new(),
                    truncate_str(a, 72),
                    None,
                    na,
                    ChangeKind::Created,
                ));
            }
            (Some(b), None) => {
                removed_keys += 1;
                let nb = parse_loose_number(b);
                rows.push(make_metric_row(
                    k.to_owned(),
                    truncate_str(b, 72),
                    String::new(),
                    nb,
                    None,
                    ChangeKind::Retired,
                ));
            }
            (Some(b), Some(a)) if b != a => {
                let nb = parse_loose_number(b);
                let na = parse_loose_number(a);
                if let (Some(fb), Some(fa)) = (nb, na) {
                    if (fa - fb).abs() <= 1e-12 {
                        continue;
                    }
                }
                modified_keys += 1;
                rows.push(make_metric_row(
                    k.to_owned(),
                    truncate_str(b, 72),
                    truncate_str(a, 72),
                    nb,
                    na,
                    ChangeKind::Modified,
                ));
            }
            _ => {}
        }
    }

    prioritize_metric_rows(&mut rows);
    MetricsDeltaData {
        format_label: format_label.to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta: None,
        rows,
    }
}

fn compute_kv_structured_result(
    key: &DeltaKey,
    format_label: &str,
    syntax: KvSyntax,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let prev_text = prev_bytes.and_then(decode_text);

    let curr_map = parse_kv_map(&curr_text, syntax);
    let prev_map = prev_text.as_deref().map(|t| parse_kv_map(t, syntax));

    if curr_map.is_empty() && prev_map.as_ref().is_none_or(BTreeMap::is_empty) {
        return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
    }

    let data = diff_kv_maps(format_label, prev_map.as_ref(), &curr_map);
    let (headline, chips) = build_metrics_headline_and_chips(&data, prev_map.is_none());
    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

fn parse_kicad_report_metrics(text: &str) -> BTreeMap<String, f64> {
    let mut metrics: BTreeMap<String, f64> = BTreeMap::new();
    let mut errors: usize = 0;
    let mut warnings: usize = 0;
    let mut unconnected: usize = 0;
    let mut rule_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut saw_drc_header = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lc = line.to_ascii_lowercase();

        // KiCad summary banners like "** Found 18 DRC violations **" or "** Found 4 unconnected pads **"
        if lc.starts_with("** found ") {
            saw_drc_header = true;
            if let Some(n) = extract_first_u64(line) {
                if lc.contains("unconnected") {
                    metrics.insert("unconnected".to_owned(), n as f64);
                } else if lc.contains("footprint") {
                    metrics.insert("footprint_errors".to_owned(), n as f64);
                } else if lc.contains("drc") {
                    metrics.insert("drc_violations".to_owned(), n as f64);
                } else if lc.contains("erc") {
                    metrics.insert("erc_violations".to_owned(), n as f64);
                } else if lc.contains("violation") || lc.contains("error") {
                    metrics.insert("violations".to_owned(), n as f64);
                }
            }
            continue;
        }

        // KiCad ERC/DRC summary lines like "Errors 3" / "Warnings 5" / "Total 8"
        if lc.starts_with("errors ") || lc.starts_with("errors:") {
            if let Some(n) = extract_first_u64(line) {
                saw_drc_header = true;
                metrics.insert("errors".to_owned(), n as f64);
                continue;
            }
        }
        if lc.starts_with("warnings ") || lc.starts_with("warnings:") {
            if let Some(n) = extract_first_u64(line) {
                saw_drc_header = true;
                metrics.insert("warnings".to_owned(), n as f64);
                continue;
            }
        }

        // Individual violation entries: "[clearance]: Clearance violation ..." / "Severity: error"
        if line.starts_with('[') {
            if let Some(end) = line.find(']') {
                let rule = line[1..end].trim();
                if !rule.is_empty() && rule.len() <= 48 && !rule.contains(' ') {
                    saw_drc_header = true;
                    *rule_counts.entry(rule.to_owned()).or_insert(0) += 1;
                    if rule.to_ascii_lowercase().contains("unconnected") {
                        unconnected += 1;
                    }
                }
            }
        }

        if lc.contains("severity: error") || lc.starts_with("errtype(") {
            saw_drc_header = true;
            errors += 1;
        } else if lc.contains("severity: warning") {
            saw_drc_header = true;
            warnings += 1;
        } else if lc.contains("unconnected") && !lc.starts_with("**") {
            unconnected += 1;
        }
    }

    if saw_drc_header {
        metrics.entry("errors".to_owned()).or_insert(errors as f64);
        metrics
            .entry("warnings".to_owned())
            .or_insert(warnings as f64);
        if unconnected > 0 || metrics.contains_key("unconnected") {
            metrics
                .entry("unconnected".to_owned())
                .or_insert(unconnected as f64);
        }
        for (rule, cnt) in rule_counts {
            metrics.insert(format!("rule.{rule}"), cnt as f64);
        }
    } else {
        // Fallback: count Error/Warning/Unconnected occurrences or key: value numeric lines.
        for raw in text.lines() {
            let line = raw.trim();
            let lc = line.to_ascii_lowercase();
            if lc.contains("error") {
                errors += 1;
            }
            if lc.contains("warning") {
                warnings += 1;
            }
            if lc.contains("unconnected") {
                unconnected += 1;
            }
            if let Some((k, v)) = line.split_once(':').or_else(|| line.split_once('=')) {
                let kt = k.trim();
                if !kt.is_empty() && kt.len() <= 48 {
                    if let Some(num) = parse_loose_number(v) {
                        metrics.insert(kt.to_owned(), num);
                    }
                }
            }
        }
        if errors > 0 || warnings > 0 || unconnected > 0 {
            metrics.insert("errors".to_owned(), errors as f64);
            metrics.insert("warnings".to_owned(), warnings as f64);
            if unconnected > 0 {
                metrics.insert("unconnected".to_owned(), unconnected as f64);
            }
        }
    }

    metrics
}

fn extract_first_u64(s: &str) -> Option<u64> {
    let mut start = None;
    for (i, ch) in s.char_indices() {
        if ch.is_ascii_digit() {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(st) = start {
            return s[st..i].parse::<u64>().ok();
        }
    }
    start.and_then(|st| s[st..].parse::<u64>().ok())
}

fn compute_report_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let prev_text = prev_bytes.and_then(decode_text);

    let curr_metrics = parse_kicad_report_metrics(&curr_text);
    let prev_metrics = prev_text.as_deref().map(parse_kicad_report_metrics);

    if curr_metrics.is_empty() && prev_metrics.as_ref().is_none_or(BTreeMap::is_empty) {
        return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
    }

    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;

    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
    if let Some(pm) = &prev_metrics {
        for k in pm.keys() {
            all_keys.insert(k.as_str());
        }
    }
    for k in curr_metrics.keys() {
        all_keys.insert(k.as_str());
    }

    for k in all_keys {
        let bv = prev_metrics.as_ref().and_then(|m| m.get(k).copied());
        let av = curr_metrics.get(k).copied();
        match (bv, av) {
            (Some(b), Some(a)) => {
                if (a - b).abs() > 1e-9 {
                    modified_keys += 1;
                    rows.push(make_metric_row(
                        k.to_owned(),
                        format_num(b),
                        format_num(a),
                        Some(b),
                        Some(a),
                        ChangeKind::Modified,
                    ));
                }
            }
            (None, Some(a)) => {
                if prev_metrics.is_some() && a.abs() > 1e-9 {
                    modified_keys += 1;
                    rows.push(make_metric_row(
                        k.to_owned(),
                        "0".to_owned(),
                        format_num(a),
                        Some(0.0),
                        Some(a),
                        ChangeKind::Modified,
                    ));
                } else if prev_metrics.is_none() {
                    added_keys += 1;
                    rows.push(make_metric_row(
                        k.to_owned(),
                        String::new(),
                        format_num(a),
                        None,
                        Some(a),
                        ChangeKind::Created,
                    ));
                }
            }
            (Some(b), None) if b.abs() > 1e-9 => {
                removed_keys += 1;
                rows.push(make_metric_row(
                    k.to_owned(),
                    format_num(b),
                    "0".to_owned(),
                    Some(b),
                    Some(0.0),
                    ChangeKind::Modified,
                ));
            }
            _ => {}
        }
    }

    prioritize_metric_rows(&mut rows);
    let data = MetricsDeltaData {
        format_label: "Report".to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta: None,
        rows,
    };
    let (headline, chips) = build_metrics_headline_and_chips(&data, prev_metrics.is_none());
    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

struct XmlSummary {
    elements: usize,
    attributes: usize,
    tag_counts: BTreeMap<String, usize>,
}

fn summarize_xml(text: &str) -> Result<XmlSummary, String> {
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;

    let mut elements = 0usize;
    let mut attributes = 0usize;
    let mut tag_counts: BTreeMap<String, usize> = BTreeMap::new();

    for node in doc.descendants() {
        if node.is_element() {
            elements += 1;
            attributes += node.attributes().len();
            *tag_counts
                .entry(node.tag_name().name().to_owned())
                .or_insert(0) += 1;
        }
    }

    Ok(XmlSummary {
        elements,
        attributes,
        tag_counts,
    })
}

fn compute_xml_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let Ok(curr) = summarize_xml(&curr_text) else {
        return compute_code_result(key, prev_bytes, curr_bytes, prev_len, curr_len);
    };
    let prev = prev_bytes
        .and_then(decode_text)
        .and_then(|t| summarize_xml(&t).ok());

    let mut rows = Vec::new();
    let mut added_keys = 0usize;
    let mut removed_keys = 0usize;
    let mut modified_keys = 0usize;

    let prev_elems = prev.as_ref().map(|p| p.elements).unwrap_or(0);
    let prev_attrs = prev.as_ref().map(|p| p.attributes).unwrap_or(0);

    if prev.is_none() || prev_elems != curr.elements {
        rows.push(make_metric_row(
            "elements".to_owned(),
            if prev.is_some() {
                prev_elems.to_string()
            } else {
                String::new()
            },
            curr.elements.to_string(),
            prev.as_ref().map(|_| prev_elems as f64),
            Some(curr.elements as f64),
            if prev.is_some() {
                ChangeKind::Modified
            } else {
                ChangeKind::Created
            },
        ));
    }
    if prev.is_none() || prev_attrs != curr.attributes {
        rows.push(make_metric_row(
            "attributes".to_owned(),
            if prev.is_some() {
                prev_attrs.to_string()
            } else {
                String::new()
            },
            curr.attributes.to_string(),
            prev.as_ref().map(|_| prev_attrs as f64),
            Some(curr.attributes as f64),
            if prev.is_some() {
                ChangeKind::Modified
            } else {
                ChangeKind::Created
            },
        ));
    }

    let mut all_tags: BTreeSet<&str> = BTreeSet::new();
    if let Some(p) = &prev {
        for t in p.tag_counts.keys() {
            all_tags.insert(t.as_str());
        }
    }
    for t in curr.tag_counts.keys() {
        all_tags.insert(t.as_str());
    }

    for tag in all_tags {
        let b = prev.as_ref().and_then(|p| p.tag_counts.get(tag).copied());
        let a = curr.tag_counts.get(tag).copied();
        match (b, a) {
            (None, Some(n)) => {
                added_keys += 1;
                rows.push(make_metric_row(
                    format!("<{tag}>"),
                    String::new(),
                    n.to_string(),
                    None,
                    Some(n as f64),
                    ChangeKind::Created,
                ));
            }
            (Some(n), None) => {
                removed_keys += 1;
                rows.push(make_metric_row(
                    format!("<{tag}>"),
                    n.to_string(),
                    String::new(),
                    Some(n as f64),
                    None,
                    ChangeKind::Retired,
                ));
            }
            (Some(bn), Some(an)) if bn != an => {
                modified_keys += 1;
                rows.push(make_metric_row(
                    format!("<{tag}>"),
                    bn.to_string(),
                    an.to_string(),
                    Some(bn as f64),
                    Some(an as f64),
                    ChangeKind::Modified,
                ));
            }
            _ => {}
        }
    }

    prioritize_metric_rows(&mut rows);
    let data = MetricsDeltaData {
        format_label: "XML".to_owned(),
        added_keys,
        removed_keys,
        modified_keys,
        row_delta: Some((prev_elems, curr.elements)),
        rows,
    };
    let (headline, chips) = build_metrics_headline_and_chips(&data, prev.is_none());
    finish_result(key.clone(), headline, chips, DeltaVisual::Metrics(data))
}

// ===========================================================================
// Engine 4: Markdown & Jupyter Notebooks
// ===========================================================================

fn extract_markdown_sections(text: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut current_title: Option<String> = None;
    let mut current_body = String::new();
    let mut in_fence = false;
    let mut seen_counts: HashMap<String, usize> = HashMap::new();

    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }

        if !in_fence {
            if let Some(title) = parse_md_heading(trimmed) {
                if let Some(prev_title) = current_title.take() {
                    sections.push((prev_title, std::mem::take(&mut current_body)));
                }
                let count = seen_counts.entry(title.clone()).or_insert(0);
                *count += 1;
                let unique = if *count == 1 {
                    title
                } else {
                    format!("{title} ({count})")
                };
                current_title = Some(unique);
                continue;
            }
        }

        if current_title.is_some() {
            current_body.push_str(line);
            current_body.push('\n');
        }
    }

    if let Some(last_title) = current_title {
        sections.push((last_title, current_body));
    }

    sections
}

fn parse_md_heading(trimmed: &str) -> Option<String> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    let cleaned = rest.trim().trim_end_matches('#').trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(truncate_str(cleaned, 64))
    }
}

fn compute_markdown_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let prev_text = prev_bytes.and_then(decode_text).unwrap_or_default();

    let prev_sections = extract_markdown_sections(&prev_text);
    let curr_sections = extract_markdown_sections(&curr_text);

    let prev_map: HashMap<&str, &str> = prev_sections
        .iter()
        .map(|(t, b)| (t.as_str(), b.as_str()))
        .collect();
    let curr_set: HashSet<&str> = curr_sections.iter().map(|(t, _)| t.as_str()).collect();

    let mut added_sections = Vec::new();
    let mut modified_sections = Vec::new();
    let mut removed_sections = Vec::new();

    for (title, body) in &curr_sections {
        match prev_map.get(title.as_str()) {
            None => added_sections.push(title.clone()),
            Some(&prev_body) if prev_body != body.as_str() => {
                modified_sections.push(title.clone());
            }
            _ => {}
        }
    }
    for (title, _) in &prev_sections {
        if !curr_set.contains(title.as_str()) {
            removed_sections.push(title.clone());
        }
    }

    let diff = diff_lines_structured(&prev_text, &curr_text);

    let mut headline_parts = Vec::new();
    for s in modified_sections.iter().take(2) {
        headline_parts.push(format!("~{s}"));
    }
    for s in added_sections.iter().take(2) {
        if headline_parts.len() < 3 {
            headline_parts.push(format!("+{s}"));
        }
    }
    for s in removed_sections.iter().take(1) {
        if headline_parts.len() < 3 {
            headline_parts.push(format!("\u{2212}{s}"));
        }
    }
    let line_part = format_line_delta_badge(diff.added_lines, diff.removed_lines);
    if !line_part.is_empty() {
        headline_parts.push(line_part);
    }
    let headline = if headline_parts.is_empty() {
        "Markdown updated".to_owned()
    } else {
        headline_parts.join(" \u{00b7} ")
    };

    let mut chips = Vec::new();
    if diff.added_lines > 0 {
        chips.push((format!("+{}", diff.added_lines), CHIP_ADD));
    }
    if diff.removed_lines > 0 {
        chips.push((format!("\u{2212}{}", diff.removed_lines), CHIP_DEL));
    }
    let sec_changes = added_sections.len() + removed_sections.len() + modified_sections.len();
    if sec_changes > 0 {
        chips.push((
            format!("{sec_changes} {}", plural(sec_changes, "section", "sections")),
            CHIP_INFO,
        ));
    }
    if chips.is_empty() {
        chips.push(("Markdown".to_owned(), CHIP_INFO));
    }

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Document(DocumentDeltaData {
            format_label: "Markdown".to_owned(),
            added_sections,
            removed_sections,
            modified_sections,
            added_lines: diff.added_lines,
            removed_lines: diff.removed_lines,
            hunks: diff.hunks,
        }),
    )
}

struct NotebookCellInfo {
    id: Option<String>,
    cell_type: String,
    label: String,
    source: String,
    outputs_hash: u64,
    outputs_count: usize,
}

fn parse_notebook_cells(bytes: &[u8]) -> Result<Vec<NotebookCellInfo>, String> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let cells = root
        .get("cells")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing notebook cells array".to_owned())?;

    let mut out = Vec::with_capacity(cells.len());
    for (idx, cell) in cells.iter().enumerate() {
        let cell_type = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or("code")
            .to_owned();
        let id = cell
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let source = match cell.get("source") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(lines)) => {
                let mut buf = String::new();
                for l in lines {
                    if let Some(s) = l.as_str() {
                        buf.push_str(s);
                    }
                }
                buf
            }
            _ => String::new(),
        };
        let outputs_arr = cell.get("outputs").and_then(Value::as_array);
        let outputs_count = outputs_arr.map(Vec::len).unwrap_or(0);
        let outputs_hash = outputs_arr
            .map(|a| fnv1a64(Value::Array(a.clone()).to_string().as_bytes()))
            .unwrap_or(0);

        let first_line = source
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        let label_text = if cell_type == "markdown" {
            parse_md_heading(first_line).unwrap_or_else(|| {
                if first_line.is_empty() {
                    format!("Markdown #{}", idx + 1)
                } else {
                    truncate_str(first_line, 44)
                }
            })
        } else if let Some(sym) = extract_symbol_from_line(first_line) {
            sym
        } else if !first_line.is_empty() {
            truncate_str(first_line, 44)
        } else {
            format!("Cell #{}", idx + 1)
        };
        let tag = match cell_type.as_str() {
            "markdown" => "md",
            "raw" => "raw",
            _ => "code",
        };
        out.push(NotebookCellInfo {
            id,
            cell_type,
            label: format!("[{tag}] {label_text}"),
            source,
            outputs_hash,
            outputs_count,
        });
    }
    Ok(out)
}

fn flatten_notebook_sources(cells: &[NotebookCellInfo]) -> String {
    let mut buf = String::new();
    for (idx, cell) in cells.iter().enumerate() {
        buf.push_str(&format!("# %% [{}] Cell {}\n", cell.cell_type, idx + 1));
        buf.push_str(&cell.source);
        if !cell.source.ends_with('\n') {
            buf.push('\n');
        }
    }
    buf
}

fn compute_notebook_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let curr_cells = match parse_notebook_cells(curr_bytes) {
        Ok(c) => c,
        Err(_) => return compute_json_result(key, prev_bytes, curr_bytes, prev_len, curr_len),
    };
    let prev_cells = match prev_bytes {
        Some(bytes) => parse_notebook_cells(bytes).unwrap_or_default(),
        None => Vec::new(),
    };

    let mut added_sections = Vec::new();
    let mut removed_sections = Vec::new();
    let mut modified_sections = Vec::new();
    let mut output_changes = 0usize;
    let mut added_code = 0usize;
    let mut added_md = 0usize;

    let use_ids = !prev_cells.is_empty()
        && prev_cells.iter().all(|c| c.id.is_some())
        && curr_cells.iter().all(|c| c.id.is_some());

    if use_ids {
        let prev_by_id: HashMap<&str, &NotebookCellInfo> = prev_cells
            .iter()
            .filter_map(|c| c.id.as_deref().map(|id| (id, c)))
            .collect();
        let curr_ids: HashSet<&str> = curr_cells
            .iter()
            .filter_map(|c| c.id.as_deref())
            .collect();

        for cell in &curr_cells {
            let id = cell.id.as_deref().unwrap_or("");
            match prev_by_id.get(id) {
                None => {
                    if cell.cell_type == "code" {
                        added_code += 1;
                    } else if cell.cell_type == "markdown" {
                        added_md += 1;
                    }
                    added_sections.push(cell.label.clone());
                }
                Some(prev_cell) => {
                    let src_changed = prev_cell.source != cell.source;
                    let out_changed = prev_cell.outputs_hash != cell.outputs_hash
                        || prev_cell.outputs_count != cell.outputs_count;
                    if out_changed {
                        output_changes += 1;
                    }
                    if src_changed && out_changed {
                        modified_sections.push(format!("{} (+output)", cell.label));
                    } else if src_changed {
                        modified_sections.push(cell.label.clone());
                    } else if out_changed {
                        modified_sections.push(format!("{} (output)", cell.label));
                    }
                }
            }
        }
        for cell in &prev_cells {
            let id = cell.id.as_deref().unwrap_or("");
            if !curr_ids.contains(id) {
                removed_sections.push(cell.label.clone());
            }
        }
    } else {
        let shared = prev_cells.len().min(curr_cells.len());
        for i in 0..shared {
            let p = &prev_cells[i];
            let c = &curr_cells[i];
            let src_changed = p.source != c.source || p.cell_type != c.cell_type;
            let out_changed =
                p.outputs_hash != c.outputs_hash || p.outputs_count != c.outputs_count;
            if out_changed {
                output_changes += 1;
            }
            if src_changed && out_changed {
                modified_sections.push(format!("{} (+output)", c.label));
            } else if src_changed {
                modified_sections.push(c.label.clone());
            } else if out_changed {
                modified_sections.push(format!("{} (output)", c.label));
            }
        }
        for cell in curr_cells.iter().skip(shared) {
            if cell.cell_type == "code" {
                added_code += 1;
            } else if cell.cell_type == "markdown" {
                added_md += 1;
            }
            added_sections.push(cell.label.clone());
        }
        for cell in prev_cells.iter().skip(shared) {
            removed_sections.push(cell.label.clone());
        }
    }

    let prev_flat = flatten_notebook_sources(&prev_cells);
    let curr_flat = flatten_notebook_sources(&curr_cells);
    let diff = diff_lines_structured(&prev_flat, &curr_flat);

    let mut parts = Vec::new();
    let mut chips = Vec::new();
    if prev_cells.is_empty() {
        parts.push(format!(
            "New notebook \u{00b7} {} {}",
            curr_cells.len(),
            plural(curr_cells.len(), "cell", "cells")
        ));
        if added_code > 0 {
            chips.push((format!("{added_code} code"), CHIP_ADD));
        }
        if added_md > 0 {
            chips.push((format!("{added_md} md"), CHIP_INFO));
        }
    } else {
        if !added_sections.is_empty() {
            let s = format!(
                "+{} {}",
                added_sections.len(),
                plural(added_sections.len(), "cell", "cells")
            );
            parts.push(s.clone());
            chips.push((s, CHIP_ADD));
        }
        if !modified_sections.is_empty() {
            let s = format!("~{} modified", modified_sections.len());
            parts.push(s.clone());
            chips.push((s, CHIP_MOD));
        }
        if !removed_sections.is_empty() {
            let s = format!(
                "\u{2212}{} {}",
                removed_sections.len(),
                plural(removed_sections.len(), "cell", "cells")
            );
            parts.push(s.clone());
            chips.push((s, CHIP_DEL));
        }
        if output_changes > 0 {
            let s = format!(
                "{output_changes} {} updated",
                plural(output_changes, "output", "outputs")
            );
            parts.push(s);
            chips.push((format!("{output_changes} outputs"), CHIP_INFO));
        }
    }

    if chips.is_empty() {
        chips.push(("Notebook".to_owned(), CHIP_INFO));
    }
    let headline = if parts.is_empty() {
        "Notebook metadata updated".to_owned()
    } else {
        parts.join(" \u{00b7} ")
    };

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Document(DocumentDeltaData {
            format_label: "Notebook".to_owned(),
            added_sections,
            removed_sections,
            modified_sections,
            added_lines: diff.added_lines,
            removed_lines: diff.removed_lines,
            hunks: diff.hunks,
        }),
    )
}

// ===========================================================================
// Engine 5: Archives (ZIP / 3MF / DOCX / XLSX / PPTX via Central Directory)
// ===========================================================================

fn read_zip_manifest(bytes: &[u8]) -> Result<BTreeMap<String, (u32, u64)>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let entry_count = archive.len();
    if entry_count > MAX_ZIP_ENTRIES {
        return Err(format!(
            "Archive has {entry_count} entries, exceeding {MAX_ZIP_ENTRIES} entry safety cap"
        ));
    }
    let mut manifest = BTreeMap::new();
    for i in 0..entry_count {
        let Ok(entry) = archive.by_index_raw(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        manifest.insert(entry.name().to_owned(), (entry.crc32(), entry.size()));
    }
    Ok(manifest)
}

fn compute_archive_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let curr_map = match read_zip_manifest(curr_bytes) {
        Ok(m) => m,
        Err(err) => {
            return binary_summary_result(
                key,
                prev_len,
                curr_len,
                Some(format!("Archive central directory unreadable: {err}")),
            );
        }
    };
    let prev_map = match prev_bytes {
        Some(bytes) => match read_zip_manifest(bytes) {
            Ok(m) => Some(m),
            Err(_) => None,
        },
        None => None,
    };

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged = 0usize;

    let mut total_added = 0usize;
    let mut total_removed = 0usize;
    let mut total_modified = 0usize;

    match &prev_map {
        Some(pm) => {
            for (name, &(crc, size)) in &curr_map {
                match pm.get(name) {
                    None => {
                        total_added += 1;
                        if added.len() < ARCHIVE_MAX_LISTED {
                            added.push(name.clone());
                        }
                    }
                    Some(&(pcrc, psize)) if pcrc != crc || psize != size => {
                        total_modified += 1;
                        if modified.len() < ARCHIVE_MAX_LISTED {
                            modified.push(name.clone());
                        }
                    }
                    Some(_) => {
                        unchanged += 1;
                    }
                }
            }
            for name in pm.keys() {
                if !curr_map.contains_key(name) {
                    total_removed += 1;
                    if removed.len() < ARCHIVE_MAX_LISTED {
                        removed.push(name.clone());
                    }
                }
            }
        }
        None => {
            for name in curr_map.keys() {
                total_added += 1;
                if added.len() < ARCHIVE_MAX_LISTED {
                    added.push(name.clone());
                }
            }
        }
    }

    let mut parts = Vec::new();
    let mut chips = Vec::new();
    if prev_map.is_none() {
        parts.push(format!(
            "New archive \u{00b7} {total_added} {}",
            plural(total_added, "file", "files")
        ));
        chips.push((format!("{total_added} files"), CHIP_ADD));
    } else {
        if total_added > 0 {
            let s = format!("+{total_added} {}", plural(total_added, "file", "files"));
            parts.push(s);
            chips.push((format!("+{total_added}"), CHIP_ADD));
        }
        if total_modified > 0 {
            let s = format!("~{total_modified} updated");
            parts.push(s);
            chips.push((format!("~{total_modified}"), CHIP_MOD));
        }
        if total_removed > 0 {
            let s = format!("\u{2212}{total_removed} removed");
            parts.push(s);
            chips.push((format!("\u{2212}{total_removed}"), CHIP_DEL));
        }
    }
    if chips.is_empty() {
        chips.push(("Unchanged".to_owned(), CHIP_MUTED));
    }
    let headline = if parts.is_empty() {
        format!(
            "Archive recompressed ({unchanged} {} unchanged)",
            plural(unchanged, "file", "files")
        )
    } else {
        parts.join(" \u{00b7} ")
    };

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Archive(ArchiveDeltaData {
            added,
            removed,
            modified,
            unchanged,
        }),
    )
}

// ===========================================================================
// Engine 6: Code / HDL / SPICE / Text (Bounded Hash-Myers + Symbol Extractor)
// ===========================================================================

#[derive(Clone, Copy, Debug)]
enum EditOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

struct LineDiffSummary {
    added_lines: usize,
    removed_lines: usize,
    hunks: Vec<CodeHunkLine>,
    truncated: bool,
    changed_old_indices: Vec<usize>,
    changed_new_indices: Vec<usize>,
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn split_lines_cr(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn compute_edit_script(a: &[&str], b: &[&str]) -> Vec<EditOp> {
    let ha: Vec<u64> = a.iter().map(|s| fnv1a64(s.as_bytes())).collect();
    let hb: Vec<u64> = b.iter().map(|s| fnv1a64(s.as_bytes())).collect();

    let min_len = a.len().min(b.len());
    let mut prefix = 0usize;
    while prefix < min_len && ha[prefix] == hb[prefix] && a[prefix] == b[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    let rem_min = min_len - prefix;
    while suffix < rem_min {
        let ai = a.len() - 1 - suffix;
        let bi = b.len() - 1 - suffix;
        if ha[ai] == hb[bi] && a[ai] == b[bi] {
            suffix += 1;
        } else {
            break;
        }
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let mid_ha = &ha[prefix..a.len() - suffix];
    let mid_hb = &hb[prefix..b.len() - suffix];

    let mut ops = Vec::with_capacity(a.len().max(b.len()) + 16);
    for i in 0..prefix {
        ops.push(EditOp::Equal(i, i));
    }

    if mid_a.is_empty() {
        for j in 0..mid_b.len() {
            ops.push(EditOp::Insert(prefix + j));
        }
    } else if mid_b.is_empty() {
        for i in 0..mid_a.len() {
            ops.push(EditOp::Delete(prefix + i));
        }
    } else if let Some(mid_ops) = myers_diff_bounded(mid_a, mid_b, mid_ha, mid_hb, MYERS_MAX_D) {
        for op in mid_ops {
            match op {
                EditOp::Equal(i, j) => ops.push(EditOp::Equal(prefix + i, prefix + j)),
                EditOp::Delete(i) => ops.push(EditOp::Delete(prefix + i)),
                EditOp::Insert(j) => ops.push(EditOp::Insert(prefix + j)),
            }
        }
    } else {
        // Fallback when edit distance exceeds D_max = 2048: O(N + M) replacement block.
        for i in 0..mid_a.len() {
            ops.push(EditOp::Delete(prefix + i));
        }
        for j in 0..mid_b.len() {
            ops.push(EditOp::Insert(prefix + j));
        }
    }

    let a_suf_start = a.len() - suffix;
    let b_suf_start = b.len() - suffix;
    for k in 0..suffix {
        ops.push(EditOp::Equal(a_suf_start + k, b_suf_start + k));
    }

    ops
}

fn myers_diff_bounded(
    a: &[&str],
    b: &[&str],
    ha: &[u64],
    hb: &[u64],
    d_cap: usize,
) -> Option<Vec<EditOp>> {
    let n = a.len();
    let m = b.len();
    let max_d = d_cap.min(n + m);
    let offset = max_d as isize;
    let mut v = vec![-1isize; 2 * max_d + 1];
    let mut trace: Vec<Vec<isize>> = Vec::with_capacity(max_d.min(128) + 1);
    let mut found_d: Option<usize> = None;

    'outer: for d in 0..=max_d {
        let lo = (offset - d as isize) as usize;
        let hi = (offset + d as isize) as usize;
        trace.push(v[lo..=hi].to_vec());

        let d_i = d as isize;
        let mut k = -d_i;
        while k <= d_i {
            let ki = (k + offset) as usize;
            let start_x = if d == 0 {
                0isize
            } else {
                let down_x = if k < d_i {
                    let cx = v[ki + 1];
                    if cx >= 0 && cx - k <= m as isize {
                        cx
                    } else {
                        -1
                    }
                } else {
                    -1
                };
                let right_x = if k > -d_i {
                    let px = v[ki - 1];
                    if px >= 0 && px + 1 <= n as isize {
                        px + 1
                    } else {
                        -1
                    }
                } else {
                    -1
                };
                down_x.max(right_x)
            };

            if start_x < 0 {
                v[ki] = -1;
                k += 2;
                continue;
            }

            let mut x = start_x as usize;
            let mut y = (start_x - k) as usize;
            while x < n && y < m && ha[x] == hb[y] && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            v[ki] = x as isize;
            if x == n && y == m {
                found_d = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }

    let d_end = found_d?;
    let mut rev_ops = Vec::with_capacity(n.max(m) + d_end);
    let mut x = n;
    let mut y = m;

    for d in (0..=d_end).rev() {
        if d == 0 {
            while x > 0 && y > 0 {
                x -= 1;
                y -= 1;
                rev_ops.push(EditOp::Equal(x, y));
            }
            break;
        }
        let d_i = d as isize;
        let prev_v = &trace[d];
        let get_prev = |diag: isize| -> isize { prev_v[(diag + d_i) as usize] };
        let k = x as isize - y as isize;

        let down_x = if k < d_i {
            let cx = get_prev(k + 1);
            if cx >= 0 && cx - k <= m as isize {
                cx
            } else {
                -1
            }
        } else {
            -1
        };
        let right_x = if k > -d_i {
            let px = get_prev(k - 1);
            if px >= 0 && px + 1 <= n as isize {
                px + 1
            } else {
                -1
            }
        } else {
            -1
        };

        let prev_k = if down_x >= right_x { k + 1 } else { k - 1 };
        let prev_x = get_prev(prev_k) as usize;
        let prev_y = (prev_x as isize - prev_k) as usize;

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev_ops.push(EditOp::Equal(x, y));
        }

        if x == prev_x {
            y -= 1;
            rev_ops.push(EditOp::Insert(y));
        } else {
            x -= 1;
            rev_ops.push(EditOp::Delete(x));
        }
    }

    rev_ops.reverse();
    Some(rev_ops)
}

fn diff_lines_structured(prev_text: &str, curr_text: &str) -> LineDiffSummary {
    let a = split_lines_cr(prev_text);
    let b = split_lines_cr(curr_text);
    let ops = compute_edit_script(&a, &b);

    let mut added_lines = 0usize;
    let mut removed_lines = 0usize;
    let mut changed_old_indices = Vec::new();
    let mut changed_new_indices = Vec::new();
    let mut change_positions = Vec::new();

    for (idx, op) in ops.iter().enumerate() {
        match *op {
            EditOp::Equal(_, _) => {}
            EditOp::Delete(i) => {
                removed_lines += 1;
                changed_old_indices.push(i);
                change_positions.push(idx);
            }
            EditOp::Insert(j) => {
                added_lines += 1;
                changed_new_indices.push(j);
                change_positions.push(idx);
            }
        }
    }

    // Build merged hunk windows with CODE_HUNK_CONTEXT lines of context.
    let mut windows: Vec<(usize, usize)> = Vec::new();
    for pos in change_positions {
        let start = pos.saturating_sub(CODE_HUNK_CONTEXT);
        let end = (pos + CODE_HUNK_CONTEXT + 1).min(ops.len());
        if let Some(last) = windows.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        windows.push((start, end));
    }

    let mut hunks = Vec::new();
    let mut truncated = false;
    'windows: for (start, end) in windows {
        for op in &ops[start..end] {
            if hunks.len() >= CODE_MAX_HUNK_LINES {
                truncated = true;
                break 'windows;
            }
            let line = match *op {
                EditOp::Equal(i, j) => CodeHunkLine {
                    kind: 0,
                    old_line: Some((i + 1) as u32),
                    new_line: Some((j + 1) as u32),
                    text: truncate_str(b[j], CODE_MAX_LINE_CHARS),
                },
                EditOp::Delete(i) => CodeHunkLine {
                    kind: -1,
                    old_line: Some((i + 1) as u32),
                    new_line: None,
                    text: truncate_str(a[i], CODE_MAX_LINE_CHARS),
                },
                EditOp::Insert(j) => CodeHunkLine {
                    kind: 1,
                    old_line: None,
                    new_line: Some((j + 1) as u32),
                    text: truncate_str(b[j], CODE_MAX_LINE_CHARS),
                },
            };
            hunks.push(line);
        }
    }

    LineDiffSummary {
        added_lines,
        removed_lines,
        hunks,
        truncated,
        changed_old_indices,
        changed_new_indices,
    }
}

fn extract_symbol_from_line(line: &str) -> Option<String> {
    let t = line.trim_start();
    if t.is_empty()
        || t.starts_with("//")
        || t.starts_with('#')
        || t.starts_with('*')
        || t.starts_with("--")
    {
        return None;
    }

    // SPICE: .subckt NAME ... / .model NAME ...
    let lc = t.to_ascii_lowercase();
    for spice_kw in [".subckt ", ".model "] {
        if lc.starts_with(spice_kw) {
            let rest = t[spice_kw.len()..].trim_start();
            return take_ident(rest);
        }
    }

    // Strip leading visibility / modifier keywords iteratively.
    let mut cur = t;
    loop {
        let next = strip_leading_modifier(cur);
        if next.len() == cur.len() {
            break;
        }
        cur = next.trim_start();
    }

    for kw in [
        "def ",
        "class ",
        "fn ",
        "struct ",
        "enum ",
        "trait ",
        "mod ",
        "module ",
        "interface ",
        "package ",
        "entity ",
        "architecture ",
        "function ",
        "func ",
        "subroutine ",
    ] {
        if let Some(rest) = strip_ascii_prefix_ci(cur, kw) {
            return take_ident(rest.trim_start());
        }
    }

    // Rust `impl<T> TypeName` or `impl Trait for TypeName`
    if let Some(rest) = cur.strip_prefix("impl") {
        if rest.starts_with([' ', '<']) {
            let mut r = rest.trim_start();
            if r.starts_with('<') {
                if let Some(close) = r.find('>') {
                    r = r[close + 1..].trim_start();
                }
            }
            if let Some((_, after_for)) = r.split_once(" for ") {
                if let Some(name) = take_ident(after_for.trim_start()) {
                    return Some(name);
                }
            }
            if let Some(name) = take_ident(r) {
                return Some(name);
            }
        }
    }

    None
}

fn strip_leading_modifier(s: &str) -> &str {
    for prefix in [
        "pub(crate) ",
        "pub(super) ",
        "pub(in ",
        "pub ",
        "async ",
        "unsafe ",
        "extern \"C\" ",
        "extern ",
        "export default ",
        "export ",
        "static ",
        "inline ",
        "virtual ",
        "const ",
        "private ",
        "protected ",
        "public ",
        "override ",
        "final ",
    ] {
        if prefix == "pub(in " {
            if let Some(rest) = s.strip_prefix("pub(in ") {
                if let Some(close) = rest.find(')') {
                    return &rest[close + 1..];
                }
            }
        } else if let Some(rest) = s.strip_prefix(prefix) {
            return rest;
        }
    }
    s
}

fn strip_ascii_prefix_ci<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    if s.len() < kw.len() || !s.is_char_boundary(kw.len()) {
        return None;
    }
    if s[..kw.len()].eq_ignore_ascii_case(kw) {
        Some(&s[kw.len()..])
    } else {
        None
    }
}

fn take_ident(s: &str) -> Option<String> {
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        if idx == 0 {
            if ch.is_ascii_alphabetic() || ch == '_' {
                end = ch.len_utf8();
            } else {
                return None;
            }
        } else if ch.is_ascii_alphanumeric() || ch == '_' || ch == '$' {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        None
    } else {
        Some(s[..end].to_owned())
    }
}

fn push_symbol(symbols: &mut Vec<String>, seen: &mut HashSet<String>, sym: String) {
    if symbols.len() < MAX_CHANGED_SYMBOLS && seen.insert(sym.clone()) {
        symbols.push(sym);
    }
}

fn collect_changed_symbols(
    a: &[&str],
    b: &[&str],
    old_changed: &[usize],
    new_changed: &[usize],
) -> Vec<String> {
    let mut symbols = Vec::new();
    let mut seen = HashSet::new();

    // First look on and immediately above newly inserted / modified lines.
    for &idx in new_changed {
        if symbols.len() >= MAX_CHANGED_SYMBOLS {
            break;
        }
        if let Some(sym) = extract_symbol_from_line(b[idx]) {
            push_symbol(&mut symbols, &mut seen, sym);
            continue;
        }
        let search_start = idx.saturating_sub(80);
        for back in (search_start..idx).rev() {
            if let Some(sym) = extract_symbol_from_line(b[back]) {
                push_symbol(&mut symbols, &mut seen, sym);
                break;
            }
        }
    }

    // Also inspect deleted lines for removed or edited symbols.
    for &idx in old_changed {
        if symbols.len() >= MAX_CHANGED_SYMBOLS {
            break;
        }
        if let Some(sym) = extract_symbol_from_line(a[idx]) {
            push_symbol(&mut symbols, &mut seen, sym);
            continue;
        }
        let search_start = idx.saturating_sub(80);
        for back in (search_start..idx).rev() {
            if let Some(sym) = extract_symbol_from_line(a[back]) {
                push_symbol(&mut symbols, &mut seen, sym);
                break;
            }
        }
    }

    symbols
}

fn compute_code_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let Some(curr_text) = decode_text(curr_bytes) else {
        return binary_summary_result(key, prev_len, curr_len, None);
    };
    let prev_text = match prev_bytes {
        Some(bytes) => match decode_text(bytes) {
            Some(s) => s,
            None => return binary_summary_result(key, prev_len, curr_len, None),
        },
        None => String::new(),
    };

    let diff = diff_lines_structured(&prev_text, &curr_text);
    let a = split_lines_cr(&prev_text);
    let b = split_lines_cr(&curr_text);
    let changed_symbols =
        collect_changed_symbols(&a, &b, &diff.changed_old_indices, &diff.changed_new_indices);

    let line_badge = format_line_delta_badge(diff.added_lines, diff.removed_lines);
    let headline = if !changed_symbols.is_empty() {
        let preview_syms = changed_symbols
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if line_badge.is_empty() {
            preview_syms
        } else {
            format!("{line_badge} \u{00b7} {preview_syms}")
        }
    } else if !line_badge.is_empty() {
        line_badge
    } else {
        "Whitespace / encoding update".to_owned()
    };

    let mut chips = Vec::new();
    if diff.added_lines > 0 {
        chips.push((format!("+{}", diff.added_lines), CHIP_ADD));
    }
    if diff.removed_lines > 0 {
        chips.push((format!("\u{2212}{}", diff.removed_lines), CHIP_DEL));
    }
    if !changed_symbols.is_empty() {
        chips.push((
            format!(
                "{} {}",
                changed_symbols.len(),
                plural(changed_symbols.len(), "symbol", "symbols")
            ),
            CHIP_INFO,
        ));
    }
    if chips.is_empty() {
        chips.push(("Text".to_owned(), CHIP_MUTED));
    }

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Code(CodeDeltaData {
            added_lines: diff.added_lines,
            removed_lines: diff.removed_lines,
            changed_symbols,
            hunks: diff.hunks,
            truncated: diff.truncated,
        }),
    )
}

// ===========================================================================
// Engine 7: Binary / Oversized Fallback & Shared Helpers
// ===========================================================================

fn binary_summary_result(
    key: &DeltaKey,
    prev_len: Option<u64>,
    curr_len: u64,
    note: Option<String>,
) -> DeltaResult {
    let (headline, detail, chip) = match prev_len {
        Some(prev) => {
            let delta = curr_len as i128 - prev as i128;
            let delta_txt = format_signed_bytes(delta);
            let headline = format!(
                "{delta_txt} ({} \u{2192} {})",
                format_bytes(prev),
                format_bytes(curr_len)
            );
            let detail = match note {
                Some(n) => format!("{n} \u{00b7} {headline}"),
                None => format!("Binary payload changed: {headline}"),
            };
            let color = if delta > 0 {
                CHIP_ADD
            } else if delta < 0 {
                CHIP_DEL
            } else {
                CHIP_MOD
            };
            (headline, detail, (delta_txt, color))
        }
        None => {
            let size_txt = format_bytes(curr_len);
            let headline = format!("New file \u{00b7} {size_txt}");
            let detail = match note {
                Some(n) => format!("{n} \u{00b7} {size_txt}"),
                None => format!("Binary file created ({size_txt})"),
            };
            (headline, detail, (format!("+{size_txt}"), CHIP_ADD))
        }
    };

    finish_result(
        key.clone(),
        headline,
        vec![chip],
        DeltaVisual::SummaryOnly { detail },
    )
}

fn format_line_delta_badge(added: usize, removed: usize) -> String {
    match (added, removed) {
        (0, 0) => String::new(),
        (a, 0) => format!("+{a} {}", plural(a, "line", "lines")),
        (0, r) => format!("\u{2212}{r} {}", plural(r, "line", "lines")),
        (a, r) => format!("+{a} \u{2212}{r} lines"),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn format_signed_bytes(delta: i128) -> String {
    if delta > 0 {
        format!("+{}", format_bytes(delta as u64))
    } else if delta < 0 {
        format!("\u{2212}{}", format_bytes(delta.unsigned_abs() as u64))
    } else {
        "\u{00b1}0 B".to_owned()
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut iter = s.char_indices();
    if let Some((byte_idx, _)) = iter.nth(max_chars) {
        let mut out = s[..byte_idx].to_owned();
        out.push('\u{2026}');
        out
    } else {
        s.to_owned()
    }
}

fn plural<'a>(count: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if count == 1 {
        singular
    } else {
        plural
    }
}

fn estimate_kicad_diff_bytes(diff: &KicadDiff) -> usize {
    match diff {
        KicadDiff::Pcb(p) => {
            let docs = (p.before.tracks.len() + p.after.tracks.len()) * 96
                + (p.before.vias.len() + p.after.vias.len()) * 64
                + (p.before.footprints.len() + p.after.footprints.len()) * 512
                + (p.before.zones.len() + p.after.zones.len()) * 512
                + (p.before.graphics.len() + p.after.graphics.len()) * 96;
            docs + p.items.len() * 160 + 4096
        }
        KicadDiff::Schematic(s) => {
            let docs = (s.before.symbols.len() + s.after.symbols.len()) * 512
                + (s.before.wires.len() + s.after.wires.len()) * 64
                + (s.before.labels.len() + s.after.labels.len()) * 96;
            docs + s.items.len() * 160 + 4096
        }
    }
}

fn estimate_visual_bytes(visual: &DeltaVisual) -> usize {
    match visual {
        DeltaVisual::Kicad(diff) => estimate_kicad_diff_bytes(diff),
        DeltaVisual::Image(img) => {
            let img_bytes = |ci: &ColorImage| ci.pixels.len().saturating_mul(4) + 64;
            let mut total = img_bytes(&img.after_rgba);
            if let Some(b) = &img.before_rgba {
                total += img_bytes(b);
            }
            if let Some(h) = &img.heatmap_rgba {
                total += img_bytes(h);
            }
            if let Some(hl) = &img.heatmap_light_rgba {
                total += img_bytes(hl);
            }
            total + 128
        }
        DeltaVisual::Metrics(m) => {
            let rows_bytes: usize = m
                .rows
                .iter()
                .map(|r| r.key.len() + r.before.len() + r.after.len() + 96)
                .sum();
            m.format_label.len() + rows_bytes + 128
        }
        DeltaVisual::Code(c) => {
            let syms: usize = c.changed_symbols.iter().map(|s| s.len() + 24).sum();
            let hunks: usize = c.hunks.iter().map(|h| h.text.len() + 32).sum();
            syms + hunks + 128
        }
        DeltaVisual::Document(d) => {
            let secs: usize = d
                .added_sections
                .iter()
                .chain(d.removed_sections.iter())
                .chain(d.modified_sections.iter())
                .map(|s| s.len() + 24)
                .sum();
            let hunks: usize = d.hunks.iter().map(|h| h.text.len() + 32).sum();
            d.format_label.len() + secs + hunks + 128
        }
        DeltaVisual::Archive(a) => {
            let entries: usize = a
                .added
                .iter()
                .chain(a.removed.iter())
                .chain(a.modified.iter())
                .map(|s| s.len() + 24)
                .sum();
            entries + 128
        }
        DeltaVisual::SummaryOnly { detail } => detail.len() + 64,
    }
}

fn finish_result(
    key: DeltaKey,
    headline: String,
    chips: Vec<(String, Color32)>,
    visual: DeltaVisual,
) -> DeltaResult {
    let chips_bytes: usize = chips.iter().map(|(s, _)| s.len() + 28).sum();
    let key_bytes = key.path.len()
        + key.curr_digest.len()
        + key.prev_digest.as_ref().map_or(0, String::len);
    let heap_bytes = key_bytes + headline.len() + chips_bytes + estimate_visual_bytes(&visual) + 192;
    DeltaResult {
        key,
        headline,
        chips,
        visual,
        heap_bytes,
    }
}
