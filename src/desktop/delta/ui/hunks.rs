//! Virtualized unified diff hunk viewer and syntax-tinted `LayoutJob` builders
//! shared by Code and Document inspectors.

use super::primitives::{contains_ascii_ci, paint_calm_filter_notice, paint_calm_notice};
use super::super::{CodeHunkLine, FileRevision};
use super::{FilterCacheKind, FilteredListCache};
use crate::desktop::theme;
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, FontId, Margin, Rect, Sense, Stroke, Ui,
};

const ROW_H_DIFF: f32 = 17.0_f32;
const MAX_HUNK_LINE_BYTES: usize = 4096;

fn cap_hunk_line(line: &str) -> &str {
    if line.len() <= MAX_HUNK_LINE_BYTES {
        return line;
    }
    let mut end = MAX_HUNK_LINE_BYTES;
    while end > 0 && !line.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    &line[..end]
}

fn is_wide_glyph(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

fn line_display_cells(line: &str) -> usize {
    let capped = cap_hunk_line(line);
    let mut cells = 0_usize;
    for ch in capped.chars() {
        cells += match ch {
            '\t' => 4,
            c if is_wide_glyph(c) => 2,
            _ => 1,
        };
    }
    if line.len() > capped.len() {
        cells += 1;
    }
    cells
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HunkHighlightMode {
    Code,
    Markdown,
}

pub(super) fn hunk_highlight_mode_for_rev(
    rev: &FileRevision,
    format_label: Option<&str>,
) -> HunkHighlightMode {
    if matches!(format_label, Some("Markdown")) {
        return HunkHighlightMode::Markdown;
    }
    let ext = rev.ext();
    if matches!(ext.as_str(), "md" | "markdown" | "mdown" | "mkd" | "mdx")
        || rev.current.media.to_ascii_lowercase().contains("markdown")
    {
        HunkHighlightMode::Markdown
    } else {
        HunkHighlightMode::Code
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_virtualized_hunks(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    rev_id: u64,
    cache_kind: FilterCacheKind,
    hunks: &[CodeHunkLine],
    hl_mode: HunkHighlightMode,
    filter: &mut String,
    cache: &mut FilteredListCache,
    max_h: f32,
    compact: bool,
    p: theme::Palette,
    _dark: bool,
) {
    let query = filter.trim().to_ascii_lowercase();
    if !cache.matches(rev_id, cache_kind, hunks.len(), &query) {
        cache.indices.clear();
        cache.max_line_cells = 0;
        if query.is_empty() {
            cache.indices.reserve(hunks.len());
            for (i, line) in hunks.iter().enumerate() {
                cache.indices.push(i);
                cache.max_line_cells = cache.max_line_cells.max(line_display_cells(&line.text));
            }
        } else {
            for (i, line) in hunks.iter().enumerate() {
                if contains_ascii_ci(&line.text, &query) {
                    cache.indices.push(i);
                    cache.max_line_cells =
                        cache.max_line_cells.max(line_display_cells(&line.text));
                }
            }
        }
        cache.key = Some((rev_id, cache_kind, hunks.len(), query));
    }

    let add_bg = p.wash(theme::GREEN);
    let del_bg = p.wash(theme::CORAL);
    let add_ink = p.ink_on(theme::GREEN, add_bg);
    let del_ink = p.ink_on(theme::CORAL, del_bg);
    let num_w = if compact { 26.0_f32 } else { 34.0_f32 };
    let gutter_total = 3.0_f32 + num_w * 2.0_f32 + 16.0_f32;

    let scroll_h = (max_h - 6.0_f32).max(60.0_f32);
    let avail_w = ui.available_width().max(140.0_f32);
    let scroll_id = ui.id().with(&id_salt);
    let width_cache_id = scroll_id.with((
        "hunk-max-w",
        rev_id,
        cache.indices.len(),
        theme::galley_epoch(ui.ctx()),
    ));
    let observed_w = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(width_cache_id))
        .unwrap_or(0.0_f32);
    let mono_w = ui
        .painter()
        .layout_no_wrap(
            "0".to_owned(),
            FontId::monospace(11.0_f32),
            Color32::TRANSPARENT,
        )
        .size()
        .x
        .max(6.6_f32);
    let right_margin = 18.0_f32;
    let desired_w = (gutter_total + (cache.max_line_cells as f32) * mono_w + right_margin)
        .max(observed_w)
        .ceil();

    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width((avail_w - 2.0_f32).max(140.0_f32));
            if cache.indices.is_empty() {
                ui.set_min_height(scroll_h);
                ui.add_space(6.0_f32);
                if hunks.is_empty() {
                    paint_calm_notice(ui, "No textual diff hunks.", p);
                } else {
                    paint_calm_filter_notice(
                        ui,
                        "No diff lines match the active filter.",
                        filter,
                        p,
                    );
                }
                return;
            }

            // Set zero row spacing before `show_rows` so its row-pitch math matches `ROW_H_DIFF`.
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            let mut frame_max_w = observed_w;
            egui::ScrollArea::both()
                .id_salt(id_salt)
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show_rows(ui, ROW_H_DIFF, cache.indices.len(), |ui, range| {
                    let viewport_w = ui.available_width().max(140.0_f32);
                    let row_w = desired_w.max(viewport_w);
                    if desired_w > viewport_w {
                        ui.set_min_width(row_w);
                    }

                    for vis_idx in range {
                        let line = &hunks[cache.indices[vis_idx]];
                        let (row_rect, row_resp) =
                            ui.allocate_exact_size(vec2(row_w, ROW_H_DIFF), Sense::hover());
                        if !ui.is_rect_visible(row_rect) {
                            continue;
                        }
                        let row_clip = row_rect.intersect(ui.clip_rect());
                        if !row_clip.is_positive() {
                            continue;
                        }
                        let painter = ui.painter().with_clip_rect(row_clip);

                        let (bg, bar_col, sign, sign_col) = if line.kind > 0 {
                            (Some(add_bg), Some(add_ink), "+", add_ink)
                        } else if line.kind < 0 {
                            (Some(del_bg), Some(del_ink), "−", del_ink)
                        } else {
                            (None, None, " ", p.muted)
                        };

                        if let Some(fill) = bg {
                            painter.rect_filled(row_rect, CornerRadius::ZERO, fill);
                        }
                        if let Some(bc) = bar_col {
                            let stripe = Rect::from_min_size(
                                row_rect.min,
                                vec2(2.5_f32, row_rect.height()),
                            );
                            painter.rect_filled(stripe, CornerRadius::ZERO, bc);
                        }

                        // Dual line numbers (old | new)
                        let old_s = line
                            .old_line
                            .map(|n| n.to_string())
                            .unwrap_or_default();
                        let new_s = line
                            .new_line
                            .map(|n| n.to_string())
                            .unwrap_or_default();

                        let line_bg = bg.unwrap_or(p.field);
                        let num_col = p.ink_on(p.muted_subtle(), line_bg);
                        let cy = row_rect.center().y;
                        let old_x_right = row_rect.left() + 3.0_f32 + num_w - 3.0_f32;
                        let new_x_right = row_rect.left() + 3.0_f32 + num_w * 2.0_f32 - 3.0_f32;

                        if !old_s.is_empty() {
                            let g = painter.layout_no_wrap(old_s, FontId::monospace(9.8_f32), num_col);
                            painter.galley(
                                pos2(old_x_right - g.size().x, cy - g.size().y * 0.5_f32),
                                g,
                                num_col,
                            );
                        }
                        if !new_s.is_empty() {
                            let g = painter.layout_no_wrap(new_s, FontId::monospace(9.8_f32), num_col);
                            painter.galley(
                                pos2(new_x_right - g.size().x, cy - g.size().y * 0.5_f32),
                                g,
                                num_col,
                            );
                        }

                        // Hairline divider between line numbers and code
                        let div_x = row_rect.left() + 3.0_f32 + num_w * 2.0_f32 + 1.5_f32;
                        painter.line_segment(
                            [pos2(div_x, row_rect.top()), pos2(div_x, row_rect.bottom())],
                            Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.65_f32)),
                        );

                        // Sign (+ / − / space)
                        let sign_g = painter.layout_no_wrap(
                            sign.to_owned(),
                            FontId::monospace(11.0_f32),
                            sign_col,
                        );
                        painter.galley(
                            pos2(div_x + 4.0_f32, cy - sign_g.size().y * 0.5_f32),
                            sign_g,
                            sign_col,
                        );

                        // Syntax-tinted monospace code text (11px)
                        let code_x = row_rect.left() + gutter_total;
                        let code_clip = Rect::from_min_max(
                            pos2(code_x, row_rect.top()),
                            pos2(row_rect.right() - 4.0_f32, row_rect.bottom()),
                        )
                        .intersect(row_clip);
                        let job = syntax_tinted_job(&line.text, line_bg, hl_mode, p);
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        let needed_w = gutter_total + galley.size().x + right_margin;
                        if needed_w > frame_max_w {
                            frame_max_w = needed_w;
                        }
                        let overflowed = gutter_total + galley.size().x + 6.0_f32 > viewport_w;
                        let gy = cy - galley.size().y * 0.5_f32;
                        if code_clip.is_positive() {
                            painter
                                .with_clip_rect(code_clip)
                                .galley(pos2(code_x, gy), galley, p.text);
                        }

                        if overflowed {
                            row_resp.on_hover_text(&line.text);
                        }
                    }
                });
            if frame_max_w > observed_w + 1.0_f32 {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(width_cache_id, frame_max_w));
                ui.ctx().request_repaint();
            }
        });
}

