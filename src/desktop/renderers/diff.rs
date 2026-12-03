//! Dedicated Unified & Git Diff / Patch parser and virtualized renderer.
//!
//! Exposes `DiffView` directly (including `DiffView::from_aligned_lines` for
//! `file_history/view.rs`) and registers `DiffRenderer` (`builtin.diff`, score 92).

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{design, theme};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Rect, RichText, Stroke, Ui};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

const MAX_DIFF_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DISPLAY_LINE_BYTES: usize = 4096;
const MAX_SEARCH_MATCHES: usize = 20_000;
const CORAL: Color32 = Color32::from_rgb(228, 108, 102);
const HUNK_BLUE: Color32 = Color32::from_rgb(96, 156, 224);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffFileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Binary,
}

impl DiffFileStatus {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "MOD",
            Self::Added => "NEW",
            Self::Deleted => "DEL",
            Self::Renamed => "REN",
            Self::Binary => "BIN",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    Meta,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct DiffHunk {
    pub header: String,
    pub section_heading: String,
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug)]
pub struct DiffFile {
    pub old_path: String,
    pub new_path: String,
    pub display_path: String,
    pub status: DiffFileStatus,
    pub meta_lines: Vec<String>,
    pub hunks: Vec<DiffHunk>,
    pub added: usize,
    pub removed: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedDiff {
    pub preamble: Vec<String>,
    pub files: Vec<DiffFile>,
    pub total_added: usize,
    pub total_removed: usize,
    pub max_old_line: usize,
    pub max_new_line: usize,
    pub max_line_cols: usize,
}

/// Content sniffer for unified and git diffs/patches.
pub fn is_unified_diff(text: &str) -> bool {
    let mut saw_old_hdr = false;
    let mut saw_new_hdr = false;
    let mut saw_hunk = false;
    let mut saw_hunk_body = false;

    for raw in text.lines().take(200) {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("diff --git ") {
            return true;
        }
        if !saw_hunk {
            if line.starts_with("--- ") && line.len() > 4 {
                saw_old_hdr = true;
            } else if saw_old_hdr && line.starts_with("+++ ") && line.len() > 4 {
                saw_new_hdr = true;
            } else if parse_hunk_header(line).is_some() {
                saw_hunk = true;
                if saw_old_hdr && saw_new_hdr {
                    return true;
                }
            }
        } else if line.starts_with('+') || line.starts_with('-') || line.starts_with(' ') {
            saw_hunk_body = true;
            break;
        }
    }
    saw_hunk && saw_hunk_body
}

/// Parse a unified or git diff/patch into structured files and hunks.
pub fn parse(source: &str) -> ParsedDiff {
    let mut parsed = ParsedDiff::default();
    let mut cur_file: Option<DiffFile> = None;
    let mut cur_hunk: Option<DiffHunk> = None;
    let mut cur_old = 0_usize;
    let mut cur_new = 0_usize;
    let mut rem_old = 0_usize;
    let mut rem_new = 0_usize;

    let flush_hunk = |cur_file: &mut Option<DiffFile>, cur_hunk: &mut Option<DiffHunk>| {
        if let Some(hunk) = cur_hunk.take() {
            if let Some(file) = cur_file.as_mut() {
                file.hunks.push(hunk);
            }
        }
    };

    let flush_file = |parsed: &mut ParsedDiff,
                      cur_file: &mut Option<DiffFile>,
                      cur_hunk: &mut Option<DiffHunk>| {
        flush_hunk(cur_file, cur_hunk);
        if let Some(mut file) = cur_file.take() {
            finalize_file(&mut file);
            parsed.total_added += file.added;
            parsed.total_removed += file.removed;
            parsed.files.push(file);
        }
    };

    for raw in source.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        // New git diff section always starts a fresh file entry
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_file(&mut parsed, &mut cur_file, &mut cur_hunk);
            rem_old = 0;
            rem_new = 0;
            let (old_p, new_p) = parse_git_diff_paths(rest);
            let display = choose_display_path(&old_p, &new_p);
            cur_file = Some(DiffFile {
                old_path: old_p,
                new_path: new_p,
                display_path: display,
                status: DiffFileStatus::Modified,
                meta_lines: Vec::new(),
                hunks: Vec::new(),
                added: 0,
                removed: 0,
            });
            continue;
        }

        // Valid hunk header starts a new hunk (even if previous hunk counts were slightly off)
        if let Some(hdr) = parse_hunk_header(line) {
            flush_hunk(&mut cur_file, &mut cur_hunk);
            if cur_file.is_none() {
                cur_file = Some(DiffFile {
                    old_path: String::new(),
                    new_path: String::new(),
                    display_path: "Patch".to_owned(),
                    status: DiffFileStatus::Modified,
                    meta_lines: Vec::new(),
                    hunks: Vec::new(),
                    added: 0,
                    removed: 0,
                });
            }
            cur_old = hdr.old_start;
            cur_new = hdr.new_start;
            rem_old = hdr.old_count;
            rem_new = hdr.new_count;
            parsed.max_line_cols = parsed.max_line_cols.max(line.chars().count());
            cur_hunk = Some(DiffHunk {
                header: hdr.spec,
                section_heading: hdr.section,
                old_start: hdr.old_start,
                old_count: hdr.old_count,
                new_start: hdr.new_start,
                new_count: hdr.new_count,
                lines: Vec::new(),
            });
            continue;
        }

        // Inside an active hunk whose expected lines are not yet exhausted
        if cur_hunk.is_some() && (rem_old > 0 || rem_new > 0) {
            if let Some(rest) = line.strip_prefix('+') {
                let new_no = cur_new.max(1);
                cur_new = new_no + 1;
                rem_new = rem_new.saturating_sub(1);
                parsed.max_new_line = parsed.max_new_line.max(new_no);
                parsed.max_line_cols = parsed.max_line_cols.max(display_cols(rest));
                if let Some(h) = cur_hunk.as_mut() {
                    h.lines.push(DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(new_no),
                        text: rest.to_owned(),
                    });
                }
                if let Some(f) = cur_file.as_mut() {
                    f.added += 1;
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix('-') {
                let old_no = cur_old.max(1);
                cur_old = old_no + 1;
                rem_old = rem_old.saturating_sub(1);
                parsed.max_old_line = parsed.max_old_line.max(old_no);
                parsed.max_line_cols = parsed.max_line_cols.max(display_cols(rest));
                if let Some(h) = cur_hunk.as_mut() {
                    h.lines.push(DiffLine {
                        kind: DiffLineKind::Removed,
                        old_line: Some(old_no),
                        new_line: None,
                        text: rest.to_owned(),
                    });
                }
                if let Some(f) = cur_file.as_mut() {
                    f.removed += 1;
                }
                continue;
            }
            if line.starts_with("\\ ") {
                parsed.max_line_cols = parsed.max_line_cols.max(display_cols(line));
                if let Some(h) = cur_hunk.as_mut() {
                    h.lines.push(DiffLine {
                        kind: DiffLineKind::Meta,
                        old_line: None,
                        new_line: None,
                        text: line.to_owned(),
                    });
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix(' ') {
                let old_no = cur_old.max(1);
                let new_no = cur_new.max(1);
                cur_old = old_no + 1;
                cur_new = new_no + 1;
                rem_old = rem_old.saturating_sub(1);
                rem_new = rem_new.saturating_sub(1);
                parsed.max_old_line = parsed.max_old_line.max(old_no);
                parsed.max_new_line = parsed.max_new_line.max(new_no);
                parsed.max_line_cols = parsed.max_line_cols.max(display_cols(rest));
                if let Some(h) = cur_hunk.as_mut() {
                    h.lines.push(DiffLine {
                        kind: DiffLineKind::Context,
                        old_line: Some(old_no),
                        new_line: Some(new_no),
                        text: rest.to_owned(),
                    });
                }
                continue;
            }
            if line.is_empty() {
                let old_no = cur_old.max(1);
                let new_no = cur_new.max(1);
                cur_old = old_no + 1;
                cur_new = new_no + 1;
                rem_old = rem_old.saturating_sub(1);
                rem_new = rem_new.saturating_sub(1);
                parsed.max_old_line = parsed.max_old_line.max(old_no);
                parsed.max_new_line = parsed.max_new_line.max(new_no);
                if let Some(h) = cur_hunk.as_mut() {
                    h.lines.push(DiffLine {
                        kind: DiffLineKind::Context,
                        old_line: Some(old_no),
                        new_line: Some(new_no),
                        text: String::new(),
                    });
                }
                continue;
            }
        }

        // Trailing "\ No newline at end of file" immediately after a finished hunk
        if cur_hunk.is_some() && line.starts_with("\\ ") {
            if let Some(h) = cur_hunk.as_mut() {
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Meta,
                    old_line: None,
                    new_line: None,
                    text: line.to_owned(),
                });
            }
            continue;
        }

        // Standalone unified diff file headers (`--- path` / `+++ path`)
        if let Some(old_raw) = line.strip_prefix("--- ") {
            let old_p = extract_header_path(old_raw);
            let starts_new_file = cur_file
                .as_ref()
                .is_none_or(|f| !f.hunks.is_empty() || cur_hunk.is_some());
            if starts_new_file {
                flush_file(&mut parsed, &mut cur_file, &mut cur_hunk);
                cur_file = Some(DiffFile {
                    old_path: old_p.clone(),
                    new_path: String::new(),
                    display_path: strip_ab_prefix(&old_p).to_owned(),
                    status: if old_p == "/dev/null" {
                        DiffFileStatus::Added
                    } else {
                        DiffFileStatus::Modified
                    },
                    meta_lines: Vec::new(),
                    hunks: Vec::new(),
                    added: 0,
                    removed: 0,
                });
            } else if let Some(f) = cur_file.as_mut() {
                f.old_path = old_p.clone();
                if old_p == "/dev/null" {
                    f.status = DiffFileStatus::Added;
                }
            }
            continue;
        }

        if let Some(new_raw) = line.strip_prefix("+++ ") {
            let new_p = extract_header_path(new_raw);
            if let Some(f) = cur_file.as_mut() {
                f.new_path = new_p.clone();
                if new_p == "/dev/null" {
                    f.status = DiffFileStatus::Deleted;
                }
                f.display_path = choose_display_path(&f.old_path, &f.new_path);
            }
            continue;
        }

        // Git extended file metadata lines
        if let Some(f) = cur_file.as_mut().filter(|_| cur_hunk.is_none()) {
            if line.starts_with("new file mode ") {
                f.status = DiffFileStatus::Added;
                f.meta_lines.push(line.to_owned());
                continue;
            }
            if line.starts_with("deleted file mode ") {
                f.status = DiffFileStatus::Deleted;
                f.meta_lines.push(line.to_owned());
                continue;
            }
            if let Some(from) = line.strip_prefix("rename from ") {
                f.status = DiffFileStatus::Renamed;
                f.old_path = from.trim().to_owned();
                f.meta_lines.push(line.to_owned());
                continue;
            }
            if let Some(to) = line.strip_prefix("rename to ") {
                f.status = DiffFileStatus::Renamed;
                f.new_path = to.trim().to_owned();
                f.display_path = format!("{} → {}", strip_ab_prefix(&f.old_path), to.trim());
                f.meta_lines.push(line.to_owned());
                continue;
            }
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                f.status = DiffFileStatus::Binary;
                f.meta_lines.push(line.to_owned());
                continue;
            }
            if line.starts_with("index ")
                || line.starts_with("old mode ")
                || line.starts_with("new mode ")
                || line.starts_with("similarity index ")
                || line.starts_with("dissimilarity index ")
                || line.starts_with("copy from ")
                || line.starts_with("copy to ")
            {
                f.meta_lines.push(line.to_owned());
                continue;
            }
        }

