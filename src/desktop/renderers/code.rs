//! Syntect-powered syntax-highlighted code viewer and rich Markdown document renderer.
//!
//! Exposes `CodeView` directly so desktop surfaces (`artifacts.rs`,
//! `delivery_desk/preview.rs`, `html_view.rs`, `sqlite_view.rs`, `logic_trace`,
//! `notebook.rs`) can embed cached, virtualized syntax-highlighted source plates
//! without duplicating state or lexing work.

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{design, document, theme};
use eframe::egui::{self, Align, Color32, FontId, Rect, RichText, Stroke, Ui};
use egui_extras::syntax_highlighting::{self, CodeTheme, SyntectSettings};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const MAX_CODE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MARKDOWN_BYTES: u64 = 8 * 1024 * 1024;
const CHUNK_LINES: usize = 64;
const MAX_CHUNK_BYTES: usize = 64 * 1024;
const MAX_HIGHLIGHT_LINE_BYTES: usize = 4096;
const MAX_DISPLAY_LINE_BYTES: usize = 4096;
const MAX_SYNTAX_CACHE_LINES: usize = 4096;
const MAX_JOB_CACHE_ROWS: usize = 1024;
const MAX_SEARCH_MATCHES: usize = 20_000;

fn syntect_settings() -> &'static SyntectSettings {
    static SETTINGS: OnceLock<SyntectSettings> = OnceLock::new();
    SETTINGS.get_or_init(SyntectSettings::default)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FallbackKind {
    HdlVerilog,
    HdlVhdl,
    Spice,
    Gerber,
    KicadSExpr,
    Log,
    TomlIni,
    CStyle,
    Plain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HighlightBackend {
    Syntect(String),
    Fallback(FallbackKind),
}

#[derive(Clone, Debug)]
struct StyledSpan {
    range: Range<usize>,
    color: Color32,
    italics: bool,
}

#[derive(Clone, Copy, Debug)]
struct SearchMatch {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Clone, Debug)]
struct VisualRow {
    line: usize,
    byte_range: Range<usize>,
    is_first: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GalleyCacheKey {
    dark: bool,
    wrap_cols: usize,
    query_rev: u64,
    active_match: usize,
    ppp_bits: u32,
}

/// Reusable cached, virtualized syntax-highlighted source code viewer.
///
/// Supports all languages bundled with `syntect` via `egui_extras::syntax_highlighting`
/// plus dedicated domain highlighters for HDL (Verilog/SystemVerilog/VHDL), SPICE,
/// Gerber/Excellon CAM, KiCad S-expressions, TOML/INI, and structured logs.
pub struct CodeView {
    text: Arc<str>,
    lines: Vec<Range<usize>>,
    max_line_cols: usize,
    language: String,
    filename: String,
    display_lang: String,
    backend: HighlightBackend,
    start_line: usize,
    wrap: bool,
    show_toolbar: bool,
    truncated: bool,
    id_salt: String,
    query: String,
    query_rev: u64,
    matches: Vec<SearchMatch>,
    matches_by_line: HashMap<usize, Range<usize>>,
    matches_capped: bool,
    active_match: usize,
    jump_input: String,
    focused_line: Option<usize>,
    pending_scroll_line: Option<usize>,
    syntax_cache_dark: Option<bool>,
    syntax_cache: HashMap<usize, Vec<StyledSpan>>,
    syntax_cache_order: VecDeque<usize>,
    cached_wrap_cols: Option<usize>,
    visual_rows: Vec<VisualRow>,
    galley_cache_key: Option<GalleyCacheKey>,
    galley_cache: HashMap<usize, Arc<egui::Galley>>,
    galley_cache_order: VecDeque<usize>,
    gutter_galley_ppp: Option<u32>,
    gutter_galleys: HashMap<usize, Arc<egui::Galley>>,
    gutter_galley_order: VecDeque<usize>,
    wrap_dot_galley: Option<Arc<egui::Galley>>,
    cached_char_w: Option<(u32, f32)>,
}

impl CodeView {
    pub fn new(text: impl Into<Arc<str>>, language: impl Into<String>) -> Self {
        let text: Arc<str> = text.into();
        let language: String = language.into();
        let (lines, max_line_cols) = index_lines(&text);
        let first_line = lines
            .first()
            .map(|r| &text[r.clone()])
            .unwrap_or("");
        let (backend, display_lang) = resolve_backend(&language, "", first_line);
        Self {
            text,
            lines,
            max_line_cols,
            language,
            filename: String::new(),
            display_lang,
            backend,
            start_line: 1,
            wrap: false,
            show_toolbar: true,
            truncated: false,
            id_salt: "code-view".to_owned(),
            query: String::new(),
            query_rev: 0,
            matches: Vec::new(),
            matches_by_line: HashMap::new(),
            matches_capped: false,
            active_match: 0,
            jump_input: String::new(),
            focused_line: None,
            pending_scroll_line: None,
            syntax_cache_dark: None,
            syntax_cache: HashMap::new(),
            syntax_cache_order: VecDeque::new(),
            cached_wrap_cols: None,
            visual_rows: Vec::new(),
            galley_cache_key: None,
            galley_cache: HashMap::new(),
            galley_cache_order: VecDeque::new(),
            gutter_galley_ppp: None,
            gutter_galleys: HashMap::new(),
            gutter_galley_order: VecDeque::new(),
            wrap_dot_galley: None,
            cached_char_w: None,
        }
    }

    pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
        self.filename = filename.into();
        let first_line = self
            .lines
            .first()
            .map(|r| &self.text[r.clone()])
            .unwrap_or("");
        let (backend, display_lang) = resolve_backend(&self.language, &self.filename, first_line);
        self.backend = backend;
        self.display_lang = display_lang;
        self.clear_caches();
        self
    }

    pub fn with_start_line(mut self, start_line: usize) -> Self {
        self.start_line = start_line.max(1);
        self
    }

    pub fn with_wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self.clear_galley_cache();
        self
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

    pub fn set_content(&mut self, text: impl Into<Arc<str>>, language: impl Into<String>) {
        self.text = text.into();
        self.language = language.into();
        let (lines, max_line_cols) = index_lines(&self.text);
        self.lines = lines;
        self.max_line_cols = max_line_cols;
        let first_line = self
            .lines
            .first()
            .map(|r| &self.text[r.clone()])
            .unwrap_or("");
        let (backend, display_lang) = resolve_backend(&self.language, &self.filename, first_line);
        self.backend = backend;
        self.display_lang = display_lang;
        self.focused_line = None;
        self.pending_scroll_line = None;
        self.clear_caches();
        self.recompute_matches();
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        let next = query.into();
        if self.query == next {
            return;
        }
        self.query = next;
        self.query_rev = self.query_rev.wrapping_add(1);
        self.recompute_matches();
        if let Some(first) = self.matches.first() {
            self.active_match = 0;
            self.focused_line = Some(first.line);
            self.pending_scroll_line = Some(first.line);
        } else {
            self.active_match = 0;
        }
        self.clear_galley_cache();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        if self.wrap != wrap {
            self.wrap = wrap;
            self.clear_galley_cache();
        }
    }

    pub fn toggle_wrap(&mut self) {
        self.set_wrap(!self.wrap);
    }

    pub fn wrap(&self) -> bool {
        self.wrap
    }

    pub fn jump_to_line(&mut self, line_1_based: usize) {
        if self.lines.is_empty() {
            return;
        }
        let target_abs = line_1_based.max(self.start_line);
        let idx = target_abs
            .saturating_sub(self.start_line)
            .min(self.lines.len().saturating_sub(1));
        self.focused_line = Some(idx);
        self.pending_scroll_line = Some(idx);
    }

