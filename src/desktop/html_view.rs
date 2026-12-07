//! Passive reading view for HTML documents. The desktop never fetches network
//! resources, runs scripts, or instantiates interactive form controls.
use super::{design, document, theme};
use crate::desktop::renderers::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, ShellAction, ViewCapabilities, ViewCommand,
};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Stroke, Ui,
};
use scraper::{node::Element, Html, Node};
use std::sync::Arc;

const PARSE_BYTES: usize = 256 * 1024;
const EXCERPT_BYTES: usize = 16 * 1024;
const EXCERPT_BLOCKS: usize = 96;
const FULL_MAX_BLOCKS: usize = 8_000;
const FULL_PAGE_BLOCKS: usize = 120;
const MAX_RENDERER_BYTES: u64 = 8 * 1024 * 1024;
const READING_PLATE_MAX_W: f32 = 760.0;

fn is_serif_safe(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii() || matches!(c, '·' | '×' | '—' | '–' | '•' | '…' | '°'))
}

fn prefix(s: &str, limit: usize) -> &str {
    let mut end = s.len().min(limit);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct InlineStyle {
    strong: bool,
    emphasis: bool,
    code: bool,
    strike: bool,
    link_href: Option<String>,
}

#[derive(Clone, Debug)]
struct InlineSpan {
    text: String,
    style: InlineStyle,
}

#[derive(Clone, Debug)]
struct HtmlTableCell {
    is_header: bool,
    text: String,
}

#[derive(Clone, Debug)]
struct HtmlTableRow {
    is_header: bool,
    cells: Vec<HtmlTableCell>,
}

#[derive(Clone, Debug, Default)]
struct HtmlTable {
    caption: Option<String>,
    rows: Vec<HtmlTableRow>,
}

#[derive(Clone, Debug)]
enum Block {
    Title(String),
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        spans: Vec<InlineSpan>,
    },
    ListItem {
        depth: usize,
        ordered: Option<usize>,
        spans: Vec<InlineSpan>,
    },
    BlockQuote {
        depth: usize,
        spans: Vec<InlineSpan>,
    },
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    Table(HtmlTable),
    ImagePlaceholder {
        alt: String,
        src: Option<String>,
    },
    Rule,
}

impl Block {
    fn plain_text(&self, out: &mut String) {
        match self {
            Self::Title(t) | Self::Heading { text: t, .. } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t);
            }
            Self::Paragraph { spans } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                for s in spans {
                    out.push_str(&s.text);
                }
            }
            Self::ListItem {
                depth,
                ordered,
                spans,
            } => {
                if !out.is_empty() {
                    out.push('\n');
                }
                for _ in 0..*depth {
                    out.push_str("  ");
                }
                match ordered {
                    Some(n) => out.push_str(&format!("{n}. ")),
                    None => out.push_str("• "),
                }
                for s in spans {
                    out.push_str(&s.text);
                }
            }
            Self::BlockQuote { depth, spans } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                for _ in 0..(*depth).max(1) {
                    out.push_str("> ");
                }
                for s in spans {
                    out.push_str(&s.text);
                }
            }
            Self::CodeBlock { text, .. } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(text);
            }
            Self::Table(table) => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                if let Some(cap) = &table.caption {
                    out.push_str(cap);
                    out.push('\n');
                }
                for (r_idx, row) in table.rows.iter().enumerate() {
                    if r_idx > 0 {
                        out.push('\n');
                    }
                    for (c_idx, cell) in row.cells.iter().enumerate() {
                        if c_idx > 0 {
                            out.push('\t');
                        }
                        out.push_str(&cell.text);
                    }
                }
            }
            Self::ImagePlaceholder { alt, src } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str("[Image");
                if !alt.is_empty() {
                    out.push_str(": ");
                    out.push_str(alt);
                } else if let Some(s) = src {
                    out.push_str(": ");
                    out.push_str(s);
                }
                out.push(']');
            }
            Self::Rule => {
                if !out.is_empty() {
                    out.push_str("\n\n---\n");
                }
            }
        }
    }

    fn count_matches(&self, needle_lower: &str) -> usize {
        if needle_lower.is_empty() {
            return 0;
        }
        match self {
            Self::Title(t) | Self::Heading { text: t, .. } => count_ci(t, needle_lower),
            Self::Paragraph { spans }
            | Self::ListItem { spans, .. }
            | Self::BlockQuote { spans, .. } => spans
                .iter()
                .map(|s| count_ci(&s.text, needle_lower))
                .sum(),
            Self::CodeBlock { text, .. } => count_ci(text, needle_lower),
            Self::Table(t) => {
                let cap = t
                    .caption
                    .as_deref()
                    .map_or(0, |c| count_ci(c, needle_lower));
                let cells: usize = t
                    .rows
                    .iter()
                    .flat_map(|r| r.cells.iter())
                    .map(|c| count_ci(&c.text, needle_lower))
                    .sum();
                cap + cells
            }
            Self::ImagePlaceholder { alt, src } => {
                count_ci(alt, needle_lower)
                    + src.as_deref().map_or(0, |s| count_ci(s, needle_lower))
            }
            Self::Rule => 0,
        }
    }
}

fn count_ci(haystack: &str, needle_lower: &str) -> usize {
    if needle_lower.is_empty() || haystack.is_empty() {
        return 0;
    }
    haystack.to_lowercase().matches(needle_lower).count()
}

#[derive(Clone, Copy)]
enum ListKind {
    Unordered,
    Ordered(usize),
}

struct ActiveTable {
    table: HtmlTable,
    in_thead: bool,
    in_caption: bool,
    caption_buf: String,
    caption_space: bool,
    in_row: bool,
    cell: Option<(bool, String, bool)>,
}

impl ActiveTable {
    fn new() -> Self {
        Self {
            table: HtmlTable::default(),
            in_thead: false,
            in_caption: false,
            caption_buf: String::new(),
            caption_space: false,
            in_row: false,
            cell: None,
        }
    }

    fn ensure_row(&mut self) {
        if !self.in_row {
            self.table.rows.push(HtmlTableRow {
                is_header: self.in_thead,
                cells: Vec::new(),
            });
            self.in_row = true;
        }
    }

    fn finish_cell(&mut self) {
        if let Some((is_header, text, _)) = self.cell.take() {
            self.ensure_row();
            if let Some(row) = self.table.rows.last_mut() {
                row.cells.push(HtmlTableCell {
                    is_header,
                    text: text.trim().to_owned(),
                });
            }
        }
    }

    fn finish_row(&mut self) {
        self.finish_cell();
        if self.in_row {
            if let Some(row) = self.table.rows.last_mut() {
                if !row.cells.is_empty() && row.cells.iter().all(|c| c.is_header) {
                    row.is_header = true;
                }
            }
            self.in_row = false;
        }
    }

    fn push_text(&mut self, s: &str, max_cell_bytes: usize) {
        if self.in_caption {
            for ch in s.chars() {
                if ch.is_whitespace() {
                    self.caption_space = true;
                } else {
                    if self.caption_space && !self.caption_buf.is_empty() {
                        self.caption_buf.push(' ');
                    }
                    if self.caption_buf.len() < 256 {
                        self.caption_buf.push(ch);
                    }
                    self.caption_space = false;
                }
            }
            return;
        }
        if let Some((_, ref mut buf, ref mut space)) = self.cell {
            for ch in s.chars() {
                if ch.is_whitespace() {
                    *space = true;
                } else {
                    if *space && !buf.is_empty() && !buf.ends_with('\n') {
                        buf.push(' ');
                    }
                    if buf.len() < max_cell_bytes {
                        buf.push(ch);
                    }
                    *space = false;
                }
            }
        }
    }

    fn finish(mut self) -> Option<HtmlTable> {
        self.finish_row();
        let cap = self.caption_buf.trim();
        if !cap.is_empty() {
            self.table.caption = Some(cap.to_owned());
        }
        self.table
            .rows
            .retain(|r| r.cells.iter().any(|c| !c.text.is_empty()));
        if self.table.rows.is_empty() {
            None
        } else {
            Some(self.table)
        }
    }
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    // Inline accumulator
    spans: Vec<InlineSpan>,
    pending_space: bool,
    // Formatting context
    heading_level: Option<u8>,
    strong_depth: usize,
    em_depth: usize,
    code_depth: usize,
    strike_depth: usize,
    quote_depth: usize,
    link_stack: Vec<String>,
    list_stack: Vec<ListKind>,
    pending_list_marker: Option<(usize, Option<usize>)>,
    // Preformatted context
    pre_depth: usize,
    pre_lang: Option<String>,
    pre_buf: String,
    // Table context
    table_depth: usize,
    active_table: Option<ActiveTable>,
    // Budgets
    bytes: usize,
    truncated: bool,
    max_bytes: usize,
    max_blocks: usize,
    // Stats
    table_count: usize,
    link_count: usize,
    image_count: usize,
}