        // Any header/commit message before the first file (e.g. git format-patch)
        if cur_file.is_none() && parsed.files.is_empty() {
            parsed.preamble.push(line.to_owned());
            parsed.max_line_cols = parsed.max_line_cols.max(display_cols(line));
        }
    }

    flush_file(&mut parsed, &mut cur_file, &mut cur_hunk);
    parsed
}

#[derive(Clone, Debug)]
enum DisplayRow {
    Preamble(usize),
    FileHeader {
        file_idx: usize,
    },
    FileMeta {
        file_idx: usize,
        meta_idx: usize,
    },
    HunkHeader {
        file_idx: usize,
        hunk_idx: usize,
    },
    DiffLine {
        file_idx: usize,
        hunk_idx: usize,
        line_idx: usize,
        is_last_in_hunk: bool,
    },
    CollapsedContext {
        count: usize,
        is_last_in_hunk: bool,
    },
    Spacer,
}

#[derive(Clone, Copy, Debug)]
struct DiffMatch {
    display_row: usize,
    start: usize,
    end: usize,
}

/// Reusable virtualized Unified & Git Diff viewer.
///
/// Implements `RenderedView` for `RendererRegistry` and can also be embedded
/// directly by `file_history/view.rs` via `DiffView::from_aligned_lines`.
pub struct DiffView {
    source: String,
    parsed: ParsedDiff,
    compact: bool,
    collapsed_files: HashSet<usize>,
    display_rows: Vec<DisplayRow>,
    file_row_offsets: Vec<usize>,
    query: String,
    matches: Vec<DiffMatch>,
    matches_by_row: HashMap<usize, Range<usize>>,
    matches_capped: bool,
    active_match: usize,
    pending_scroll_row: Option<usize>,
    show_toolbar: bool,
    truncated: bool,
    id_salt: String,
}

impl DiffView {
    pub fn from_unified(source: impl Into<String>) -> Self {
        let source = source.into();
        let parsed = parse(&source);
        Self::from_parsed(source, parsed)
    }

    pub fn from_parsed(source: impl Into<String>, parsed: ParsedDiff) -> Self {
        let mut view = Self {
            source: source.into(),
            parsed,
            compact: false,
            collapsed_files: HashSet::new(),
            display_rows: Vec::new(),
            file_row_offsets: Vec::new(),
            query: String::new(),
            matches: Vec::new(),
            matches_by_row: HashMap::new(),
            matches_capped: false,
            active_match: 0,
            pending_scroll_row: None,
            show_toolbar: true,
            truncated: false,
            id_salt: "diff-view".to_owned(),
        };
        view.rebuild_display_rows();
        view
    }

    /// Build a `DiffView` directly from aligned `(old_line, new_line, text, gap)` rows,
    /// matching `file_history::compare::Content::Lines`.
    pub fn from_aligned_lines(
        title: impl Into<String>,
        rows: impl IntoIterator<Item = (Option<usize>, Option<usize>, String, bool)>,
    ) -> Self {
        let title = title.into();
        let mut hunks: Vec<DiffHunk> = Vec::new();
        let mut cur_lines: Vec<DiffLine> = Vec::new();
        let mut added = 0_usize;
        let mut removed = 0_usize;
        let mut max_old = 0_usize;
        let mut max_new = 0_usize;
        let mut max_cols = 0_usize;

        let push_hunk = |hunks: &mut Vec<DiffHunk>, lines: &mut Vec<DiffLine>| {
            if lines.is_empty() {
                return;
            }
            let old_start = lines.iter().find_map(|l| l.old_line).unwrap_or(0);
            let new_start = lines.iter().find_map(|l| l.new_line).unwrap_or(0);
            let old_count = lines.iter().filter(|l| l.old_line.is_some()).count();
            let new_count = lines.iter().filter(|l| l.new_line.is_some()).count();
            let header = format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@");
            hunks.push(DiffHunk {
                header,
                section_heading: String::new(),
                old_start,
                old_count,
                new_start,
                new_count,
                lines: std::mem::take(lines),
            });
        };

        let mut source = format!("--- a/{title}\n+++ b/{title}\n");
        for (old_line, new_line, text, gap) in rows {
            if gap && !cur_lines.is_empty() {
                push_hunk(&mut hunks, &mut cur_lines);
            }
            if let Some(n) = old_line {
                max_old = max_old.max(n);
            }
            if let Some(n) = new_line {
                max_new = max_new.max(n);
            }
            max_cols = max_cols.max(display_cols(&text));
            let kind = match (old_line, new_line) {
                (None, Some(_)) => {
                    added += 1;
                    source.push('+');
                    DiffLineKind::Added
                }
                (Some(_), None) => {
                    removed += 1;
                    source.push('-');
                    DiffLineKind::Removed
                }
                _ => {
                    source.push(' ');
                    DiffLineKind::Context
                }
            };
            source.push_str(&text);
            source.push('\n');
            cur_lines.push(DiffLine {
                kind,
                old_line,
                new_line,
                text,
            });
        }
        push_hunk(&mut hunks, &mut cur_lines);

        let file = DiffFile {
            old_path: title.clone(),
            new_path: title.clone(),
            display_path: title,
            status: DiffFileStatus::Modified,
            meta_lines: Vec::new(),
            hunks,
            added,
            removed,
        };
        let parsed = ParsedDiff {
            preamble: Vec::new(),
            files: vec![file],
            total_added: added,
            total_removed: removed,
            max_old_line: max_old,
            max_new_line: max_new,
            max_line_cols: max_cols,
        };
        Self::from_parsed(source, parsed)
    }

    pub fn with_toolbar(mut self, show_toolbar: bool) -> Self {
        self.show_toolbar = show_toolbar;
        self
    }

    pub fn with_truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    pub fn with_id_salt(mut self, salt: impl Into<String>) -> Self {
        self.id_salt = salt.into();
        self
    }

    pub fn set_compact(&mut self, compact: bool) {
        if self.compact != compact {
            self.compact = compact;
            self.rebuild_display_rows();
            self.recompute_matches();
        }
    }

    pub fn is_compact(&self) -> bool {
        self.compact
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        let next = query.into();
        if self.query == next {
            return;
        }
        self.query = next;
        self.recompute_matches();
        if let Some(first) = self.matches.first() {
            self.active_match = 0;
            self.pending_scroll_row = Some(first.display_row);
        } else {
            self.active_match = 0;
        }
    }

    pub fn next_match(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.active_match = (self.active_match + 1) % self.matches.len();
        self.pending_scroll_row = Some(self.matches[self.active_match].display_row);
    }