    pub fn next_match(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.active_match = (self.active_match + 1) % self.matches.len();
        let line = self.matches[self.active_match].line;
        self.focused_line = Some(line);
        self.pending_scroll_line = Some(line);
        self.clear_galley_cache();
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
        let line = self.matches[self.active_match].line;
        self.focused_line = Some(line);
        self.pending_scroll_line = Some(line);
        self.clear_galley_cache();
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn active_match_index(&self) -> Option<usize> {
        (!self.matches.is_empty()).then_some(self.active_match)
    }

    pub fn line_count(&self) -> usize {
        self.lines.len().max(1)
    }

    pub fn byte_len(&self) -> usize {
        self.text.len()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    pub fn display_language(&self) -> &str {
        &self.display_lang
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let mut ignored = Vec::new();
        self.show(ui, &mut ignored);
    }

    pub fn show(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if self.syntax_cache_dark != Some(dark) {
            self.syntax_cache.clear();
            self.syntax_cache_order.clear();
            self.syntax_cache_dark = Some(dark);
            self.clear_galley_cache();
        }

        let plate = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.spacing_mut().item_spacing.y = 0.0_f32;

                if self.show_toolbar {
                    self.render_toolbar(ui, p, dark, actions);
                    let sep_y = ui.cursor().top();
                    ui.painter().line_segment(
                        [
                            egui::pos2(ui.max_rect().left(), sep_y),
                            egui::pos2(ui.max_rect().right(), sep_y),
                        ],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                }

                self.render_code_body(ui, p, dark);
            });

        let plate_rect = plate.response.rect;
        design::specimen_card_chrome(ui.painter(), plate_rect, 6.0_f32, None, p, dark);

        if !self.show_toolbar && !self.query.is_empty() {
            let (prev, next) = render_floating_match_pill(
                ui,
                &self.id_salt,
                plate_rect,
                self.active_match,
                self.matches.len(),
                self.matches_capped,
                p,
                dark,
            );
            if prev {
                self.prev_match();
            } else if next {
                self.next_match();
            }
        }
    }

    fn clear_galley_cache(&mut self) {
        self.galley_cache.clear();
        self.galley_cache_order.clear();
        self.galley_cache_key = None;
    }

    fn clear_caches(&mut self) {
        self.syntax_cache.clear();
        self.syntax_cache_order.clear();
        self.syntax_cache_dark = None;
        self.cached_wrap_cols = None;
        self.visual_rows.clear();
        self.clear_galley_cache();
    }

    fn recompute_matches(&mut self) {
        self.matches.clear();
        self.matches_by_line.clear();
        self.matches_capped = false;
        if self.query.is_empty() {
            return;
        }
        let needle = self.query.as_str();
        for (line_idx, range) in self.lines.iter().enumerate() {
            let line = &self.text[range.clone()];
            let found = find_matches_ci(line, needle);
            if found.is_empty() {
                continue;
            }
            let start_idx = self.matches.len();
            for (s, e) in found {
                if self.matches.len() >= MAX_SEARCH_MATCHES {
                    self.matches_capped = true;
                    break;
                }
                self.matches.push(SearchMatch {
                    line: line_idx,
                    start: s,
                    end: e,
                });
            }
            let end_idx = self.matches.len();
            if end_idx > start_idx {
                self.matches_by_line.insert(line_idx, start_idx..end_idx);
            }
            if self.matches_capped {
                break;
            }
        }
    }

    fn render_toolbar(
        &mut self,
        ui: &mut Ui,
        p: theme::Palette,
        dark: bool,
        actions: &mut Vec<ShellAction>,
    ) {
        egui::Frame::new()
            .fill(p.header)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    mini_pill(ui, &self.display_lang, p.accent, p);
                    let line_n = self.line_count();
                    mini_pill(
                        ui,
                        &format!(
                            "{} {} · {}",
                            format_usize(line_n),
                            if line_n == 1 { "line" } else { "lines" },
                            format_bytes(self.text.len() as u64)
                        ),
                        p.muted,
                        p,
                    );
                    if self.truncated {
                        mini_pill(ui, "TRUNCATED", p.amber, p);
                    }

                    // Find field
                    let mut query_draft = self.query.clone();
                    let find_resp = ui.add(
                        egui::TextEdit::singleline(&mut query_draft)
                            .hint_text("Find…")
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
                        let chip_text = if count == 0 {
                            "0 matches".to_owned()
                        } else {
                            let suffix = if self.matches_capped { "+" } else { "" };
                            format!("{} / {}{}", self.active_match + 1, count, suffix)
                        };
                        let chip_tone = if count == 0 {
                            Color32::from_rgb(228, 108, 102)
                        } else {
                            p.amber
                        };
                        let chip_fill = chip_tone.gamma_multiply(if dark { 0.18 } else { 0.13 });
                        let chip_ink = p.ink_on(chip_tone, chip_fill);
                        egui::Frame::new()
                            .fill(chip_fill)
                            .stroke(Stroke::new(0.75_f32, chip_tone.gamma_multiply(0.35_f32)))
                            .corner_radius(4)
                            .inner_margin(egui::Margin::symmetric(6, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(chip_text)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(chip_ink),
                                );
                            });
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
                        if ui
                            .small_button("×")
                            .on_hover_text("Clear search")
                            .clicked()
                        {
                            self.set_query(String::new());
                        }
                    }

                    // Jump-to-line input
                    let jump_resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.jump_input)
                                .hint_text("Ln")
                                .desired_width(50.0_f32),
                        )
                        .on_hover_text("Jump to line number (Enter)");
                    if jump_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let digits: String = self
                            .jump_input
                            .chars()
                            .filter(|c| c.is_ascii_digit())
                            .collect();
                        if let Ok(line_no) = digits.parse::<usize>() {
                            if line_no > 0 {
                                self.jump_to_line(line_no);
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("Copy")
                            .on_hover_text("Copy source text")
                            .clicked()
                        {
                            ui.ctx().copy_text(self.text.to_string());
                            actions.push(ShellAction::Toast("Copied source to clipboard".into()));
                        }
                        let wrap_label = RichText::new("Wrap")
                            .size(12.0_f32)
                            .color(if self.wrap { p.accent } else { p.muted });
                        if ui
                            .add(egui::Button::new(wrap_label).small().selected(self.wrap))
                            .on_hover_text("Toggle soft line wrapping")
                            .clicked()
                        {
                            self.toggle_wrap();
                        }
                    });
                });
            });
    }

    fn ensure_visual_rows(&mut self, wrap_cols: usize) {
        if self.cached_wrap_cols == Some(wrap_cols) {
            return;
        }
        self.cached_wrap_cols = Some(wrap_cols);
        self.visual_rows.clear();
        self.visual_rows.reserve(self.lines.len());
        for (line_idx, range) in self.lines.iter().enumerate() {
            let line = &self.text[range.clone()];
            if line.is_empty() {
                self.visual_rows.push(VisualRow {
                    line: line_idx,
                    byte_range: 0..0,
                    is_first: true,
                });
                continue;
            }
            let segments = split_wrapped_line(line, wrap_cols);
            for (seg_i, seg_range) in segments.into_iter().enumerate() {
                self.visual_rows.push(VisualRow {
                    line: line_idx,
                    byte_range: seg_range,
                    is_first: seg_i == 0,
                });
            }
        }
    }

    fn ensure_lines_highlighted(
        &mut self,
        ctx: &egui::Context,
        style: &egui::Style,
        p: theme::Palette,
        dark: bool,
        needed_lines: Range<usize>,
    ) {
        if self.lines.is_empty() || needed_lines.is_empty() {
            return;
        }
        let first_chunk = needed_lines.start / CHUNK_LINES;
        let last_chunk = needed_lines.end.saturating_sub(1) / CHUNK_LINES;

        for chunk_idx in first_chunk..=last_chunk {
            let chunk_start = chunk_idx * CHUNK_LINES;
            let chunk_end = (chunk_start + CHUNK_LINES).min(self.lines.len());
            let all_cached = (chunk_start..chunk_end).all(|l| self.syntax_cache.contains_key(&l));
            if all_cached {
                continue;
            }
            let highlighted = self.highlight_chunk(ctx, style, p, dark, chunk_start..chunk_end);
            for (offset, spans) in highlighted.into_iter().enumerate() {
                let line_idx = chunk_start + offset;
                if !self.syntax_cache.contains_key(&line_idx) {
                    self.syntax_cache_order.push_back(line_idx);
                }
                self.syntax_cache.insert(line_idx, spans);
            }
            while self.syntax_cache.len() > MAX_SYNTAX_CACHE_LINES {
                if let Some(evict) = self.syntax_cache_order.pop_front() {
                    if !(needed_lines.start..needed_lines.end).contains(&evict) {
                        self.syntax_cache.remove(&evict);
                    }
                } else {
                    break;
                }
            }
        }
    }

    fn highlight_chunk(
        &self,
        ctx: &egui::Context,
        style: &egui::Style,
        p: theme::Palette,
        dark: bool,
        chunk: Range<usize>,
    ) -> Vec<Vec<StyledSpan>> {
        match &self.backend {
            HighlightBackend::Syntect(syntax_name) => {
                self.highlight_chunk_syntect(ctx, style, p, dark, chunk, syntax_name)
            }
            HighlightBackend::Fallback(kind) => {
                let palette = FallbackPalette::new(p, dark);
                let mut out = Vec::with_capacity(chunk.len());
                for line_idx in chunk {
                    let line = &self.text[self.lines[line_idx].clone()];
                    let prefix_end = clamp_char_boundary(line, MAX_HIGHLIGHT_LINE_BYTES);
                    let mut spans = highlight_fallback_line(&line[..prefix_end], *kind, palette);
                    if prefix_end < line.len() {
                        spans.push(StyledSpan {
                            range: prefix_end..line.len(),
                            color: palette.plain,
                            italics: false,
                        });
                    }
                    out.push(spans);
                }
                out
            }
        }
    }

    fn highlight_chunk_syntect(
        &self,
        ctx: &egui::Context,
        style: &egui::Style,
        p: theme::Palette,
        dark: bool,
        chunk: Range<usize>,
        syntax_name: &str,
    ) -> Vec<Vec<StyledSpan>> {
        let mut combined = String::new();
        let mut line_slices: Vec<(usize, usize, usize)> = Vec::with_capacity(chunk.len());
        let mut too_large = false;
        for line_idx in chunk.clone() {
            let line = &self.text[self.lines[line_idx].clone()];
            let cap = clamp_char_boundary(line, MAX_HIGHLIGHT_LINE_BYTES);
            if combined.len() + cap + 1 > MAX_CHUNK_BYTES && !combined.is_empty() {
                too_large = true;
                break;
            }
            let start = combined.len();
            combined.push_str(&line[..cap]);
            combined.push('\n');
            line_slices.push((start, start + cap, line.len()));
        }

        let code_theme = if dark {
            CodeTheme::dark(theme::MONO_TEXT)
        } else {
            CodeTheme::light(theme::MONO_TEXT)
        };
        let settings = syntect_settings();
        let plain_fg = p.ink_on(p.text, p.field);

        if too_large {
            let mut out = Vec::with_capacity(chunk.len());
            for line_idx in chunk {
                let line = &self.text[self.lines[line_idx].clone()];
                let cap = clamp_char_boundary(line, MAX_HIGHLIGHT_LINE_BYTES);
                let mut single = String::with_capacity(cap + 1);
                single.push_str(&line[..cap]);
                single.push('\n');
                let job = syntax_highlighting::highlight_with(
                    ctx,
                    style,
                    &code_theme,
                    &single,
                    syntax_name,
                    settings,
                );
                let mut spans = extract_single_line_spans(&job, cap, p);
                if cap < line.len() {
                    spans.push(StyledSpan {
                        range: cap..line.len(),
                        color: plain_fg,
                        italics: false,
                    });
                }
                out.push(spans);
            }
            return out;
        }

        let job = syntax_highlighting::highlight_with(
            ctx,
            style,
            &code_theme,
            &combined,
            syntax_name,
            settings,
        );

        let mut per_line: Vec<Vec<StyledSpan>> = vec![Vec::new(); line_slices.len()];
        let mut li = 0_usize;
        for sec in &job.sections {
            let s0 = sec.byte_range.start;
            let s1 = sec.byte_range.end;
            if s0 >= s1 {
                continue;
            }
            let color = p.ink_on(sec.format.color, p.field);
            let italics = sec.format.italics;
            while li < line_slices.len() && line_slices[li].1 <= s0 {
                li += 1;
            }
            let mut cur = li;
            while cur < line_slices.len() && line_slices[cur].0 < s1 {
                let (l0, l1, _) = line_slices[cur];
                let a = s0.max(l0);
                let b = s1.min(l1);
                if a < b {
                    per_line[cur].push(StyledSpan {
                        range: (a - l0)..(b - l0),
                        color,
                        italics,
                    });
                }
                if s1 <= l1 {
                    break;
                }
                cur += 1;
            }
        }

        for (i, (_, l1, full_len)) in line_slices.iter().enumerate() {
            let highlighted_len = *l1 - line_slices[i].0;
            if highlighted_len < *full_len {
                per_line[i].push(StyledSpan {
                    range: highlighted_len..*full_len,
                    color: plain_fg,
                    italics: false,
                });
            }
        }
        per_line
    }

    fn build_row_job(
        &self,
        line_idx: usize,
        slice_range: Range<usize>,
        p: theme::Palette,
        dark: bool,
    ) -> egui::text::LayoutJob {
        let full_line = self
            .lines
            .get(line_idx)
            .map(|r| &self.text[r.clone()])
            .unwrap_or("");
        let r0 = slice_range.start.min(full_line.len());
        let r1 = slice_range.end.min(full_line.len()).max(r0);
        let display_cap = if !self.wrap && r1.saturating_sub(r0) > MAX_DISPLAY_LINE_BYTES {
            clamp_char_boundary(full_line, r0 + MAX_DISPLAY_LINE_BYTES)
        } else {
            r1
        };
        let truncated_line = display_cap < r1;

        let font_id = FontId::monospace(theme::MONO_TEXT);
        let plain_fg = p.ink_on(p.text, p.field);
        let mut job = egui::text::LayoutJob {
            halign: Align::LEFT,
            ..Default::default()
        };
        job.wrap.max_width = f32::INFINITY;

        if r0 == display_cap {
            return job;
        }

        let fallback_whole = [StyledSpan {
            range: 0..full_line.len(),
            color: plain_fg,
            italics: false,
        }];
        let spans = self
            .syntax_cache
            .get(&line_idx)
            .filter(|s| !s.is_empty())
            .map(Vec::as_slice)
            .unwrap_or(&fallback_whole);

        let line_matches = self
            .matches_by_line
            .get(&line_idx)
            .cloned()
            .unwrap_or(0..0);

        let mut emitted_to = r0;
        for span in spans {
            let s0 = span.range.start.max(r0);
            let s1 = span.range.end.min(display_cap);
            if s0 >= s1 {
                continue;
            }
            if s0 > emitted_to {
                append_segment_with_matches(
                    &mut job,
                    full_line,
                    emitted_to..s0,
                    plain_fg,
                    false,
                    &font_id,
                    &self.matches[line_matches.clone()],
                    line_matches.start,
                    self.active_match,
                    p,
                    dark,
                );
            }
            append_segment_with_matches(
                &mut job,
                full_line,
                s0..s1,
                span.color,
                span.italics,
                &font_id,
                &self.matches[line_matches.clone()],
                line_matches.start,
                self.active_match,
                p,
                dark,
            );
            emitted_to = s1;
        }

        if emitted_to < display_cap {
            append_segment_with_matches(
                &mut job,
                full_line,
                emitted_to..display_cap,
                plain_fg,
                false,
                &font_id,
                &self.matches[line_matches.clone()],
                line_matches.start,
                self.active_match,
                p,
                dark,
            );
        }

        if truncated_line {
            job.append(
                "  … (long line clipped; enable Wrap or Copy)",
                0.0_f32,
                egui::TextFormat {
                    font_id,
                    color: p.ink_on(p.muted, p.field),
                    italics: true,
                    ..Default::default()
                },
            );
        }

        job
    }

    fn render_code_body(&mut self, ui: &mut Ui, p: theme::Palette, dark: bool) {
        let mono_font = FontId::monospace(theme::MONO_TEXT);
        let ppp_bits = ui.ctx().pixels_per_point().to_bits();
        let char_w = match self.cached_char_w {
            Some((bits, w)) if bits == ppp_bits => w,
            _ => {
                let w = ui
                    .painter()
                    .layout_no_wrap("0".to_owned(), mono_font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x
                    .max(7.5_f32);
                self.cached_char_w = Some((ppp_bits, w));
                w
            }
        };
        let row_h = (ui.text_style_height(&egui::TextStyle::Monospace).max(17.0_f32) + 3.0_f32).round();
        let avail_w = ui.available_width().max(120.0_f32);

        let max_line = self
            .start_line
            .saturating_add(self.lines.len().saturating_sub(1))
            .max(1);
        let digits = (max_line.checked_ilog10().unwrap_or(0) as usize + 1).max(2);
        let gutter_w = ((digits as f32) * char_w + 18.0_f32).max(40.0_f32);

        let wrap_cols = if self.wrap {
            let cols = ((avail_w - gutter_w - 22.0_f32) / char_w).floor().max(20.0_f32) as usize;
            self.ensure_visual_rows(cols);
            cols
        } else {
            0
        };

        let key = GalleyCacheKey {
            dark,
            wrap_cols,
            query_rev: self.query_rev,
            active_match: self.active_match,
            ppp_bits,
        };
        if self.galley_cache_key != Some(key) {
            self.galley_cache.clear();
            self.galley_cache_order.clear();
            self.galley_cache_key = Some(key);
        }
        if self.gutter_galley_ppp != Some(ppp_bits) {
            self.gutter_galleys.clear();
            self.gutter_galley_order.clear();
            self.wrap_dot_galley = None;
            self.gutter_galley_ppp = Some(ppp_bits);
        }

        let total_rows = if self.wrap {
            self.visual_rows.len().max(1)
        } else {
            self.lines.len().max(1)
        };

        let content_w = if self.wrap {
            avail_w
        } else {
            let est_cols = self.max_line_cols.min(MAX_DISPLAY_LINE_BYTES + 48) as f32;
            (gutter_w + 18.0_f32 + est_cols * char_w).max(avail_w)
        };

        let scroll_id = egui::Id::new((&self.id_salt, self.wrap, self.text.len()));
        let mut scroll = if self.wrap {
            egui::ScrollArea::vertical()
        } else {
            egui::ScrollArea::both()
        }
        .id_salt(scroll_id)
        .auto_shrink([false, false]);

        if let Some(target_line) = self.pending_scroll_line.take() {
            let target_row = if self.wrap {
                self.visual_rows
                    .iter()
                    .position(|vr| vr.line >= target_line)
                    .unwrap_or(0)
            } else {
                target_line.min(total_rows.saturating_sub(1))
            };
            let offset = (target_row.saturating_sub(3) as f32) * row_h;
            scroll = scroll.vertical_scroll_offset(offset);
        }

        let gutter_bg = if dark {
            p.plinth
        } else {
            p.header.lerp_to_gamma(p.field, 0.48_f32)
        };
        let gutter_fg = p.ink_on(p.muted, gutter_bg).gamma_multiply(if dark { 0.84 } else { 0.88 });
        let wrap_dot_fg = p.muted.gamma_multiply(0.45_f32);
        let focus_bg = p.accent.gamma_multiply(if dark { 0.11_f32 } else { 0.08_f32 });
        let ctx = ui.ctx().clone();
        let style = ui.style().clone();

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            scroll.show_rows(ui, row_h, total_rows, |ui, row_range| {
                if !self.wrap {
                    ui.set_min_width(content_w);
                }
                let needed_lines = if self.wrap {
                    let first = self
                        .visual_rows
                        .get(row_range.start)
                        .map_or(0, |vr| vr.line);
                    let last = self
                        .visual_rows
                        .get(row_range.end.saturating_sub(1))
                        .map_or(first, |vr| vr.line);
                    first..(last + 1).min(self.lines.len())
                } else {
                    row_range.start..row_range.end.min(self.lines.len())
                };
                self.ensure_lines_highlighted(&ctx, &style, p, dark, needed_lines);

                for row_idx in row_range.clone() {
                    let (line_idx, slice_range, is_first) = if self.wrap {
                        if let Some(vr) = self.visual_rows.get(row_idx) {
                            (vr.line, vr.byte_range.clone(), vr.is_first)
                        } else {
                            (0, 0..0, true)
                        }
                    } else {
                        let len = self.lines.get(row_idx).map_or(0, |r| r.len());
                        (row_idx, 0..len, true)
                    };

                    let galley = if let Some(cached) = self.galley_cache.get(&row_idx) {
                        Arc::clone(cached)
                    } else {
                        let built = self.build_row_job(line_idx, slice_range, p, dark);
                        let shaped = ui.fonts_mut(|fonts| fonts.layout_job(built));
                        let mut scanned = 0_usize;
                        let max_scan = self.galley_cache_order.len();
                        while self.galley_cache.len() >= MAX_JOB_CACHE_ROWS && scanned < max_scan {
                            scanned += 1;
                            if let Some(evict) = self.galley_cache_order.pop_front() {
                                if row_range.contains(&evict) {
                                    self.galley_cache_order.push_back(evict);
                                } else {
                                    self.galley_cache.remove(&evict);
                                }
                            } else {
                                break;
                            }
                        }
                        self.galley_cache_order.push_back(row_idx);
                        self.galley_cache.insert(row_idx, Arc::clone(&shaped));
                        shaped
                    };

                    let is_focused = self.focused_line == Some(line_idx);
                    let (num_galley, num_color) = if is_first {
                        let line_no = self.start_line.saturating_add(line_idx);
                        let g = if let Some(cached) = self.gutter_galleys.get(&line_no) {
                            Arc::clone(cached)
                        } else {
                            let shaped = ui.painter().layout_no_wrap(
                                line_no.to_string(),
                                mono_font.clone(),
                                Color32::PLACEHOLDER,
                            );
                            while self.gutter_galleys.len() >= MAX_JOB_CACHE_ROWS {
                                if let Some(evict) = self.gutter_galley_order.pop_front() {
                                    self.gutter_galleys.remove(&evict);
                                } else {
                                    break;
                                }
                            }
                            self.gutter_galley_order.push_back(line_no);
                            self.gutter_galleys.insert(line_no, Arc::clone(&shaped));
                            shaped
                        };
                        (g, if is_focused { p.accent } else { gutter_fg })
                    } else {
                        let g = match &self.wrap_dot_galley {
                            Some(cached) => Arc::clone(cached),
                            None => {
                                let shaped = ui.painter().layout_no_wrap(
                                    "·".to_owned(),
                                    mono_font.clone(),
                                    Color32::PLACEHOLDER,
                                );
                                self.wrap_dot_galley = Some(Arc::clone(&shaped));
                                shaped
                            }
                        };
                        (g, wrap_dot_fg)
                    };
                    let row_w = ui.available_width().max(content_w);

                    ui.allocate_ui_with_layout(
                        egui::vec2(row_w, row_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            let row_rect = ui.max_rect();
                            if is_focused {
                                ui.painter().rect_filled(row_rect, 0, focus_bg);
                            }

                            let (gutter_rect, _) = ui.allocate_exact_size(
                                egui::vec2(gutter_w, row_h),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                gutter_rect,
                                0,
                                if is_focused {
                                    gutter_bg.lerp_to_gamma(p.accent, 0.14_f32)
                                } else {
                                    gutter_bg
                                },
                            );
                            ui.painter().line_segment(
                                [
                                    egui::pos2(gutter_rect.right() - 0.5_f32, gutter_rect.top()),
                                    egui::pos2(gutter_rect.right() - 0.5_f32, gutter_rect.bottom()),
                                ],
                                Stroke::new(1.0_f32, p.hairline),
                            );
                            if is_focused && is_first {
                                ui.painter().rect_filled(
                                    Rect::from_min_max(
                                        gutter_rect.min,
                                        egui::pos2(
                                            gutter_rect.left() + 2.5_f32,
                                            gutter_rect.bottom(),
                                        ),
                                    ),
                                    0,
                                    p.accent,
                                );
                            }

                            let num_pos = egui::Align2::RIGHT_CENTER
                                .anchor_size(
                                    egui::pos2(gutter_rect.right() - 8.0_f32, gutter_rect.center().y),
                                    num_galley.size(),
                                )
                                .min;
                            ui.painter().galley(num_pos, num_galley, num_color);

                            ui.add_space(9.0_f32);
                            ui.add(
                                egui::Label::new(galley)
                                    .wrap_mode(egui::TextWrapMode::Extend)
                                    .selectable(true),
                            );
                        },
                    );
                }
            });
        });
    }
}