impl Reader {
    fn parse(source: &str) -> Self {
        Self::parse_with_limit(source, EXCERPT_BYTES, EXCERPT_BLOCKS)
    }

    fn parse_with_limit(source: &str, max_bytes: usize, max_blocks: usize) -> Self {
        let dom = Html::parse_document(source.strip_prefix('\u{feff}').unwrap_or(source));
        let root = dom.root_element();
        let mut out = Self {
            max_bytes,
            max_blocks,
            ..Default::default()
        };
        if let Some(title) = root
            .child_elements()
            .find(|e| e.value().name().eq_ignore_ascii_case("head"))
            .and_then(|head| {
                head.child_elements()
                    .find(|e| e.value().name().eq_ignore_ascii_case("title"))
            })
        {
            let mut raw = String::new();
            for text in title.text() {
                raw.push_str(text);
            }
            let cleaned = normalize_ws(&raw);
            if !cleaned.is_empty() {
                out.push_block(Block::Title(cleaned));
            }
        }
        let Some(body) = root
            .child_elements()
            .find(|e| e.value().name().eq_ignore_ascii_case("body"))
        else {
            return out;
        };
        // Walk the parsed tree iteratively: deeply nested markup never becomes a Rust call stack.
        let mut pending = vec![(*body, false)];
        while let Some((node, closing)) = pending.pop() {
            if out.truncated {
                break;
            }
            match node.value() {
                Node::Text(text) => out.text(text),
                Node::Element(tag) if closing => out.end(tag.name()),
                Node::Element(tag) if !omitted(tag) => {
                    out.start(tag);
                    pending.push((node, true));
                    pending.extend(node.children().rev().map(|child| (child, false)));
                }
                _ => {}
            }
        }
        out.flush_inline();
        if let Some(tbl) = out.active_table.take().and_then(ActiveTable::finish) {
            out.table_count += 1;
            out.push_block(Block::Table(tbl));
        }
        out
    }

    fn current_style(&self) -> InlineStyle {
        InlineStyle {
            strong: self.strong_depth > 0,
            emphasis: self.em_depth > 0,
            code: self.code_depth > 0,
            strike: self.strike_depth > 0,
            link_href: self.link_stack.last().cloned(),
        }
    }

    fn push_span_char(&mut self, ch: char) {
        let style = self.current_style();
        if let Some(last) = self.spans.last_mut() {
            if last.style == style {
                last.text.push(ch);
                return;
            }
        }
        self.spans.push(InlineSpan {
            text: ch.to_string(),
            style,
        });
    }

    fn text(&mut self, s: &str) {
        if self.truncated {
            return;
        }
        if self.pre_depth > 0 {
            let rem = self
                .max_bytes
                .saturating_sub(self.bytes)
                .saturating_sub(self.pre_buf.len());
            if rem == 0 {
                self.truncated = true;
                return;
            }
            let part = prefix(s, rem);
            self.pre_buf.push_str(part);
            if part.len() < s.len() {
                self.truncated = true;
            }
            return;
        }
        if self.table_depth > 0 {
            if let Some(tbl) = &mut self.active_table {
                let cap = self.max_bytes.saturating_sub(self.bytes).min(4096);
                tbl.push_text(s, cap);
            }
            return;
        }
        for ch in s.chars() {
            if ch.is_whitespace() {
                self.pending_space = true;
            } else {
                if self.pending_space
                    && !self.spans.is_empty()
                    && !self
                        .spans
                        .last()
                        .is_some_and(|sp| sp.text.ends_with('\n') || sp.text.ends_with(' '))
                {
                    self.push_span_char(' ');
                }
                self.push_span_char(ch);
                self.pending_space = false;
            }
        }
    }

    fn push_block(&mut self, block: Block) {
        if self.truncated {
            return;
        }
        if self.blocks.len() >= self.max_blocks {
            self.truncated = true;
            return;
        }
        let block_bytes = match &block {
            Block::Title(t) | Block::Heading { text: t, .. } => t.len(),
            Block::Paragraph { spans }
            | Block::ListItem { spans, .. }
            | Block::BlockQuote { spans, .. } => spans.iter().map(|s| s.text.len()).sum(),
            Block::CodeBlock { text, .. } => text.len(),
            Block::Table(t) => {
                t.caption.as_ref().map_or(0, String::len)
                    + t.rows
                        .iter()
                        .flat_map(|r| r.cells.iter())
                        .map(|c| c.text.len())
                        .sum::<usize>()
            }
            Block::ImagePlaceholder { alt, src } => {
                alt.len() + src.as_ref().map_or(0, String::len)
            }
            Block::Rule => 4,
        };
        let remaining = self.max_bytes.saturating_sub(self.bytes);
        if block_bytes > remaining && !self.blocks.is_empty() {
            self.truncated = true;
            return;
        }
        self.bytes = self.bytes.saturating_add(block_bytes);
        self.blocks.push(block);
    }

    fn flush_inline(&mut self) {
        self.pending_space = false;
        let spans = std::mem::take(&mut self.spans);
        if spans.is_empty() || spans.iter().all(|s| s.text.trim().is_empty()) {
            return;
        }
        // Trim leading/trailing whitespace cleanly.
        let mut cleaned: Vec<InlineSpan> = Vec::with_capacity(spans.len());
        for mut sp in spans {
            if cleaned.is_empty() {
                let trimmed = sp.text.trim_start();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.len() != sp.text.len() {
                    sp.text = trimmed.to_owned();
                }
            }
            cleaned.push(sp);
        }
        while let Some(last) = cleaned.last_mut() {
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                cleaned.pop();
            } else {
                if trimmed.len() != last.text.len() {
                    last.text = trimmed.to_owned();
                }
                break;
            }
        }
        if cleaned.is_empty() {
            return;
        }

        if let Some(level) = self.heading_level {
            let text: String = cleaned.iter().map(|s| s.text.as_str()).collect();
            // Deduplicate <h1> if identical to <title> right at the start of the document.
            if level == 1
                && self.blocks.len() == 1
                && matches!(&self.blocks[0], Block::Title(t) if t == &text)
            {
                return;
            }
            if level == 1 && self.blocks.is_empty() {
                self.push_block(Block::Title(text));
            } else {
                self.push_block(Block::Heading { level, text });
            }
            return;
        }

        if let Some((depth, ordered)) = self.pending_list_marker.take() {
            self.push_block(Block::ListItem {
                depth,
                ordered,
                spans: cleaned,
            });
            return;
        }

        if self.quote_depth > 0 {
            self.push_block(Block::BlockQuote {
                depth: self.quote_depth,
                spans: cleaned,
            });
            return;
        }

