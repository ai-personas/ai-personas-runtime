//! Shared `syntect` syntax highlighter and domain fallback tokenizers.
//!
//! Exposed `pub(crate)` so other desktop renderers can reuse `syntect` syntax
//! resolution and the 9 domain tokenizers (Markdown, Verilog/SystemVerilog, VHDL,
//! SPICE, Gerber/Excellon, KiCad S-expressions, structured logs, TOML/INI, and
//! C-style shaders/systems languages).

use crate::desktop::{document, theme};
use eframe::egui::{self, Color32};
use egui_extras::syntax_highlighting::{self, CodeTheme, SyntectSettings};
use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

pub(crate) const MAX_CHUNK_BYTES: usize = 64 * 1024;
pub(crate) const MAX_HIGHLIGHT_LINE_BYTES: usize = 4096;

pub(crate) fn syntect_settings() -> &'static SyntectSettings {
    static SETTINGS: OnceLock<SyntectSettings> = OnceLock::new();
    SETTINGS.get_or_init(SyntectSettings::default)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FallbackKind {
    Markdown,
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
pub(crate) enum HighlightBackend {
    Syntect(String),
    Fallback(FallbackKind),
}

#[derive(Clone, Debug)]
pub(crate) struct StyledSpan {
    pub(crate) range: Range<usize>,
    pub(crate) color: Color32,
    pub(crate) italics: bool,
    pub(crate) bold: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct FallbackPalette {
    pub(crate) plain: Color32,
    pub(crate) comment: Color32,
    pub(crate) keyword: Color32,
    pub(crate) heading: Color32,
    pub(crate) string: Color32,
    pub(crate) number: Color32,
    pub(crate) type_or_key: Color32,
    pub(crate) teal: Color32,
    pub(crate) purple: Color32,
    pub(crate) punct: Color32,
    pub(crate) error: Color32,
}

impl FallbackPalette {
    pub(crate) fn new(p: theme::Palette, dark: bool) -> Self {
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
            heading: p.ink(p.accent),
            string: p.ink_on(theme::GREEN, bg),
            number: p.ink_on(p.amber, bg),
            type_or_key: p.ink_on(blue, bg),
            teal: p.ink_on(p.teal, bg),
            purple: p.ink_on(p.purple, bg),
            punct: p.ink_on(
                p.muted
                    .lerp_to_gamma(p.text, if dark { 0.30_f32 } else { 0.25_f32 }),
                bg,
            ),
            error: p.ink_on(coral, bg),
        }
    }
}

pub(crate) fn resolve_backend(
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

    // Dedicated domain highlighters for Markdown / engineering / EDA / log formats
    match token.as_str() {
        "md" | "mdx" | "markdown" | "mdown" | "mkd" | "mkdn" | "text/markdown"
        | "text/x-markdown" => {
            let label = if token == "mdx" { "MDX" } else { "MARKDOWN" };
            return (
                HighlightBackend::Fallback(FallbackKind::Markdown),
                label.into(),
            );
        }
        "v" | "vh" | "verilog" => {
            return (
                HighlightBackend::Fallback(FallbackKind::HdlVerilog),
                "VERILOG".into(),
            );
        }
        "sv" | "svh" | "systemverilog" => {
            return (
                HighlightBackend::Fallback(FallbackKind::HdlVerilog),
                "SYSTEMVERILOG".into(),
            );
        }
        "vhd" | "vhdl" => {
            return (
                HighlightBackend::Fallback(FallbackKind::HdlVhdl),
                "VHDL".into(),
            );
        }
        "cir" | "sp" | "spice" | "net" | "scs" => {
            return (
                HighlightBackend::Fallback(FallbackKind::Spice),
                "SPICE".into(),
            );
        }
        "drl" | "xln" | "exc" => {
            return (
                HighlightBackend::Fallback(FallbackKind::Gerber),
                "EXCELLON".into(),
            );
        }
        "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gko" | "gml" | "gm1"
        | "gm2" | "gm3" | "gbr" | "ger" | "gerber" => {
            return (
                HighlightBackend::Fallback(FallbackKind::Gerber),
                "GERBER".into(),
            );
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

pub(crate) fn looks_like_log_line(line: &str) -> bool {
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

pub(crate) fn clamp_char_boundary(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn highlight_chunk(
    backend: &HighlightBackend,
    text: &str,
    lines: &[Range<usize>],
    chunk: Range<usize>,
    ctx: &egui::Context,
    style: &egui::Style,
    p: theme::Palette,
    dark: bool,
) -> Vec<Vec<StyledSpan>> {
    match backend {
        HighlightBackend::Syntect(syntax_name) => {
            highlight_chunk_syntect(text, lines, chunk, syntax_name, ctx, style, p, dark)
        }
        HighlightBackend::Fallback(kind) => {
            let palette = FallbackPalette::new(p, dark);
            let mut out = Vec::with_capacity(chunk.len());
            for line_idx in chunk {
                let line = &text[lines[line_idx].clone()];
                let prefix_end = clamp_char_boundary(line, MAX_HIGHLIGHT_LINE_BYTES);
                let mut spans = highlight_fallback_line(&line[..prefix_end], *kind, palette);
                if prefix_end < line.len() {
                    spans.push(StyledSpan {
                        range: prefix_end..line.len(),
                        color: palette.plain,
                        italics: false,
                        bold: false,
                    });
                }
                out.push(spans);
            }
            out
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn highlight_chunk_syntect(
    text: &str,
    lines: &[Range<usize>],
    chunk: Range<usize>,
    syntax_name: &str,
    ctx: &egui::Context,
    style: &egui::Style,
    p: theme::Palette,
    dark: bool,
) -> Vec<Vec<StyledSpan>> {
    let mut combined = String::new();
    let mut line_slices: Vec<(usize, usize, usize)> = Vec::with_capacity(chunk.len());
    let mut too_large = false;
    for line_idx in chunk.clone() {
        let line = &text[lines[line_idx].clone()];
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
            let line = &text[lines[line_idx].clone()];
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
                    bold: false,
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
                    bold: false,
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
                bold: false,
            });
        }
    }
    per_line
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
                bold: false,
            });
        }
    }
    spans
}

pub(crate) fn highlight_fallback_line(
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
            bold: false,
        }],
        FallbackKind::Markdown => highlight_markdown_line(line, pal),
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

fn push_styled_span(
    out: &mut Vec<StyledSpan>,
    range: Range<usize>,
    color: Color32,
    italics: bool,
    bold: bool,
) {
    if range.start >= range.end {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.range.end == range.start
            && last.color == color
            && last.italics == italics
            && last.bold == bold
        {
            last.range.end = range.end;
            return;
        }
    }
    out.push(StyledSpan {
        range,
        color,
        italics,
        bold,
    });
}

fn push_span(out: &mut Vec<StyledSpan>, range: Range<usize>, color: Color32, italics: bool) {
    push_styled_span(out, range, color, italics, false);
}

fn is_markdown_hr(trimmed: &str) -> bool {
    let mut marker: Option<u8> = None;
    let mut count = 0_usize;
    for b in trimmed.bytes() {
        if matches!(b, b' ' | b'\t') {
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

pub(crate) fn highlight_markdown_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let leading_ws = bytes
        .iter()
        .take_while(|&&b| matches!(b, b' ' | b'\t'))
        .count();
    let rest = &line[leading_ws..];

    // ATX headings (`#`..`###### `): NEVER comment-dimmed/italic — accent bold!
    if rest.starts_with('#') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && rest
                .as_bytes()
                .get(hashes)
                .is_none_or(|&b| matches!(b, b' ' | b'\t'))
        {
            let mut out = Vec::new();
            if leading_ws > 0 {
                push_styled_span(&mut out, 0..leading_ws, pal.plain, false, false);
            }
            push_styled_span(&mut out, leading_ws..len, pal.heading, false, true);
            return out;
        }
    }

    // Fenced code block delimiters (``` / ~~~)
    if rest.starts_with("```") || rest.starts_with("~~~") {
        return vec![StyledSpan {
            range: 0..len,
            color: pal.type_or_key,
            italics: false,
            bold: false,
        }];
    }

    // Horizontal rules (`---`, `***`, `___`)
    if is_markdown_hr(rest) {
        return vec![StyledSpan {
            range: 0..len,
            color: pal.comment,
            italics: false,
            bold: false,
        }];
    }

    // Blockquotes (`> ...`)
    if rest.starts_with('>') {
        let mut out = Vec::new();
        if leading_ws > 0 {
            push_styled_span(&mut out, 0..leading_ws, pal.plain, false, false);
        }
        push_styled_span(&mut out, leading_ws..len, pal.teal, true, false);
        return out;
    }

    let mut out = Vec::new();
    let mut i = 0_usize;
    if leading_ws > 0 {
        push_styled_span(&mut out, 0..leading_ws, pal.plain, false, false);
        i = leading_ws;
    }

    // Unordered, task, and ordered list markers
    if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        push_styled_span(&mut out, i..(i + 1), pal.keyword, false, true);
        i += 1;
        if i < len && bytes[i] == b' ' {
            push_styled_span(&mut out, i..(i + 1), pal.plain, false, false);
            i += 1;
        }
        if line[i..].starts_with("[ ] ")
            || line[i..].starts_with("[x] ")
            || line[i..].starts_with("[X] ")
        {
            push_styled_span(&mut out, i..(i + 3), pal.number, false, true);
            i += 3;
        }
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && digits <= 9
            && matches!(rest.as_bytes().get(digits), Some(b'.' | b')'))
            && rest.as_bytes().get(digits + 1) == Some(&b' ')
        {
            let marker_end = i + digits + 1;
            push_styled_span(&mut out, i..marker_end, pal.keyword, false, true);
            i = marker_end;
        }
    }

    // Inline Markdown spans: `code`, **bold**, [label](url), table pipes `|`
    while i < len {
        let b = bytes[i];
        if b == b'`' {
            let start = i;
            let ticks = line[i..].bytes().take_while(|&c| c == b'`').count();
            i += ticks;
            while i < len {
                if bytes[i] == b'`' {
                    let run = line[i..].bytes().take_while(|&c| c == b'`').count();
                    i += run;
                    if run == ticks {
                        break;
                    }
                    continue;
                }
                i = step_utf8(line, i);
            }
            push_styled_span(&mut out, start..i, pal.purple, false, false);
            continue;
        }
        if b == b'*' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            let mut closed = false;
            while i + 1 < len {
                if bytes[i] == b'*' && bytes[i + 1] == b'*' {
                    i += 2;
                    closed = true;
                    break;
                }
                i = step_utf8(line, i);
            }
            if closed {
                push_styled_span(&mut out, start..i, pal.keyword, false, true);
                continue;
            }
            push_styled_span(&mut out, start..(start + 2), pal.punct, false, false);
            i = start + 2;
            continue;
        }
        if b == b'[' {
            if let Some(close_br) = line[i..].find("](") {
                let link_mid = i + close_br;
                if let Some(close_p) = line[(link_mid + 2)..].find(')') {
                    let end = link_mid + 2 + close_p + 1;
                    push_styled_span(&mut out, i..(link_mid + 1), pal.type_or_key, false, false);
                    push_styled_span(&mut out, (link_mid + 1)..end, pal.teal, false, false);
                    i = end;
                    continue;
                }
            }
        }
        if b == b'|' {
            push_styled_span(&mut out, i..(i + 1), pal.punct, false, false);
            i += 1;
            continue;
        }
        let next = step_utf8(line, i);
        push_styled_span(&mut out, i..next, pal.plain, false, false);
        i = next;
    }
    out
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

pub(crate) fn highlight_verilog_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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
                && bytes.get(i + 1).is_some_and(|c| {
                    matches!(
                        c,
                        b'b' | b'B'
                            | b'h'
                            | b'H'
                            | b'd'
                            | b'D'
                            | b'o'
                            | b'O'
                            | b'0'
                            | b'1'
                            | b'x'
                            | b'X'
                            | b'z'
                            | b'Z'
                    )
                }))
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

pub(crate) fn highlight_vhdl_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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

pub(crate) fn highlight_spice_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('*') || trimmed.starts_with(';') {
        return vec![StyledSpan {
            range: 0..line.len(),
            color: pal.comment,
            italics: true,
            bold: false,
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
                b'R' | b'C'
                    | b'L'
                    | b'V'
                    | b'I'
                    | b'M'
                    | b'Q'
                    | b'D'
                    | b'J'
                    | b'X'
                    | b'E'
                    | b'G'
                    | b'F'
                    | b'H'
                    | b'B'
                    | b'K'
                    | b'T'
                    | b'U'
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

pub(crate) fn highlight_gerber_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("G04") || trimmed.starts_with(';') {
        return vec![StyledSpan {
            range: 0..line.len(),
            color: pal.comment,
            italics: true,
            bold: false,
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

pub(crate) fn highlight_sexpr_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'(' | b')' | b'"' | b';')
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

pub(crate) fn highlight_log_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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

pub(crate) fn highlight_toml_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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

pub(crate) fn highlight_cstyle_line(line: &str, pal: FallbackPalette) -> Vec<StyledSpan> {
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