impl RenderedView for CodeView {
    fn renderer_id(&self) -> &str {
        "builtin.code"
    }

    fn label(&self) -> &str {
        "Source"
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
            ViewCommand::Find(query) => self.set_query(query),
            ViewCommand::Copy => ctx.copy_text(self.text.to_string()),
            ViewCommand::ToggleWrap => self.toggle_wrap(),
            ViewCommand::ResetZoom => {}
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
            MetadataChip::tinted(self.display_lang.clone(), theme::ACCENT),
            MetadataChip::plain(format!(
                "{} {}",
                format_usize(self.line_count()),
                if self.line_count() == 1 {
                    "line"
                } else {
                    "lines"
                }
            )),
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

/// Registry-backed Syntect code view implementing `RenderedView`.
pub struct SyntectCodeView {
    pub code: CodeView,
    encoding: &'static str,
    line_ending: &'static str,
    total_size: u64,
}

impl SyntectCodeView {
    pub fn from_input(input: &RenderInput) -> Result<Self, String> {
        let (text, truncated) = input.read_text_capped(MAX_CODE_BYTES)?;
        let lang = if !input.probe.ext.is_empty() {
            input.probe.ext.clone()
        } else {
            input.probe.format_id.clone()
        };
        let code = CodeView::new(text, lang)
            .with_filename(&input.display_name)
            .with_toolbar(false)
            .with_truncated(truncated)
            .with_id_salt(format!("syntect-code:{}", input.display_name));
        Ok(Self {
            code,
            encoding: input.probe.encoding,
            line_ending: input.probe.line_ending,
            total_size: input.probe.size,
        })
    }

    pub fn inner(&self) -> &CodeView {
        &self.code
    }

    pub fn inner_mut(&mut self) -> &mut CodeView {
        &mut self.code
    }
}

impl RenderedView for SyntectCodeView {
    fn renderer_id(&self) -> &str {
        "builtin.code"
    }

    fn label(&self) -> &str {
        "Source"
    }

    fn capabilities(&self) -> ViewCapabilities {
        self.code.capabilities()
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        self.code.on_command(cmd, ctx);
    }

    fn find_next(&mut self) {
        self.code.find_next();
    }

    fn find_prev(&mut self) {
        self.code.find_prev();
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        self.code.find_status()
    }

    fn set_hosted_chrome(&mut self, hosted: bool) {
        self.code.set_hosted_chrome(hosted);
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = self.code.metadata_chips();
        chips.push(MetadataChip::plain(format!(
            "{} · {}",
            self.encoding, self.line_ending
        )));
        if self.total_size > 0 {
            chips.push(MetadataChip::plain(format_bytes(self.total_size)));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        self.code.show(ui, actions);
    }
}

/// Rich Markdown document view with readable ~760–860px editorial measure,
/// floating translucent Outline pill (overlay card or wide side rail), and host-wired Find/Copy.
pub struct MarkdownDocView {
    text: String,
    base_dir: Option<PathBuf>,
    headings: Vec<document::MarkdownHeading>,
    toc_override: Option<bool>,
    query: String,
    match_count: usize,
    active_match: usize,
    pending_scroll_match: bool,
    pending_scroll_heading: Option<usize>,
    truncated: bool,
    word_count: usize,
    id_salt: String,
}

impl MarkdownDocView {
    pub fn new(text: String, base_dir: Option<PathBuf>, truncated: bool) -> Self {
        let headings = document::markdown_headings(&text);
        let word_count = text.split_whitespace().count();
        Self {
            text,
            base_dir,
            headings,
            toc_override: None,
            query: String::new(),
            match_count: 0,
            active_match: 0,
            pending_scroll_match: false,
            pending_scroll_heading: None,
            truncated,
            word_count,
            id_salt: "markdown-doc".to_owned(),
        }
    }

    pub fn from_input(input: &RenderInput) -> Result<Self, String> {
        let (text, truncated) = input.read_text_capped(MAX_MARKDOWN_BYTES)?;
        let base_dir = if input.allow_adjacent_resources {
            input
                .path
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
        } else {
            None
        };
        let mut view = Self::new(text, base_dir, truncated);
        view.id_salt = format!("markdown-doc:{}", input.display_name);
        Ok(view)
    }

    fn set_query(&mut self, query: String) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.active_match = 0;
        self.pending_scroll_match = !self.query.is_empty();
    }

    fn next_match(&mut self) {
        if self.match_count == 0 {
            return;
        }
        self.active_match = (self.active_match + 1) % self.match_count;
        self.pending_scroll_match = true;
    }

    fn prev_match(&mut self) {
        if self.match_count == 0 {
            return;
        }
        self.active_match = if self.active_match == 0 {
            self.match_count.saturating_sub(1)
        } else {
            self.active_match.saturating_sub(1)
        };
        self.pending_scroll_match = true;
    }

    fn render_outline_entries(&mut self, ui: &mut Ui, p: theme::Palette) {
        let mut clicked_ordinal = None;
        for heading in &self.headings {
            let indent = match heading.level {
                1 => 0.0_f32,
                2 => 10.0_f32,
                _ => 20.0_f32,
            };
            ui.horizontal(|ui| {
                if indent > 0.0_f32 {
                    ui.add_space(indent);
                }
                let text = match heading.level {
                    1 => RichText::new(&heading.title)
                        .size(13.0_f32)
                        .color(p.text)
                        .strong(),
                    2 => RichText::new(&heading.title).size(12.5_f32).color(p.text),
                    _ => RichText::new(&heading.title).size(12.0_f32).color(p.muted),
                };
                let resp = ui
                    .add(
                        egui::Button::new(text)
                            .frame(false)
                            .truncate()
                            .min_size(egui::vec2(ui.available_width().max(20.0_f32), 20.0_f32)),
                    )
                    .on_hover_text(&heading.title);
                if resp.clicked() {
                    clicked_ordinal = Some(heading.ordinal);
                }
            });
        }
        if let Some(ord) = clicked_ordinal {
            self.pending_scroll_heading = Some(ord);
        }
    }

    fn render_reading_plate(&mut self, ui: &mut Ui, p: theme::Palette, dark: bool) -> Rect {
        let avail_w = ui.available_width().max(180.0_f32);
        let inner_margin = if avail_w < 560.0_f32 {
            egui::Margin::symmetric(12, 10)
        } else if avail_w < 780.0_f32 {
            egui::Margin::symmetric(16, 12)
        } else {
            egui::Margin::symmetric(20, 14)
        };
        let plate_w = avail_w.min(860.0_f32).max(180.0_f32);
        let pad_x = ((avail_w - plate_w) * 0.5_f32).max(0.0_f32);
        let scroll_heading = self.pending_scroll_heading.take();
        let scroll_match = std::mem::take(&mut self.pending_scroll_match);

        let body_id = egui::Id::new((&self.id_salt, "body", self.text.len()));
        let scroll_out = egui::ScrollArea::vertical()
            .id_salt(body_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(avail_w);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0_f32;
                    if pad_x > 0.0_f32 {
                        ui.add_space(pad_x);
                    }
                    let frame = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(inner_margin)
                        .show(ui, |ui| {
                            let content_w =
                                (plate_w - inner_margin.sum().x - 2.0_f32).max(120.0_f32);
                            ui.set_width(content_w);
                            if self.query.is_empty() && scroll_heading.is_none() {
                                self.match_count = 0;
                                if let Some(base) = self.base_dir.as_deref() {
                                    document::markdown_at(ui, &self.text, Some(base));
                                } else {
                                    document::markdown(ui, &self.text);
                                }
                            } else {
                                let layer_id = ui.painter().layer_id();
                                let start_idx = (!self.query.is_empty())
                                    .then(|| ui.painter().add(egui::Shape::Noop));
                                let report = document::markdown_document(
                                    ui,
                                    &self.text,
                                    self.base_dir.as_deref(),
                                    document::MarkdownViewOptions {
                                        find_query: &self.query,
                                        active_match: self.active_match,
                                        scroll_to_match: scroll_match,
                                        scroll_to_heading: scroll_heading,
                                    },
                                );
                                if let Some(start_idx) = start_idx {
                                    let end_idx = ui.painter().add(egui::Shape::Noop);
                                    upgrade_markdown_find_highlights(
                                        ui,
                                        layer_id,
                                        start_idx,
                                        end_idx,
                                        &self.query,
                                        p,
                                        dark,
                                    );
                                }
                                self.match_count = report.match_count;
                                if self.match_count == 0 {
                                    self.active_match = 0;
                                } else if self.active_match >= self.match_count {
                                    self.active_match = self.match_count.saturating_sub(1);
                                }
                            }
                            ui.add_space(6.0_f32);
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        frame.response.rect,
                        6.0_f32,
                        None,
                        p,
                        dark,
                    );
                });
                ui.add_space(4.0_f32);
            });
        scroll_out.inner_rect
    }