    pub fn prev_match(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.active_match = if self.active_match == 0 {
            self.matches.len().saturating_sub(1)
        } else {
            self.active_match.saturating_sub(1)
        };
        self.pending_scroll_row = Some(self.matches[self.active_match].display_row);
    }

    /// Returns `(file_count, added_lines, removed_lines)`.
    pub fn stats(&self) -> (usize, usize, usize) {
        (
            self.parsed.files.len(),
            self.parsed.total_added,
            self.parsed.total_removed,
        )
    }

    pub fn parsed(&self) -> &ParsedDiff {
        &self.parsed
    }

    pub fn jump_to_file(&mut self, file_idx: usize) {
        if self.collapsed_files.remove(&file_idx) {
            self.rebuild_display_rows();
            self.recompute_matches();
        }
        if let Some(&row) = self.file_row_offsets.get(file_idx) {
            self.pending_scroll_row = Some(row);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let mut ignored = Vec::new();
        self.show(ui, &mut ignored);
    }

    pub fn show(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if self.show_toolbar {
            self.render_summary_strip(ui, p, dark, actions);
            ui.add_space(6.0_f32);
        }

        let plate = egui::Frame::new()
            .fill(p.canvas)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.spacing_mut().item_spacing.y = 0.0_f32;
                if !self.show_toolbar && self.parsed.files.len() > 1 {
                    self.render_multi_file_hairline_bar(ui, p, dark);
                }
                self.render_virtualized_body(ui, p, dark);
            });
        let plate_rect = plate.response.rect;
        design::specimen_card_chrome(ui.painter(), plate_rect, 6.0_f32, None, p, dark);