fn syntax_tinted_job(
    line: &str,
    bg: Color32,
    mode: HunkHighlightMode,
    p: theme::Palette,
) -> egui::text::LayoutJob {
    if mode == HunkHighlightMode::Markdown {
        return syntax_tinted_markdown_job(line, bg, p);
    }

    let mut job = egui::text::LayoutJob::default();
    let font = FontId::monospace(11.0_f32);
    let base_col = p.ink_on(p.text, bg);
    let cmt_col = p.ink_on(p.muted, bg);
    let capped = cap_hunk_line(line);
    let trimmed = capped.trim_start();

    // Rust attributes (`#[...]`, `#![...]`) and C/C++ preprocessor directives (`#include`, `#define`, etc.)
    if is_code_hash_directive(trimmed) {
        job.append(
            capped,
            0.0_f32,
            egui::TextFormat {
                font_id: font.clone(),
                color: p.ink_on(p.purple, bg),
                ..Default::default()
            },
        );
        if line.len() > capped.len() {
            job.append(
                "…",
                0.0_f32,
                egui::TextFormat {
                    font_id: font,
                    color: cmt_col,
                    ..Default::default()
                },
            );
        }
        return job;
    }

    // Whole-line comment detection (`//`, `#`, `--`, `/*`)
    if trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with("--")
        || trimmed.starts_with("/*")
    {
        job.append(
            capped,
            0.0_f32,
            egui::TextFormat {
                font_id: font.clone(),
                color: cmt_col,
                ..Default::default()
            },
        );
        if line.len() > capped.len() {
            job.append(
                "…",
                0.0_f32,
                egui::TextFormat {
                    font_id: font,
                    color: cmt_col,
                    ..Default::default()
                },
            );
        }
        return job;
    }

    // Lightweight zero-allocation-heavy token tinting for keywords, strings, and numbers
    let kw_col = p.ink_on(p.purple, bg);
    let str_col = p.ink_on(p.teal, bg);
    let num_col = p.ink_on(p.amber, bg);

    let bytes = capped.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |job: &mut egui::text::LayoutJob, text: &str| {
        if !text.is_empty() {
            job.append(
                text,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: base_col,
                    ..Default::default()
                },
            );
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        // Trailing inline comment `//`
        if b == b'/' && i.saturating_add(1) < bytes.len() && bytes[i.saturating_add(1)] == b'/' {
            flush_plain(&mut job, &capped[plain_start..i]);
            job.append(
                &capped[i..],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: cmt_col,
                    ..Default::default()
                },
            );
            return job;
        }

        // Quoted string literal (`"..."` or `'...'`)
        if b == b'"' || b == b'\'' {
            flush_plain(&mut job, &capped[plain_start..i]);
            let quote = b;
            let start = i;
            i = i.saturating_add(1);
            while i < bytes.len() {
                if bytes[i] == b'\\' && i.saturating_add(1) < bytes.len() {
                    i = i.saturating_add(2);
                    continue;
                }
                if bytes[i] == quote {
                    i = i.saturating_add(1);
                    break;
                }
                i = i.saturating_add(1);
            }
            let safe_end = clamp_char_boundary(capped, i);
            job.append(
                &capped[start..safe_end],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: str_col,
                    ..Default::default()
                },
            );
            i = safe_end;
            plain_start = i;
            continue;
        }

        // Identifier / keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i = i.saturating_add(1);
            }
            let word = &capped[start..i];
            if is_code_keyword(word) {
                flush_plain(&mut job, &capped[plain_start..start]);
                job.append(
                    word,
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: kw_col,
                        ..Default::default()
                    },
                );
                plain_start = i;
            }
            continue;
        }

        // Numeric literal
        if b.is_ascii_digit()
            && (i == 0
                || !(bytes[i.saturating_sub(1)].is_ascii_alphanumeric()
                    || bytes[i.saturating_sub(1)] == b'_'))
        {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i = i.saturating_add(1);
            }
            flush_plain(&mut job, &capped[plain_start..start]);
            job.append(
                &capped[start..i],
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: num_col,
                    ..Default::default()
                },
            );
            plain_start = i;
            continue;
        }

        i = i.saturating_add(1);
    }

    let safe_plain = clamp_char_boundary(capped, plain_start);
    flush_plain(&mut job, &capped[safe_plain..]);
    if line.len() > capped.len() {
        job.append(
            "…",
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: cmt_col,
                ..Default::default()
            },
        );
    }
    job
}