    fn render_floating_outline_pill(
        &self,
        ui: &mut Ui,
        plate_rect: Rect,
        show_toc: bool,
        p: theme::Palette,
        dark: bool,
    ) -> (bool, Option<Rect>) {
        let vis = plate_rect.intersect(ui.clip_rect());
        if vis.width() < 140.0_f32 || vis.height() < 40.0_f32 {
            return (false, None);
        }
        let pill_h = 24.0_f32;
        let top = vis.top() + 8.0_f32;
        let pill_rect = Rect::from_min_max(
            egui::pos2(vis.left() + 8.0_f32, top),
            egui::pos2(
                (vis.right() - 16.0_f32).max(vis.left() + 80.0_f32),
                (top + pill_h).min(vis.bottom()),
            ),
        );

        let base_bg = if show_toc {
            p.panel
                .lerp_to_gamma(p.accent, if dark { 0.24_f32 } else { 0.14_f32 })
        } else {
            p.panel
        };
        let fill = Color32::from_rgba_unmultiplied(
            base_bg.r(),
            base_bg.g(),
            base_bg.b(),
            if dark { 228 } else { 238 },
        );
        let stroke = if show_toc {
            Stroke::new(0.9_f32, p.accent.gamma_multiply(0.55_f32))
        } else {
            Stroke::new(0.85_f32, p.border)
        };
        let ink = if show_toc {
            p.ink_on(p.accent, fill)
        } else {
            p.ink_on(p.text, fill)
        };

        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((&self.id_salt, "floating-outline-pill"))
                .max_rect(pill_rect)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        child.spacing_mut().interact_size.y = pill_h;
        child.spacing_mut().button_padding = egui::vec2(9.0_f32, 2.0_f32);
        let resp = child
            .add(
                egui::Button::new(
                    RichText::new(format!("Outline ({})", self.headings.len()))
                        .size(11.5_f32)
                        .color(ink),
                )
                .fill(fill)
                .stroke(stroke)
                .corner_radius(egui::CornerRadius::same(12))
                .min_size(egui::vec2(0.0_f32, pill_h))
                .wrap_mode(egui::TextWrapMode::Extend),
            )
            .on_hover_text(if show_toc {
                "Hide heading outline"
            } else {
                "Show heading outline"
            });
        (resp.clicked(), Some(resp.rect))
    }

    fn render_toc_overlay_card(
        &mut self,
        ui: &mut Ui,
        plate_rect: Rect,
        pill_rect: Option<Rect>,
        p: theme::Palette,
        dark: bool,
    ) {
        let vis = plate_rect.intersect(ui.clip_rect());
        if vis.width() < 160.0_f32 || vis.height() < 80.0_f32 {
            return;
        }
        let card_w = 248.0_f32.min((vis.width() - 24.0_f32).max(140.0_f32));
        let card_scroll_h = (vis.height() - 84.0_f32).clamp(64.0_f32, 320.0_f32);
        let card_pos = egui::pos2(
            (vis.right() - 16.0_f32 - card_w).max(vis.left() + 8.0_f32),
            vis.top() + 36.0_f32,
        );
        let card_bg = Color32::from_rgba_unmultiplied(
            p.panel.r(),
            p.panel.g(),
            p.panel.b(),
            if dark { 246 } else { 250 },
        );

        let had_heading_before = self.pending_scroll_heading;
        let mut close_overlay = false;
        let area_resp = egui::Area::new(egui::Id::new((&self.id_salt, "toc-overlay-card")))
            .order(egui::Order::Foreground)
            .fixed_pos(card_pos)
            .movable(false)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                let card = egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .shadow(p.elevated_shadow())
                    .show(ui, |ui| {
                        ui.set_width((card_w - 22.0_f32).max(120.0_f32));
                        egui::Sides::new().height(20.0_f32).show(
                            ui,
                            |ui| {
                                ui.label(design::caption("Outline", p.muted));
                            },
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(12.5_f32).color(p.muted),
                                        )
                                        .frame(false)
                                        .min_size(egui::vec2(18.0_f32, 18.0_f32)),
                                    )
                                    .on_hover_text("Close outline")
                                    .clicked()
                                {
                                    close_overlay = true;
                                }
                            },
                        );
                        ui.add_space(4.0_f32);
                        let toc_id = egui::Id::new((&self.id_salt, "toc-overlay-scroll"));
                        egui::ScrollArea::vertical()
                            .id_salt(toc_id)
                            .max_height(card_scroll_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                self.render_outline_entries(ui, p);
                            });
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    card.response.rect,
                    8.0_f32,
                    None,
                    p,
                    dark,
                );
                card.response.rect
            });

        let card_rect = area_resp.inner;
        let clicked_heading = self.pending_scroll_heading != had_heading_before;
        let pressed_escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let clicked_outside = ui.input(|i| {
            if !i.pointer.primary_pressed() {
                return false;
            }
            let Some(pos) = i.pointer.interact_pos() else {
                return false;
            };
            !card_rect.contains(pos) && !pill_rect.is_some_and(|r| r.contains(pos))
        });

        if close_overlay || clicked_heading || pressed_escape || clicked_outside {
            self.toc_override = Some(false);
        }
    }
}

impl RenderedView for MarkdownDocView {
    fn renderer_id(&self) -> &str {
        "builtin.markdown"
    }

    fn label(&self) -> &str {
        "Document"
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
            ViewCommand::Copy => ctx.copy_text(self.text.clone()),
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
        } else if self.match_count == 0 {
            Some((0, 0))
        } else {
            Some((self.active_match.saturating_add(1), self.match_count))
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mins = (self.word_count / 200).max(1);
        let mut chips = vec![
            MetadataChip::tinted("MARKDOWN", theme::ACCENT),
            MetadataChip::plain(format!(
                "{} words · {mins} min read",
                format_usize(self.word_count)
            )),
        ];
        if !self.headings.is_empty() {
            chips.push(MetadataChip::plain(format!(
                "{} {}",
                self.headings.len(),
                if self.headings.len() == 1 {
                    "section"
                } else {
                    "sections"
                }
            )));
        }
        if self.truncated {
            chips.push(MetadataChip::tinted(
                "Truncated preview",
                Color32::from_rgb(232, 178, 94),
            ));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        let avail_w = ui.available_width().max(180.0_f32);
        let avail_h = ui.available_height().max(120.0_f32);
        let wide_rail = avail_w >= 980.0_f32;
        let has_headings = !self.headings.is_empty();
        let show_toc = has_headings
            && self
                .toc_override
                .unwrap_or(wide_rail && self.headings.len() >= 2);

        let mut close_rail = false;
        let plate_rect = if show_toc && wide_rail {
            let toc_w = 216.0_f32;
            let mut inner_plate_rect = ui.available_rect_before_wrap();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(toc_w, avail_h),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(toc_w);
                        let card = egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width((toc_w - 22.0_f32).max(60.0_f32));
                                egui::Sides::new().height(20.0_f32).show(
                                    ui,
                                    |ui| {
                                        ui.label(design::caption("Outline", p.muted));
                                    },
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(12.5_f32)
                                                        .color(p.muted),
                                                )
                                                .frame(false)
                                                .min_size(egui::vec2(18.0_f32, 18.0_f32)),
                                            )
                                            .on_hover_text("Hide outline rail")
                                            .clicked()
                                        {
                                            close_rail = true;
                                        }
                                    },
                                );
                                ui.add_space(4.0_f32);
                                let toc_id = egui::Id::new((&self.id_salt, "toc-side"));
                                egui::ScrollArea::vertical()
                                    .id_salt(toc_id)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        self.render_outline_entries(ui, p);
                                    });
                            });
                        design::specimen_card_chrome(
                            ui.painter(),
                            card.response.rect,
                            6.0_f32,
                            None,
                            p,
                            dark,
                        );
                    },
                );
                ui.add_space(6.0_f32);
                let body_w = ui.available_width().max(200.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(body_w, avail_h),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(body_w);
                        inner_plate_rect = self.render_reading_plate(ui, p, dark);
                    },
                );
            });
            inner_plate_rect
        } else {
            self.render_reading_plate(ui, p, dark)
        };

        if close_rail {
            self.toc_override = Some(false);
        }

        if has_headings {
            let (pill_clicked, pill_rect) =
                self.render_floating_outline_pill(ui, plate_rect, show_toc, p, dark);
            if pill_clicked {
                self.toc_override = Some(!show_toc);
            } else if show_toc && !wide_rail {
                self.render_toc_overlay_card(ui, plate_rect, pill_rect, p, dark);
            }
        }
    }
}