        if !self.show_toolbar {
            if self.parsed.files.len() <= 1 {
                self.render_floating_single_file_pill(ui, plate_rect, p, dark);
            } else if !self.query.is_empty() {
                self.render_floating_find_pill(ui, plate_rect, p, dark);
            }
        }
    }

    fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        self.file_row_offsets.clear();
        self.file_row_offsets.resize(self.parsed.files.len(), 0);

        if !self.compact && !self.parsed.preamble.is_empty() {
            let has_non_empty = self.parsed.preamble.iter().any(|l| !l.trim().is_empty());
            if has_non_empty {
                for idx in 0..self.parsed.preamble.len() {
                    self.display_rows.push(DisplayRow::Preamble(idx));
                }
                self.display_rows.push(DisplayRow::Spacer);
            }
        }

        for (file_idx, file) in self.parsed.files.iter().enumerate() {
            self.file_row_offsets[file_idx] = self.display_rows.len();
            self.display_rows.push(DisplayRow::FileHeader { file_idx });

            if self.collapsed_files.contains(&file_idx) {
                self.display_rows.push(DisplayRow::Spacer);
                continue;
            }

            if !self.compact || file.hunks.is_empty() {
                for meta_idx in 0..file.meta_lines.len() {
                    self.display_rows.push(DisplayRow::FileMeta { file_idx, meta_idx });
                }
            }

            for (hunk_idx, hunk) in file.hunks.iter().enumerate() {
                self.display_rows.push(DisplayRow::HunkHeader { file_idx, hunk_idx });
                if !self.compact {
                    let last = hunk.lines.len().saturating_sub(1);
                    for line_idx in 0..hunk.lines.len() {
                        self.display_rows.push(DisplayRow::DiffLine {
                            file_idx,
                            hunk_idx,
                            line_idx,
                            is_last_in_hunk: line_idx == last,
                        });
                    }
                } else {
                    // Compact mode: show changed lines + up to 1 adjacent context line
                    let n = hunk.lines.len();
                    let mut keep = vec![false; n];
                    for (i, line) in hunk.lines.iter().enumerate() {
                        if !matches!(line.kind, DiffLineKind::Context) {
                            keep[i] = true;
                            if i > 0 {
                                keep[i - 1] = true;
                            }
                            if i + 1 < n {
                                keep[i + 1] = true;
                            }
                        }
                    }
                    let mut emitted: Vec<DisplayRow> = Vec::new();
                    let mut i = 0_usize;
                    while i < n {
                        if keep[i] {
                            emitted.push(DisplayRow::DiffLine {
                                file_idx,
                                hunk_idx,
                                line_idx: i,
                                is_last_in_hunk: false,
                            });
                            i += 1;
                        } else {
                            let start = i;
                            while i < n && !keep[i] {
                                i += 1;
                            }
                            emitted.push(DisplayRow::CollapsedContext {
                                count: i - start,
                                is_last_in_hunk: false,
                            });
                        }
                    }
                    if let Some(last_row) = emitted.last_mut() {
                        match last_row {
                            DisplayRow::DiffLine {
                                is_last_in_hunk, ..
                            }
                            | DisplayRow::CollapsedContext {
                                is_last_in_hunk, ..
                            } => *is_last_in_hunk = true,
                            _ => {}
                        }
                    }
                    self.display_rows.extend(emitted);
                }
                self.display_rows.push(DisplayRow::Spacer);
            }
        }
    }

    fn row_searchable_text(&self, row: &DisplayRow) -> Option<&str> {
        match row {
            DisplayRow::Preamble(idx) => self.parsed.preamble.get(*idx).map(String::as_str),
            DisplayRow::FileHeader { file_idx } => {
                self.parsed.files.get(*file_idx).map(|f| f.display_path.as_str())
            }
            DisplayRow::FileMeta { file_idx, meta_idx } => self
                .parsed
                .files
                .get(*file_idx)
                .and_then(|f| f.meta_lines.get(*meta_idx))
                .map(String::as_str),
            DisplayRow::HunkHeader { file_idx, hunk_idx } => self
                .parsed
                .files
                .get(*file_idx)
                .and_then(|f| f.hunks.get(*hunk_idx))
                .map(|h| h.header.as_str()),
            DisplayRow::DiffLine {
                file_idx,
                hunk_idx,
                line_idx,
                ..
            } => self
                .parsed
                .files
                .get(*file_idx)
                .and_then(|f| f.hunks.get(*hunk_idx))
                .and_then(|h| h.lines.get(*line_idx))
                .map(|l| l.text.as_str()),
            DisplayRow::CollapsedContext { .. } | DisplayRow::Spacer => None,
        }
    }

    fn recompute_matches(&mut self) {
        self.matches.clear();
        self.matches_by_row.clear();
        self.matches_capped = false;
        if self.query.is_empty() {
            return;
        }
        for (row_idx, row) in self.display_rows.iter().enumerate() {
            let Some(text) = self.row_searchable_text(row) else {
                continue;
            };
            let spans = find_matches_ci(text, &self.query);
            if spans.is_empty() {
                continue;
            }
            let start_idx = self.matches.len();
            for (s, e) in spans {
                if self.matches.len() >= MAX_SEARCH_MATCHES {
                    self.matches_capped = true;
                    break;
                }
                self.matches.push(DiffMatch {
                    display_row: row_idx,
                    start: s,
                    end: e,
                });
            }
            let end_idx = self.matches.len();
            if end_idx > start_idx {
                self.matches_by_row.insert(row_idx, start_idx..end_idx);
            }
            if self.matches_capped {
                break;
            }
        }
        if self.active_match >= self.matches.len() {
            self.active_match = 0;
        }
    }

    fn render_summary_strip(
        &mut self,
        ui: &mut Ui,
        p: theme::Palette,
        dark: bool,
        actions: &mut Vec<ShellAction>,
    ) {
        let mut jump_to: Option<usize> = None;
        let add_chip_bg = theme::GREEN.gamma_multiply(if dark { 0.16 } else { 0.12 });
        let add_chip_fg = p.ink_on(theme::GREEN, add_chip_bg);
        let del_chip_bg = CORAL.gamma_multiply(if dark { 0.16 } else { 0.12 });
        let del_chip_fg = p.ink_on(CORAL, del_chip_bg);

        let strip = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);

                    let file_n = self.parsed.files.len();
                    stat_chip(
                        ui,
                        &format!(
                            "{} {}",
                            file_n,
                            if file_n == 1 { "file" } else { "files" }
                        ),
                        p.plinth,
                        p.ink_on(p.text, p.plinth),
                        p.hairline,
                    );
                    stat_chip(
                        ui,
                        &format!("+{}", format_usize(self.parsed.total_added)),
                        add_chip_bg,
                        add_chip_fg,
                        theme::GREEN.gamma_multiply(0.32_f32),
                    );
                    stat_chip(
                        ui,
                        &format!("−{}", format_usize(self.parsed.total_removed)),
                        del_chip_bg,
                        del_chip_fg,
                        CORAL.gamma_multiply(0.32_f32),
                    );
                    if self.truncated {
                        let w_bg = p.amber.gamma_multiply(if dark { 0.18 } else { 0.13 });
                        stat_chip(
                            ui,
                            "TRUNCATED",
                            w_bg,
                            p.ink_on(p.amber, w_bg),
                            p.amber.gamma_multiply(0.35_f32),
                        );
                    }

                    // Compact / Expanded toggle
                    let mut compact = self.compact;
                    ui.selectable_value(&mut compact, false, "Expanded");
                    ui.selectable_value(&mut compact, true, "Compact");
                    if compact != self.compact {
                        self.set_compact(compact);
                    }

                    // Search highlight field
                    let mut query_draft = self.query.clone();
                    let find_resp = ui.add(
                        egui::TextEdit::singleline(&mut query_draft)
                            .hint_text("Find in diff…")
                            .desired_width(136.0_f32),
                    );
                    if find_resp.changed() {
                        self.set_query(query_draft);
                    }
                    if find_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if ui.input(|i| i.modifiers.shift) {
                            self.prev_match();
                        } else {
                            self.next_match();
                        }
                        find_resp.request_focus();
                    }

                    if !self.query.is_empty() {
                        let count = self.matches.len();
                        let label = if count == 0 {
                            "0 matches".to_owned()
                        } else {
                            let suffix = if self.matches_capped { "+" } else { "" };
                            format!("{} / {}{}", self.active_match + 1, count, suffix)
                        };
                        let tone = if count == 0 { CORAL } else { p.amber };
                        let bg = tone.gamma_multiply(if dark { 0.18 } else { 0.13 });
                        stat_chip(ui, &label, bg, p.ink_on(tone, bg), tone.gamma_multiply(0.35));
                        if ui
                            .add_enabled(count > 0, egui::Button::new("▲").small())
                            .on_hover_text("Previous match")
                            .clicked()
                        {
                            self.prev_match();
                        }
                        if ui
                            .add_enabled(count > 0, egui::Button::new("▼").small())
                            .on_hover_text("Next match")
                            .clicked()
                        {
                            self.next_match();
                        }
                        if ui.small_button("×").on_hover_text("Clear search").clicked() {
                            self.set_query(String::new());
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("Copy patch")
                            .on_hover_text("Copy complete unified diff")
                            .clicked()
                        {
                            ui.ctx().copy_text(self.source.clone());
                            actions.push(ShellAction::Toast("Copied diff to clipboard".into()));
                        }
                    });
                });

                // Clickable changed-files jump pills
                if !self.parsed.files.is_empty() {
                    ui.add_space(6.0_f32);
                    let pills_id =
                        egui::Id::new((&self.id_salt, "file-pills", self.parsed.files.len()));
                    egui::ScrollArea::horizontal()
                        .id_salt(pills_id)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                jump_to = self.render_file_jump_pills(ui, p, None);
                            });
                        });
                }
            });
        design::specimen_card_chrome(ui.painter(), strip.response.rect, 6.0_f32, None, p, dark);

        if let Some(idx) = jump_to {
            self.jump_to_file(idx);
        }
    }

    fn render_file_jump_pills(
        &self,
        ui: &mut Ui,
        p: theme::Palette,
        min_height: Option<f32>,
    ) -> Option<usize> {
        let mut jump_to: Option<usize> = None;
        let pill_add_fg = p.ink_on(theme::GREEN, p.header);
        let pill_del_fg = p.ink_on(CORAL, p.header);
        let pill_text_fg = p.ink_on(p.text, p.header);
        let font = FontId::monospace(11.5_f32);

        for (idx, file) in self.parsed.files.iter().enumerate() {
            let short_name = file
                .display_path
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&file.display_path);
            let mut job = egui::text::LayoutJob::default();
            if file.status != DiffFileStatus::Modified {
                let st_col = status_color(file.status, p);
                job.append(
                    &format!("{} ", file.status.badge()),
                    0.0_f32,
                    egui::TextFormat {
                        font_id: FontId::monospace(10.0_f32),
                        color: p.ink_on(st_col, p.header),
                        ..Default::default()
                    },
                );
            }
            job.append(
                short_name,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: pill_text_fg,
                    ..Default::default()
                },
            );
            if file.added > 0 {
                job.append(
                    &format!(" +{}", file.added),
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: pill_add_fg,
                        ..Default::default()
                    },
                );
            }
            if file.removed > 0 {
                job.append(
                    &format!(" −{}", file.removed),
                    0.0_f32,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: pill_del_fg,
                        ..Default::default()
                    },
                );
            }
            let mut btn = egui::Button::new(egui::WidgetText::from(job))
                .small()
                .fill(p.header)
                .stroke(Stroke::new(0.75_f32, p.hairline))
                .corner_radius(CornerRadius::same(5));
            if let Some(h) = min_height {
                btn = btn.min_size(egui::vec2(0.0_f32, h));
            }
            if ui
                .add(btn)
                .on_hover_text(format!(
                    "{}\n+{} added · −{} removed",
                    file.display_path, file.added, file.removed
                ))
                .clicked()
            {
                jump_to = Some(idx);
            }
        }
        jump_to
    }

    /// Slim frameless 28px hairline bar for hosted multi-file diffs:
    /// `[Compact]` toggle + horizontal scrollable file-jump pills (`+N −M`).
    fn render_multi_file_hairline_bar(&mut self, ui: &mut Ui, p: theme::Palette, dark: bool) {
        let mut jump_to: Option<usize> = None;
        let mut next_compact = self.compact;
        let bar_w = ui.available_width().max(1.0_f32);
        let bar_h = 28.0_f32;

        let bar_resp = ui.allocate_ui_with_layout(
            egui::vec2(bar_w, bar_h),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().interact_size.y = 22.0_f32;
                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 0.0_f32);
                ui.spacing_mut().button_padding = egui::vec2(7.0_f32, 1.0_f32);

                ui.add_space(6.0_f32);

                let (c_fill, c_stroke, c_ink) = if self.compact {
                    let fill = p
                        .accent
                        .gamma_multiply(if dark { 0.22_f32 } else { 0.15_f32 });
                    (
                        fill,
                        Stroke::new(0.85_f32, p.accent.gamma_multiply(0.50_f32)),
                        p.ink_on(p.accent, fill),
                    )
                } else {
                    (
                        p.panel,
                        Stroke::new(0.75_f32, p.border),
                        p.ink_on(p.muted, p.panel),
                    )
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new("Compact").size(11.5_f32).color(c_ink))
                            .fill(c_fill)
                            .stroke(c_stroke)
                            .corner_radius(CornerRadius::same(5))
                            .min_size(egui::vec2(0.0_f32, 22.0_f32))
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text(if self.compact {
                        "Compact hunks active — click for full context"
                    } else {
                        "Collapse unchanged context lines"
                    })
                    .clicked()
                {
                    next_compact = !self.compact;
                }

                // Hairline vertical divider
                let (sep_rect, _) =
                    ui.allocate_exact_size(egui::vec2(3.0_f32, 14.0_f32), egui::Sense::hover());
                ui.painter().line_segment(
                    [
                        egui::pos2(sep_rect.center().x, sep_rect.top()),
                        egui::pos2(sep_rect.center().x, sep_rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, p.hairline),
                );

                let scroll_w = (ui.available_width() - 6.0_f32).max(40.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(scroll_w, 24.0_f32),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        let pills_id = egui::Id::new((
                            &self.id_salt,
                            "hosted-file-pills",
                            self.parsed.files.len(),
                        ));
                        egui::ScrollArea::horizontal()
                            .id_salt(pills_id)
                            .max_height(24.0_f32)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().interact_size.y = 22.0_f32;
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 1.0_f32);
                                    jump_to = self.render_file_jump_pills(ui, p, Some(22.0_f32));
                                });
                            });
                    },
                );
            },
        );

        let r = bar_resp.response.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left(), r.bottom() - 0.5_f32),
                egui::pos2(r.right(), r.bottom() - 0.5_f32),
            ],
            Stroke::new(1.0_f32, p.hairline),
        );

        if next_compact != self.compact {
            self.set_compact(next_compact);
        }
        if let Some(idx) = jump_to {
            self.jump_to_file(idx);
        }
    }

    /// Floating 24px translucent top-right `Full | Compact` pill (plus match counter `2/9 ▲▼`
    /// when search is active) for hosted single-file diffs (0px top bar).
    fn render_floating_single_file_pill(
        &mut self,
        ui: &mut Ui,
        plate_rect: Rect,
        p: theme::Palette,
        dark: bool,
    ) {
        let vis = plate_rect.intersect(ui.clip_rect());
        if vis.width() < 140.0_f32 || vis.height() < 36.0_f32 {
            return;
        }
        let pill_h = 24.0_f32;
        let top = vis.top() + 4.0_f32;
        let pill_rect = Rect::from_min_max(
            egui::pos2(vis.left() + 8.0_f32, top),
            egui::pos2(
                (vis.right() - 16.0_f32).max(vis.left() + 80.0_f32),
                (top + pill_h).min(vis.bottom()),
            ),
        );

        let pill_bg = Color32::from_rgba_unmultiplied(
            p.panel.r(),
            p.panel.g(),
            p.panel.b(),
            if dark { 232 } else { 240 },
        );
        let active_fill = p
            .accent
            .gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 });
        let active_ink = p.ink_on(p.accent, active_fill);
        let inactive_ink = p.ink_on(p.muted, pill_bg);
        let btn_ink = p.ink_on(p.text, pill_bg);

        let mut next_compact = self.compact;
        let mut prev_hit = false;
        let mut next_hit = false;
        let has_query = !self.query.is_empty();
        let match_count = self.matches.len();

        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((&self.id_salt, "floating-single-diff-pill"))
                .max_rect(pill_rect)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        egui::Frame::new()
            .fill(pill_bg)
            .stroke(Stroke::new(0.85_f32, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(&mut child, |ui| {
                ui.spacing_mut().interact_size.y = 18.0_f32;
                ui.spacing_mut().item_spacing.x = 3.0_f32;
                ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 0.0_f32);

                // Right-to-left order: Compact, Full, optional [sep, ▼, ▲, count]
                let (comp_fill, comp_ink) = if self.compact {
                    (active_fill, active_ink)
                } else {
                    (Color32::TRANSPARENT, inactive_ink)
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new("Compact").size(11.0_f32).color(comp_ink))
                            .fill(comp_fill)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(0.0_f32, 18.0_f32))
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text("Collapse unchanged context lines")
                    .clicked()
                {
                    next_compact = true;
                }

                let (full_fill, full_ink) = if !self.compact {
                    (active_fill, active_ink)
                } else {
                    (Color32::TRANSPARENT, inactive_ink)
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new("Full").size(11.0_f32).color(full_ink))
                            .fill(full_fill)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(0.0_f32, 18.0_f32))
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text("Show full hunk context")
                    .clicked()
                {
                    next_compact = false;
                }

                if has_query {
                    let (sep_rect, _) =
                        ui.allocate_exact_size(egui::vec2(3.0_f32, 12.0_f32), egui::Sense::hover());
                    ui.painter().line_segment(
                        [
                            egui::pos2(sep_rect.center().x, sep_rect.top()),
                            egui::pos2(sep_rect.center().x, sep_rect.bottom()),
                        ],
                        Stroke::new(1.0_f32, p.hairline),
                    );

                    ui.spacing_mut().button_padding = egui::vec2(2.0_f32, 0.0_f32);
                    if match_count > 0 {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("▼").size(10.5_f32).color(btn_ink),
                                )
                                .frame(false)
                                .min_size(egui::vec2(16.0_f32, 18.0_f32)),
                            )
                            .on_hover_text("Next match")
                            .clicked()
                        {
                            next_hit = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("▲").size(10.5_f32).color(btn_ink),
                                )
                                .frame(false)
                                .min_size(egui::vec2(16.0_f32, 18.0_f32)),
                            )
                            .on_hover_text("Previous match")
                            .clicked()
                        {
                            prev_hit = true;
                        }
                    }

                    let tone = if match_count == 0 { CORAL } else { p.amber };
                    let count_ink = p.ink_on(tone, pill_bg);
                    let label = if match_count == 0 {
                        "0 matches".to_owned()
                    } else {
                        let suffix = if self.matches_capped { "+" } else { "" };
                        format!(
                            "{}/{}{}",
                            self.active_match.saturating_add(1),
                            match_count,
                            suffix
                        )
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .monospace()
                                .size(11.0_f32)
                                .color(count_ink),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                    );
                }
            });

        if next_compact != self.compact {
            self.set_compact(next_compact);
        }
        if prev_hit {
            self.prev_match();
        } else if next_hit {
            self.next_match();
        }
    }

    /// Floating 24px translucent bottom-right match pill (`2/9 ▲▼`) when search is active
    /// on a hosted multi-file diff.
    fn render_floating_find_pill(
        &mut self,
        ui: &mut Ui,
        plate_rect: Rect,
        p: theme::Palette,
        dark: bool,
    ) {
        let vis = plate_rect.intersect(ui.clip_rect());
        if vis.width() < 140.0_f32 || vis.height() < 56.0_f32 {
            return;
        }
        let pill_h = 24.0_f32;
        let top = (vis.bottom() - 14.0_f32 - pill_h).max(vis.top() + 32.0_f32);
        let pill_rect = Rect::from_min_max(
            egui::pos2(vis.left() + 8.0_f32, top),
            egui::pos2(
                (vis.right() - 16.0_f32).max(vis.left() + 80.0_f32),
                (top + pill_h).min(vis.bottom()),
            ),
        );

        let pill_bg = Color32::from_rgba_unmultiplied(
            p.panel.r(),
            p.panel.g(),
            p.panel.b(),
            if dark { 232 } else { 240 },
        );
        let match_count = self.matches.len();
        let tone = if match_count == 0 { CORAL } else { p.amber };
        let count_ink = p.ink_on(tone, pill_bg);
        let btn_ink = p.ink_on(p.text, pill_bg);
        let label = if match_count == 0 {
            "0 matches".to_owned()
        } else {
            let suffix = if self.matches_capped { "+" } else { "" };
            format!(
                "{}/{}{}",
                self.active_match.saturating_add(1),
                match_count,
                suffix
            )
        };

        let mut prev_hit = false;
        let mut next_hit = false;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((&self.id_salt, "floating-diff-find-pill"))
                .max_rect(pill_rect)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        egui::Frame::new()
            .fill(pill_bg)
            .stroke(Stroke::new(0.85_f32, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(&mut child, |ui| {
                ui.spacing_mut().interact_size.y = 18.0_f32;
                ui.spacing_mut().item_spacing.x = 3.0_f32;
                ui.spacing_mut().button_padding = egui::vec2(2.0_f32, 0.0_f32);
                if match_count > 0 {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("▼").size(10.5_f32).color(btn_ink))
                                .frame(false)
                                .min_size(egui::vec2(16.0_f32, 18.0_f32)),
                        )
                        .on_hover_text("Next match")
                        .clicked()
                    {
                        next_hit = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("▲").size(10.5_f32).color(btn_ink))
                                .frame(false)
                                .min_size(egui::vec2(16.0_f32, 18.0_f32)),
                        )
                        .on_hover_text("Previous match")
                        .clicked()
                    {
                        prev_hit = true;
                    }
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .monospace()
                            .size(11.0_f32)
                            .color(count_ink),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
                );
            });

        if prev_hit {
            self.prev_match();
        } else if next_hit {
            self.next_match();
        }
    }

    fn render_virtualized_body(&mut self, ui: &mut Ui, p: theme::Palette, dark: bool) {
        if self.display_rows.is_empty() {
            ui.add_space(12.0_f32);
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("No diff hunks to display.").color(p.muted));
            });
            return;
        }

        let mono_font = FontId::monospace(theme::MONO_TEXT);
        let small_mono = FontId::monospace(12.0_f32);
        let char_w = ui
            .painter()
            .layout_no_wrap("0".to_owned(), mono_font.clone(), p.muted)
            .size()
            .x
            .max(7.5_f32);
        let row_h = (ui.text_style_height(&egui::TextStyle::Monospace).max(17.0_f32) + 4.0_f32).round();

        // Dynamically sized dual old/new gutters (no {:>3} overflow!)
        let old_digits = self.parsed.max_old_line.max(1).to_string().len().max(2);
        let new_digits = self.parsed.max_new_line.max(1).to_string().len().max(2);
        let old_col_w = ((old_digits as f32) * char_w + 14.0_f32).max(34.0_f32);
        let new_col_w = ((new_digits as f32) * char_w + 14.0_f32).max(34.0_f32);
        let sign_col_w = 20.0_f32;
        let gutter_total_w = old_col_w + new_col_w + sign_col_w;
        let card_pad_x = 6.0_f32;

        let avail_w = ui.available_width().max(180.0_f32);
        let est_cols = self.parsed.max_line_cols.min(MAX_DISPLAY_LINE_BYTES) as f32;
        let content_w = (card_pad_x * 2.0_f32 + gutter_total_w + 24.0_f32 + est_cols * char_w)
            .max(avail_w);

        // Precompute WCAG-AA surfaces & inks for Graphite Dark and Paper Light
        let add_row_bg = p
            .field
            .lerp_to_gamma(theme::GREEN, if dark { 0.13_f32 } else { 0.12_f32 });
        let add_gutter_bg = p
            .field
            .lerp_to_gamma(theme::GREEN, if dark { 0.21_f32 } else { 0.19_f32 });
        let add_gutter_ink = p.ink_on(theme::GREEN, add_gutter_bg);
        let add_text_ink = p.ink_on(p.text, add_row_bg);

        let del_row_bg = p
            .field
            .lerp_to_gamma(CORAL, if dark { 0.13_f32 } else { 0.11_f32 });
        let del_gutter_bg = p
            .field
            .lerp_to_gamma(CORAL, if dark { 0.21_f32 } else { 0.18_f32 });
        let del_gutter_ink = p.ink_on(CORAL, del_gutter_bg);
        let del_text_ink = p.ink_on(p.text, del_row_bg);

        let ctx_row_bg = p.field;
        let ctx_gutter_bg = if dark {
            p.plinth
        } else {
            p.header.lerp_to_gamma(p.field, 0.48_f32)
        };
        let ctx_gutter_ink = p
            .ink_on(p.muted, ctx_gutter_bg)
            .gamma_multiply(if dark { 0.84_f32 } else { 0.88_f32 });
        let ctx_text_ink = p.ink_on(p.text, ctx_row_bg);

        let meta_row_bg = p.plinth;
        let meta_text_ink = p.ink_on(p.muted, meta_row_bg);

        let hunk_bg = p
            .header
            .lerp_to_gamma(HUNK_BLUE, if dark { 0.14_f32 } else { 0.09_f32 });
        let hunk_hdr_ink = p.ink_on(HUNK_BLUE, hunk_bg);
        let hunk_ctx_ink = p.ink_on(p.muted, hunk_bg);

        let rows_id = egui::Id::new((
            &self.id_salt,
            "diff-rows",
            self.compact,
            self.display_rows.len(),
        ));
        let mut scroll = egui::ScrollArea::both()
            .id_salt(rows_id)
            .auto_shrink([false, false]);
        if let Some(target_row) = self.pending_scroll_row.take() {
            let offset = (target_row.saturating_sub(2) as f32) * row_h;
            scroll = scroll.vertical_scroll_offset(offset);
        }

        let mut toggle_file: Option<usize> = None;
        let total_rows = self.display_rows.len();

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            scroll.show_rows(ui, row_h, total_rows, |ui, row_range| {
                ui.set_min_width(content_w);
                for row_idx in row_range {
                    let row = &self.display_rows[row_idx];
                    let row_w = ui.available_width().max(content_w);
                    let row_matches = self
                        .matches_by_row
                        .get(&row_idx)
                        .cloned()
                        .unwrap_or(0..0);
                    let has_active_match = !row_matches.is_empty()
                        && row_matches.contains(&self.active_match);

                    match row {
                        DisplayRow::Spacer => {
                            let _ = ui.allocate_exact_size(
                                egui::vec2(row_w, row_h),
                                egui::Sense::hover(),
                            );
                        }
                        DisplayRow::Preamble(idx) => {
                            let line_text = self
                                .parsed
                                .preamble
                                .get(*idx)
                                .map(String::as_str)
                                .unwrap_or("");
                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, row_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add_space(card_pad_x + 8.0_f32);
                                    let job = build_highlighted_job(
                                        line_text,
                                        small_mono.clone(),
                                        p.ink_on(p.muted, p.canvas),
                                        false,
                                        &self.matches[row_matches.clone()],
                                        row_matches.start,
                                        self.active_match,
                                        p,
                                        dark,
                                    );
                                    ui.add(
                                        egui::Label::new(job)
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(true),
                                    );
                                },
                            );
                        }
                        DisplayRow::FileHeader { file_idx } => {
                            let file = &self.parsed.files[*file_idx];
                            let collapsed = self.collapsed_files.contains(file_idx);
                            let (outer_rect, resp) = ui.allocate_exact_size(
                                egui::vec2(row_w, row_h),
                                egui::Sense::click(),
                            );
                            if resp.clicked() {
                                toggle_file = Some(*file_idx);
                            }
                            let card_rect = Rect::from_min_max(
                                egui::pos2(outer_rect.left() + card_pad_x, outer_rect.top() + 1.0_f32),
                                egui::pos2(
                                    (outer_rect.right() - card_pad_x).max(outer_rect.left() + card_pad_x + 40.0_f32),
                                    outer_rect.bottom() - 1.0_f32,
                                ),
                            );
                            let fill = if resp.hovered() { p.hover } else { p.header };
                            ui.painter().rect_filled(card_rect, CornerRadius::same(5), fill);
                            ui.painter().rect_stroke(
                                card_rect,
                                CornerRadius::same(5),
                                Stroke::new(1.0_f32, p.border),
                                egui::StrokeKind::Inside,
                            );

                            let mut x = card_rect.left() + 8.0_f32;
                            let cy = card_rect.center().y;
                            let arrow = if collapsed { "▸" } else { "▾" };
                            ui.painter().text(
                                egui::pos2(x, cy),
                                egui::Align2::LEFT_CENTER,
                                arrow,
                                small_mono.clone(),
                                p.ink_on(p.muted, fill),
                            );
                            x += 14.0_f32;

                            let st_seed = status_color(file.status, p);
                            let st_fill = st_seed.gamma_multiply(if dark { 0.20 } else { 0.14 });
                            let st_ink = p.ink_on(st_seed, st_fill);
                            let badge_rect = Rect::from_min_size(
                                egui::pos2(x, cy - 7.5_f32),
                                egui::vec2(30.0_f32, 15.0_f32),
                            );
                            ui.painter().rect_filled(badge_rect, CornerRadius::same(3), st_fill);
                            ui.painter().text(
                                badge_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                file.status.badge(),
                                FontId::monospace(9.5_f32),
                                st_ink,
                            );
                            x += 38.0_f32;

                            let path_job = build_highlighted_job(
                                &file.display_path,
                                FontId::monospace(13.0_f32),
                                p.ink_on(p.text, fill),
                                false,
                                &self.matches[row_matches.clone()],
                                row_matches.start,
                                self.active_match,
                                p,
                                dark,
                            );
                            let galley = ui.fonts_mut(|f| f.layout_job(path_job));
                            let path_end_x = x + galley.size().x;
                            ui.painter().galley(
                                egui::pos2(x, cy - galley.size().y * 0.5_f32),
                                galley,
                                p.text,
                            );

                            // Right-aligned diffstat (+N / -M + 5-block visual bar), reserving
                            // space on hosted single-file diffs so it never collides with the
                            // floating top-right `Full / Compact` pill.
                            let right_reserve =
                                if !self.show_toolbar && self.parsed.files.len() == 1 {
                                    if self.query.is_empty() {
                                        128.0_f32
                                    } else {
                                        228.0_f32
                                    }
                                } else {
                                    10.0_f32
                                };
                            let mut rx = card_rect.right() - right_reserve;
                            let show_diffstat = !(!self.show_toolbar
                                && self.parsed.files.len() == 1
                                && rx <= path_end_x + 96.0_f32);
                            let total_chg = file.added.saturating_add(file.removed);
                            if show_diffstat && total_chg > 0 {
                                let blocks = 5_usize;
                                let mut add_blocks = (file
                                    .added
                                    .saturating_mul(blocks)
                                    .saturating_add(total_chg / 2)
                                    / total_chg)
                                    .min(blocks);
                                if file.added > 0 && add_blocks == 0 {
                                    add_blocks = 1;
                                }
                                if file.removed > 0 && add_blocks == blocks {
                                    add_blocks = blocks.saturating_sub(1);
                                }
                                let del_blocks = blocks.saturating_sub(add_blocks);
                                let block_w = 5.0_f32;
                                let gap = 1.5_f32;
                                let bar_w = (blocks as f32) * (block_w + gap);
                                rx -= bar_w;
                                for b in 0..blocks {
                                    let bx = rx + (b as f32) * (block_w + gap);
                                    let b_col = if b < add_blocks {
                                        p.ink_on(theme::GREEN, fill)
                                    } else if b < add_blocks + del_blocks {
                                        p.ink_on(CORAL, fill)
                                    } else {
                                        p.hairline
                                    };
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            egui::pos2(bx, cy - 3.5_f32),
                                            egui::vec2(block_w, 7.0_f32),
                                        ),
                                        CornerRadius::same(1),
                                        b_col,
                                    );
                                }
                                rx -= 8.0_f32;
                            }
                            if show_diffstat && file.removed > 0 {
                                let del_s = format!("−{}", file.removed);
                                let g = ui.painter().layout_no_wrap(
                                    del_s,
                                    small_mono.clone(),
                                    p.ink_on(CORAL, fill),
                                );
                                rx -= g.size().x;
                                ui.painter().galley(
                                    egui::pos2(rx, cy - g.size().y * 0.5_f32),
                                    g,
                                    p.ink_on(CORAL, fill),
                                );
                                rx -= 7.0_f32;
                            }
                            if show_diffstat && file.added > 0 {
                                let add_s = format!("+{}", file.added);
                                let g = ui.painter().layout_no_wrap(
                                    add_s,
                                    small_mono.clone(),
                                    p.ink_on(theme::GREEN, fill),
                                );
                                rx -= g.size().x;
                                ui.painter().galley(
                                    egui::pos2(rx, cy - g.size().y * 0.5_f32),
                                    g,
                                    p.ink_on(theme::GREEN, fill),
                                );
                            }
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                        DisplayRow::FileMeta { file_idx, meta_idx } => {
                            let text = self
                                .parsed
                                .files
                                .get(*file_idx)
                                .and_then(|f| f.meta_lines.get(*meta_idx))
                                .map(String::as_str)
                                .unwrap_or("");
                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, row_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add_space(card_pad_x + 12.0_f32);
                                    let job = build_highlighted_job(
                                        text,
                                        small_mono.clone(),
                                        p.ink_on(p.muted, p.canvas),
                                        true,
                                        &self.matches[row_matches.clone()],
                                        row_matches.start,
                                        self.active_match,
                                        p,
                                        dark,
                                    );
                                    ui.add(
                                        egui::Label::new(job)
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(true),
                                    );
                                },
                            );
                        }
                        DisplayRow::HunkHeader { file_idx, hunk_idx } => {
                            let hunk = &self.parsed.files[*file_idx].hunks[*hunk_idx];
                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, row_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0_f32;
                                    let outer = ui.max_rect();
                                    let card_left = outer.left() + card_pad_x;
                                    let card_right =
                                        (outer.right() - card_pad_x).max(card_left + 80.0_f32);
                                    let card_rect = Rect::from_min_max(
                                        egui::pos2(card_left, outer.top()),
                                        egui::pos2(card_right, outer.bottom()),
                                    );
                                    let top_corners = CornerRadius {
                                        nw: 6,
                                        ne: 6,
                                        sw: 0,
                                        se: 0,
                                    };
                                    ui.painter().rect_filled(card_rect, top_corners, hunk_bg);
                                    // Top, left, right border of hunk card + bottom divider
                                    let b_stroke = Stroke::new(1.0_f32, p.border);
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(card_left + 4.0_f32, card_rect.top() + 0.5_f32),
                                            egui::pos2(card_right - 4.0_f32, card_rect.top() + 0.5_f32),
                                        ],
                                        b_stroke,
                                    );
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(card_left + 0.5_f32, card_rect.top() + 4.0_f32),
                                            egui::pos2(card_left + 0.5_f32, card_rect.bottom()),
                                        ],
                                        b_stroke,
                                    );
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(card_right - 0.5_f32, card_rect.top() + 4.0_f32),
                                            egui::pos2(card_right - 0.5_f32, card_rect.bottom()),
                                        ],
                                        b_stroke,
                                    );
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(card_left, card_rect.bottom() - 0.5_f32),
                                            egui::pos2(card_right, card_rect.bottom() - 0.5_f32),
                                        ],
                                        Stroke::new(1.0_f32, p.hairline),
                                    );

                                    // Subtle hunk marker in gutter area
                                    let gutter_right = card_left + gutter_total_w;
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(gutter_right - 0.5_f32, card_rect.top()),
                                            egui::pos2(gutter_right - 0.5_f32, card_rect.bottom()),
                                        ],
                                        Stroke::new(1.0_f32, p.hairline),
                                    );
                                    ui.painter().text(
                                        egui::pos2(
                                            card_left + gutter_total_w * 0.5_f32,
                                            card_rect.center().y,
                                        ),
                                        egui::Align2::CENTER_CENTER,
                                        "@@",
                                        small_mono.clone(),
                                        hunk_hdr_ink,
                                    );

                                    ui.add_space(card_pad_x + gutter_total_w + 8.0_f32);
                                    let mut job = build_highlighted_job(
                                        &hunk.header,
                                        small_mono.clone(),
                                        hunk_hdr_ink,
                                        false,
                                        &self.matches[row_matches.clone()],
                                        row_matches.start,
                                        self.active_match,
                                        p,
                                        dark,
                                    );
                                    if !hunk.section_heading.is_empty() {
                                        job.append(
                                            &format!("  {}", hunk.section_heading),
                                            0.0_f32,
                                            egui::TextFormat {
                                                font_id: small_mono.clone(),
                                                color: hunk_ctx_ink,
                                                italics: true,
                                                ..Default::default()
                                            },
                                        );
                                    }
                                    ui.add(
                                        egui::Label::new(job)
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(true),
                                    );
                                },
                            );
                        }
                        DisplayRow::CollapsedContext {
                            count,
                            is_last_in_hunk,
                        } => {
                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, row_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    let outer = ui.max_rect();
                                    let card_left = outer.left() + card_pad_x;
                                    let card_right =
                                        (outer.right() - card_pad_x).max(card_left + 80.0_f32);
                                    let card_rect = Rect::from_min_max(
                                        egui::pos2(card_left, outer.top()),
                                        egui::pos2(card_right, outer.bottom()),
                                    );
                                    ui.painter().rect_filled(card_rect, 0, meta_row_bg);
                                    paint_hunk_card_edges(
                                        ui.painter(),
                                        card_rect,
                                        *is_last_in_hunk,
                                        p.border,
                                    );
                                    ui.add_space(card_pad_x + gutter_total_w + 8.0_f32);
                                    ui.label(
                                        RichText::new(format!(
                                            "··· {} unchanged {} ···",
                                            count,
                                            if *count == 1 { "line" } else { "lines" }
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .italics()
                                        .color(meta_text_ink),
                                    );
                                },
                            );
                        }
                        DisplayRow::DiffLine {
                            file_idx,
                            hunk_idx,
                            line_idx,
                            is_last_in_hunk,
                        } => {
                            let line = &self.parsed.files[*file_idx].hunks[*hunk_idx].lines[*line_idx];
                            let (row_bg, g_bg, g_ink, t_ink, sign, italic) = match line.kind {
                                DiffLineKind::Added => {
                                    (add_row_bg, add_gutter_bg, add_gutter_ink, add_text_ink, "+", false)
                                }
                                DiffLineKind::Removed => {
                                    (del_row_bg, del_gutter_bg, del_gutter_ink, del_text_ink, "−", false)
                                }
                                DiffLineKind::Context => {
                                    (ctx_row_bg, ctx_gutter_bg, ctx_gutter_ink, ctx_text_ink, " ", false)
                                }
                                DiffLineKind::Meta => {
                                    (meta_row_bg, meta_row_bg, meta_text_ink, meta_text_ink, "\\", true)
                                }
                            };

                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, row_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0_f32;
                                    let outer = ui.max_rect();
                                    let card_left = outer.left() + card_pad_x;
                                    let card_right =
                                        (outer.right() - card_pad_x).max(card_left + 80.0_f32);
                                    let card_rect = Rect::from_min_max(
                                        egui::pos2(card_left, outer.top()),
                                        egui::pos2(card_right, outer.bottom()),
                                    );
                                    let x_old_end = card_left + old_col_w;
                                    let x_new_end = x_old_end + new_col_w;
                                    let x_sign_end = x_new_end + sign_col_w;

                                    // Full card row fill + distinct gutter tint
                                    ui.painter().rect_filled(card_rect, 0, row_bg);
                                    ui.painter().rect_filled(
                                        Rect::from_min_max(
                                            egui::pos2(card_left, card_rect.top()),
                                            egui::pos2(x_new_end, card_rect.bottom()),
                                        ),
                                        0,
                                        g_bg,
                                    );

                                    // Subtle left indicator on active search match row
                                    if has_active_match {
                                        ui.painter().rect_filled(
                                            Rect::from_min_max(
                                                egui::pos2(card_left + 1.0_f32, card_rect.top()),
                                                egui::pos2(card_left + 4.0_f32, card_rect.bottom()),
                                            ),
                                            0,
                                            p.amber,
                                        );
                                    }

                                    // Vertical gutter hairlines
                                    let hairline = Stroke::new(1.0_f32, p.hairline);
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(x_old_end - 0.5_f32, card_rect.top()),
                                            egui::pos2(x_old_end - 0.5_f32, card_rect.bottom()),
                                        ],
                                        hairline,
                                    );
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(x_new_end - 0.5_f32, card_rect.top()),
                                            egui::pos2(x_new_end - 0.5_f32, card_rect.bottom()),
                                        ],
                                        hairline,
                                    );

                                    // Dual right-aligned tabular line numbers
                                    let cy = card_rect.center().y;
                                    if let Some(old_n) = line.old_line {
                                        ui.painter().text(
                                            egui::pos2(x_old_end - 7.0_f32, cy),
                                            egui::Align2::RIGHT_CENTER,
                                            old_n.to_string(),
                                            mono_font.clone(),
                                            g_ink,
                                        );
                                    }
                                    if let Some(new_n) = line.new_line {
                                        ui.painter().text(
                                            egui::pos2(x_new_end - 7.0_f32, cy),
                                            egui::Align2::RIGHT_CENTER,
                                            new_n.to_string(),
                                            mono_font.clone(),
                                            g_ink,
                                        );
                                    }
                                    // Sign marker (+ / − / space)
                                    if sign != " " {
                                        ui.painter().text(
                                            egui::pos2((x_new_end + x_sign_end) * 0.5_f32, cy),
                                            egui::Align2::CENTER_CENTER,
                                            sign,
                                            mono_font.clone(),
                                            g_ink,
                                        );
                                    }

                                    paint_hunk_card_edges(
                                        ui.painter(),
                                        card_rect,
                                        *is_last_in_hunk,
                                        p.border,
                                    );

                                    ui.add_space(card_pad_x + gutter_total_w + 6.0_f32);
                                    let display_text = clip_display_line(&line.text);
                                    let job = build_highlighted_job(
                                        display_text,
                                        mono_font.clone(),
                                        t_ink,
                                        italic,
                                        &self.matches[row_matches.clone()],
                                        row_matches.start,
                                        self.active_match,
                                        p,
                                        dark,
                                    );
                                    ui.add(
                                        egui::Label::new(job)
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(true),
                                    );
                                },
                            );
                        }
                    }
                }
            });
        });

        if let Some(file_idx) = toggle_file {
            if !self.collapsed_files.remove(&file_idx) {
                self.collapsed_files.insert(file_idx);
            }
            self.rebuild_display_rows();
            self.recompute_matches();
        }
    }
}