        self.push_block(Block::Paragraph { spans: cleaned });
    }

    fn start(&mut self, tag: &Element) {
        let name = tag.name().to_ascii_lowercase();
        let name = name.as_str();

        if self.pre_depth > 0 {
            match name {
                "pre" => self.pre_depth += 1,
                "code" if self.pre_lang.is_none() => {
                    self.pre_lang = extract_code_lang(tag);
                }
                "br" => self.pre_buf.push('\n'),
                _ => {}
            }
            return;
        }

        if self.table_depth > 0 {
            match name {
                "table" => {
                    self.table_depth += 1;
                }
                "caption" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.in_caption = true;
                    }
                }
                "thead" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.in_thead = true;
                    }
                }
                "tr" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.finish_row();
                        tbl.ensure_row();
                    }
                }
                "th" | "td" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.finish_cell();
                        let is_header = name == "th" || tbl.in_thead;
                        tbl.cell = Some((is_header, String::new(), false));
                    }
                }
                "br" => {
                    if let Some(tbl) = &mut self.active_table {
                        if let Some((_, ref mut buf, ref mut space)) = tbl.cell {
                            if !buf.is_empty() && !buf.ends_with('\n') {
                                buf.push('\n');
                            }
                            *space = false;
                        }
                    }
                }
                "p" | "div" | "li" | "tr" => {
                    if let Some(tbl) = &mut self.active_table {
                        if let Some((_, ref mut buf, ref mut space)) = tbl.cell {
                            if !buf.is_empty() {
                                *space = true;
                            }
                        }
                    }
                }
                "th" | "td" => {
                    if let Some(tbl) = &mut self.active_table {
                        if let Some((_, ref mut buf, ref mut space)) = tbl.cell {
                            if !buf.is_empty() {
                                buf.push_str(" · ");
                                *space = false;
                            }
                        }
                    }
                }
                "img" => {
                    if let Some(alt) = tag.attr("alt").map(str::trim).filter(|s| !s.is_empty()) {
                        if let Some(tbl) = &mut self.active_table {
                            tbl.push_text(alt, 4096);
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        match name {
            "pre" => {
                self.flush_inline();
                self.pre_depth = 1;
                self.pre_lang = extract_code_lang(tag);
                self.pre_buf.clear();
            }
            "table" => {
                self.flush_inline();
                self.table_depth = 1;
                self.active_table = Some(ActiveTable::new());
            }
            "h1" => {
                self.flush_inline();
                self.heading_level = Some(1);
            }
            "h2" => {
                self.flush_inline();
                self.heading_level = Some(2);
            }
            "h3" => {
                self.flush_inline();
                self.heading_level = Some(3);
            }
            "h4" | "legend" | "caption" => {
                self.flush_inline();
                self.heading_level = Some(4);
            }
            "h5" => {
                self.flush_inline();
                self.heading_level = Some(5);
            }
            "h6" => {
                self.flush_inline();
                self.heading_level = Some(6);
            }
            "blockquote" => {
                self.flush_inline();
                self.quote_depth += 1;
            }
            "ul" => {
                self.flush_inline();
                self.list_stack.push(ListKind::Unordered);
            }
            "ol" => {
                self.flush_inline();
                let start = tag
                    .attr("start")
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .unwrap_or(1);
                self.list_stack.push(ListKind::Ordered(start));
            }
            "li" => {
                self.flush_inline();
                let depth = self.list_stack.len().saturating_sub(1);
                let ordered = match self.list_stack.last_mut() {
                    Some(ListKind::Ordered(n)) => {
                        let current = *n;
                        *n = n.saturating_add(1);
                        Some(current)
                    }
                    _ => None,
                };
                self.pending_list_marker = Some((depth, ordered));
            }
            "hr" => {
                self.flush_inline();
                self.push_block(Block::Rule);
            }
            "br" => {
                if !self.spans.is_empty() {
                    self.push_span_char('\n');
                    self.pending_space = false;
                }
            }
            "img" => {
                let alt = tag
                    .attr("alt")
                    .map(normalize_ws)
                    .unwrap_or_default();
                let src = tag
                    .attr("src")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if !alt.is_empty() || src.is_some() {
                    self.flush_inline();
                    self.image_count += 1;
                    self.push_block(Block::ImagePlaceholder { alt, src });
                }
            }
            "strong" | "b" => self.strong_depth += 1,
            "em" | "i" | "cite" | "var" | "dfn" => self.em_depth += 1,
            "code" | "kbd" | "samp" | "tt" => self.code_depth += 1,
            "s" | "del" | "strike" => self.strike_depth += 1,
            "a" => {
                if let Some(href) = tag.attr("href").map(str::trim).filter(|h| {
                    let prefix_http = h
                        .get(..7)
                        .is_some_and(|p| p.eq_ignore_ascii_case("http://"));
                    let prefix_https = h
                        .get(..8)
                        .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
                    (prefix_http || prefix_https)
                        && !h.bytes().any(|b| b <= 0x20 || b == 0x7F)
                }) {
                    self.link_stack.push(href.to_owned());
                    self.link_count += 1;
                }
            }
            "input" => {
                let label = if tag.attr("type").is_some_and(|t| {
                    ["button", "submit", "reset"]
                        .iter()
                        .any(|v| t.eq_ignore_ascii_case(v))
                }) {
                    tag.attr("value").or_else(|| tag.attr("aria-label"))
                } else {
                    tag.attr("aria-label").or_else(|| tag.attr("placeholder"))
                };
                if let Some(label) = label {
                    self.pending_space = true;
                    self.text(label);
                    self.pending_space = true;
                }
            }
            "select" | "textarea" => {
                if let Some(label) = tag.attr("aria-label").or_else(|| tag.attr("placeholder")) {
                    self.pending_space = true;
                    self.text(label);
                    self.pending_space = true;
                }
            }
            _ if is_block_boundary(name) => {
                self.flush_inline();
            }
            _ => {}
        }
    }

    fn end(&mut self, raw_name: &str) {
        let name = raw_name.to_ascii_lowercase();
        let name = name.as_str();

        if self.pre_depth > 0 {
            if name == "pre" {
                self.pre_depth -= 1;
                if self.pre_depth == 0 {
                    let language = self.pre_lang.take();
                    let raw = std::mem::take(&mut self.pre_buf);
                    let trimmed = raw
                        .strip_prefix('\n')
                        .unwrap_or(&raw)
                        .trim_end_matches(['\n', '\r'])
                        .to_owned();
                    if !trimmed.is_empty() {
                        self.push_block(Block::CodeBlock {
                            language,
                            text: trimmed,
                        });
                    }
                }
            }
            return;
        }

        if self.table_depth > 0 {
            match name {
                "table" => {
                    self.table_depth -= 1;
                    if self.table_depth == 0 {
                        if let Some(tbl) = self.active_table.take().and_then(ActiveTable::finish) {
                            self.table_count += 1;
                            self.push_block(Block::Table(tbl));
                        }
                    }
                }
                "caption" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.in_caption = false;
                    }
                }
                "thead" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.in_thead = false;
                    }
                }
                "tr" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.finish_row();
                    }
                }
                "th" | "td" if self.table_depth == 1 => {
                    if let Some(tbl) = &mut self.active_table {
                        tbl.finish_cell();
                    }
                }
                _ => {}
            }
            return;
        }

        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "legend" | "caption" => {
                self.flush_inline();
                self.heading_level = None;
            }
            "blockquote" => {
                self.flush_inline();
                self.quote_depth = self.quote_depth.saturating_sub(1);
            }
            "ul" | "ol" => {
                self.flush_inline();
                self.list_stack.pop();
            }
            "li" => {
                self.flush_inline();
                self.pending_list_marker = None;
            }
            "strong" | "b" => self.strong_depth = self.strong_depth.saturating_sub(1),
            "em" | "i" | "cite" | "var" | "dfn" => {
                self.em_depth = self.em_depth.saturating_sub(1)
            }
            "code" | "kbd" | "samp" | "tt" => {
                self.code_depth = self.code_depth.saturating_sub(1)
            }
            "s" | "del" | "strike" => self.strike_depth = self.strike_depth.saturating_sub(1),
            "a" => {
                self.link_stack.pop();
            }
            _ if is_block_boundary(name) => {
                self.flush_inline();
            }
            _ => {}
        }
    }

    fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            block.plain_text(&mut out);
        }
        out
    }

    fn total_matches(&self, needle_lower: &str) -> usize {
        if needle_lower.is_empty() {
            return 0;
        }
        self.blocks.iter().map(|b| b.count_matches(needle_lower)).sum()
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_code_lang(tag: &Element) -> Option<String> {
    let class = tag.attr("class")?;
    for token in class.split_whitespace() {
        if let Some(lang) = token
            .strip_prefix("language-")
            .or_else(|| token.strip_prefix("lang-"))
        {
            let cleaned = lang.trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

fn is_block_boundary(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "dd"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "header"
            | "label"
            | "main"
            | "nav"
            | "option"
            | "p"
            | "section"
            | "summary"
    )
}

fn omitted(tag: &Element) -> bool {
    let name = tag.name();
    matches!(
        name.to_ascii_lowercase().as_str(),
        "head"
            | "style"
            | "script"
            | "template"
            | "noscript"
            | "iframe"
            | "object"
            | "embed"
            | "svg"
            | "math"
            | "canvas"
            | "audio"
            | "video"
            | "datalist"
    ) || tag.attr("hidden").is_some()
        || tag
            .attr("aria-hidden")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
        || (name.eq_ignore_ascii_case("input")
            && tag
                .attr("type")
                .is_some_and(|s| s.eq_ignore_ascii_case("hidden")))
}

// ---------------------------------------------------------------------------
// Shared Stage Editorial Rendering Helpers
// ---------------------------------------------------------------------------

fn status_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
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

fn html_toolbar(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let bar = egui::Frame::new()
        .fill(p.header)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            ui.horizontal_wrapped(add);
        });
    design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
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
    let recently_copied = now < until;
    if recently_copied {
        let remaining_ms = ((until - now) * 1000.0).clamp(50.0, 1500.0) as u64;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(remaining_ms));
    }
    let p = theme::palette(ui);
    let text = if recently_copied {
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

fn paint_heading_underline(ui: &mut Ui, p: theme::Palette) {
    let avail = ui.available_width().max(16.0_f32);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 4.0_f32), egui::Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0_f32, p.hairline),
    );
    let cap_end = (rect.left() + 44.0_f32).min(rect.right());
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(cap_end, y)],
        Stroke::new(1.75_f32, p.accent.gamma_multiply(0.75_f32)),
    );
}