/// Primary rich Markdown document renderer (`builtin.markdown`).
pub struct MarkdownDocRenderer {
    descriptor: RendererDescriptor,
}

impl MarkdownDocRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.markdown",
                "Document",
                RendererGroup::Primary,
                90,
                Some(MAX_MARKDOWN_BYTES),
                true,
                "Rich Markdown document with outline, callouts, tables, and math",
            ),
        }
    }
}

impl Default for MarkdownDocRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for MarkdownDocRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let ext = probe.ext.to_ascii_lowercase();
        let fmt = probe.format_id.to_ascii_lowercase();
        if matches!(ext.as_str(), "md" | "markdown" | "mdown" | "mkd" | "mkdn")
            || matches!(fmt.as_str(), "md" | "markdown" | "mdown")
            || probe.declared_mime.eq_ignore_ascii_case("text/markdown")
            || probe.declared_mime.eq_ignore_ascii_case("text/x-markdown")
        {
            Some(90)
        } else {
            None
        }
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        Ok(Box::new(MarkdownDocView::from_input(input)?))
    }
}

/// Universal Syntect + domain-fallback syntax-highlighted Source renderer (`builtin.code`).
pub struct CodeRenderer {
    descriptor: RendererDescriptor,
}

impl CodeRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.code",
                "Source",
                RendererGroup::Source,
                80,
                Some(MAX_CODE_BYTES),
                true,
                "Syntax-highlighted source view with virtualized line scrolling and search",
            ),
        }
    }
}

impl Default for CodeRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for CodeRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        let ext = probe.ext.to_ascii_lowercase();
        let fmt = probe.format_id.to_ascii_lowercase();
        if is_specialized_text_format(&ext, &fmt) {
            return Some(45);
        }
        if is_pure_source_file(&ext, &probe.filename) {
            return Some(80);
        }
        Some(45)
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        Ok(Box::new(SyntectCodeView::from_input(input)?))
    }
}

/// Register both `MarkdownDocRenderer` (priority 90) and `CodeRenderer` (80 source / 45 text).
pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(MarkdownDocRenderer::new()));
    reg.register(Arc::new(CodeRenderer::new()));
}

fn is_specialized_text_format(ext: &str, format_id: &str) -> bool {
    matches!(
        format_id,
        "md" | "markdown"
            | "mdown"
            | "diff"
            | "patch"
            | "unified-diff"
            | "json"
            | "jsonl"
            | "yaml"
            | "yml"
            | "toml"
            | "csv"
            | "tsv"
            | "svg"
            | "xml"
            | "html"
            | "ipynb"
            | "dot"
            | "graphviz"
            | "mermaid"
            | "plantuml"
            | "kicad_pcb"
            | "kicad_sch"
            | "kicad_mod"
            | "kicad_sym"
            | "kicad_pro"
            | "kicad_wks"
            | "spice"
            | "cir"
            | "sp"
            | "ckt"
            | "gerber"
            | "excellon"
    ) || matches!(
        ext,
        "md" | "markdown"
            | "mdown"
            | "mkd"
            | "mkdn"
            | "diff"
            | "patch"
            | "rej"
            | "json"
            | "jsonl"
            | "ndjson"
            | "geojson"
            | "yaml"
            | "yml"
            | "toml"
            | "svg"
            | "xml"
            | "html"
            | "htm"
            | "xhtml"
            | "csv"
            | "tsv"
            | "ipynb"
            | "dot"
            | "gv"
            | "mmd"
            | "mermaid"
            | "puml"
            | "plantuml"
            | "kicad_pcb"
            | "kicad_sch"
            | "kicad_pro"
            | "kicad_mod"
            | "kicad_sym"
            | "kicad_wks"
            | "spice"
            | "cir"
            | "sp"
            | "ckt"
            | "gbr"
            | "ger"
            | "gerber"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gtp"
            | "gbp"
            | "gko"
            | "gml"
            | "gm1"
            | "gm2"
            | "gm3"
            | "drl"
            | "xln"
            | "exc"
            | "vcd"
    )
}

fn is_pure_source_file(ext: &str, filename: &str) -> bool {
    if matches!(
        ext,
        "rs" | "py"
            | "pyi"
            | "pyw"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hh"
            | "hpp"
            | "hxx"
            | "ino"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "scala"
            | "cs"
            | "fs"
            | "swift"
            | "m"
            | "mm"
            | "rb"
            | "php"
            | "pl"
            | "pm"
            | "lua"
            | "r"
            | "jl"
            | "hs"
            | "ml"
            | "mli"
            | "ex"
            | "exs"
            | "erl"
            | "clj"
            | "cljs"
            | "lisp"
            | "scm"
            | "el"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "sql"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "env"
            | "zig"
            | "nim"
            | "d"
            | "dart"
            | "groovy"
            | "gradle"
            | "cmake"
            | "mk"
            | "makefile"
            | "dockerfile"
            | "nix"
            | "tf"
            | "hcl"
            | "proto"
            | "graphql"
            | "gql"
            | "glsl"
            | "wgsl"
            | "hlsl"
            | "metal"
            | "cu"
            | "cuh"
            | "asm"
            | "s"
            | "ld"
            | "v"
            | "sv"
            | "vh"
            | "svh"
            | "vhd"
            | "vhdl"
            | "cir"
            | "sp"
            | "spice"
            | "net"
            | "tex"
            | "latex"
            | "sty"
            | "cls"
            | "bib"
            | "awk"
            | "sed"
            | "vim"
            | "log"
            | "logs"
    ) {
        return true;
    }
    let leaf = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    matches!(
        leaf.to_ascii_lowercase().as_str(),
        "makefile"
            | "gnumakefile"
            | "dockerfile"
            | "cmakelists.txt"
            | "justfile"
            | "vagrantfile"
            | "rakefile"
            | "gemfile"
            | "cargo.lock"
            | ".bashrc"
            | ".zshrc"
            | ".profile"
            | ".gitignore"
            | ".env"
    )
}

fn resolve_backend(
    language_hint: &str,
    filename: &str,
    first_line: &str,
) -> (HighlightBackend, String) {
    let mut token = language_hint.trim().to_ascii_lowercase();
    let leaf = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let leaf_lower = leaf.to_ascii_lowercase();
    if token.is_empty() {
        token = Path::new(leaf)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
    }
    if token.is_empty() {
        token = match leaf_lower.as_str() {
            "makefile" | "gnumakefile" => "makefile".into(),
            "dockerfile" => "dockerfile".into(),
            "cmakelists.txt" => "cmake".into(),
            "cargo.lock" => "toml".into(),
            "rakefile" | "gemfile" | "vagrantfile" => "rb".into(),
            ".bashrc" | ".zshrc" | ".profile" | ".env" => "sh".into(),
            _ => String::new(),
        };
    }

    // Dedicated domain highlighters for engineering / EDA / log formats
    match token.as_str() {
        "v" | "vh" | "verilog" => {
            return (HighlightBackend::Fallback(FallbackKind::HdlVerilog), "VERILOG".into());
        }
        "sv" | "svh" | "systemverilog" => {
            return (
                HighlightBackend::Fallback(FallbackKind::HdlVerilog),
                "SYSTEMVERILOG".into(),
            );
        }
        "vhd" | "vhdl" => {
            return (HighlightBackend::Fallback(FallbackKind::HdlVhdl), "VHDL".into());
        }
        "cir" | "sp" | "spice" | "net" | "scs" => {
            return (HighlightBackend::Fallback(FallbackKind::Spice), "SPICE".into());
        }
        "drl" | "xln" | "exc" => {
            return (HighlightBackend::Fallback(FallbackKind::Gerber), "EXCELLON".into());
        }
        "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gko" | "gml" | "gm1"
        | "gm2" | "gm3" | "gbr" | "ger" | "gerber" => {
            return (HighlightBackend::Fallback(FallbackKind::Gerber), "GERBER".into());
        }
        "kicad_pcb" | "kicad_sch" | "kicad_mod" | "kicad_sym" | "kicad_wks" | "kicad_dru"
        | "kicad_prl" => {
            return (
                HighlightBackend::Fallback(FallbackKind::KicadSExpr),
                document::language_label(&token),
            );
        }
        "log" | "logs" | "out" | "err" => {
            return (HighlightBackend::Fallback(FallbackKind::Log), "LOG".into());
        }
        _ => {}
    }

    let ps = &syntect_settings().ps;
    let try_syntect = |cand: &str| -> Option<String> {
        let syn = ps
            .find_syntax_by_token(cand)
            .or_else(|| ps.find_syntax_by_name(cand))?;
        if syn.name == "Plain Text" {
            None
        } else {
            Some(syn.name.clone())
        }
    };

    let candidates: Vec<&str> = match token.as_str() {
        "ts" | "mts" | "cts" | "typescript" => vec!["ts", "typescript", "js"],
        "tsx" | "jsx" => vec!["tsx", "jsx", "js"],
        "mjs" | "cjs" => vec!["js"],
        "jsonl" | "ndjson" | "geojson" | "ipynb" | "kicad_pro" | "jsonc" => vec!["json"],
        "yml" => vec!["yaml"],
        "bash" | "zsh" | "fish" | "ksh" | "sh" | "shell" => vec!["sh", "bash"],
        "h" => vec!["h", "c", "cpp"],
        "hh" | "hpp" | "hxx" | "cc" | "cxx" | "ino" => vec!["cpp", "c"],
        "md" | "markdown" | "mdown" | "mkd" | "mkdn" => vec!["md"],
        "tex" | "latex" | "sty" | "cls" | "bib" => vec!["tex"],
        "htm" | "xhtml" => vec!["html"],
        "svg" | "xaml" | "plist" | "csproj" | "pom" => vec!["xml"],
        "scss" | "sass" | "less" => vec![token.as_str(), "css"],
        "patch" | "rej" => vec!["diff"],
        "pyi" | "pyw" => vec!["py"],
        "dockerfile" => vec!["dockerfile", "sh"],
        "makefile" | "mk" => vec!["Makefile", "makefile"],
        "" => Vec::new(),
        other => vec![other],
    };

    for cand in candidates {
        if let Some(name) = try_syntect(cand) {
            let label = if token.is_empty() {
                document::language_label(&name)
            } else {
                document::language_label(&token)
            };
            return (HighlightBackend::Syntect(name), label);
        }
    }

    if matches!(
        token.as_str(),
        "toml" | "ini" | "cfg" | "conf" | "env" | "properties"
    ) {
        return (
            HighlightBackend::Fallback(FallbackKind::TomlIni),
            document::language_label(&token),
        );
    }
    if matches!(
        token.as_str(),
        "zig" | "wgsl" | "glsl" | "vert" | "frag" | "hlsl" | "metal" | "cu" | "cuh"
    ) {
        return (
            HighlightBackend::Fallback(FallbackKind::CStyle),
            document::language_label(&token),
        );
    }

    if !first_line.is_empty() {
        if let Some(syn) = ps.find_syntax_by_first_line(first_line) {
            if syn.name != "Plain Text" {
                let label = if token.is_empty() {
                    document::language_label(&syn.name)
                } else {
                    document::language_label(&token)
                };
                return (HighlightBackend::Syntect(syn.name.clone()), label);
            }
        }
        if looks_like_log_line(first_line) {
            return (HighlightBackend::Fallback(FallbackKind::Log), "LOG".into());
        }
    }

    let label = if token.is_empty() {
        "TEXT".to_owned()
    } else {
        document::language_label(&token)
    };
    (HighlightBackend::Fallback(FallbackKind::Plain), label)
}

fn looks_like_log_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let has_iso = trimmed.len() >= 19
        && trimmed.as_bytes()[4] == b'-'
        && trimmed.as_bytes()[7] == b'-'
        && matches!(trimmed.as_bytes()[10], b'T' | b' ');
    let has_level = trimmed.contains(" ERROR ")
        || trimmed.contains(" WARN ")
        || trimmed.contains(" INFO ")
        || trimmed.contains("[ERROR]")
        || trimmed.contains("[WARN]")
        || trimmed.contains("[INFO]");
    has_iso || has_level
}