impl RenderedView for DiffView {
    fn renderer_id(&self) -> &str {
        "builtin.diff"
    }

    fn label(&self) -> &str {
        "Diff"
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
            ViewCommand::Find(query) => self.set_query(query),
            ViewCommand::Copy => ctx.copy_text(self.source.clone()),
            ViewCommand::ResetZoom | ViewCommand::ToggleWrap => {}
        }
    }

    fn find_next(&mut self) {
        self.next_match();
    }

    fn find_prev(&mut self) {
        self.prev_match();
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.query.is_empty() {
            None
        } else if self.matches.is_empty() {
            Some((0, 0))
        } else {
            Some((self.active_match.saturating_add(1), self.matches.len()))
        }
    }

    fn set_hosted_chrome(&mut self, hosted: bool) {
        self.show_toolbar = !hosted;
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![
            MetadataChip::plain(format!(
                "{} {}",
                self.parsed.files.len(),
                if self.parsed.files.len() == 1 {
                    "file"
                } else {
                    "files"
                }
            )),
            MetadataChip::tinted(
                format!("+{}", format_usize(self.parsed.total_added)),
                theme::GREEN,
            ),
            MetadataChip::tinted(
                format!("−{}", format_usize(self.parsed.total_removed)),
                CORAL,
            ),
        ];
        if self.truncated {
            chips.push(MetadataChip::tinted(
                "Truncated preview",
                Color32::from_rgb(232, 178, 94),
            ));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        self.show(ui, actions);
    }
}