fn paint_rule(ui: &mut Ui, p: theme::Palette) {
    ui.add_space(6.0_f32);
    let avail = ui.available_width().max(20.0_f32);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 8.0_f32), egui::Sense::hover());
    let y = rect.center().y;
    let cx = rect.center().x;
    let gap = 7.0_f32;
    let stroke = Stroke::new(1.0_f32, p.hairline);
    if rect.width() > 36.0_f32 {
        ui.painter()
            .line_segment([egui::pos2(rect.left(), y), egui::pos2(cx - gap, y)], stroke);
        ui.painter()
            .line_segment([egui::pos2(cx + gap, y), egui::pos2(rect.right(), y)], stroke);
        ui.painter()
            .circle_filled(egui::pos2(cx, y), 2.0_f32, p.accent.gamma_multiply(0.55_f32));
    } else {
        ui.painter()
            .line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], stroke);
    }
    ui.add_space(6.0_f32);
}

fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    text: &str,
    base_fmt: &egui::TextFormat,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    if needle_lower.is_empty() || text.is_empty() {
        job.append(text, 0.0_f32, base_fmt.clone());
        return;
    }
    let hl_bg = p.amber.gamma_multiply(if dark { 0.36_f32 } else { 0.30_f32 });
    let mut hl_fmt = base_fmt.clone();
    hl_fmt.background = hl_bg;
    hl_fmt.color = p.ink_on(p.text, hl_bg);
    hl_fmt.expand_bg = 1.5_f32;

    let lower = text.to_lowercase();
    let mut cursor = 0_usize;
    let mut lower_cursor = 0_usize;
    // Map byte positions conservatively only when char counts align (always exact for ASCII and
    // nearly all Unicode; falls back to full-span highlight if case-folding shifts byte length).
    if lower.len() != text.len() {
        if lower.contains(needle_lower) {
            job.append(text, 0.0_f32, hl_fmt);
        } else {
            job.append(text, 0.0_f32, base_fmt.clone());
        }
        return;
    }
    while let Some(rel) = lower[lower_cursor..].find(needle_lower) {
        let start = lower_cursor + rel;
        let end = start + needle_lower.len();
        if text.is_char_boundary(start) && text.is_char_boundary(end) {
            if start > cursor {
                job.append(&text[cursor..start], 0.0_f32, base_fmt.clone());
            }
            job.append(&text[start..end], 0.0_f32, hl_fmt.clone());
            cursor = end;
        }
        lower_cursor = end;
        if lower_cursor >= lower.len() {
            break;
        }
    }
    if cursor < text.len() {
        job.append(&text[cursor..], 0.0_f32, base_fmt.clone());
    }
}

fn build_spans_job(
    spans: &[InlineSpan],
    base_size: f32,
    muted_italics: bool,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) -> (egui::text::LayoutJob, Vec<(String, String)>) {
    let mut job = egui::text::LayoutJob::default();
    let mut links: Vec<(String, String)> = Vec::new();
    for sp in spans {
        let font_id = if sp.style.code {
            FontId::monospace((base_size - 2.0_f32).max(12.0_f32))
        } else {
            FontId::proportional(base_size + if sp.style.strong { 0.5_f32 } else { 0.0_f32 })
        };
        let is_link = sp.style.link_href.is_some();
        let bg = if sp.style.code {
            if dark {
                p.plinth
            } else {
                p.header
            }
        } else {
            Color32::TRANSPARENT
        };
        let color = if is_link {
            p.ink_on(theme::BLUE, if bg == Color32::TRANSPARENT { p.panel } else { bg })
        } else if sp.style.code {
            p.ink_on(p.accent, bg)
        } else if muted_italics {
            p.text.lerp_to_gamma(p.muted, 0.22_f32)
        } else {
            p.text
        };
        let fmt = egui::TextFormat {
            font_id,
            line_height: Some(base_size * 1.44_f32),
            color,
            italics: sp.style.emphasis || (muted_italics && !sp.style.code),
            underline: if is_link {
                Stroke::new(1.0_f32, color.gamma_multiply(0.55_f32))
            } else {
                Stroke::NONE
            },
            strikethrough: if sp.style.strike {
                Stroke::new(1.0_f32, p.muted)
            } else {
                Stroke::NONE
            },
            background: bg,
            expand_bg: if sp.style.code { 2.0_f32 } else { 0.0_f32 },
            ..Default::default()
        };
        append_highlighted(&mut job, &sp.text, &fmt, needle_lower, p, dark);
        if let Some(href) = &sp.style.link_href {
            let trimmed = sp.text.trim();
            if !trimmed.is_empty() && !links.iter().any(|(_, h)| h == href) {
                links.push((trimmed.to_owned(), href.clone()));
            }
        }
    }
    (job, links)
}

fn render_passive_links(ui: &mut Ui, links: &[(String, String)], p: theme::Palette) {
    if links.is_empty() {
        return;
    }
    ui.add_space(2.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
        let fill = p.ink(theme::BLUE).gamma_multiply(0.09_f32);
        let stroke = p.ink(theme::BLUE).gamma_multiply(0.28_f32);
        let ink = p.ink_on(theme::BLUE, fill);
        for (label, href) in links {
            let short_dest = compact_href(href);
            let badge_text = if short_dest.eq_ignore_ascii_case(label) {
                format!("↗ {short_dest}")
            } else {
                format!("↗ {}", document::truncate_words(&short_dest, 34))
            };
            let resp = egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(0.75_f32, stroke))
                .corner_radius(5)
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(badge_text)
                                .monospace()
                                .size(11.0_f32)
                                .color(ink),
                        )
                        .sense(egui::Sense::click())
                        .wrap_mode(egui::TextWrapMode::Extend),
                    )
                })
                .inner;
            if resp
                .on_hover_cursor(egui::CursorIcon::Copy)
                .on_hover_text(format!(
                    "Passive link destination (never opened automatically)\n{href}\nClick to copy URL"
                ))
                .clicked()
            {
                ui.ctx().copy_text(href.clone());
            }
        }
    });
}

fn compact_href(href: &str) -> String {
    let trimmed = href.trim();
    let stripped = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let stripped = stripped.strip_prefix("www.").unwrap_or(stripped);
    document::truncate_words(stripped, 44)
}

