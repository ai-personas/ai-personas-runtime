//! ZIP-container archive central-directory delta engine and rich preview engine.

use super::code::{build_code_delta, CAP_CODE};
use super::super::{
    ArchiveDeltaData, DefaultInspectMode, DeltaKey, DeltaResult, DeltaVisual, RichPreviewDeltaData,
};
use super::{
    binary_summary_result, finish_result, format_line_delta_badge, format_signed_bytes,
    make_preview_payload, media_base_lc, plural, DeltaComputeContext, DeltaEngine, CHIP_ADD,
    CHIP_DEL, CHIP_INFO, CHIP_MOD, CHIP_MUTED,
};
use crate::desktop::fmt::format_bytes;
use crate::desktop::renderers::probe::FileProbe;
use crate::desktop::renderers::{RenderProfile, RendererGroup, RendererOffer, RendererRegistry};
use eframe::egui::ColorImage;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CAP_RICH_PREVIEW: u64 = 24 * 1024 * 1024;
const CAP_ARCHIVE: u64 = 32 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 50_000;
const ARCHIVE_MAX_LISTED: usize = 1_000;
const PDF_THUMB_MAX_BYTES: u64 = 16 * 1024 * 1024;
const PDF_THUMB_MAX_W: u32 = 220;
const PDF_THUMB_MAX_H: u32 = 280;
const PDF_THUMB_PNG_MAX_DIM: u32 = 4096;
const PDF_THUMB_PNG_MAX_ALLOC: u64 = 64 * 1024 * 1024;
const PDF_THUMB_TIMEOUT: Duration = Duration::from_secs(4);

pub struct RichPreviewDeltaEngine;
pub struct ArchiveDeltaEngine;

fn best_rich_offer(probe: &FileProbe) -> Option<(RendererOffer, u64)> {
    let reg = RendererRegistry::standard();
    let profile = RenderProfile::InlineBounded {
        max_bytes: CAP_RICH_PREVIEW,
    };
    let mut sizing_probe = probe.clone();
    sizing_probe.size = 0;
    let offers = reg.match_all(&sizing_probe, profile);
    let offer = offers.into_iter().find(|o| {
        matches!(
            o.group,
            RendererGroup::Primary | RendererGroup::Visual | RendererGroup::Structured
        )
    })?;
    let desc_cap = reg
        .descriptors()
        .into_iter()
        .find(|d| d.id == offer.id)
        .and_then(|d| d.max_bytes)
        .unwrap_or(CAP_RICH_PREVIEW);
    Some((offer, desc_cap.min(CAP_RICH_PREVIEW)))
}

impl DeltaEngine for RichPreviewDeltaEngine {
    fn id(&self) -> &'static str {
        "delta.rich_preview"
    }

    fn score(&self, probe: &FileProbe) -> Option<i16> {
        best_rich_offer(probe).map(|_| 84)
    }

    fn max_bytes(&self, probe: &FileProbe) -> u64 {
        best_rich_offer(probe).map_or(CAP_RICH_PREVIEW, |(_, cap)| cap)
    }

    fn compute(&self, ctx: &DeltaComputeContext<'_>) -> DeltaResult {
        compute_rich_preview_result(ctx)
    }
}

impl DeltaEngine for ArchiveDeltaEngine {
    fn id(&self) -> &'static str {
        "delta.archive"
    }

    fn score(&self, probe: &FileProbe) -> Option<i16> {
        let mime = media_base_lc(&probe.declared_mime);
        if matches!(
            probe.format_id.as_str(),
            "zip" | "jar" | "whl" | "epub" | "3mf" | "fcstd"
        ) || matches!(
            probe.ext.as_str(),
            "zip" | "jar" | "whl" | "epub" | "3mf" | "fcstd"
        ) || mime == "application/zip"
        {
            Some(72)
        } else {
            None
        }
    }

    fn max_bytes(&self, _probe: &FileProbe) -> u64 {
        CAP_ARCHIVE
    }

    fn compute(&self, ctx: &DeltaComputeContext<'_>) -> DeltaResult {
        compute_archive_result(
            ctx.key,
            ctx.prev_bytes.as_deref(),
            &ctx.curr_bytes,
            ctx.prev_len,
            ctx.curr_len,
        )
    }
}

fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

struct ArchiveDeltaStats {
    data: ArchiveDeltaData,
    total_added: usize,
    total_removed: usize,
    total_modified: usize,
    had_prev: bool,
}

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

fn build_archive_delta(
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
) -> Result<ArchiveDeltaStats, String> {
    let curr_map = read_zip_manifest(curr_bytes)?;
    let prev_map = match prev_bytes {
        Some(bytes) => read_zip_manifest(bytes).ok(),
        None => None,
    };

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged = 0usize;

    let mut total_added = 0usize;
    let mut total_removed = 0usize;
    let mut total_modified = 0usize;
    let had_prev = prev_map.is_some();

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

    Ok(ArchiveDeltaStats {
        data: ArchiveDeltaData {
            added,
            removed,
            modified,
            unchanged,
        },
        total_added,
        total_removed,
        total_modified,
        had_prev,
    })
}

fn compute_archive_result(
    key: &DeltaKey,
    prev_bytes: Option<&[u8]>,
    curr_bytes: &[u8],
    prev_len: Option<u64>,
    curr_len: u64,
) -> DeltaResult {
    let stats = match build_archive_delta(prev_bytes, curr_bytes) {
        Ok(s) => s,
        Err(err) => {
            return binary_summary_result(
                key,
                prev_len,
                curr_len,
                Some(format!("Archive central directory unreadable: {err}")),
            );
        }
    };

    let mut parts = Vec::new();
    let mut chips = Vec::new();
    if !stats.had_prev {
        parts.push(format!(
            "New archive \u{00b7} {} {}",
            stats.total_added,
            plural(stats.total_added, "file", "files")
        ));
        chips.push((format!("{} files", stats.total_added), CHIP_ADD));
    } else {
        if stats.total_added > 0 {
            let s = format!(
                "+{} {}",
                stats.total_added,
                plural(stats.total_added, "file", "files")
            );
            parts.push(s);
            chips.push((format!("+{}", stats.total_added), CHIP_ADD));
        }
        if stats.total_modified > 0 {
            let s = format!("~{} updated", stats.total_modified);
            parts.push(s);
            chips.push((format!("~{}", stats.total_modified), CHIP_MOD));
        }
        if stats.total_removed > 0 {
            let s = format!("\u{2212}{} removed", stats.total_removed);
            parts.push(s);
            chips.push((format!("\u{2212}{}", stats.total_removed), CHIP_DEL));
        }
    }
    if chips.is_empty() {
        chips.push(("Unchanged".to_owned(), CHIP_MUTED));
    }
    let headline = if parts.is_empty() {
        format!(
            "Archive recompressed ({} {} unchanged)",
            stats.data.unchanged,
            plural(stats.data.unchanged, "file", "files")
        )
    } else {
        parts.join(" \u{00b7} ")
    };

    finish_result(
        key.clone(),
        headline,
        chips,
        DeltaVisual::Archive(stats.data),
    )
}

fn format_size_summary(prev_len: Option<u64>, curr_len: u64) -> String {
    match prev_len {
        Some(prev) => {
            let delta = curr_len as i128 - prev as i128;
            format!(
                "{} ({} \u{2192} {})",
                format_signed_bytes(delta),
                format_bytes(prev),
                format_bytes(curr_len)
            )
        }
        None => format_bytes(curr_len),
    }
}

fn is_pdf_probe(probe: &FileProbe) -> bool {
    let mime = media_base_lc(&probe.declared_mime);
    probe.format_id.eq_ignore_ascii_case("pdf")
        || probe.ext.eq_ignore_ascii_case("pdf")
        || mime == "application/pdf"
}