/// Primary unified / git diff renderer (`builtin.diff`, score 92).
pub struct DiffRenderer {
    descriptor: RendererDescriptor,
}

impl DiffRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.diff",
                "Diff",
                RendererGroup::Primary,
                92,
                Some(MAX_DIFF_BYTES),
                true,
                "Unified and Git diff viewer with dual line gutters and hunk cards",
            ),
        }
    }
}

impl Default for DiffRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for DiffRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let ext = probe.ext.to_ascii_lowercase();
        let fmt = probe.format_id.to_ascii_lowercase();
        let mime = probe.declared_mime.to_ascii_lowercase();
        if matches!(ext.as_str(), "diff" | "patch" | "rej")
            || matches!(fmt.as_str(), "diff" | "patch" | "unified-diff")
            || matches!(
                mime.as_str(),
                "text/x-diff" | "text/x-patch" | "application/x-patch"
            )
        {
            Some(92)
        } else {
            None
        }
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_DIFF_BYTES)?;
        let parsed = parse(&text);
        if parsed.files.is_empty() && !is_unified_diff(&text) {
            return Err("File does not contain unified diff hunks.".into());
        }
        let view = DiffView::from_parsed(text, parsed)
            .with_toolbar(false)
            .with_truncated(truncated)
            .with_id_salt(format!("diff:{}", input.display_name));
        Ok(Box::new(view))
    }
}

