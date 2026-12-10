//! Universal off-thread visual diff computers for the Delta / Change Map engine.
//!
//! All work runs off the UI thread on a worker-owned read-only SQLite connection
//! with a strict stat-before-read guard and per-format byte caps.

mod archive;
mod code;
mod document;
mod image;
mod kicad;
mod structured;

pub use archive::{ArchiveDeltaEngine, RichPreviewDeltaEngine};
pub use code::CodeDeltaEngine;
pub use document::{MarkdownDeltaEngine, NotebookDeltaEngine};
pub use image::ImageDeltaEngine;
pub use kicad::KicadDeltaEngine;
pub use structured::StructuredDeltaEngine;

use super::{
    ArchiveDeltaData, CodeDeltaData, DefaultInspectMode, DeltaKey, DeltaResult, DeltaVisual,
    PreviewBytes, PreviewPayload, PREVIEW_INLINE_AFTER_MAX_BYTES, PREVIEW_INLINE_BEFORE_MAX_BYTES,
};
use crate::desktop::fmt::format_bytes;
use crate::desktop::renderers::kicad::diff::KicadDiff;
use crate::desktop::renderers::probe::{probe_bytes, probe_stat, FileProbe};
use crate::desktop::theme;
use eframe::egui::{Color32, ColorImage};
use rusqlite::{Connection, OptionalExtension};
use std::sync::{Arc, OnceLock};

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

/// Bounded compute inputs handed to a [`DeltaEngine`] after the stat-before-read guard
/// and Phase-2 magic-byte / container refinement have completed.
pub struct DeltaComputeContext<'a> {
    pub key: &'a DeltaKey,
    pub media: &'a str,
    pub probe: &'a FileProbe,
    pub prev_len: Option<u64>,
    pub curr_len: u64,
    pub prev_bytes: Option<Arc<[u8]>>,
    pub curr_bytes: Arc<[u8]>,
}

/// Extensible format-specific visual/structural delta engine keyed on [`FileProbe`].
pub trait DeltaEngine: Send + Sync {
    fn id(&self) -> &'static str;

    /// Score this engine for `probe` (higher wins; `None` = decline).
    /// Must behave consistently on both Phase-1 `probe_stat` (0 bytes read)
    /// and Phase-2 `probe_bytes` (magic/container/content-sniffed).
    fn score(&self, probe: &FileProbe) -> Option<i16>;

    /// Max single-blob byte size this engine will read from SQLite.
    /// Returning `0` short-circuits with zero blob reads.
    fn max_bytes(&self, probe: &FileProbe) -> u64;

    /// Compute a visual/structural delta from bounded bytes.
    fn compute(&self, ctx: &DeltaComputeContext<'_>) -> DeltaResult;
}

/// Priority-scored registry of [`DeltaEngine`] implementations keyed on [`FileProbe`].
pub struct DeltaEngineRegistry {
    engines: Vec<Arc<dyn DeltaEngine>>,
}

impl DeltaEngineRegistry {
    pub fn empty() -> Self {
        Self {
            engines: Vec::new(),
        }
    }

    pub fn register(&mut self, engine: Arc<dyn DeltaEngine>) {
        let id = engine.id();
        if let Some(slot) = self.engines.iter_mut().find(|e| e.id() == id) {
            *slot = engine;
        } else {
            self.engines.push(engine);
        }
    }

    pub fn standard() -> Arc<Self> {
        static STANDARD: OnceLock<Arc<DeltaEngineRegistry>> = OnceLock::new();
        STANDARD
            .get_or_init(|| {
                let mut reg = Self::empty();
                reg.register(Arc::new(KicadDeltaEngine));
                reg.register(Arc::new(ImageDeltaEngine));
                reg.register(Arc::new(MarkdownDeltaEngine));
                reg.register(Arc::new(NotebookDeltaEngine));
                reg.register(Arc::new(StructuredDeltaEngine));
                reg.register(Arc::new(RichPreviewDeltaEngine));
                reg.register(Arc::new(ArchiveDeltaEngine));
                reg.register(Arc::new(CodeDeltaEngine));
                reg.register(Arc::new(BinarySummaryDeltaEngine));
                Arc::new(reg)
            })
            .clone()
    }

    pub fn select(&self, probe: &FileProbe) -> &Arc<dyn DeltaEngine> {
        self.engines
            .iter()
            .filter_map(|e| e.score(probe).map(|s| (s, e)))
            .max_by_key(|(s, _)| *s)
            .map(|(_, e)| e)
            .expect("DeltaEngineRegistry must contain a fallback engine")
    }
}

pub struct BinarySummaryDeltaEngine;

impl DeltaEngine for BinarySummaryDeltaEngine {
    fn id(&self) -> &'static str {
        "delta.binary_summary"
    }

    fn score(&self, _probe: &FileProbe) -> Option<i16> {
        Some(0)
    }

    fn max_bytes(&self, _probe: &FileProbe) -> u64 {
        0
    }

    fn compute(&self, ctx: &DeltaComputeContext<'_>) -> DeltaResult {
        binary_summary_result(ctx.key, ctx.prev_len, ctx.curr_len, None)
    }
}