fn index_lines(text: &str) -> (Vec<Range<usize>>, usize) {
    let mut lines = Vec::new();
    let mut max_cols = 0_usize;
    let bytes = text.as_bytes();
    let mut start = 0_usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            let end = if i > start && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            max_cols = max_cols.max(line_display_cols(&text[start..end]));
            lines.push(start..end);
            start = i + 1;
        }
    }
    if start < text.len() || lines.is_empty() {
        let end = if text.len() > start && bytes[text.len() - 1] == b'\r' {
            text.len() - 1
        } else {
            text.len()
        };
        max_cols = max_cols.max(line_display_cols(&text[start..end]));
        lines.push(start..end);
    }
    (lines, max_cols)
}

fn line_display_cols(line: &str) -> usize {
    let mut cols = 0_usize;
    for ch in line.chars().take(MAX_DISPLAY_LINE_BYTES) {
        cols += if ch == '\t' { 4 } else { 1 };
    }
    cols
}

fn split_wrapped_line(line: &str, max_cols: usize) -> Vec<Range<usize>> {
    let limit = max_cols.max(16);
    let mut out = Vec::new();
    let mut seg_start = 0_usize;
    let mut cols = 0_usize;
    let mut last_space_after: Option<usize> = None;
    let mut last_space_cols = 0_usize;

    for (byte_idx, ch) in line.char_indices() {
        let w = if ch == '\t' {
            4
        } else if ch.is_ascii() {
            1
        } else {
            2
        };
        if cols + w > limit && byte_idx > seg_start {
            let split_at = match last_space_after {
                Some(sp) if sp > seg_start && cols.saturating_sub(last_space_cols) <= 14 => sp,
                _ => byte_idx,
            };
            out.push(seg_start..split_at);
            seg_start = split_at;
            cols = line[seg_start..byte_idx]
                .chars()
                .map(|c| {
                    if c == '\t' {
                        4
                    } else if c.is_ascii() {
                        1
                    } else {
                        2
                    }
                })
                .sum();
            last_space_after = None;
            last_space_cols = 0;
        }
        cols += w;
        if ch.is_ascii_whitespace() {
            last_space_after = Some(byte_idx + ch.len_utf8());
            last_space_cols = cols;
        }
    }
    if seg_start < line.len() || out.is_empty() {
        out.push(seg_start..line.len());
    }
    out
}

fn clamp_char_boundary(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn extract_single_line_spans(
    job: &egui::text::LayoutJob,
    cap: usize,
    p: theme::Palette,
) -> Vec<StyledSpan> {
    let mut spans = Vec::with_capacity(job.sections.len());
    for sec in &job.sections {
        let a = sec.byte_range.start.min(cap);
        let b = sec.byte_range.end.min(cap);
        if a < b {
            spans.push(StyledSpan {
                range: a..b,
                color: p.ink_on(sec.format.color, p.field),
                italics: sec.format.italics,
            });
        }
    }
    spans
}

/// Calibrated warm highlight backgrounds & WCAG-AA inks matching Workspace Find's
/// Dark & Paper Light contrast for both `CodeView` and `MarkdownDocView`.
fn find_highlight_colors(p: theme::Palette, dark: bool, is_active: bool) -> (Color32, Color32) {
    let bg = if dark {
        if is_active {
            Color32::from_rgb(236, 182, 86)
        } else {
            Color32::from_rgb(112, 84, 42)
        }
    } else if is_active {
        Color32::from_rgb(245, 194, 78)
    } else {
        Color32::from_rgb(248, 224, 152)
    };
    let fg = if is_active {
        p.ink_on(Color32::from_rgb(20, 19, 16), bg)
    } else if dark {
        p.ink_on(Color32::from_rgb(255, 249, 238), bg)
    } else {
        p.ink_on(p.text, bg)
    };
    (bg, fg)
}

#[allow(clippy::too_many_arguments)]
fn recolor_markdown_find_job(
    job: &egui::text::LayoutJob,
    query: &str,
    doc_active_bg: Color32,
    doc_inactive_bg: Color32,
    active_bg: Color32,
    active_fg: Color32,
    inactive_bg: Color32,
    inactive_fg: Color32,
) -> Option<(egui::text::LayoutJob, Vec<Range<usize>>)> {
    if job.text.is_empty() || query.is_empty() {
        return None;
    }
    let mut has_doc_marks = false;
    let mut active_ranges: Vec<Range<usize>> = Vec::new();
    for sec in &job.sections {
        if sec.format.background == doc_active_bg {
            has_doc_marks = true;
            if sec.byte_range.start < sec.byte_range.end {
                active_ranges.push(sec.byte_range.clone());
            }
        } else if sec.format.background == doc_inactive_bg {
            has_doc_marks = true;
        }
    }

    // Only run full-galley text scan on prose/headings/lists/tables/code blocks
    // (skip single-line chrome labels such as `Copy`, `Wrap`, or gutter line numbers).
    let eligible_for_text_scan = has_doc_marks
        || job.wrap.max_width.is_finite()
        || job.sections.len() > 1
        || job.text.contains('\n');
    if !eligible_for_text_scan {
        return None;
    }

    let matches = find_matches_ci(&job.text, query);
    if !has_doc_marks && matches.is_empty() {
        return None;
    }

    let text_len = job.text.len();
    let mut new_sections: Vec<egui::text::LayoutSection> =
        Vec::with_capacity(job.sections.len() + matches.len() * 2);
    for sec in &job.sections {
        let s0 = sec.byte_range.start.min(text_len);
        let s1 = sec.byte_range.end.min(text_len);
        if s0 >= s1 {
            new_sections.push(sec.clone());
            continue;
        }
        if sec.format.background == doc_active_bg {
            let mut updated = sec.clone();
            updated.format.background = active_bg;
            updated.format.color = active_fg;
            updated.format.expand_bg = updated.format.expand_bg.max(2.0_f32);
            new_sections.push(updated);
            continue;
        }
        if sec.format.background == doc_inactive_bg {
            let mut updated = sec.clone();
            updated.format.background = inactive_bg;
            updated.format.color = inactive_fg;
            updated.format.expand_bg = updated.format.expand_bg.max(1.75_f32);
            new_sections.push(updated);
            continue;
        }

        let mut cur = s0;
        let mut first_piece = true;
        for &(m0, m1) in &matches {
            if m1 <= cur {
                continue;
            }
            if m0 >= s1 {
                break;
            }
            let ov0 = m0.max(cur);
            let ov1 = m1.min(s1);
            if ov0 > cur {
                new_sections.push(egui::text::LayoutSection {
                    leading_space: if first_piece { sec.leading_space } else { 0.0_f32 },
                    byte_range: cur..ov0,
                    format: sec.format.clone(),
                });
                first_piece = false;
            }
            if ov1 > ov0 {
                let is_active = active_ranges.iter().any(|ar| ov0 < ar.end && ov1 > ar.start);
                let mut hl_fmt = sec.format.clone();
                hl_fmt.background = if is_active { active_bg } else { inactive_bg };
                hl_fmt.color = if is_active { active_fg } else { inactive_fg };
                hl_fmt.expand_bg = hl_fmt
                    .expand_bg
                    .max(if is_active { 2.0_f32 } else { 1.75_f32 });
                new_sections.push(egui::text::LayoutSection {
                    leading_space: if first_piece { sec.leading_space } else { 0.0_f32 },
                    byte_range: ov0..ov1,
                    format: hl_fmt,
                });
                first_piece = false;
            }
            cur = ov1;
        }
        if cur < s1 {
            new_sections.push(egui::text::LayoutSection {
                leading_space: if first_piece { sec.leading_space } else { 0.0_f32 },
                byte_range: cur..s1,
                format: sec.format.clone(),
            });
        }
    }

    let mut new_job = job.clone();
    new_job.sections = new_sections;
    Some((new_job, active_ranges))
}

fn galley_byte_range_rects(
    galley: &egui::Galley,
    galley_pos: egui::Pos2,
    byte_range: Range<usize>,
) -> Vec<Rect> {
    let text = galley.job.text.as_str();
    if byte_range.start >= byte_range.end
        || byte_range.end > text.len()
        || !text.is_char_boundary(byte_range.start)
        || !text.is_char_boundary(byte_range.end)
    {
        return Vec::new();
    }
    let char_start = text[..byte_range.start].chars().count();
    let char_end = char_start + text[byte_range.start..byte_range.end].chars().count();
    let mut rects = Vec::new();
    let mut cur_char = 0_usize;
    for placed in &galley.rows {
        let row_len = placed.glyphs.len();
        let row_start = cur_char;
        let row_end = cur_char + row_len;
        let ov0 = char_start.max(row_start);
        let ov1 = char_end.min(row_end);
        if ov0 < ov1 {
            let offset = galley_pos.to_vec2() + placed.pos.to_vec2();
            let mut r = Rect::NOTHING;
            for g in &placed.glyphs[(ov0 - row_start)..(ov1 - row_start)] {
                r = r.union(g.logical_rect().translate(offset));
            }
            if r.is_positive() {
                rects.push(r.expand(2.0_f32));
            }
        }
        cur_char = row_end + usize::from(placed.ends_with_newline);
        if cur_char >= char_end {
            break;
        }
    }
    rects
}

pub(crate) fn upgrade_markdown_find_highlights(
    ui: &Ui,
    layer_id: egui::LayerId,
    start_idx: egui::layers::ShapeIdx,
    end_idx: egui::layers::ShapeIdx,
    query: &str,
    p: theme::Palette,
    dark: bool,
) {
    if query.is_empty() || end_idx.0 <= start_idx.0 + 1 {
        return;
    }
    let doc_active_bg = p.amber;
    let doc_inactive_bg = p
        .amber
        .gamma_multiply(if dark { 0.30_f32 } else { 0.34_f32 });
    let (active_bg, active_fg) = find_highlight_colors(p, dark, true);
    let (inactive_bg, inactive_fg) = find_highlight_colors(p, dark, false);

    struct PendingGalley {
        shape_idx: egui::layers::ShapeIdx,
        pos: egui::Pos2,
        clip_rect: Rect,
        job: egui::text::LayoutJob,
        active_ranges: Vec<Range<usize>>,
    }

    // Pass 1 (read-only graphics lock): collect visible rendered Markdown text galleys
    // containing matches and upgrade their highlight backgrounds & contrast.
    let pending: Vec<PendingGalley> = ui.ctx().graphics(|g| {
        let Some(list) = g.get(layer_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let first = start_idx.0 + 1;
        let count = end_idx.0.saturating_sub(first);
        for (shape_i, clipped) in list.all_entries().enumerate().skip(first).take(count) {
            let egui::Shape::Text(ts) = &clipped.shape else {
                continue;
            };
            if let Some((new_job, active_ranges)) = recolor_markdown_find_job(
                ts.galley.job.as_ref(),
                query,
                doc_active_bg,
                doc_inactive_bg,
                active_bg,
                active_fg,
                inactive_bg,
                inactive_fg,
            ) {
                out.push(PendingGalley {
                    shape_idx: egui::layers::ShapeIdx(shape_i),
                    pos: ts.pos,
                    clip_rect: clipped.clip_rect,
                    job: new_job,
                    active_ranges,
                });
            }
        }
        out
    });

    if pending.is_empty() {
        return;
    }

    // Pass 2 (fonts lock only): re-shape matching visible galleys with identical wrap/layout metrics.
    let mut shaped: Vec<(egui::layers::ShapeIdx, Arc<egui::Galley>)> =
        Vec::with_capacity(pending.len());
    let mut active_rings: Vec<(Rect, Rect)> = Vec::new();
    ui.fonts_mut(|fonts| {
        for item in pending {
            let new_galley = fonts.layout_job(item.job);
            for range in item.active_ranges {
                for rect in galley_byte_range_rects(&new_galley, item.pos, range) {
                    active_rings.push((item.clip_rect, rect));
                }
            }
            shaped.push((item.shape_idx, new_galley));
        }
    });

    // Pass 3 (write graphics lock): install upgraded galleys in-place without layout shift.
    ui.ctx().graphics_mut(|g| {
        if let Some(list) = g.get_mut(layer_id) {
            for (shape_idx, new_galley) in shaped {
                list.mutate_shape(shape_idx, |clipped| {
                    if let egui::Shape::Text(ts) = &mut clipped.shape {
                        ts.galley = new_galley;
                    }
                });
            }
        }
    });

    // Paint a subtle crisp warm outline around the active match (`1/N`) for instant visual focus.
    if !active_rings.is_empty() {
        let ring_col = if dark {
            Color32::from_rgb(255, 224, 148)
        } else {
            Color32::from_rgb(176, 108, 16)
        };
        for (clip_rect, ring_rect) in active_rings {
            ui.painter().with_clip_rect(clip_rect).rect_stroke(
                ring_rect,
                egui::CornerRadius::same(3),
                Stroke::new(1.25_f32, ring_col),
                egui::StrokeKind::Outside,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_segment_with_matches(
    job: &mut egui::text::LayoutJob,
    line: &str,
    seg: Range<usize>,
    color: Color32,
    italics: bool,
    font_id: &FontId,
    line_matches: &[SearchMatch],
    first_match_global_idx: usize,
    active_match: usize,
    p: theme::Palette,
    dark: bool,
) {
    if seg.start >= seg.end {
        return;
    }
    let make_plain = || egui::TextFormat {
        font_id: font_id.clone(),
        color,
        italics,
        ..Default::default()
    };
    if line_matches.is_empty() {
        job.append(&line[seg], 0.0_f32, make_plain());
        return;
    }

    let mut cur = seg.start;
    for (local_i, m) in line_matches.iter().enumerate() {
        if m.end <= cur {
            continue;
        }
        if m.start >= seg.end {
            break;
        }
        let ov_start = m.start.max(cur);
        let ov_end = m.end.min(seg.end);
        if ov_start > cur {
            job.append(&line[cur..ov_start], 0.0_f32, make_plain());
        }
        let global_idx = first_match_global_idx + local_i;
        let is_active = global_idx == active_match;
        let (bg, fg) = find_highlight_colors(p, dark, is_active);
        job.append(
            &line[ov_start..ov_end],
            0.0_f32,
            egui::TextFormat {
                font_id: font_id.clone(),
                color: fg,
                italics,
                background: bg,
                expand_bg: if is_active { 1.5_f32 } else { 1.25_f32 },
                ..Default::default()
            },
        );
        cur = ov_end;
    }
    if cur < seg.end {
        job.append(&line[cur..seg.end], 0.0_f32, make_plain());
    }
}

#[derive(Clone, Copy)]
struct FallbackPalette {
    plain: Color32,
    comment: Color32,
    keyword: Color32,
    string: Color32,
    number: Color32,
    type_or_key: Color32,
    punct: Color32,
    error: Color32,
}

impl FallbackPalette {
    fn new(p: theme::Palette, dark: bool) -> Self {
        let bg = p.field;
        let blue = if dark {
            Color32::from_rgb(132, 186, 240)
        } else {
            theme::BLUE
        };
        let coral = Color32::from_rgb(228, 108, 102);
        Self {
            plain: p.ink_on(p.text, bg),
            comment: p.ink_on(p.muted, bg),
            keyword: p.ink_on(p.accent, bg),
            string: p.ink_on(theme::GREEN, bg),
            number: p.ink_on(p.amber, bg),
            type_or_key: p.ink_on(blue, bg),
            punct: p.ink_on(
                p.muted
                    .lerp_to_gamma(p.text, if dark { 0.30_f32 } else { 0.25_f32 }),
                bg,
            ),
            error: p.ink_on(coral, bg),
        }
    }
}

fn highlight_fallback_line(
    line: &str,
    kind: FallbackKind,
    pal: FallbackPalette,
) -> Vec<StyledSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    match kind {
        FallbackKind::Plain => vec![StyledSpan {
            range: 0..line.len(),
            color: pal.plain,
            italics: false,
        }],
        FallbackKind::Log => highlight_log_line(line, pal),
        FallbackKind::Gerber => highlight_gerber_line(line, pal),
        FallbackKind::Spice => highlight_spice_line(line, pal),
        FallbackKind::KicadSExpr => highlight_sexpr_line(line, pal),
        FallbackKind::HdlVerilog => highlight_verilog_line(line, pal),
        FallbackKind::HdlVhdl => highlight_vhdl_line(line, pal),
        FallbackKind::TomlIni => highlight_toml_line(line, pal),
        FallbackKind::CStyle => highlight_cstyle_line(line, pal),
    }
}

fn push_span(out: &mut Vec<StyledSpan>, range: Range<usize>, color: Color32, italics: bool) {
    if range.start >= range.end {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.range.end == range.start && last.color == color && last.italics == italics {
            last.range.end = range.end;
            return;
        }
    }
    out.push(StyledSpan {
        range,
        color,
        italics,
    });
}

fn step_utf8(s: &str, i: usize) -> usize {
    let b = s.as_bytes()[i];
    if b < 128 {
        i + 1
    } else {
        i + s[i..].chars().next().map_or(1, char::len_utf8)
    }
}

fn scan_string_lit(line: &str, start: usize, quote: u8) -> usize {
    let bytes = line.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i = step_utf8(line, i + 1);
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i = step_utf8(line, i);
    }
    bytes.len()
}

fn scan_num(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    if bytes[i] == b'0'
        && matches!(
            bytes.get(i + 1).copied(),
            Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        )
    {
        i += 2;
        while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
        return i;
    }
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if matches!(bytes.get(i).copied(), Some(b'e' | b'E')) {
        let mut exp = i + 1;
        if matches!(bytes.get(exp).copied(), Some(b'+' | b'-')) {
            exp += 1;
        }
        let d0 = exp;
        while exp < bytes.len() && (bytes[exp].is_ascii_digit() || bytes[exp] == b'_') {
            exp += 1;
        }
        if exp > d0 {
            i = exp;
        }
    }
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i
}

fn highlight_verilog_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i = step_utf8(line, i);
            }
            push_span(&mut out, start..i, pal.comment, true);
            continue;
        }
        if b == b'"' {
            let end = scan_string_lit(line, i, b'"');
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            continue;
        }
        if b == b'`' || b == b'$' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            push_span(&mut out, start..i, pal.type_or_key, false);
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'\''
                && bytes
                    .get(i + 1)
                    .is_some_and(|c| matches!(c, b'b' | b'B' | b'h' | b'H' | b'd' | b'D' | b'o' | b'O' | b'0' | b'1' | b'x' | b'X' | b'z' | b'Z')))
        {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'\'' | b'.'))
            {
                i += 1;
            }
            push_span(&mut out, start..i, pal.number, false);
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let w = &line[start..i];
            let color = if matches!(
                w,
                "module"
                    | "endmodule"
                    | "input"
                    | "output"
                    | "inout"
                    | "wire"
                    | "reg"
                    | "logic"
                    | "bit"
                    | "byte"
                    | "int"
                    | "integer"
                    | "real"
                    | "parameter"
                    | "localparam"
                    | "assign"
                    | "always"
                    | "always_ff"
                    | "always_comb"
                    | "always_latch"
                    | "initial"
                    | "begin"
                    | "end"
                    | "if"
                    | "else"
                    | "case"
                    | "casex"
                    | "casez"
                    | "endcase"
                    | "default"
                    | "for"
                    | "while"
                    | "repeat"
                    | "forever"
                    | "generate"
                    | "endgenerate"
                    | "genvar"
                    | "posedge"
                    | "negedge"
                    | "interface"
                    | "endinterface"
                    | "modport"
                    | "package"
                    | "endpackage"
                    | "import"
                    | "export"
                    | "typedef"
                    | "struct"
                    | "packed"
                    | "enum"
                    | "function"
                    | "endfunction"
                    | "task"
                    | "endtask"
                    | "return"
                    | "assert"
                    | "property"
                    | "sequence"
            ) {
                pal.keyword
            } else if w.as_bytes()[0].is_ascii_uppercase() && w.len() >= 2 {
                pal.type_or_key
            } else {
                pal.plain
            };
            push_span(&mut out, start..i, color, false);
            continue;
        }
        let next = step_utf8(line, i);
        let col = if b.is_ascii_whitespace() {
            pal.plain
        } else {
            pal.punct
        };
        push_span(&mut out, i..next, col, false);
        i = next;
    }
    out
}