/// Register `DiffRenderer` (`builtin.diff`).
pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(DiffRenderer::new()));
}

struct ParsedHunkHeader {
    spec: String,
    section: String,
    old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
}

fn parse_hunk_header(line: &str) -> Option<ParsedHunkHeader> {
    let rest = line.strip_prefix("@@ ")?;
    let end_idx = rest.find(" @@")?;
    let range_spec = &rest[..end_idx];
    let mut parts = range_spec.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_hunk_range(old_part)?;
    let (new_start, new_count) = parse_hunk_range(new_part)?;
    let section = rest[(end_idx + 3)..].trim().to_owned();
    let spec = format!("@@ {range_spec} @@");
    Some(ParsedHunkHeader {
        spec,
        section,
        old_start,
        old_count,
        new_start,
        new_count,
    })
}

fn parse_hunk_range(spec: &str) -> Option<(usize, usize)> {
    if let Some((start_s, count_s)) = spec.split_once(',') {
        Some((start_s.parse().ok()?, count_s.parse().ok()?))
    } else {
        Some((spec.parse().ok()?, 1))
    }
}

fn parse_git_diff_paths(rest: &str) -> (String, String) {
    let trimmed = rest.trim();
    if let Some(pos) = trimmed.find(" b/") {
        let a = trimmed[..pos].trim().trim_matches('"');
        let b = trimmed[(pos + 1)..].trim().trim_matches('"');
        return (a.to_owned(), b.to_owned());
    }
    let mut parts = trimmed.split_whitespace();
    let a = parts.next().unwrap_or("").trim_matches('"').to_owned();
    let b = parts.next().unwrap_or("").trim_matches('"').to_owned();
    (a, b)
}