fn is_code_hash_directive(trimmed: &str) -> bool {
    trimmed.starts_with("#[")
        || trimmed.starts_with("#![")
        || trimmed.starts_with("#include")
        || trimmed.starts_with("#define")
        || trimmed.starts_with("#ifdef")
        || trimmed.starts_with("#ifndef")
        || trimmed.starts_with("#endif")
        || trimmed.starts_with("#else")
        || trimmed.starts_with("#elif")
        || trimmed.starts_with("#pragma")
        || trimmed.starts_with("#if ")
        || trimmed.starts_with("#undef")
}

fn syntax_tinted_markdown_job(line: &str, bg: Color32, p: theme::Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = FontId::monospace(11.0_f32);
    let bold_font = FontId::new(11.0_f32, theme::font_mono_bold());
    let base_col = p.ink_on(p.text, bg);
    let muted_col = p.ink_on(p.muted, bg);
    let accent_col = p.ink_on(p.accent, bg);
    let code_col = p.ink_on(p.teal, bg);
    let list_col = p.ink_on(p.amber, bg);
    let quote_col = p.ink_on(p.purple, bg);
    let link_col = p.ink_on(p.blue, bg);

    let capped = cap_hunk_line(line);

    let trimmed = capped.trim_start();
    let indent_len = capped.len() - trimmed.len();
    let indent = &capped[..indent_len];

    // 1. ATX Headings (`#`..`###### `): NEVER comment-gray — accent hashes + bold heading text
    if trimmed.starts_with('#') {
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        let after_hash = trimmed.as_bytes().get(hashes).copied();
        if (1..=6).contains(&hashes) && matches!(after_hash, None | Some(b' ' | b'\t')) {
            if !indent.is_empty() {
                job.append(
                    indent,
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: base_col,
                        ..Default::default()
                    },
                );
            }
            let marker_end = if after_hash.is_some() {
                hashes + 1
            } else {
                hashes
            };
            job.append(
                &trimmed[..marker_end],
                0.0_f32,
                egui::TextFormat {
                    font_id: bold_font.clone(),
                    color: accent_col,
                    ..Default::default()
                },
            );
            if marker_end < trimmed.len() {
                job.append(
                    &trimmed[marker_end..],
                    0.0_f32,
                    egui::TextFormat {
                        font_id: bold_font,
                        color: base_col,
                        ..Default::default()
                    },
                );
            }
            if line.len() > capped.len() {
                job.append(
                    "…",
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font,
                        color: muted_col,
                        ..Default::default()
                    },
                );
            }
            return job;
        }
    }

    // 2. Code fences (``` / ~~~)
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        job.append(
            capped,
            0.0_f32,
            egui::TextFormat {
                font_id: font.clone(),
                color: code_col,
                ..Default::default()
            },
        );
        if line.len() > capped.len() {
            job.append(
                "…",
                0.0_f32,
                egui::TextFormat {
                    font_id: font,
                    color: muted_col,
                    ..Default::default()
                },
            );
        }
        return job;
    }

    // 3. Horizontal rule (`---`, `***`, `___`)
    if is_markdown_hr(trimmed) {
        job.append(
            capped,
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: muted_col,
                ..Default::default()
            },
        );
        return job;
    }

    // 4. Blockquotes (`> `)
    if trimmed.starts_with('>') {
        if !indent.is_empty() {
            job.append(
                indent,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: base_col,
                    ..Default::default()
                },
            );
        }
        let mut q_end = 0usize;
        let tb = trimmed.as_bytes();
        while q_end < tb.len() && (tb[q_end] == b'>' || tb[q_end] == b' ') {
            let prev = tb[q_end];
            q_end += 1;
            if prev == b' ' && tb.get(q_end) != Some(&b'>') {
                break;
            }
        }
        job.append(
            &trimmed[..q_end],
            0.0_f32,
            egui::TextFormat {
                font_id: bold_font.clone(),
                color: quote_col,
                ..Default::default()
            },
        );
        append_markdown_inline(
            &mut job,
            &trimmed[q_end..],
            &font,
            &bold_font,
            muted_col,
            muted_col,
            code_col,
            link_col,
            true,
        );
        if line.len() > capped.len() {
            job.append(
                "…",
                0.0_f32,
                egui::TextFormat {
                    font_id: font,
                    color: muted_col,
                    ..Default::default()
                },
            );
        }
        return job;
    }

    // 5. Unordered / ordered / task list items
    if !indent.is_empty() {
        job.append(
            indent,
            0.0_f32,
            egui::TextFormat {
                font_id: font.clone(),
                color: base_col,
                ..Default::default()
            },
        );
    }
    let body = if let Some((marker_len, task_len)) = markdown_list_prefix_len(trimmed) {
        job.append(
            &trimmed[..marker_len],
            0.0_f32,
            egui::TextFormat {
                font_id: bold_font.clone(),
                color: list_col,
                ..Default::default()
            },
        );
        if task_len > 0 {
            job.append(
                &trimmed[marker_len..marker_len + task_len],
                0.0_f32,
                egui::TextFormat {
                    font_id: bold_font.clone(),
                    color: code_col,
                    ..Default::default()
                },
            );
        }
        &trimmed[marker_len + task_len..]
    } else {
        trimmed
    };

    append_markdown_inline(
        &mut job,
        body,
        &font,
        &bold_font,
        base_col,
        muted_col,
        code_col,
        link_col,
        false,
    );

    if line.len() > capped.len() {
        job.append(
            "…",
            0.0_f32,
            egui::TextFormat {
                font_id: font,
                color: muted_col,
                ..Default::default()
            },
        );
    }
    job
}