fn highlight_vhdl_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if b == b'"' {
            let end = scan_string_lit(line, i, b'"');
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            continue;
        }
        if b == b'\''
            && bytes.get(i + 1).is_some_and(|&c| c < 128 && c != b'\'')
            && bytes.get(i + 2) == Some(&b'\'')
        {
            push_span(&mut out, i..(i + 3), pal.string, false);
            i += 3;
            continue;
        }
        if b.is_ascii_digit() {
            let end = scan_num(bytes, i);
            let mut end2 = end;
            if bytes.get(end2) == Some(&b'#') {
                end2 += 1;
                while end2 < len && (bytes[end2].is_ascii_hexdigit() || bytes[end2] == b'_') {
                    end2 += 1;
                }
                if bytes.get(end2) == Some(&b'#') {
                    end2 += 1;
                }
            }
            push_span(&mut out, i..end2, pal.number, false);
            i = end2;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let lower = line[start..i].to_ascii_lowercase();
            let color = if matches!(
                lower.as_str(),
                "entity"
                    | "architecture"
                    | "is"
                    | "of"
                    | "begin"
                    | "end"
                    | "port"
                    | "generic"
                    | "signal"
                    | "variable"
                    | "constant"
                    | "type"
                    | "subtype"
                    | "process"
                    | "if"
                    | "then"
                    | "elsif"
                    | "else"
                    | "case"
                    | "when"
                    | "for"
                    | "loop"
                    | "while"
                    | "generate"
                    | "in"
                    | "out"
                    | "inout"
                    | "buffer"
                    | "downto"
                    | "to"
                    | "library"
                    | "use"
                    | "package"
                    | "body"
                    | "component"
                    | "map"
                    | "others"
                    | "null"
                    | "and"
                    | "or"
                    | "not"
                    | "xor"
                    | "nand"
                    | "nor"
                    | "return"
                    | "function"
                    | "procedure"
                    | "wait"
                    | "until"
                    | "assert"
                    | "report"
            ) {
                pal.keyword
            } else if matches!(
                lower.as_str(),
                "std_logic"
                    | "std_logic_vector"
                    | "std_ulogic"
                    | "unsigned"
                    | "signed"
                    | "integer"
                    | "natural"
                    | "positive"
                    | "boolean"
                    | "real"
                    | "time"
                    | "rising_edge"
                    | "falling_edge"
            ) {
                pal.type_or_key
            } else {
                pal.plain
            };
            push_span(&mut out, start..i, color, false);
            continue;
        }
        let next = step_utf8(line, i);
        let col = if b.is_ascii_whitespace() {
            pal.plain
        } else {
            pal.punct
        };
        push_span(&mut out, i..next, col, false);
        i = next;
    }
    out
}

fn highlight_spice_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('*') || trimmed.starts_with(';') {
        return vec![StyledSpan {
            range: 0..line.len(),
            color: pal.comment,
            italics: true,
        }];
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    let mut first_token = true;
    while i < len {
        let b = bytes[i];
        if b == b';' || (b == b'$' && bytes.get(i + 1) == Some(&b' ')) {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.plain, false);
            continue;
        }
        if b == b'"' || b == b'\'' {
            let end = scan_string_lit(line, i, b);
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            first_token = false;
            continue;
        }
        if first_token && b == b'.' {
            let start = i;
            i += 1;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.keyword, false);
            first_token = false;
            continue;
        }
        if first_token
            && matches!(
                b.to_ascii_uppercase(),
                b'R' | b'C' | b'L' | b'V' | b'I' | b'M' | b'Q' | b'D' | b'J' | b'X' | b'E' | b'G'
                    | b'F' | b'H' | b'B' | b'K' | b'T' | b'U'
            )
        {
            let start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.type_or_key, false);
            first_token = false;
            continue;
        }
        if b.is_ascii_digit()
            || (matches!(b, b'-' | b'+') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            if matches!(b, b'-' | b'+') {
                i += 1;
            }
            let end = scan_num(bytes, i);
            push_span(&mut out, start..end, pal.number, false);
            i = end;
            first_token = false;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.')) {
                i += 1;
            }
            let col = if bytes.get(i) == Some(&b'=') {
                pal.type_or_key
            } else {
                pal.plain
            };
            push_span(&mut out, start..i, col, false);
            first_token = false;
            continue;
        }
        let next = step_utf8(line, i);
        push_span(&mut out, i..next, pal.punct, false);
        i = next;
        first_token = false;
    }
    out
}