fn extract_header_path(raw: &str) -> String {
    let before_tab = raw.split('\t').next().unwrap_or(raw).trim();
    before_tab.trim_matches('"').to_owned()
}

fn strip_ab_prefix(path: &str) -> &str {
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path)
}

fn choose_display_path(old_path: &str, new_path: &str) -> String {
    let old_clean = strip_ab_prefix(old_path);
    let new_clean = strip_ab_prefix(new_path);
    if !new_clean.is_empty() && new_clean != "/dev/null" {
        if !old_clean.is_empty() && old_clean != "/dev/null" && old_clean != new_clean {
            format!("{old_clean} → {new_clean}")
        } else {
            new_clean.to_owned()
        }
    } else if !old_clean.is_empty() && old_clean != "/dev/null" {
        old_clean.to_owned()
    } else {
        "Patch".to_owned()
    }
}

fn finalize_file(file: &mut DiffFile) {
    if file.display_path.is_empty() || file.display_path == "/dev/null" {
        file.display_path = choose_display_path(&file.old_path, &file.new_path);
    }
}

fn status_color(status: DiffFileStatus, p: theme::Palette) -> Color32 {
    match status {
        DiffFileStatus::Added => theme::GREEN,
        DiffFileStatus::Deleted => CORAL,
        DiffFileStatus::Renamed => p.amber,
        DiffFileStatus::Binary => HUNK_BLUE,
        DiffFileStatus::Modified => p.accent,
    }
}

fn paint_hunk_card_edges(
    painter: &egui::Painter,
    card_rect: Rect,
    is_last_in_hunk: bool,
    border_color: Color32,
) {
    let stroke = Stroke::new(1.0_f32, border_color);
    painter.line_segment(
        [
            egui::pos2(card_rect.left() + 0.5_f32, card_rect.top()),
            egui::pos2(card_rect.left() + 0.5_f32, card_rect.bottom()),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(card_rect.right() - 0.5_f32, card_rect.top()),
            egui::pos2(card_rect.right() - 0.5_f32, card_rect.bottom()),
        ],
        stroke,
    );
    if is_last_in_hunk {
        painter.line_segment(
            [
                egui::pos2(card_rect.left(), card_rect.bottom() - 0.5_f32),
                egui::pos2(card_rect.right(), card_rect.bottom() - 0.5_f32),
            ],
            stroke,
        );
    }
}

fn stat_chip(ui: &mut Ui, text: &str, fill: Color32, ink: Color32, border: Color32) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, border))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0_f32).color(ink))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
}

fn display_cols(line: &str) -> usize {
    let mut cols = 0_usize;
    for ch in line.chars().take(MAX_DISPLAY_LINE_BYTES) {
        cols += if ch == '\t' { 4 } else { 1 };
    }
    cols
}

fn clip_display_line(line: &str) -> &str {
    if line.len() <= MAX_DISPLAY_LINE_BYTES {
        return line;
    }
    let mut idx = MAX_DISPLAY_LINE_BYTES;
    while idx > 0 && !line.is_char_boundary(idx) {
        idx -= 1;
    }
    &line[..idx]
}

#[allow(clippy::too_many_arguments)]
fn build_highlighted_job(
    text: &str,
    font_id: FontId,
    color: Color32,
    italics: bool,
    row_matches: &[DiffMatch],
    first_match_global_idx: usize,
    active_match: usize,
    p: theme::Palette,
    dark: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob {
        halign: Align::LEFT,
        ..Default::default()
    };
    job.wrap.max_width = f32::INFINITY;
    let plain_fmt = egui::TextFormat {
        font_id: font_id.clone(),
        color,
        italics,
        ..Default::default()
    };
    if row_matches.is_empty() || text.is_empty() {
        job.append(text, 0.0_f32, plain_fmt);
        return job;
    }
    let mut cur = 0_usize;
    let len = text.len();
    for (local_i, m) in row_matches.iter().enumerate() {
        let s = m.start.min(len);
        let e = m.end.min(len);
        if s >= e || e <= cur || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        if s > cur {
            job.append(&text[cur..s], 0.0_f32, plain_fmt.clone());
        }
        let is_active = first_match_global_idx + local_i == active_match;
        let bg = if is_active {
            p.amber
        } else {
            p.amber
                .gamma_multiply(if dark { 0.30_f32 } else { 0.34_f32 })
        };
        let fg = if is_active {
            p.ink_on(Color32::from_rgb(18, 18, 16), bg)
        } else {
            p.ink_on(p.text, bg)
        };
        job.append(
            &text[s..e],
            0.0_f32,
            egui::TextFormat {
                font_id: font_id.clone(),
                color: fg,
                italics,
                background: bg,
                expand_bg: 1.0_f32,
                ..Default::default()
            },
        );
        cur = e;
    }
    if cur < len {
        job.append(&text[cur..], 0.0_f32, plain_fmt);
    }
    job
}

fn find_matches_ci(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle.as_bytes();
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
    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return Vec::new();
    }
    let h_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut out = Vec::new();
    let mut start_ci = 0_usize;
    while start_ci < h_chars.len() {
        let mut hi = start_ci;
        let mut ni = 0_usize;
        let mut matched = true;
        while ni < needle_lower.len() {
            if hi >= h_chars.len() {
                matched = false;
                break;
            }
            let (_, hc) = h_chars[hi];
            let mut ok = true;
            for lc in hc.to_lowercase() {
                if ni >= needle_lower.len() || lc != needle_lower[ni] {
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

fn format_usize(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