fn rasterize_pdf_page1_thumb(bytes: &[u8]) -> Option<(Arc<ColorImage>, u32)> {
    if bytes.is_empty()
        || (bytes.len() as u64) > PDF_THUMB_MAX_BYTES
        || !ai_personas::pdf_preview::is_pdf(bytes)
    {
        return None;
    }
    let deadline = Instant::now() + PDF_THUMB_TIMEOUT;
    let page = ai_personas::pdf_preview::render_with_control(bytes, 1, || {
        Instant::now() >= deadline
    })
    .ok()?;

    let mut reader = ::image::ImageReader::with_format(
        Cursor::new(page.png.as_slice()),
        ::image::ImageFormat::Png,
    );
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(PDF_THUMB_PNG_MAX_DIM);
    limits.max_image_height = Some(PDF_THUMB_PNG_MAX_DIM);
    limits.max_alloc = Some(PDF_THUMB_PNG_MAX_ALLOC);
    reader.limits(limits);

    let decoded = reader.decode().ok()?;
    let resized = if decoded.width() > PDF_THUMB_MAX_W || decoded.height() > PDF_THUMB_MAX_H {
        decoded.resize(
            PDF_THUMB_MAX_W,
            PDF_THUMB_MAX_H,
            ::image::imageops::FilterType::Triangle,
        )
    } else {
        decoded
    };
    let rgba = resized.into_rgba8();
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let img = Arc::new(ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw()));
    Some((img, page.page_count.max(1)))
}