fn render_table(
    ui: &mut Ui,
    table: &HtmlTable,
    table_id: usize,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    if let Some(cap) = &table.caption {
        ui.label(
            RichText::new(cap)
                .size(theme::SMALL_TEXT)
                .italics()
                .color(p.muted),
        );
        ui.add_space(3.0_f32);
    }
    let columns = table.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let avail = ui.available_width().max(160.0_f32);
    // Estimate natural column weights from text length (sampled across first 60 rows).
    let mut weights = vec![10.0_f32; columns];
    for row in table.rows.iter().take(60) {
        for (c, cell) in row.cells.iter().enumerate() {
            let chars = cell.text.chars().count().clamp(4, 42) as f32;
            weights[c] = weights[c].max(chars);
        }
    }
    let weight_sum: f32 = weights.iter().sum::<f32>().max(1.0_f32);
    let target_total = avail.max((columns as f32) * 86.0_f32);
    let mut col_widths: Vec<f32> = weights
        .iter()
        .map(|w| ((w / weight_sum) * target_total).clamp(74.0_f32, 300.0_f32))
        .collect();
    let sum_w: f32 = col_widths.iter().sum();
    if sum_w < avail - 2.0_f32 && sum_w > 0.0_f32 {
        let scale = (avail - 2.0_f32) / sum_w;
        for w in &mut col_widths {
            *w *= scale;
        }
    }
    let total_w: f32 = col_widths.iter().sum();
    let zebra = if dark {
        p.panel.lerp_to_gamma(p.field, 0.52_f32)
    } else {
        p.panel.lerp_to_gamma(p.header, 0.36_f32)
    };
    let row_count = table.rows.len();

    let plate = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            egui::ScrollArea::horizontal()
                .id_salt(("html-table", table_id, columns, row_count))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_min_width(total_w);
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    for (r_idx, row) in table.rows.iter().enumerate() {
                        let bg_slot = ui.painter().add(egui::Shape::Noop);
                        let row_resp = ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            for (c_idx, &col_w) in col_widths.iter().enumerate() {
                                let cell = row.cells.get(c_idx);
                                let is_hdr =
                                    row.is_header || cell.is_some_and(|c| c.is_header);
                                let text = cell.map_or("", |c| c.text.as_str());
                                let inner_w = (col_w - 16.0_f32).max(24.0_f32);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(col_w, 0.0_f32),
                                    egui::Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(col_w);
                                        egui::Frame::NONE
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_max_width(inner_w);
                                                let fmt = egui::TextFormat {
                                                    font_id: FontId::proportional(
                                                        theme::SMALL_TEXT
                                                            + if is_hdr { 0.4_f32 } else { 0.0_f32 },
                                                    ),
                                                    color: p.text,
                                                    ..Default::default()
                                                };
                                                let mut job = egui::text::LayoutJob::default();
                                                job.wrap.max_width = inner_w;
                                                append_highlighted(
                                                    &mut job,
                                                    text,
                                                    &fmt,
                                                    needle_lower,
                                                    p,
                                                    dark,
                                                );
                                                ui.add(egui::Label::new(job).selectable(true));
                                            });
                                    },
                                );
                            }
                        });
                        let row_rect = Rect::from_min_max(
                            row_resp.response.rect.min,
                            egui::pos2(
                                row_resp.response.rect.left() + total_w,
                                row_resp.response.rect.bottom(),
                            ),
                        );
                        let fill = if row.is_header {
                            Some(p.header)
                        } else if r_idx % 2 == 1 {
                            Some(zebra)
                        } else {
                            None
                        };
                        if let Some(bg) = fill {
                            ui.painter().set(
                                bg_slot,
                                egui::epaint::RectShape::filled(row_rect, CornerRadius::ZERO, bg),
                            );
                        }
                        let mut vx = row_rect.left();
                        for &w in col_widths.iter().take(columns.saturating_sub(1)) {
                            vx += w;
                            ui.painter().line_segment(
                                [
                                    egui::pos2(vx, row_rect.top()),
                                    egui::pos2(vx, row_rect.bottom()),
                                ],
                                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.85_f32)),
                            );
                        }
                        if r_idx + 1 < row_count {
                            let stroke = if row.is_header {
                                Stroke::new(1.0_f32, p.border)
                            } else {
                                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.85_f32))
                            };
                            ui.painter().line_segment(
                                [
                                    egui::pos2(row_rect.left(), row_rect.bottom()),
                                    egui::pos2(row_rect.right(), row_rect.bottom()),
                                ],
                                stroke,
                            );
                        }
                    }
                });
        });
    design::specimen_card_chrome(ui.painter(), plate.response.rect, 6.0_f32, None, p, dark);
}

fn render_image_placeholder(
    ui: &mut Ui,
    alt: &str,
    src: Option<&str>,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    let frame = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            ui.horizontal(|ui| {
                // Crisp vector picture-frame glyph.
                let (icon_rect, _) =
                    ui.allocate_exact_size(egui::vec2(22.0_f32, 18.0_f32), egui::Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(icon_rect, 3, p.plinth);
                painter.rect_stroke(
                    icon_rect,
                    3,
                    Stroke::new(1.0_f32, p.muted.gamma_multiply(0.65_f32)),
                    egui::StrokeKind::Inside,
                );
                let l = icon_rect.left();
                let t = icon_rect.top();
                let w = icon_rect.width();
                let h = icon_rect.height();
                painter.circle_filled(
                    egui::pos2(l + w * 0.32_f32, t + h * 0.34_f32),
                    1.8_f32,
                    p.accent.gamma_multiply(0.75_f32),
                );
                painter.add(egui::Shape::line(
                    vec![
                        egui::pos2(l + w * 0.14_f32, t + h * 0.80_f32),
                        egui::pos2(l + w * 0.42_f32, t + h * 0.48_f32),
                        egui::pos2(l + w * 0.62_f32, t + h * 0.66_f32),
                        egui::pos2(l + w * 0.78_f32, t + h * 0.44_f32),
                        egui::pos2(l + w * 0.90_f32, t + h * 0.80_f32),
                    ],
                    Stroke::new(1.1_f32, p.muted),
                ));

                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, "IMG", Color32::from_rgb(115, 105, 164), p);
                        if !alt.is_empty() {
                            let fmt = egui::TextFormat {
                                font_id: FontId::proportional(theme::SMALL_TEXT + 0.5_f32),
                                color: p.text,
                                ..Default::default()
                            };
                            let mut job = egui::text::LayoutJob::default();
                            append_highlighted(&mut job, alt, &fmt, needle_lower, p, dark);
                            ui.add(egui::Label::new(job).wrap().selectable(true));
                        } else {
                            ui.label(
                                RichText::new("Image placeholder (no alt text)")
                                    .size(theme::SMALL_TEXT)
                                    .italics()
                                    .color(p.muted),
                            );
                        }
                    });
                    if let Some(src) = src {
                        let caption = document::truncate_words(src, 72);
                        ui.add(
                            egui::Label::new(
                                RichText::new(caption)
                                    .monospace()
                                    .size(11.0_f32)
                                    .color(p.muted),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!(
                            "Image source (not fetched in passive HTML view):\n{src}"
                        ));
                    }
                });
            });
        });
    let _ = frame;
}