fn media_base_lc(media: &str) -> String {
    media
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn make_preview_payload(
    ctx: &DeltaComputeContext<'_>,
    default_mode: DefaultInspectMode,
    preferred_renderer: Option<&str>,
    thumb_rgba: Option<Arc<ColorImage>>,
) -> PreviewPayload {
    PreviewPayload {
        probe: ctx.probe.clone(),
        default_mode,
        after: PreviewBytes::from_bounded(
            &ctx.curr_bytes,
            &ctx.key.curr_digest,
            PREVIEW_INLINE_AFTER_MAX_BYTES,
        ),
        before: ctx
            .prev_bytes
            .as_ref()
            .zip(ctx.key.prev_digest.as_deref())
            .map(|(b, d)| PreviewBytes::from_bounded(b, d, PREVIEW_INLINE_BEFORE_MAX_BYTES)),
        preferred_renderer: preferred_renderer.map(str::to_owned),
        thumb_rgba,
    }
}

/// Compute a visual/structural delta between `key.prev_digest` (if any) and `key.curr_digest`.
///
/// Performs a two-phase stat-before-read guard against `objects` before loading any blob bytes,
/// and surfaces transient SQLite I/O or interruption errors as `Err` so background workers can
/// drop and reconnect without permanently caching transient failures.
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
    let media_opt = (!media.trim().is_empty()).then_some(media);
    let registry = DeltaEngineRegistry::standard();

    // Phase 1: Zero-read stat probe (0 bytes read from SQLite).
    let stat_probe = probe_stat(&key.path, curr_stat.bytes, media_opt);
    let stat_engine = registry.select(&stat_probe);
    let cap = stat_engine.max_bytes(&stat_probe);

    if cap == 0 {
        return Ok(binary_summary_result(
            key,
            prev_bytes_len,
            curr_stat.bytes,
            None,
        ));
    }
    if max_blob_len > cap {
        return Ok(binary_summary_result(
            key,
            prev_bytes_len,
            curr_stat.bytes,
            Some(format!("Exceeds {} inline diff cap", format_bytes(cap))),
        ));
    }

    // Phase 2: Bounded SQLite read into Arc<[u8]>.
    let curr_bytes: Arc<[u8]> = match read_object_bytes(conn, &key.curr_digest)? {
        Some(b) => Arc::from(b),
        None => {
            return Ok(binary_summary_result(
                key,
                prev_bytes_len,
                curr_stat.bytes,
                Some("Current blob bytes unavailable".to_owned()),
            ));
        }
    };

    let prev_bytes: Option<Arc<[u8]>> = match (key.prev_digest.as_deref(), prev_stat.is_some()) {
        (Some(prev), true) => read_object_bytes(conn, prev)?.map(Arc::from),
        _ => None,
    };

    // Refine probe using magic bytes, ZIP container inspection, and content sniffing.
    let byte_probe = probe_bytes(&key.path, &curr_bytes, media_opt);
    let final_engine = if byte_probe.format_id != stat_probe.format_id
        || byte_probe.is_text != stat_probe.is_text
    {
        registry.select(&byte_probe)
    } else {
        stat_engine
    };

    let final_cap = final_engine.max_bytes(&byte_probe);
    if final_cap == 0 {
        return Ok(binary_summary_result(
            key,
            prev_bytes_len,
            curr_stat.bytes,
            None,
        ));
    }
    if max_blob_len > final_cap {
        return Ok(binary_summary_result(
            key,
            prev_bytes_len,
            curr_stat.bytes,
            Some(format!(
                "Exceeds {} inline diff cap",
                format_bytes(final_cap)
            )),
        ));
    }

    let ctx = DeltaComputeContext {
        key,
        media,
        probe: &byte_probe,
        prev_len: prev_bytes_len,
        curr_len: curr_stat.bytes,
        prev_bytes,
        curr_bytes,
    };
    Ok(final_engine.compute(&ctx))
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
// Binary / Oversized Fallback & Shared Helpers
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

fn estimate_code_bytes(c: &CodeDeltaData) -> usize {
    let syms: usize = c.changed_symbols.iter().map(|s| s.len() + 24).sum();
    let hunks: usize = c.hunks.iter().map(|h| h.text.len() + 32).sum();
    syms + hunks + 128
}

fn estimate_archive_bytes(a: &ArchiveDeltaData) -> usize {
    let entries: usize = a
        .added
        .iter()
        .chain(a.removed.iter())
        .chain(a.modified.iter())
        .map(|s| s.len() + 24)
        .sum();
    entries + 128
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
            if let Some(p) = &img.preview {
                total += p.approx_bytes();
            }
            total + 128
        }
        DeltaVisual::Metrics(m) => {
            let rows_bytes: usize = m
                .rows
                .iter()
                .map(|r| r.key.len() + r.before.len() + r.after.len() + 96)
                .sum();
            let preview_bytes = m.preview.as_ref().map_or(0, PreviewPayload::approx_bytes);
            m.format_label.len() + rows_bytes + preview_bytes + 128
        }
        DeltaVisual::Code(c) => estimate_code_bytes(c),
        DeltaVisual::Document(d) => {
            let secs: usize = d
                .added_sections
                .iter()
                .chain(d.removed_sections.iter())
                .chain(d.modified_sections.iter())
                .map(|s| s.len() + 24)
                .sum();
            let markers: usize = d.section_markers.iter().map(|m| m.title.len() + 32).sum();
            let hunks: usize = d.hunks.iter().map(|h| h.text.len() + 32).sum();
            d.format_label.len() + secs + markers + hunks + d.preview.approx_bytes() + 128
        }
        DeltaVisual::Archive(a) => estimate_archive_bytes(a),
        DeltaVisual::RichPreview(r) => {
            let hunks_bytes = r.secondary_hunks.as_ref().map_or(0, estimate_code_bytes);
            let archive_bytes = r
                .secondary_archive
                .as_ref()
                .map_or(0, estimate_archive_bytes);
            r.format_label.len()
                + r.detail.len()
                + r.preview.approx_bytes()
                + hunks_bytes
                + archive_bytes
                + 128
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