fn highlight_gerber_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("G04") || trimmed.starts_with(';') {
        return vec![StyledSpan {
            range: 0..line.len(),
            color: pal.comment,
            italics: true,
        }];
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b == b'%' {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b'%' {
                i = step_utf8(line, i);
            }
            if i < len && bytes[i] == b'%' {
                i += 1;
            }
            push_span(&mut out, start..i, pal.type_or_key, false);
            continue;
        }
        if matches!(b, b'G' | b'M' | b'T') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let start = i;
            i += 1;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.keyword, false);
            continue;
        }
        if b == b'D' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let start = i;
            i += 1;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.string, false);
            continue;
        }
        if matches!(b, b'X' | b'Y' | b'I' | b'J' | b'C')
            && bytes
                .get(i + 1)
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
        {
            let start = i;
            i += 1;
            if matches!(bytes.get(i).copied(), Some(b'-' | b'+')) {
                i += 1;
            }
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            push_span(&mut out, start..i, pal.number, false);
            continue;
        }
        let next = step_utf8(line, i);
        let col = if b == b'*' { pal.punct } else { pal.plain };
        push_span(&mut out, i..next, col, false);
        i = next;
    }
    out
}

fn highlight_sexpr_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    let mut after_open = false;
    while i < len {
        let b = bytes[i];
        if b == b';' {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if b == b'"' {
            let end = scan_string_lit(line, i, b'"');
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            after_open = false;
            continue;
        }
        if b == b'(' || b == b')' {
            after_open = b == b'(';
            push_span(&mut out, i..(i + 1), pal.punct, false);
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.plain, false);
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            if b == b'-' {
                i += 1;
            }
            let end = scan_num(bytes, i);
            push_span(&mut out, start..end, pal.number, false);
            i = end;
            after_open = false;
            continue;
        }
        let start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'(' | b')' | b'"' | b';')
        {
            i = step_utf8(line, i);
        }
        let word = &line[start..i];
        let color = if after_open {
            if matches!(
                word,
                "kicad_pcb"
                    | "kicad_sch"
                    | "footprint"
                    | "symbol"
                    | "module"
                    | "segment"
                    | "via"
                    | "pad"
                    | "zone"
                    | "wire"
                    | "net"
                    | "layers"
                    | "property"
                    | "sheet"
            ) {
                pal.keyword
            } else {
                pal.type_or_key
            }
        } else if matches!(word, "yes" | "no" | "true" | "false" | "hide" | "locked") {
            pal.keyword
        } else {
            pal.plain
        };
        push_span(&mut out, start..i, color, false);
        after_open = false;
    }
    out
}

fn highlight_log_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b == b'"' {
            let end = scan_string_lit(line, i, b'"');
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            continue;
        }
        // Bracketed tags or timestamps like [2026-12-03 12:00:00] or [ERROR]
        if b == b'[' {
            let start = i;
            let mut j = i + 1;
            while j < len && bytes[j] != b']' && j - start < 64 {
                j = step_utf8(line, j);
            }
            if j < len && bytes[j] == b']' {
                let inner = line[(start + 1)..j].trim();
                let color = match inner.to_ascii_uppercase().as_str() {
                    "ERROR" | "ERR" | "FATAL" | "CRIT" | "CRITICAL" | "PANIC" => pal.error,
                    "WARN" | "WARNING" => pal.number,
                    "INFO" | "OK" => pal.string,
                    "DEBUG" | "TRACE" => pal.type_or_key,
                    _ => pal.comment,
                };
                push_span(&mut out, start..(j + 1), color, false);
                i = j + 1;
                continue;
            }
        }
        // ISO timestamp e.g. 2026-12-03T12:04:11.123Z
        if b.is_ascii_digit()
            && i + 10 <= len
            && bytes.get(i + 4) == Some(&b'-')
            && bytes.get(i + 7) == Some(&b'-')
        {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'-' | b':' | b'.' | b'+' | b'T' | b'Z'))
            {
                i += 1;
            }
            push_span(&mut out, start..i, pal.comment, false);
            continue;
        }
        if b.is_ascii_digit() {
            let end = scan_num(bytes, i);
            push_span(&mut out, i..end, pal.number, false);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            let word = &line[start..i];
            let color = match word {
                "ERROR" | "ERR" | "FATAL" | "CRITICAL" | "PANIC" | "FAILED" => pal.error,
                "WARN" | "WARNING" => pal.number,
                "INFO" | "NOTICE" | "OK" | "PASSED" => pal.string,
                "DEBUG" | "TRACE" => pal.type_or_key,
                _ if bytes.get(i) == Some(&b'=') => pal.type_or_key,
                _ => pal.plain,
            };
            push_span(&mut out, start..i, color, false);
            continue;
        }
        let next = step_utf8(line, i);
        let col = if b.is_ascii_whitespace() {
            pal.plain
        } else {
            pal.punct
        };
        push_span(&mut out, i..next, col, false);
        i = next;
    }
    out
}

fn highlight_toml_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    let mut at_start = true;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.plain, false);
            continue;
        }
        if b == b'#' || (at_start && b == b';') {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if at_start && b == b'[' {
            let start = i;
            while i < len && bytes[i] != b']' {
                i = step_utf8(line, i);
            }
            if i < len && bytes[i] == b']' {
                i += 1;
                if bytes.get(i) == Some(&b']') {
                    i += 1;
                }
            }
            push_span(&mut out, start..i, pal.keyword, false);
            at_start = false;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let end = scan_string_lit(line, i, b);
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            at_start = false;
            continue;
        }
        if b.is_ascii_digit()
            || (matches!(b, b'-' | b'+') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            if matches!(b, b'-' | b'+') {
                i += 1;
            }
            let end = scan_num(bytes, i);
            push_span(&mut out, start..end, pal.number, false);
            i = end;
            at_start = false;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.'))
            {
                i += 1;
            }
            let word = &line[start..i];
            let mut look = i;
            while look < len && matches!(bytes[look], b' ' | b'\t') {
                look += 1;
            }
            let color = if at_start && bytes.get(look) == Some(&b'=') {
                pal.type_or_key
            } else if matches!(word, "true" | "false" | "null" | "inf" | "nan") {
                pal.keyword
            } else {
                pal.plain
            };
            push_span(&mut out, start..i, color, false);
            at_start = false;
            continue;
        }
        let next = step_utf8(line, i);
        push_span(&mut out, i..next, pal.punct, false);
        i = next;
        at_start = false;
    }
    out
}

fn highlight_cstyle_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0_usize;
    let mut at_start = true;
    while i < len {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            push_span(&mut out, i..len, pal.comment, true);
            break;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i = step_utf8(line, i);
            }
            push_span(&mut out, start..i, pal.comment, true);
            at_start = false;
            continue;
        }
        if at_start && b == b'#' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            push_span(&mut out, start..i, pal.type_or_key, false);
            at_start = false;
            continue;
        }
        if b == b'"' {
            let end = scan_string_lit(line, i, b'"');
            push_span(&mut out, i..end, pal.string, false);
            i = end;
            at_start = false;
            continue;
        }
        if b.is_ascii_digit() {
            let end = scan_num(bytes, i);
            push_span(&mut out, i..end, pal.number, false);
            i = end;
            at_start = false;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let w = &line[start..i];
            let color = if matches!(
                w,
                "fn" | "const"
                    | "var"
                    | "let"
                    | "pub"
                    | "struct"
                    | "enum"
                    | "union"
                    | "if"
                    | "else"
                    | "switch"
                    | "case"
                    | "for"
                    | "while"
                    | "loop"
                    | "return"
                    | "break"
                    | "continue"
                    | "true"
                    | "false"
                    | "null"
                    | "void"
                    | "uniform"
                    | "in"
                    | "out"
                    | "layout"
                    | "comptime"
                    | "try"
                    | "catch"
                    | "defer"
                    | "errdefer"
                    | "extern"
            ) {
                pal.keyword
            } else if matches!(
                w,
                "u8" | "u16"
                    | "u32"
                    | "u64"
                    | "usize"
                    | "i8"
                    | "i16"
                    | "i32"
                    | "i64"
                    | "isize"
                    | "f16"
                    | "f32"
                    | "f64"
                    | "bool"
                    | "vec2"
                    | "vec3"
                    | "vec4"
                    | "mat2"
                    | "mat3"
                    | "mat4"
                    | "float"
                    | "int"
            ) || (w.len() >= 2
                && w.as_bytes()[0].is_ascii_uppercase()
                && w.as_bytes().iter().any(u8::is_ascii_lowercase))
            {
                pal.type_or_key
            } else {
                pal.plain
            };
            push_span(&mut out, start..i, color, false);
            at_start = false;
            continue;
        }
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut out, start..i, pal.plain, false);
            continue;
        }
        let next = step_utf8(line, i);
        push_span(&mut out, i..next, pal.punct, false);
        i = next;
        at_start = false;
    }
    out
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

/// Renders a tiny translucent 24px bottom-right floating search match pill (`3 / 14 ▲ ▼`).
/// Returns `(prev_clicked, next_clicked)`.
#[allow(clippy::too_many_arguments)]
fn render_floating_match_pill(
    ui: &mut Ui,
    id_salt: &str,
    plate_rect: Rect,
    active_match: usize,
    match_count: usize,
    capped: bool,
    p: theme::Palette,
    dark: bool,
) -> (bool, bool) {
    let vis = plate_rect.intersect(ui.clip_rect());
    if vis.width() < 140.0_f32 || vis.height() < 48.0_f32 {
        return (false, false);
    }
    let pill_h = 24.0_f32;
    let inset_r = 16.0_f32;
    let inset_b = 14.0_f32;
    let top = (vis.bottom() - inset_b - pill_h).max(vis.top() + 4.0_f32);
    let pill_rect = Rect::from_min_max(
        egui::pos2(vis.left() + 8.0_f32, top),
        egui::pos2(
            (vis.right() - inset_r).max(vis.left() + 80.0_f32),
            (top + pill_h).min(vis.bottom()),
        ),
    );

    let pill_bg = Color32::from_rgba_unmultiplied(
        p.panel.r(),
        p.panel.g(),
        p.panel.b(),
        if dark { 232 } else { 240 },
    );
    let tone = if match_count == 0 {
        Color32::from_rgb(228, 108, 102)
    } else {
        p.amber
    };
    let count_ink = p.ink_on(tone, pill_bg);
    let btn_ink = p.ink_on(p.text, pill_bg);
    let label = if match_count == 0 {
        "0 matches".to_owned()
    } else {
        let suffix = if capped { "+" } else { "" };
        format!(
            "{} / {}{}",
            active_match.saturating_add(1),
            match_count,
            suffix
        )
    };

    let mut prev = false;
    let mut next = false;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((id_salt, "floating-find-pill"))
            .max_rect(pill_rect)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    egui::Frame::new()
        .fill(pill_bg)
        .stroke(Stroke::new(0.85_f32, p.border))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(&mut child, |ui| {
            ui.spacing_mut().interact_size.y = 18.0_f32;
            ui.spacing_mut().item_spacing.x = 3.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(3.0_f32, 0.0_f32);
            if match_count > 0 {
                if ui
                    .add(
                        egui::Button::new(RichText::new("▼").size(10.5_f32).color(btn_ink))
                            .frame(false)
                            .min_size(egui::vec2(18.0_f32, 18.0_f32)),
                    )
                    .on_hover_text("Next match")
                    .clicked()
                {
                    next = true;
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("▲").size(10.5_f32).color(btn_ink))
                            .frame(false)
                            .min_size(egui::vec2(18.0_f32, 18.0_f32)),
                    )
                    .on_hover_text("Previous match")
                    .clicked()
                {
                    prev = true;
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
    (prev, next)
}

fn mini_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let fg = p.ink_on(color, p.plinth);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(10.5_f32).color(fg))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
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

fn format_bytes(size: u64) -> String {
    if size >= 1024 * 1024 {
        format!("{:.1} MiB", size as f64 / 1_048_576.0_f64)
    } else if size >= 1024 {
        format!("{:.1} KiB", size as f64 / 1024.0_f64)
    } else {
        format!("{size} B")
    }
}