fn render_blocks(
    ui: &mut Ui,
    blocks: &[Block],
    needle_lower: &str,
    compact: bool,
    wrap_code: bool,
    salt: usize,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let body_size = if compact { 14.5_f32 } else { theme::BODY_TEXT };

    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Title(text) => {
                if idx > 0 {
                    ui.add_space(if compact { 6.0_f32 } else { 12.0_f32 });
                }
                let font_id = if is_serif_safe(text) {
                    FontId::new(
                        if compact { 23.0_f32 } else { 30.0_f32 },
                        FontFamily::Name("Studio display".into()),
                    )
                } else {
                    FontId::proportional(if compact { 19.0_f32 } else { 23.0_f32 })
                };
                let fmt = egui::TextFormat {
                    font_id,
                    color: p.text,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                append_highlighted(&mut job, text, &fmt, needle_lower, p, dark);
                ui.add(egui::Label::new(job).wrap().selectable(true));
                paint_heading_underline(ui, p);
                ui.add_space(if compact { 4.0_f32 } else { 8.0_f32 });
            }
            Block::Heading { level, text } => {
                if idx > 0 {
                    ui.add_space(match *level {
                        1 | 2 => if compact { 7.0_f32 } else { 12.0_f32 },
                        3 => if compact { 5.0_f32 } else { 9.0_f32 },
                        _ => if compact { 4.0_f32 } else { 7.0_f32 },
                    });
                }
                let (font_id, color) = match *level {
                    1 => (
                        if is_serif_safe(text) {
                            FontId::new(
                                if compact { 21.0_f32 } else { 26.0_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(if compact { 18.0_f32 } else { 21.0_f32 })
                        },
                        p.text,
                    ),
                    2 => (
                        if is_serif_safe(text) {
                            FontId::new(
                                if compact { 18.5_f32 } else { 22.5_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(if compact { 16.5_f32 } else { 19.0_f32 })
                        },
                        p.text,
                    ),
                    3 => (
                        FontId::proportional(if compact { 15.5_f32 } else { 17.5_f32 }),
                        p.text,
                    ),
                    4 => (
                        FontId::proportional(if compact { 14.5_f32 } else { 16.0_f32 }),
                        p.text,
                    ),
                    5 => (FontId::proportional(14.5_f32), p.muted),
                    _ => (FontId::proportional(13.5_f32), p.muted),
                };
                let fmt = egui::TextFormat {
                    font_id,
                    color,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                append_highlighted(&mut job, text, &fmt, needle_lower, p, dark);
                ui.add(egui::Label::new(job).wrap().selectable(true));
                ui.add_space(if compact { 2.0_f32 } else { 4.0_f32 });
            }
            Block::Paragraph { spans } => {
                let (job, links) = build_spans_job(spans, body_size, false, needle_lower, p, dark);
                ui.add(egui::Label::new(job).wrap().selectable(true));
                render_passive_links(ui, &links, p);
                ui.add_space(if compact { 4.0_f32 } else { 7.0_f32 });
            }
            Block::ListItem {
                depth,
                ordered,
                spans,
            } => {
                let indent = ((*depth).min(6) as f32) * 18.0_f32 + 4.0_f32;
                let (job, links) = build_spans_job(spans, body_size, false, needle_lower, p, dark);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.add_space(indent);
                    if let Some(num) = ordered {
                        ui.label(
                            RichText::new(format!("{num}."))
                                .monospace()
                                .size((body_size - 2.0_f32).max(12.0_f32))
                                .color(p.muted),
                        );
                    } else {
                        let glyph = match depth % 3 {
                            0 => "•",
                            1 => "◦",
                            _ => "▪",
                        };
                        ui.label(
                            RichText::new(glyph)
                                .size(body_size)
                                .color(p.accent.gamma_multiply(0.90_f32)),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(job).wrap().selectable(true));
                        render_passive_links(ui, &links, p);
                    });
                });
                ui.add_space(if compact { 2.0_f32 } else { 4.0_f32 });
            }
            Block::BlockQuote { depth, spans } => {
                let indent = ((*depth).saturating_sub(1).min(4) as f32) * 12.0_f32;
                let rail_color = if *depth <= 1 { p.accent } else { p.amber };
                let fill = p
                    .panel
                    .lerp_to_gamma(rail_color, if dark { 0.08_f32 } else { 0.055_f32 });
                let (job, links) = build_spans_job(spans, body_size, true, needle_lower, p, dark);
                ui.horizontal(|ui| {
                    if indent > 0.0_f32 {
                        ui.add_space(indent);
                    }
                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(0.75_f32, p.hairline))
                        .corner_radius(CornerRadius {
                            nw: 2,
                            sw: 2,
                            ne: 6,
                            se: 6,
                        })
                        .inner_margin(egui::Margin {
                            left: 14,
                            right: 12,
                            top: 8,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(job).wrap().selectable(true));
                                render_passive_links(ui, &links, p);
                            });
                        });
                    let r = resp.response.rect;
                    let rail = Rect::from_min_max(
                        r.min,
                        egui::pos2((r.left() + 3.0_f32).min(r.right()), r.bottom()),
                    );
                    ui.painter()
                        .rect_filled(rail, CornerRadius::same(2), rail_color);
                });
                ui.add_space(if compact { 5.0_f32 } else { 8.0_f32 });
            }
            Block::CodeBlock { language, text } => {
                let lang = language.as_deref().unwrap_or("text");
                let lang_badge = document::language_label(lang);
                let line_count = text.split('\n').count().max(1);
                let plate = egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        egui::Frame::new()
                            .fill(p.header)
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(1.0_f32));
                                ui.horizontal_wrapped(|ui| {
                                    neutral_pill(ui, &lang_badge, p.accent, p);
                                    ui.label(
                                        RichText::new(if line_count == 1 {
                                            "1 line".to_owned()
                                        } else {
                                            format!("{line_count} lines")
                                        })
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let copy_id = ui.id().with(("html-code-copy", salt, idx));
                                            copy_button_with_feedback(
                                                ui,
                                                copy_id,
                                                "Copy",
                                                "Copy code block",
                                                || text.clone(),
                                            );
                                        },
                                    );
                                });
                            });
                        let sep_y = ui.cursor().top();
                        ui.painter().line_segment(
                            [
                                egui::pos2(ui.max_rect().left(), sep_y),
                                egui::pos2(ui.max_rect().right(), sep_y),
                            ],
                            Stroke::new(1.0_f32, p.hairline),
                        );
                        if wrap_code {
                            document::code_view(ui, text, lang, true, 1);
                        } else {
                            egui::ScrollArea::horizontal()
                                .id_salt(("html-pre", salt, idx, text.len()))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    document::code_view(ui, text, lang, false, 1);
                                });
                        }
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    plate.response.rect,
                    6.0_f32,
                    None,
                    p,
                    dark,
                );
                ui.add_space(if compact { 5.0_f32 } else { 9.0_f32 });
            }
            Block::Table(table) => {
                render_table(ui, table, salt.wrapping_mul(1009) ^ idx, needle_lower, p, dark);
                ui.add_space(if compact { 5.0_f32 } else { 9.0_f32 });
            }
            Block::ImagePlaceholder { alt, src } => {
                render_image_placeholder(ui, alt, src.as_deref(), needle_lower, p, dark);
                ui.add_space(if compact { 4.0_f32 } else { 7.0_f32 });
            }
            Block::Rule => paint_rule(ui, p),
        }
    }
}

fn render_empty_or_notice_plate(
    ui: &mut Ui,
    badge: &str,
    badge_color: Color32,
    headline: &str,
    detail: &str,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let plate = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(20, 18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(READING_PLATE_MAX_W).max(1.0_f32));
            ui.horizontal_wrapped(|ui| {
                status_pill(ui, badge, badge_color, p);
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
    design::specimen_card_chrome(
        ui.painter(),
        plate.response.rect,
        8.0_f32,
        Some(badge_color),
        p,
        dark,
    );
}

fn render_reading_plate(
    ui: &mut Ui,
    compact: bool,
    inner: impl FnOnce(&mut Ui),
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let avail = ui.available_width().max(1.0_f32);
    let plate_w = avail.min(READING_PLATE_MAX_W);
    let pad_x = ((avail - plate_w) * 0.5_f32).max(0.0_f32);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0_f32;
        if pad_x > 1.0_f32 {
            ui.add_space(pad_x);
        }
        let plate = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(if compact {
                egui::Margin::symmetric(14, 11)
            } else {
                egui::Margin::symmetric(24, 20)
            })
            .show(ui, |ui| {
                ui.set_width(
                    (plate_w - if compact { 28.0_f32 } else { 48.0_f32 }).max(120.0_f32),
                );
                inner(ui);
            });
        design::specimen_card_chrome(ui.painter(), plate.response.rect, 8.0_f32, None, p, dark);
    });
}

fn render_source_plate(
    ui: &mut Ui,
    shown: &str,
    wrap: bool,
    start_line: usize,
    salt: impl std::hash::Hash,
    fill_vertical: bool,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let plate = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(0)
        .show(ui, |ui| {
            if wrap {
                egui::ScrollArea::vertical()
                    .id_salt(("html-src-wrap", salt))
                    .auto_shrink([false, !fill_vertical])
                    .show(ui, |ui| {
                        document::code_view(ui, shown, "html", true, start_line);
                    });
            } else {
                egui::ScrollArea::both()
                    .id_salt(("html-src", salt))
                    .auto_shrink([false, !fill_vertical])
                    .show(ui, |ui| {
                        document::code_view(ui, shown, "html", false, start_line);
                    });
            }
        });
    design::specimen_card_chrome(ui.painter(), plate.response.rect, 6.0_f32, None, p, dark);
}

// ---------------------------------------------------------------------------
// Public Legacy Callers: `Preview` (delivery desk) & `Document` (artifacts)
// ---------------------------------------------------------------------------

pub(super) struct Preview {
    document: Option<Reader>,
    source: String,
    more_source: bool,
}

impl Preview {
    pub(super) fn read(bytes: &[u8]) -> ai_personas::neural::Result<Self> {
        let source = std::str::from_utf8(bytes)
            .ok()
            .filter(|s| !s.contains('\0'))
            .ok_or_else(|| {
                ai_personas::neural::failure(
                    "The HTML preview requires UTF-8 text. The exact file is available to save.",
                )
            })?;
        let excerpt = prefix(source, EXCERPT_BYTES);
        Ok(Self {
            document: (bytes.len() <= PARSE_BYTES).then(|| Reader::parse(source)),
            source: excerpt.to_owned(),
            more_source: excerpt.len() < source.len(),
        })
    }