fn is_markdown_hr(trimmed: &str) -> bool {
    let mut marker = None;
    let mut count = 0usize;
    for b in trimmed.bytes() {
        if b == b' ' || b == b'\t' {
            continue;
        }
        if matches!(b, b'-' | b'*' | b'_') {
            if let Some(m) = marker {
                if m != b {
                    return false;
                }
            } else {
                marker = Some(b);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

/// Returns `(list_marker_len, optional_task_checkbox_len)` for Markdown list lines.
fn markdown_list_prefix_len(trimmed: &str) -> Option<(usize, usize)> {
    let b = trimmed.as_bytes();
    let marker_len = if b.len() >= 2
        && matches!(b[0], b'-' | b'*' | b'+')
        && matches!(b[1], b' ' | b'\t')
    {
        2
    } else {
        let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if (1..=5).contains(&digits)
            && b.len() >= digits + 2
            && matches!(b[digits], b'.' | b')')
            && matches!(b[digits + 1], b' ' | b'\t')
        {
            digits + 2
        } else {
            return None;
        }
    };
    let rest = &trimmed[marker_len..];
    let task_len = if rest.starts_with("[ ] ")
        || rest.starts_with("[x] ")
        || rest.starts_with("[X] ")
    {
        4
    } else {
        0
    };
    Some((marker_len, task_len))
}

#[allow(clippy::too_many_arguments)]
fn append_markdown_inline(
    job: &mut egui::text::LayoutJob,
    text: &str,
    font: &FontId,
    bold_font: &FontId,
    base_col: Color32,
    muted_col: Color32,
    code_col: Color32,
    link_col: Color32,
    italics: bool,
) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |job: &mut egui::text::LayoutJob, slice: &str| {
        if !slice.is_empty() {
            job.append(
                slice,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: base_col,
                    italics,
                    ..Default::default()
                },
            );
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        // Inline code span: `` `code` ``
        if b == b'`' {
            if let Some(rel_end) = bytes[i + 1..].iter().position(|&c| c == b'`') {
                let end = i + 1 + rel_end + 1;
                flush_plain(job, &text[plain_start..i]);
                job.append(
                    &text[i..end],
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: code_col,
                        italics: false,
                        ..Default::default()
                    },
                );
                i = end;
                plain_start = i;
                continue;
            }
        }

        // Bold emphasis: `**strong**`
        if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(rel_end) = text[i + 2..].find("**") {
                if rel_end > 0 {
                    let inner_start = i + 2;
                    let inner_end = inner_start + rel_end;
                    let close_end = inner_end + 2;
                    flush_plain(job, &text[plain_start..i]);
                    job.append(
                        "**",
                        0.0_f32,
                        egui::TextFormat {
                            font_id: font.clone(),
                            color: muted_col,
                            italics,
                            ..Default::default()
                        },
                    );
                    job.append(
                        &text[inner_start..inner_end],
                        0.0_f32,
                        egui::TextFormat {
                            font_id: bold_font.clone(),
                            color: base_col,
                            italics,
                            ..Default::default()
                        },
                    );
                    job.append(
                        "**",
                        0.0_f32,
                        egui::TextFormat {
                            font_id: font.clone(),
                            color: muted_col,
                            italics,
                            ..Default::default()
                        },
                    );
                    i = close_end;
                    plain_start = i;
                    continue;
                }
            }
        }

        // Inline link: `[label](url)`
        if b == b'[' {
            if let Some(rel_rb) = bytes[i + 1..].iter().position(|&c| c == b']') {
                let rb = i + 1 + rel_rb;
                if bytes.get(rb + 1) == Some(&b'(') {
                    if let Some(rel_rp) = bytes[rb + 2..].iter().position(|&c| c == b')') {
                        let rp = rb + 2 + rel_rp;
                        flush_plain(job, &text[plain_start..i]);
                        job.append(
                            &text[i..=rb],
                            0.0_f32,
                            egui::TextFormat {
                                font_id: font.clone(),
                                color: link_col,
                                italics,
                                ..Default::default()
                            },
                        );
                        job.append(
                            &text[rb + 1..=rp],
                            0.0_f32,
                            egui::TextFormat {
                                font_id: font.clone(),
                                color: muted_col,
                                italics,
                                ..Default::default()
                            },
                        );
                        i = rp + 1;
                        plain_start = i;
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    flush_plain(job, &text[plain_start..]);
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx = idx.saturating_add(1);
    }
    idx
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "let"
            | "mut"
            | "const"
            | "static"
            | "mod"
            | "use"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "return"
            | "async"
            | "await"
            | "def"
            | "class"
            | "import"
            | "from"
            | "function"
            | "export"
            | "type"
            | "interface"
            | "true"
            | "false"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "null"
            | "module"
    )
}