fn compute_rich_preview_result(ctx: &DeltaComputeContext<'_>) -> DeltaResult {
    let offer = best_rich_offer(ctx.probe).map(|(o, _)| o);
    let preferred_renderer = offer.as_ref().map(|o| o.id.as_str());
    let format_label = ctx.probe.presentation.display_name.to_owned();
    let tag = ctx.probe.presentation.tag;
    let size_summary = format_size_summary(ctx.prev_len, ctx.curr_len);

    // Bounded off-thread PDF Page-1 raster thumbnail + page count (safe None fallback).
    let (thumb_rgba, pdf_pages) = if is_pdf_probe(ctx.probe) {
        match rasterize_pdf_page1_thumb(&ctx.curr_bytes) {
            Some((img, pages)) => (Some(img), Some(pages)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    // Optional bounded secondary diff for text formats (HTML, Mermaid, DOT, Gerber, SPICE, etc.)
    let secondary_hunks = if ctx.probe.is_text
        && (ctx.curr_bytes.len() as u64) <= CAP_CODE
        && ctx
            .prev_bytes
            .as_deref()
            .is_none_or(|b| (b.len() as u64) <= CAP_CODE)
    {
        build_code_delta(ctx.prev_bytes.as_deref(), &ctx.curr_bytes)
    } else {
        None
    };

    // Optional central-directory archive diff for ZIP-based Office/EPUB/3MF containers.
    let archive_stats = if secondary_hunks.is_none() && is_zip_bytes(&ctx.curr_bytes) {
        build_archive_delta(ctx.prev_bytes.as_deref(), &ctx.curr_bytes).ok()
    } else {
        None
    };

    let (headline, chips) = if let Some(c) = &secondary_hunks {
        let line_badge = format_line_delta_badge(c.added_lines, c.removed_lines);
        let mut chips = Vec::new();
        let headline = if ctx.prev_bytes.is_none() {
            chips.push(("New".to_owned(), CHIP_ADD));
            if c.added_lines > 0 {
                chips.push((format!("+{}", c.added_lines), CHIP_ADD));
            }
            chips.push((tag.to_owned(), CHIP_INFO));
            if !line_badge.is_empty() {
                format!("New {format_label} \u{00b7} {line_badge}")
            } else {
                format!("New {format_label} \u{00b7} {}", format_bytes(ctx.curr_len))
            }
        } else {
            if c.added_lines > 0 {
                chips.push((format!("+{}", c.added_lines), CHIP_ADD));
            }
            if c.removed_lines > 0 {
                chips.push((format!("\u{2212}{}", c.removed_lines), CHIP_DEL));
            }
            if chips.len() < 3 {
                chips.push((tag.to_owned(), CHIP_INFO));
            }
            if !line_badge.is_empty() {
                format!("{format_label} \u{00b7} {line_badge}")
            } else {
                format!("{format_label} updated")
            }
        };
        (headline, chips)
    } else if let Some(stats) = &archive_stats {
        let mut chips = Vec::new();
        let headline = if !stats.had_prev {
            chips.push(("New".to_owned(), CHIP_ADD));
            chips.push((format_bytes(ctx.curr_len), CHIP_INFO));
            chips.push((tag.to_owned(), CHIP_INFO));
            format!("New {format_label} \u{00b7} {}", format_bytes(ctx.curr_len))
        } else {
            let delta = ctx.curr_len as i128 - ctx.prev_len.unwrap_or(0) as i128;
            let delta_txt = format_signed_bytes(delta);
            let delta_col = if delta > 0 {
                CHIP_ADD
            } else if delta < 0 {
                CHIP_DEL
            } else {
                CHIP_MOD
            };
            let changed_parts = stats.total_added + stats.total_modified + stats.total_removed;
            chips.push((delta_txt.clone(), delta_col));
            if changed_parts > 0 {
                chips.push((
                    format!("~{changed_parts} {}", plural(changed_parts, "part", "parts")),
                    CHIP_MOD,
                ));
            }
            chips.push((tag.to_owned(), CHIP_INFO));
            if changed_parts > 0 {
                format!(
                    "{format_label} \u{00b7} {changed_parts} {} changed \u{00b7} {delta_txt}",
                    plural(changed_parts, "part", "parts")
                )
            } else {
                format!("{format_label} \u{00b7} {delta_txt}")
            }
        };
        (headline, chips)
    } else {
        let page_label = pdf_pages.map(|n| format!("{n} {}", plural(n as usize, "page", "pages")));
        match ctx.prev_len {
            Some(prev) => {
                let delta = ctx.curr_len as i128 - prev as i128;
                let delta_txt = format_signed_bytes(delta);
                let delta_col = if delta > 0 {
                    CHIP_ADD
                } else if delta < 0 {
                    CHIP_DEL
                } else {
                    CHIP_MOD
                };
                let (headline, chips) = match page_label {
                    Some(pages_txt) => (
                        format!("{format_label} \u{00b7} {pages_txt} \u{00b7} {size_summary}"),
                        vec![
                            (delta_txt, delta_col),
                            (pages_txt, CHIP_INFO),
                            (tag.to_owned(), CHIP_INFO),
                        ],
                    ),
                    None => (
                        format!("{format_label} \u{00b7} {size_summary}"),
                        vec![(delta_txt, delta_col), (tag.to_owned(), CHIP_INFO)],
                    ),
                };
                (headline, chips)
            }
            None => {
                let size_txt = format_bytes(ctx.curr_len);
                let (headline, chips) = match page_label {
                    Some(pages_txt) => (
                        format!("New {format_label} \u{00b7} {pages_txt} \u{00b7} {size_txt}"),
                        vec![
                            ("New".to_owned(), CHIP_ADD),
                            (pages_txt, CHIP_INFO),
                            (size_txt, CHIP_INFO),
                        ],
                    ),
                    None => (
                        format!("New {format_label} \u{00b7} {size_txt}"),
                        vec![
                            ("New".to_owned(), CHIP_ADD),
                            (size_txt, CHIP_INFO),
                            (tag.to_owned(), CHIP_INFO),
                        ],
                    ),
                };
                (headline, chips)
            }
        }
    };

    let detail = match pdf_pages {
        Some(n) => format!(
            "{format_label} \u{00b7} {n} {} \u{00b7} {size_summary}",
            plural(n as usize, "page", "pages")
        ),
        None => format!("{format_label} \u{00b7} {size_summary}"),
    };
    let preview = make_preview_payload(
        ctx,
        DefaultInspectMode::PreviewFirst,
        preferred_renderer,
        thumb_rgba,
    );
    let secondary_archive = archive_stats.map(|s| s.data);

    finish_result(
        ctx.key.clone(),
        headline,
        chips,
        DeltaVisual::RichPreview(RichPreviewDeltaData {
            format_label,
            detail,
            preview,
            secondary_hunks,
            secondary_archive,
        }),
    )
}