    pub(super) fn show(&self, ui: &mut Ui, reference: &str, source: &mut bool) {
        let p = theme::palette(ui);
        let wrap_id = ui.id().with(("html-preview-wrap", reference));
        let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);

        html_toolbar(ui, |ui| {
            ui.selectable_value(source, false, "Document");
            ui.selectable_value(source, true, "HTML source");
            ui.separator();
            status_pill(ui, "HTML", p.accent, p);
            if let Some(doc) = &self.document {
                if doc.table_count > 0 {
                    neutral_pill(
                        ui,
                        &format!(
                            "{} {}",
                            doc.table_count,
                            if doc.table_count == 1 { "table" } else { "tables" }
                        ),
                        p.muted,
                        p,
                    );
                }
            } else {
                status_pill(ui, "> 256 KiB", p.amber, p);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let copy_id = ui.id().with(("html-preview-copy", reference, *source));
                if *source {
                    copy_button_with_feedback(
                        ui,
                        copy_id,
                        "Copy source",
                        "Copy HTML source excerpt",
                        || self.source.clone(),
                    );
                    let wrap_label = RichText::new("Wrap")
                        .size(theme::SMALL_TEXT)
                        .color(if wrap { p.accent } else { p.text });
                    if ui
                        .add(egui::Button::new(wrap_label).small().selected(wrap))
                        .on_hover_text("Toggle soft line wrapping")
                        .clicked()
                    {
                        wrap = !wrap;
                    }
                } else if let Some(doc) = &self.document {
                    copy_button_with_feedback(
                        ui,
                        copy_id,
                        "Copy text",
                        "Copy extracted document text",
                        || doc.plain_text(),
                    );
                }
            });
        });
        ui.data_mut(|d| d.insert_temp(wrap_id, wrap));
        ui.add_space(4.0_f32);

        let height = (ui.ctx().content_rect().height() * 0.36_f32).clamp(170.0_f32, 340.0_f32);
        if *source {
            if self.source.is_empty() {
                render_empty_or_notice_plate(
                    ui,
                    "EMPTY",
                    p.muted,
                    "Empty HTML file",
                    "This file contains no markup bytes.",
                );
            } else {
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        let scroll = if wrap {
                            egui::ScrollArea::vertical()
                        } else {
                            egui::ScrollArea::both()
                        };
                        scroll
                            .id_salt(("issued-html-src", reference, wrap))
                            .auto_shrink([false, true])
                            .min_scrolled_height(height)
                            .max_height(height)
                            .show(ui, |ui| {
                                document::code_view(ui, &self.source, "html", wrap, 1);
                            });
                    });
            }
        } else if let Some(doc) = &self.document {
            if doc.blocks.is_empty() {
                render_empty_or_notice_plate(
                    ui,
                    "HTML",
                    p.muted,
                    "No readable document text",
                    "No visible body text was found in this passive preview. Switch to HTML source to inspect raw markup.",
                );
            } else {
                egui::Frame::new()
                    .fill(p.canvas)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        egui::ScrollArea::vertical()
                            .id_salt(("issued-html-doc", reference))
                            .auto_shrink([false, true])
                            .min_scrolled_height(height)
                            .max_height(height)
                            .show(ui, |ui| {
                                render_reading_plate(ui, true, |ui| {
                                    render_blocks(ui, &doc.blocks, "", true, false, 1);
                                });
                            });
                    });
            }
        } else {
            render_empty_or_notice_plate(
                ui,
                "OVERSIZED",
                p.amber,
                "Document exceeds the 256 KiB inline preview cap",
                "Switch to HTML source for a highlighted excerpt, or open the full file in the File Desk for the complete reading view.",
            );
        }

        if (*source && self.more_source)
            || (!*source && self.document.as_ref().is_some_and(|d| d.truncated))
        {
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new("Showing an excerpt · open the full file for complete contents.")
                    .size(theme::SMALL_TEXT)
                    .color(p.muted),
            );
        }
    }
}

pub(super) struct Document {
    source: String,
    reading: Reader,
}

impl Document {
    pub fn new(source: String) -> Self {
        let reading =
            Reader::parse_with_limit(&source, source.len().saturating_mul(2).max(64 * 1024), FULL_MAX_BLOCKS);
        Self { source, reading }
    }

    pub fn show(&self, ui: &mut Ui, source: &mut bool, page: &mut usize) {
        let base_id = ui.id().with("html-doc-state");
        let search_id = base_id.with("search");
        let wrap_id = base_id.with("wrap");
        let mut search = ui
            .data(|d| d.get_temp::<String>(search_id))
            .unwrap_or_default();
        let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);

        self.show_with_state(ui, source, page, &mut wrap, &mut search, false, false);

        ui.data_mut(|d| {
            d.insert_temp(search_id, search);
            d.insert_temp(wrap_id, wrap);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn show_with_state(
        &self,
        ui: &mut Ui,
        source: &mut bool,
        page: &mut usize,
        wrap: &mut bool,
        search: &mut String,
        source_truncated: bool,
        hosted_chrome: bool,
    ) {
        let p = theme::palette(ui);
        let needle_lower = search.trim().to_lowercase();
        let match_count = if *source {
            count_ci(&self.source, &needle_lower)
        } else {
            self.reading.total_matches(&needle_lower)
        };

        if !hosted_chrome {
            html_toolbar(ui, |ui| {
                let reading_clicked = ui.selectable_value(source, false, "Document").changed();
                let html_clicked = ui.selectable_value(source, true, "HTML source").changed();
                if reading_clicked || html_clicked {
                    *page = 0;
                }
                ui.separator();
                status_pill(ui, "HTML", p.accent, p);
                neutral_pill(ui, "Passive", p.muted, p);
                if !*source && self.reading.table_count > 0 {
                    neutral_pill(
                        ui,
                        &format!(
                            "{} {}",
                            self.reading.table_count,
                            if self.reading.table_count == 1 {
                                "table"
                            } else {
                                "tables"
                            }
                        ),
                        p.muted,
                        p,
                    );
                }
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(search)
                        .desired_width(170.0_f32)
                        .hint_text("Find in document…"),
                );
                if !needle_lower.is_empty() {
                    let color = if match_count > 0 { p.amber } else { p.muted };
                    neutral_pill(
                        ui,
                        &format!(
                            "{match_count} {}",
                            if match_count == 1 { "match" } else { "matches" }
                        ),
                        p.ink(color),
                        p,
                    );
                    if ui.small_button("×").on_hover_text("Clear search").clicked() {
                        search.clear();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let copy_src_id = ui.id().with("html-doc-copy-src");
                    let copy_txt_id = ui.id().with("html-doc-copy-txt");
                    if *source {
                        copy_button_with_feedback(
                            ui,
                            copy_src_id,
                            "Copy source",
                            "Copy full HTML source",
                            || self.source.clone(),
                        );
                        let wrap_label = RichText::new("Wrap")
                            .size(theme::SMALL_TEXT)
                            .color(if *wrap { p.accent } else { p.text });
                        if ui
                            .add(egui::Button::new(wrap_label).small().selected(*wrap))
                            .on_hover_text("Toggle soft line wrapping")
                            .clicked()
                        {
                            *wrap = !*wrap;
                        }
                    } else {
                        copy_button_with_feedback(
                            ui,
                            copy_src_id,
                            "Copy source",
                            "Copy raw HTML source",
                            || self.source.clone(),
                        );
                        copy_button_with_feedback(
                            ui,
                            copy_txt_id,
                            "Copy text",
                            "Copy extracted plain text",
                            || self.reading.plain_text(),
                        );
                    }
                });
            });

            ui.add_space(5.0_f32);
        } else if !needle_lower.is_empty() && (*source || match_count > 0) {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0_f32;
                ui.add_space(2.0_f32);
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 22.0_f32;
                    egui::Sides::new()
                        .shrink_left()
                        .height(24.0_f32)
                        .spacing(8.0_f32)
                        .show(
                            ui,
                            |ui| {
                                let color = if match_count > 0 { p.amber } else { p.muted };
                                neutral_pill(
                                    ui,
                                    &format!(
                                        "{match_count} {}",
                                        if match_count == 1 { "match" } else { "matches" }
                                    ),
                                    p.ink(color),
                                    p,
                                );
                            },
                            |_ui| {},
                        );
                });
                ui.add_space(1.0_f32);
                design::divider_h(ui);
            });
        }

        if source_truncated {
            ui.label(
                RichText::new("Showing the first 8 MiB of this HTML file.")
                    .size(theme::SMALL_TEXT)
                    .color(p.ink(p.amber)),
            );
            ui.add_space(3.0_f32);
        }

        if *source {
            if self.source.is_empty() {
                render_empty_or_notice_plate(
                    ui,
                    "EMPTY",
                    p.muted,
                    "Empty HTML file",
                    "This file contains no HTML markup.",
                );
                return;
            }
            let (shown, start_line) = if self.source.len() > 64 * 1024 {
                let slice = super::artifacts::source_page(ui, &self.source, page);
                let offset = (slice.as_ptr() as usize).saturating_sub(self.source.as_ptr() as usize);
                let line = if offset <= self.source.len() && self.source.is_char_boundary(offset) {
                    self.source[..offset].bytes().filter(|&b| b == b'\n').count() + 1
                } else {
                    1
                };
                (slice, line)
            } else {
                (self.source.as_str(), 1)
            };
            render_source_plate(ui, shown, *wrap, start_line, (*page, *wrap), true);
            return;
        }

        let blocks = &self.reading.blocks;
        if blocks.is_empty() {
            render_empty_or_notice_plate(
                ui,
                "HTML",
                p.muted,
                "No readable document text",
                "No visible body text was extracted from this document. Switch to HTML source to inspect its markup.",
            );
            return;
        }

        let filtered: Vec<&Block> = if needle_lower.is_empty() {
            Vec::new()
        } else {
            blocks
                .iter()
                .filter(|b| b.count_matches(&needle_lower) > 0)
                .collect()
        };

        if !needle_lower.is_empty() {
            if filtered.is_empty() {
                render_empty_or_notice_plate(
                    ui,
                    "FIND",
                    p.muted,
                    "No matching blocks",
                    "No visible text, heading, list item, or table cell matches the current query.",
                );
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt(("html-reading-search", &needle_lower))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let owned: Vec<Block> = filtered.into_iter().cloned().collect();
                    render_reading_plate(ui, false, |ui| {
                        render_blocks(ui, &owned, &needle_lower, false, *wrap, 77);
                    });
                    ui.add_space(10.0_f32);
                });
            return;
        }

        let count = blocks.len().div_ceil(FULL_PAGE_BLOCKS).max(1);
        *page = (*page).min(count.saturating_sub(1));
        if count > 1 {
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
                                if ui
                                    .add_enabled(
                                        *page > 0,
                                        egui::Button::new(RichText::new("‹").size(13.0_f32))
                                            .small()
                                            .frame_when_inactive(false),
                                    )
                                    .on_hover_text("Previous section")
                                    .clicked()
                                {
                                    *page = page.saturating_sub(1);
                                }
                                ui.label(
                                    RichText::new(format!("Section {} / {count}", *page + 1))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                                if ui
                                    .add_enabled(
                                        *page + 1 < count,
                                        egui::Button::new(RichText::new("›").size(13.0_f32))
                                            .small()
                                            .frame_when_inactive(false),
                                    )
                                    .on_hover_text("Next section")
                                    .clicked()
                                {
                                    *page += 1;
                                }
                            },
                            |_ui| {},
                        );
                });
                ui.add_space(1.0_f32);
                design::divider_h(ui);
            });
        }

        let start = *page * FULL_PAGE_BLOCKS;
        let end = (start + FULL_PAGE_BLOCKS).min(blocks.len());
        egui::ScrollArea::vertical()
            .id_salt(("html-reading", *page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                render_reading_plate(ui, false, |ui| {
                    render_blocks(ui, &blocks[start..end], "", false, *wrap, *page + 10);
                });
                ui.add_space(12.0_f32);
            });
    }
}

/// Pre-parsed passive HTML fragment (used by Jupyter notebook `text/html` outputs
/// such as DataFrames and rich HTML displays without re-parsing on every frame).
pub(crate) struct PassiveFragment {
    reader: Reader,
}

impl PassiveFragment {
    pub(crate) fn parse(html: &str) -> Self {
        Self {
            reader: Reader::parse_with_limit(html, 256 * 1024, 240),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.reader.blocks.is_empty()
    }

    pub(crate) fn plain_text(&self) -> String {
        self.reader.plain_text()
    }

    pub(crate) fn count_matches(&self, needle_lower: &str) -> usize {
        self.reader.total_matches(needle_lower)
    }

    pub(crate) fn show(&self, ui: &mut Ui, needle_lower: &str, salt: usize) {
        if self.reader.blocks.is_empty() {
            return;
        }
        render_blocks(ui, &self.reader.blocks, needle_lower, true, false, salt);
    }
}

// ---------------------------------------------------------------------------
// First-class `RendererRegistry` entry (`builtin.html`)
// ---------------------------------------------------------------------------

pub(crate) struct HtmlDocRenderer {
    descriptor: RendererDescriptor,
}

impl HtmlDocRenderer {
    pub(crate) fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.html",
                "Document",
                RendererGroup::Primary,
                88,
                Some(MAX_RENDERER_BYTES),
                true,
                "Passive editorial HTML reader with tables, lists, blockquotes, and highlighted source",
            ),
        }
    }
}

pub(crate) fn renderer() -> Arc<dyn FileRenderer> {
    Arc::new(HtmlDocRenderer::new())
}

impl FileRenderer for HtmlDocRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let fmt = probe.format_id.to_ascii_lowercase();
        let ext = probe.ext.to_ascii_lowercase();
        if matches!(fmt.as_str(), "html" | "htm" | "xhtml")
            || matches!(ext.as_str(), "html" | "htm" | "xhtml")
            || probe.declared_mime.eq_ignore_ascii_case("text/html")
            || probe.declared_mime.eq_ignore_ascii_case("application/xhtml+xml")
        {
            return Some(88);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (source, truncated) = input.read_text_capped(MAX_RENDERER_BYTES)?;
        Ok(Box::new(HtmlRenderedView {
            doc: Document::new(source),
            truncated,
            show_source: false,
            page: 0,
            wrap: false,
            search: String::new(),
            hosted_chrome: true,
        }))
    }
}

struct HtmlRenderedView {
    doc: Document,
    truncated: bool,
    show_source: bool,
    page: usize,
    wrap: bool,
    search: String,
    hosted_chrome: bool,
}

impl RenderedView for HtmlRenderedView {
    fn renderer_id(&self) -> &str {
        "builtin.html"
    }

    fn label(&self) -> &str {
        "Document"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: true,
        }
    }

    fn set_hosted_chrome(&mut self, hosted: bool) {
        self.hosted_chrome = hosted;
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        let needle = self.search.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        let count = if self.show_source {
            count_ci(&self.doc.source, &needle)
        } else {
            self.doc.reading.total_matches(&needle)
        };
        Some((usize::from(count > 0), count))
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(query) => {
                self.search = query;
                self.page = 0;
            }
            ViewCommand::Copy => {
                let text = if self.show_source {
                    self.doc.source.clone()
                } else {
                    self.doc.reading.plain_text()
                };
                ctx.copy_text(text);
            }
            ViewCommand::ToggleWrap => {
                self.wrap = !self.wrap;
            }
            ViewCommand::ResetZoom => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![
            MetadataChip::tinted("HTML", theme::ACCENT),
            MetadataChip::plain("Passive"),
        ];
        let blocks = self.doc.reading.blocks.len();
        chips.push(MetadataChip::plain(format!(
            "{blocks} {}",
            if blocks == 1 { "block" } else { "blocks" }
        )));
        if self.doc.reading.table_count > 0 {
            let t = self.doc.reading.table_count;
            chips.push(MetadataChip::plain(format!(
                "{t} {}",
                if t == 1 { "table" } else { "tables" }
            )));
        }
        if self.doc.reading.link_count > 0 {
            let l = self.doc.reading.link_count;
            chips.push(MetadataChip::plain(format!(
                "{l} {}",
                if l == 1 { "link" } else { "links" }
            )));
        }
        if self.doc.reading.image_count > 0 {
            let i = self.doc.reading.image_count;
            chips.push(MetadataChip::plain(format!(
                "{i} {}",
                if i == 1 { "image" } else { "images" }
            )));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        self.doc.show_with_state(
            ui,
            &mut self.show_source,
            &mut self.page,
            &mut self.wrap,
            &mut self.search,
            self.truncated,
            self.hosted_chrome,
        );
    }
}
