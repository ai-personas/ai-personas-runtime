//! Shared, selectable Markdown and source presentation for messages and files.
use super::{design, theme};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Stroke, Ui,
};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
pub(crate) mod edition_links;
mod issued_text;
pub(crate) use issued_text::Files;
use issued_text::Runs;

const MAX_CACHED_MARKDOWN_BYTES: usize = 256 * 1024;
const MAX_EXCERPT_CACHE_ENTRIES: usize = 512;
const MAX_PARSED_MARKDOWN_ENTRIES: usize = 128;
const MAX_TRACKED_LOCAL_IMAGE_URIS: usize = 512;

type ParsedEvents = Arc<[(Event<'static>, std::ops::Range<usize>)]>;

struct ExcerptEntry {
    source: Arc<str>,
    limit: usize,
    output: String,
    stamp: u64,
}

#[derive(Default)]
struct ExcerptCache {
    clock: u64,
    entries: HashMap<(u64, usize, usize), ExcerptEntry>,
}

struct ParsedEntry {
    source: Arc<str>,
    events: ParsedEvents,
    stamp: u64,
}

#[derive(Default)]
struct ParsedMarkdownCache {
    clock: u64,
    entries: HashMap<(u64, usize), ParsedEntry>,
}

fn content_digest(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn evict_oldest_entries<K: Eq + std::hash::Hash + Copy, V>(
    entries: &mut HashMap<K, V>,
    stamp_of: impl Fn(&V) -> u64,
    keep_at_most: usize,
) {
    if entries.len() <= keep_at_most {
        return;
    }
    let mut ranked: Vec<(u64, K)> = entries
        .iter()
        .map(|(&k, v)| (stamp_of(v), k))
        .collect();
    ranked.sort_unstable_by_key(|&(stamp, _)| stamp);
    let drop_count = entries.len().saturating_sub(keep_at_most);
    for (_, key) in ranked.into_iter().take(drop_count) {
        entries.remove(&key);
    }
}

fn excerpt_cache() -> &'static Mutex<ExcerptCache> {
    static CACHE: OnceLock<Mutex<ExcerptCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ExcerptCache::default()))
}

fn parsed_markdown_cache() -> &'static Mutex<ParsedMarkdownCache> {
    static CACHE: OnceLock<Mutex<ParsedMarkdownCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ParsedMarkdownCache::default()))
}

fn parse_markdown_events(text: &str) -> ParsedEvents {
    Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
    .into_offset_iter()
    .map(|(event, span)| (event.into_static(), span))
    .collect::<Vec<_>>()
    .into()
}

fn cached_markdown_events(text: &str) -> ParsedEvents {
    if text.len() > MAX_CACHED_MARKDOWN_BYTES {
        return parse_markdown_events(text);
    }
    let key = (content_digest(text), text.len());
    {
        let mut guard = parsed_markdown_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = &mut *guard;
        if let Some(entry) = cache.entries.get_mut(&key) {
            if entry.source.as_ref() == text {
                cache.clock = cache.clock.wrapping_add(1);
                entry.stamp = cache.clock;
                return Arc::clone(&entry.events);
            }
        }
    }
    let events = parse_markdown_events(text);
    let mut guard = parsed_markdown_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = &mut *guard;
    if cache.entries.len() >= MAX_PARSED_MARKDOWN_ENTRIES && !cache.entries.contains_key(&key) {
        evict_oldest_entries(
            &mut cache.entries,
            |entry| entry.stamp,
            MAX_PARSED_MARKDOWN_ENTRIES * 3 / 4,
        );
    }
    cache.clock = cache.clock.wrapping_add(1);
    let stamp = cache.clock;
    cache.entries.insert(
        key,
        ParsedEntry {
            source: Arc::from(text),
            events: Arc::clone(&events),
            stamp,
        },
    );
    events
}

fn local_image_uris() -> &'static Mutex<BTreeSet<String>> {
    static URIS: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    URIS.get_or_init(|| Mutex::new(BTreeSet::new()))
}

fn resolve_local_image_uri(base: &std::path::Path, target: &str) -> Option<String> {
    let path = url::Url::from_directory_path(base)
        .ok()
        .and_then(|b| b.join(target).ok())
        .and_then(|u| u.to_file_path().ok())?;
    Some(format!("file://{}", path.display()))
}

fn record_local_image_uri(uri: &str) {
    let mut guard = local_image_uris()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= MAX_TRACKED_LOCAL_IMAGE_URIS && !guard.contains(uri) {
        if let Some(oldest) = guard.iter().next().cloned() {
            guard.remove(&oldest);
        }
    }
    guard.insert(uri.to_owned());
}

/// Invalidate only the local `file://` images referenced by one workspace Markdown
/// document, leaving every other cached image across Studio untouched.
pub(super) fn forget_local_images_for(
    ctx: &egui::Context,
    text: &str,
    base: &std::path::Path,
) {
    if !text.contains("![") {
        return;
    }
    let events = cached_markdown_events(text);
    let mut uris = Vec::new();
    for (event, _) in events.iter() {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            if let Some(uri) = resolve_local_image_uri(base, dest_url.as_ref()) {
                uris.push(uri);
            }
        }
    }
    if uris.is_empty() {
        return;
    }
    {
        let mut guard = local_image_uris()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for uri in &uris {
            guard.remove(uri);
        }
    }
    for uri in uris {
        ctx.forget_image(&uri);
    }
}

/// Invalidate only the local `file://` images previously loaded by workspace
/// Markdown previews, leaving every other cached image across Studio untouched.
pub(super) fn forget_local_images(ctx: &egui::Context) {
    let uris: Vec<String> = {
        let mut guard = local_image_uris()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard).into_iter().collect()
    };
    for uri in uris {
        ctx.forget_image(&uri);
    }
}

fn compute_excerpt(text: &str, limit: usize) -> String {
    let mut plain = String::new();
    for event in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Text(text) | Event::Code(text) => plain.push_str(&text),
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::CodeBlock,
            ) => plain.push(' '),
            _ => {}
        }
    }
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_words(&plain, limit)
}

/// A short reading preview, with Markdown formatting removed before truncation.
/// The full source and formatted message remain available in the conversation.
pub fn excerpt(text: &str, limit: usize) -> String {
    if text.len() > MAX_CACHED_MARKDOWN_BYTES {
        return compute_excerpt(text, limit);
    }
    let key = (content_digest(text), text.len(), limit);
    {
        let mut guard = excerpt_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = &mut *guard;
        if let Some(entry) = cache.entries.get_mut(&key) {
            if entry.source.as_ref() == text && entry.limit == limit {
                cache.clock = cache.clock.wrapping_add(1);
                entry.stamp = cache.clock;
                return entry.output.clone();
            }
        }
    }
    let output = compute_excerpt(text, limit);
    let mut guard = excerpt_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = &mut *guard;
    if cache.entries.len() >= MAX_EXCERPT_CACHE_ENTRIES && !cache.entries.contains_key(&key) {
        evict_oldest_entries(
            &mut cache.entries,
            |entry| entry.stamp,
            MAX_EXCERPT_CACHE_ENTRIES * 3 / 4,
        );
    }
    cache.clock = cache.clock.wrapping_add(1);
    let stamp = cache.clock;
    cache.entries.insert(
        key,
        ExcerptEntry {
            source: Arc::from(text),
            limit,
            output: output.clone(),
            stamp,
        },
    );
    output
}

/// Truncate `text` to at most `limit` characters on a clean word boundary,
/// snapping back to the last ASCII whitespace within 16 chars of the cutoff
/// (when present in the second half of the window) and trimming dangling
/// punctuation before appending `'…'`.
pub(crate) fn truncate_words(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(limit).collect();
    truncate_head(head, chars.next(), limit)
}

pub(crate) fn truncate_head(head: String, next: Option<char>, limit: usize) -> String {
    let Some(next) = next else {
        return head;
    };
    let at_boundary = next.is_ascii_whitespace()
        || head.chars().next_back().is_some_and(|c| c.is_ascii_whitespace());
    let slice = if at_boundary {
        head.as_str()
    } else {
        let floor = (limit / 2).max(limit.saturating_sub(16));
        let mut split = None;
        for (char_pos, (byte_pos, c)) in head.char_indices().enumerate() {
            if char_pos >= floor && c.is_ascii_whitespace() {
                split = Some(byte_pos);
            }
        }
        split.map_or(head.as_str(), |byte_pos| &head[..byte_pos])
    };
    let trimmed = slice.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '—' | '–' | '-' | '(')
    });
    let mut out = if trimmed.is_empty() {
        head.trim_end().to_owned()
    } else {
        trimmed.to_owned()
    };
    out.push('…');
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyntaxFamily {
    Json,
    HashComments,
    CStyle,
    Markup,
    SExpr,
    Sql,
    CamTrace,
    Plain,
}

fn syntax_family(language: &str) -> SyntaxFamily {
    match language.trim().to_ascii_lowercase().as_str() {
        "json" | "jsonl" | "geojson" | "kicad_pro" => SyntaxFamily::Json,
        "py" | "python" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "ini"
        | "cfg" | "conf" | "env" | "makefile" | "mk" | "cmake" | "dockerfile" | "r" | "rb"
        | "pl" | "nix" | "tf" => SyntaxFamily::HashComments,
        "rs" | "rust" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "js" | "jsx" | "mjs"
        | "cjs" | "ts" | "tsx" | "java" | "go" | "cs" | "swift" | "kt" | "zig" | "glsl"
        | "wgsl" | "css" | "scss" | "v" | "sv" | "vh" | "ld" | "s" | "asm" => SyntaxFamily::CStyle,
        "html" | "htm" | "xml" | "svg" | "xaml" | "plist" | "kicad_wks" => SyntaxFamily::Markup,
        "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym" | "lisp" | "scm" | "clj"
        | "sexp" => SyntaxFamily::SExpr,
        "sql" => SyntaxFamily::Sql,
        "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp"
        | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" | "vcd" | "spice" | "cir"
        | "sp" | "net" => SyntaxFamily::CamTrace,
        _ => SyntaxFamily::Plain,
    }
}

pub(super) fn language_label(language: &str) -> String {
    let norm = language.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" | "txt" | "text" => "TEXT".into(),
        "rs" | "rust" => "RUST".into(),
        "py" | "python" => "PYTHON".into(),
        "c" => "C".into(),
        "h" => "C HEADER".into(),
        "cc" | "cpp" | "cxx" => "C++".into(),
        "hpp" | "hh" => "C++ HEADER".into(),
        "js" | "mjs" | "cjs" => "JAVASCRIPT".into(),
        "ts" => "TYPESCRIPT".into(),
        "tsx" | "jsx" => norm.to_ascii_uppercase(),
        "json" | "jsonl" => "JSON".into(),
        "md" | "markdown" => "MARKDOWN".into(),
        "sh" | "bash" | "zsh" => "SHELL".into(),
        "toml" => "TOML".into(),
        "yaml" | "yml" => "YAML".into(),
        "sql" => "SQL".into(),
        "html" | "htm" => "HTML".into(),
        "xml" => "XML".into(),
        "svg" => "SVG".into(),
        "csv" => "CSV".into(),
        "tsv" => "TSV".into(),
        "kicad_sch" => "KICAD SCH".into(),
        "kicad_pcb" => "KICAD PCB".into(),
        "kicad_pro" => "KICAD PRO".into(),
        "vcd" => "VCD TRACE".into(),
        "cir" | "sp" | "spice" => "SPICE".into(),
        other => other.chars().take(12).flat_map(char::to_uppercase).collect(),
    }
}

#[derive(Clone, Copy)]
struct SyntaxColors {
    plain: Color32,
    comment: Color32,
    keyword: Color32,
    string: Color32,
    number: Color32,
    type_or_key: Color32,
    punct: Color32,
}

impl SyntaxColors {
    fn new(p: theme::Palette, dark: bool) -> Self {
        if dark {
            Self {
                plain: p.text,
                comment: p.muted,
                keyword: Color32::from_rgb(240, 152, 114),
                string: Color32::from_rgb(144, 206, 158),
                number: Color32::from_rgb(236, 192, 108),
                type_or_key: Color32::from_rgb(136, 186, 238),
                punct: p.muted.lerp_to_gamma(p.text, 0.30_f32),
            }
        } else {
            Self {
                plain: p.text,
                comment: p.muted,
                keyword: Color32::from_rgb(154, 58, 32),
                string: Color32::from_rgb(28, 108, 66),
                number: Color32::from_rgb(138, 84, 12),
                type_or_key: Color32::from_rgb(32, 82, 148),
                punct: p.muted.lerp_to_gamma(p.text, 0.25_f32),
            }
        }
    }
}

fn is_keyword(family: SyntaxFamily, word: &str) -> bool {
    match family {
        SyntaxFamily::Json => matches!(word, "true" | "false" | "null"),
        SyntaxFamily::Sql => matches!(
            word.to_ascii_uppercase().as_str(),
            "SELECT"
                | "FROM"
                | "WHERE"
                | "JOIN"
                | "LEFT"
                | "RIGHT"
                | "INNER"
                | "OUTER"
                | "ON"
                | "AS"
                | "CREATE"
                | "TABLE"
                | "INDEX"
                | "INSERT"
                | "INTO"
                | "VALUES"
                | "UPDATE"
                | "SET"
                | "DELETE"
                | "ORDER"
                | "GROUP"
                | "BY"
                | "HAVING"
                | "LIMIT"
                | "OFFSET"
                | "AND"
                | "OR"
                | "NOT"
                | "NULL"
                | "IS"
                | "IN"
                | "DISTINCT"
                | "PRIMARY"
                | "KEY"
                | "BEGIN"
                | "COMMIT"
                | "PRAGMA"
        ),
        SyntaxFamily::HashComments => matches!(
            word,
            "def"
                | "class"
                | "import"
                | "from"
                | "as"
                | "return"
                | "yield"
                | "if"
                | "elif"
                | "else"
                | "for"
                | "while"
                | "in"
                | "not"
                | "and"
                | "or"
                | "with"
                | "try"
                | "except"
                | "finally"
                | "raise"
                | "pass"
                | "break"
                | "continue"
                | "lambda"
                | "async"
                | "await"
                | "True"
                | "False"
                | "None"
                | "true"
                | "false"
                | "null"
                | "then"
                | "fi"
                | "do"
                | "done"
                | "case"
                | "esac"
                | "export"
                | "local"
                | "function"
                | "set"
        ),
        SyntaxFamily::CStyle => matches!(
            word,
            "fn" | "let"
                | "mut"
                | "const"
                | "static"
                | "pub"
                | "struct"
                | "enum"
                | "trait"
                | "impl"
                | "type"
                | "mod"
                | "use"
                | "crate"
                | "super"
                | "self"
                | "Self"
                | "if"
                | "else"
                | "match"
                | "for"
                | "while"
                | "loop"
                | "in"
                | "break"
                | "continue"
                | "return"
                | "async"
                | "await"
                | "where"
                | "unsafe"
                | "extern"
                | "ref"
                | "move"
                | "as"
                | "true"
                | "false"
                | "void"
                | "int"
                | "uint"
                | "char"
                | "short"
                | "long"
                | "float"
                | "double"
                | "signed"
                | "unsigned"
                | "volatile"
                | "typedef"
                | "sizeof"
                | "switch"
                | "case"
                | "default"
                | "do"
                | "inline"
                | "register"
                | "restrict"
                | "bool"
                | "NULL"
                | "nullptr"
                | "class"
                | "public"
                | "private"
                | "protected"
                | "virtual"
                | "override"
                | "template"
                | "namespace"
                | "auto"
                | "new"
                | "delete"
                | "var"
                | "function"
                | "export"
                | "import"
                | "from"
                | "try"
                | "catch"
                | "throw"
                | "finally"
                | "interface"
                | "package"
                | "func"
                | "defer"
                | "go"
                | "chan"
                | "select"
        ),
        _ => false,
    }
}

fn is_primitive_type(word: &str) -> bool {
    matches!(
        word,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "str"
            | "String"
            | "Vec"
            | "Option"
            | "Result"
            | "uint8_t"
            | "uint16_t"
            | "uint32_t"
            | "uint64_t"
            | "int8_t"
            | "int16_t"
            | "int32_t"
            | "int64_t"
            | "size_t"
            | "ssize_t"
            | "uintptr_t"
            | "ptrdiff_t"
            | "bool_t"
    )
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn scan_quoted(text: &str, start: usize, quote: u8) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            i += if bytes[i] < 128 {
                1
            } else {
                text[i..].chars().next().map_or(1, char::len_utf8)
            };
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        if bytes[i] == b'\n' {
            return i;
        }
        i += if bytes[i] < 128 {
            1
        } else {
            text[i..].chars().next().map_or(1, char::len_utf8)
        };
    }
    bytes.len()
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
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
        let digit_start = exp;
        while exp < bytes.len() && (bytes[exp].is_ascii_digit() || bytes[exp] == b'_') {
            exp += 1;
        }
        if exp > digit_start {
            i = exp;
        }
    }
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i
}

fn highlight_code_job(
    text: &str,
    language: &str,
    p: theme::Palette,
    dark: bool,
    max_width: f32,
) -> egui::text::LayoutJob {
    let family = syntax_family(language);
    let colors = SyntaxColors::new(p, dark);
    let font = FontId::monospace(theme::MONO_TEXT);
    let make_fmt = |color: Color32, italics: bool| egui::TextFormat {
        font_id: font.clone(),
        color,
        italics,
        ..Default::default()
    };
    let fmt_plain = make_fmt(colors.plain, false);
    let fmt_comment = make_fmt(colors.comment, true);
    let fmt_keyword = make_fmt(colors.keyword, false);
    let fmt_string = make_fmt(colors.string, false);
    let fmt_number = make_fmt(colors.number, false);
    let fmt_type = make_fmt(colors.type_or_key, false);
    let fmt_punct = make_fmt(colors.punct, false);

    let mut job = egui::text::LayoutJob {
        halign: Align::LEFT,
        ..Default::default()
    };
    job.wrap.max_width = max_width;

    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0_usize;
    let mut in_block_comment = false;
    let mut in_xml_comment = false;
    let mut at_line_start = true;
    let mut after_open_paren = false;

    while i < len {
        if in_block_comment {
            let start = i;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    in_block_comment = false;
                    break;
                }
                if bytes[i] < 128 {
                    i += 1;
                } else {
                    i += text[i..].chars().next().map_or(1, char::len_utf8);
                }
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = text[start..i].ends_with('\n');
            continue;
        }
        if in_xml_comment {
            let start = i;
            while i < len {
                if bytes[i..].starts_with(b"-->") {
                    i += 3;
                    in_xml_comment = false;
                    break;
                }
                if bytes[i] < 128 {
                    i += 1;
                } else {
                    i += text[i..].chars().next().map_or(1, char::len_utf8);
                }
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = text[start..i].ends_with('\n');
            continue;
        }

        let b = bytes[i];
        if b >= 128 {
            let start = i;
            while i < len && bytes[i] >= 128 {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
            }
            job.append(&text[start..i], 0.0_f32, fmt_plain.clone());
            at_line_start = false;
            after_open_paren = false;
            continue;
        }

        if b == b'\n' {
            job.append("\n", 0.0_f32, fmt_plain.clone());
            i += 1;
            at_line_start = true;
            after_open_paren = false;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'\r' {
            let start = i;
            while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r') {
                i += 1;
            }
            job.append(&text[start..i], 0.0_f32, fmt_plain.clone());
            continue;
        }

        // Comments by language family
        if family == SyntaxFamily::CStyle && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += if bytes[i] < 128 {
                    1
                } else {
                    text[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = false;
            continue;
        }
        if family == SyntaxFamily::CStyle && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            let start = i;
            i += 2;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    in_block_comment = false;
                    break;
                }
                i += if bytes[i] < 128 {
                    1
                } else {
                    text[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = text[start..i].ends_with('\n');
            continue;
        }
        if (family == SyntaxFamily::HashComments && b == b'#')
            || (family == SyntaxFamily::SExpr && b == b';')
            || (family == SyntaxFamily::Sql && b == b'-' && bytes.get(i + 1) == Some(&b'-'))
            || (family == SyntaxFamily::Plain && at_line_start && b == b'#')
            || (family == SyntaxFamily::CamTrace
                && ((at_line_start && b == b'*') || bytes[i..].starts_with(b"G04")))
        {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += if bytes[i] < 128 {
                    1
                } else {
                    text[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = false;
            continue;
        }
        if family == SyntaxFamily::Markup && bytes[i..].starts_with(b"<!--") {
            in_xml_comment = true;
            let start = i;
            i += 4;
            while i < len {
                if bytes[i..].starts_with(b"-->") {
                    i += 3;
                    in_xml_comment = false;
                    break;
                }
                i += if bytes[i] < 128 {
                    1
                } else {
                    text[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            job.append(&text[start..i], 0.0_f32, fmt_comment.clone());
            at_line_start = text[start..i].ends_with('\n');
            continue;
        }

        // Preprocessor / Rust attribute / TOML section / VCD directive
        if family == SyntaxFamily::CStyle && at_line_start && b == b'#' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'!')) {
                i += 1;
            }
            job.append(&text[start..i], 0.0_f32, fmt_type.clone());
            at_line_start = false;
            continue;
        }
        if family == SyntaxFamily::HashComments && at_line_start && b == b'[' {
            let start = i;
            while i < len && bytes[i] != b'\n' && bytes[i] != b']' {
                i += if bytes[i] < 128 {
                    1
                } else {
                    text[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            if i < len && bytes[i] == b']' {
                i += 1;
            }
            job.append(&text[start..i], 0.0_f32, fmt_type.clone());
            at_line_start = false;
            continue;
        }
        if family == SyntaxFamily::CamTrace && (b == b'$' || b == b'%') {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            job.append(&text[start..i], 0.0_f32, fmt_type.clone());
            at_line_start = false;
            continue;
        }

        // Markup tags
        if family == SyntaxFamily::Markup && b == b'<' {
            let start = i;
            i += 1;
            if matches!(bytes.get(i).copied(), Some(b'/' | b'!' | b'?')) {
                i += 1;
            }
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
            {
                i += 1;
            }
            job.append(&text[start..i], 0.0_f32, fmt_type.clone());
            at_line_start = false;
            continue;
        }

        // Quoted strings
        if b == b'"' || (b == b'\'' && family != SyntaxFamily::Plain) {
            let start = i;
            let end = scan_quoted(text, start, b);
            i = end;
            let is_json_key = family == SyntaxFamily::Json && {
                let mut look = end;
                while look < len && matches!(bytes[look], b' ' | b'\t') {
                    look += 1;
                }
                bytes.get(look) == Some(&b':')
            };
            let fmt = if is_json_key {
                fmt_type.clone()
            } else {
                fmt_string.clone()
            };
            job.append(&text[start..end], 0.0_f32, fmt);
            at_line_start = false;
            after_open_paren = false;
            continue;
        }

        // Numeric literals
        if b.is_ascii_digit()
            || (b == b'-'
                && matches!(family, SyntaxFamily::Json | SyntaxFamily::SExpr | SyntaxFamily::CamTrace)
                && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            if b == b'-' {
                i += 1;
            }
            let end = scan_number(bytes, i);
            i = end;
            job.append(&text[start..end], 0.0_f32, fmt_number.clone());
            at_line_start = false;
            after_open_paren = false;
            continue;
        }

        // Identifiers, keywords, keys, and types
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len
                && (is_ident_cont(bytes[i])
                    || (matches!(family, SyntaxFamily::SExpr | SyntaxFamily::HashComments)
                        && bytes[i] == b'-'))
            {
                i += 1;
            }
            let word = &text[start..i];
            let mut look = i;
            while look < len && matches!(bytes[look], b' ' | b'\t') {
                look += 1;
            }
            let is_mapping_key = family == SyntaxFamily::HashComments
                && at_line_start
                && matches!(bytes.get(look).copied(), Some(b':' | b'='));
            let is_pascal_type = family == SyntaxFamily::CStyle
                && word.len() >= 2
                && word.as_bytes()[0].is_ascii_uppercase()
                && word.as_bytes().iter().any(u8::is_ascii_lowercase);
            let is_macro = family == SyntaxFamily::CStyle && bytes.get(i) == Some(&b'!');
            let fmt = if is_keyword(family, word) {
                fmt_keyword.clone()
            } else if after_open_paren && family == SyntaxFamily::SExpr {
                fmt_type.clone()
            } else if is_mapping_key
                || is_primitive_type(word)
                || is_pascal_type
                || is_macro
                || (family == SyntaxFamily::Markup && bytes.get(look) == Some(&b'='))
            {
                fmt_type.clone()
            } else {
                fmt_plain.clone()
            };
            job.append(word, 0.0_f32, fmt);
            at_line_start = false;
            after_open_paren = false;
            continue;
        }

        // Punctuation & operators
        let start = i;
        after_open_paren = b == b'(';
        i += 1;
        while i < len
            && bytes[i] < 128
            && !bytes[i].is_ascii_alphanumeric()
            && !matches!(
                bytes[i],
                b' ' | b'\t'
                    | b'\r'
                    | b'\n'
                    | b'"'
                    | b'\''
                    | b'_'
                    | b'/'
                    | b'#'
                    | b'<'
                    | b'('
                    | b';'
                    | b'-'
            )
        {
            i += 1;
        }
        job.append(&text[start..i], 0.0_f32, fmt_punct.clone());
        at_line_start = false;
    }
    job
}

/// Precision source/code surface with an aligned non-selectable line-number gutter
/// and zero-dependency Graphite/Paper WCAG AA syntax tinting.
pub(super) fn code_view(
    ui: &mut Ui,
    text: &str,
    language: &str,
    wrap: bool,
    start_line: usize,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let display_text = text
        .strip_suffix('\n')
        .map(|s| s.strip_suffix('\r').unwrap_or(s))
        .unwrap_or(text);
    let line_count = display_text.split('\n').count().max(1);
    let first_line = start_line.max(1);
    let max_line = first_line.saturating_add(line_count.saturating_sub(1));
    let mono_font = FontId::monospace(theme::MONO_TEXT);
    let digit_w = ui
        .painter()
        .layout_no_wrap("0".to_owned(), mono_font.clone(), p.muted)
        .size()
        .x
        .max(7.5_f32);
    let digits = max_line.to_string().len().max(2);
    let gutter_w = ((digits as f32) * digit_w + 18.0_f32).max(38.0_f32);
    let code_max_w = if wrap {
        (ui.available_width() - gutter_w - 14.0_f32).max(140.0_f32)
    } else {
        f32::INFINITY
    };
    let job = highlight_code_job(display_text, language, p, dark, code_max_w);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let min_line_h = ui.text_style_height(&egui::TextStyle::Monospace).max(16.0_f32);
    let content_h = galley.size().y.max(min_line_h);
    let gutter_bg = if dark {
        p.plinth
    } else {
        p.header.lerp_to_gamma(p.field, 0.48_f32)
    };
    let gutter_fg = p.muted.gamma_multiply(if dark { 0.72_f32 } else { 0.80_f32 });
    let wrap_dot_fg = p.muted.gamma_multiply(0.38_f32);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let (gutter_rect, _) = ui.allocate_exact_size(
            egui::vec2(gutter_w, content_h + 8.0_f32),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(gutter_rect, 0, gutter_bg);
        ui.painter().line_segment(
            [
                egui::pos2(gutter_rect.right() - 0.5_f32, gutter_rect.top()),
                egui::pos2(gutter_rect.right() - 0.5_f32, gutter_rect.bottom()),
            ],
            Stroke::new(1.0_f32, p.hairline),
        );
        ui.add_space(9.0_f32);
        let code_resp = ui
            .vertical(|ui| {
                ui.add_space(4.0_f32);
                let resp = ui.add(egui::Label::new(Arc::clone(&galley)).selectable(true));
                ui.add_space(4.0_f32);
                resp
            })
            .inner;

        let clip = ui.clip_rect().intersect(gutter_rect);
        if clip.height() > 0.0_f32 {
            let gutter_painter = ui.painter().with_clip_rect(clip);
            let mut line_no = first_line;
            let mut is_new_source_line = true;
            for placed in &galley.rows {
                let row_top = code_resp.rect.top() + placed.pos.y;
                let row_bottom = row_top + placed.size.y;
                if row_bottom >= clip.top() - 4.0_f32 && row_top <= clip.bottom() + 4.0_f32 {
                    let (label_str, fg) = if is_new_source_line {
                        (line_no.to_string(), gutter_fg)
                    } else {
                        ("·".to_owned(), wrap_dot_fg)
                    };
                    gutter_painter.text(
                        egui::pos2(gutter_rect.right() - 8.0_f32, row_top),
                        egui::Align2::RIGHT_TOP,
                        label_str,
                        mono_font.clone(),
                        fg,
                    );
                }
                if placed.ends_with_newline {
                    line_no += 1;
                    is_new_source_line = true;
                } else {
                    is_new_source_line = false;
                }
            }
        }
    });
}

pub fn code(ui: &mut Ui, text: &str, language: &str) {
    code_view(ui, text, language, false, 1);
}

pub fn markdown(ui: &mut Ui, text: &str) {
    markdown_at(ui, text, None);
}

pub fn markdown_at(ui: &mut Ui, text: &str, base: Option<&std::path::Path>) {
    render_markdown(ui, text, Reading::File(base));
}

pub fn message_markdown(ui: &mut Ui, text: &str) {
    render_markdown(ui, text, Reading::Message);
}

/// The reading view interprets Markdown. The transcript uses the submitted
/// string directly, including its line breaks and any formatting characters.
pub fn message_edition(ui: &mut Ui, id: egui::Id, text: &str, start_as_sent: bool) {
    let p = theme::palette(ui);
    let mut literal = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(start_as_sent);
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut literal, false, "Reading view");
        ui.selectable_value(&mut literal, true, "As sent");
        if literal {
            ui.small(format!("{} UTF-8 bytes", text.len()));
            if ui.small_button("Copy exact text").clicked() {
                ui.ctx().copy_text(text.to_owned());
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, literal));
    if literal {
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(8)
            .corner_radius(6)
            .show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(id.with("lines"))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text).monospace())
                                .selectable(true)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            });
    } else {
        message_markdown(ui, text);
    }
}

enum Reading<'a> {
    File(Option<&'a std::path::Path>),
    Message,
    Issued(std::ops::Range<usize>, Files<'a>),
}

/// Parse the whole document (reference definitions may be in another section).
/// Issued documents have no local base, remote actions or executable content.
/// Return only an index into this edition's file list; opening requires a
/// fresh read by the delivery desk. No other destination is actionable.
pub(super) fn issued_section(
    ui: &mut Ui,
    text: &str,
    section: std::ops::Range<usize>,
    files: Files<'_>,
) -> Option<usize> {
    render_markdown(ui, text, Reading::Issued(section, files))
}

fn is_serif_safe(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii() || matches!(c, '·' | '×' | '—' | '–' | '•' | '…' | '°')
    })
}

fn paint_markdown_rule(ui: &mut Ui, p: theme::Palette) {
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

fn paint_heading_underline(ui: &mut Ui, p: theme::Palette) {
    let avail = ui.available_width().max(16.0_f32);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 4.0_f32), egui::Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0_f32, p.hairline),
    );
    let cap_end = (rect.left() + 42.0_f32).min(rect.right());
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(cap_end, y)],
        Stroke::new(1.75_f32, p.accent.gamma_multiply(0.75_f32)),
    );
}

fn render_markdown(ui: &mut Ui, text: &str, reading: Reading<'_>) -> Option<usize> {
    let dark = ui.visuals().dark_mode;
    let preserve_lines = matches!(reading, Reading::Message);
    let base = match &reading {
        Reading::File(path) => *path,
        _ => None,
    };
    let p = theme::palette(ui);
    let link_color = ui.visuals().hyperlink_color;
    let issued = match &reading {
        Reading::Issued(_, files) => Some(files),
        _ => None,
    };
    let names = issued.map_or(&[][..], |f| f.names);
    let follow = std::cell::Cell::new(None);
    let mut cursor = issued_text::Cursor::default();
    let mut job = Runs::<egui::text::LayoutJob>::default();
    let mut heading: Option<HeadingLevel> = None;
    let mut strong = 0_usize;
    let mut emphasis = 0_usize;
    let mut strike = 0_usize;
    let mut quote = 0_usize;
    let mut quote_frames: Vec<(egui::layers::ShapeIdx, f32, usize)> = Vec::new();
    let mut lists: Vec<Option<u64>> = vec![];
    let mut links: Vec<(String, String)> = vec![];
    let mut link: Option<(String, String)> = None;
    let mut code_block: Option<(String, String)> = None;
    let mut table: Option<Vec<Vec<Runs<String>>>> = None;
    let mut code_index = 0_usize;

    let flush_inner =
        |ui: &mut Ui, job: &mut Runs<egui::text::LayoutJob>, links: &mut Vec<(String, String)>| {
            if let Some(i) = std::mem::take(job).show(ui, names, Into::into) {
                follow.set(Some(i));
            }
            if !links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    for (label, url) in links.drain(..) {
                        if issued.is_none()
                            && (url.starts_with("https://") || url.starts_with("http://"))
                        {
                            ui.hyperlink_to(label, url);
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{label} · {url}")).small().weak(),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            }
        };

    let flush = |ui: &mut Ui,
                 job: &mut Runs<egui::text::LayoutJob>,
                 links: &mut Vec<(String, String)>,
                 quote_depth: usize| {
        if quote_depth == 0 {
            flush_inner(ui, job, links);
        } else {
            let indent = (quote_depth as f32) * 14.0_f32;
            let max_w = (ui.available_width() - indent - 10.0_f32).max(80.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0_f32;
                ui.add_space(indent);
                ui.vertical(|ui| {
                    ui.set_max_width(max_w);
                    flush_inner(ui, job, links);
                });
            });
        }
    };

    let parsed_events = cached_markdown_events(text);
    for (event, span) in parsed_events.iter() {
        if matches!(&reading, Reading::Issued(section, _) if !section.contains(&span.start)) {
            continue;
        }
        let Some(mark) = cursor.mark(event, span.start, issued) else {
            continue;
        };
        let bound = mark.file;
        if let Some((language, source)) = &mut code_block {
            match event {
                Event::End(TagEnd::CodeBlock) => {
                    code_index += 1;
                    let block_id = ui.id().with(("md-code-block", code_index));
                    let wrap_id = block_id.with("wrap");
                    let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);
                    let lang_badge = language_label(language);
                    let lines_n = source
                        .strip_suffix('\n')
                        .unwrap_or(source)
                        .split('\n')
                        .count()
                        .max(1);
                    let line_stat = if lines_n == 1 {
                        "1 line".to_owned()
                    } else {
                        format!("{lines_n} lines")
                    };
                    let mut render_plate = |ui: &mut Ui| {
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
                                    .inner_margin(egui::Margin::symmetric(10, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width().max(1.0_f32));
                                        ui.horizontal_wrapped(|ui| {
                                            egui::Frame::new()
                                                .fill(p.plinth)
                                                .stroke(Stroke::new(0.75_f32, p.hairline))
                                                .corner_radius(4)
                                                .inner_margin(egui::Margin::symmetric(6, 1))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(&lang_badge)
                                                            .monospace()
                                                            .size(10.5_f32)
                                                            .color(p.accent),
                                                    );
                                                });
                                            ui.label(
                                                RichText::new(&line_stat)
                                                    .monospace()
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui
                                                        .small_button("Copy")
                                                        .on_hover_text("Copy code block")
                                                        .clicked()
                                                    {
                                                        ui.ctx().copy_text(source.clone());
                                                    }
                                                    let wrap_label =
                                                        RichText::new("Wrap").size(12.0_f32).color(
                                                            if wrap { p.accent } else { p.muted },
                                                        );
                                                    if ui
                                                        .add(
                                                            egui::Button::new(wrap_label)
                                                                .small()
                                                                .selected(wrap),
                                                        )
                                                        .on_hover_text("Toggle soft line wrapping")
                                                        .clicked()
                                                    {
                                                        wrap = !wrap;
                                                    }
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
                                if wrap {
                                    code_view(ui, source, language, true, 1);
                                } else {
                                    egui::ScrollArea::horizontal()
                                        .id_salt(("code-plate", code_index, source.len()))
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| code_view(ui, source, language, false, 1));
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
                    };
                    if quote > 0 {
                        let indent = (quote as f32) * 14.0_f32;
                        let max_w = (ui.available_width() - indent - 10.0_f32).max(120.0_f32);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            ui.add_space(indent);
                            ui.vertical(|ui| {
                                ui.set_width(max_w);
                                render_plate(ui);
                            });
                        });
                    } else {
                        render_plate(ui);
                    }
                    ui.data_mut(|d| d.insert_temp(wrap_id, wrap));
                    ui.add_space(5.0_f32);
                    code_block = None;
                }
                Event::Text(t) => source.push_str(t.as_ref()),
                _ => {}
            }
            continue;
        }
        if let Some(rows) = &mut table {
            match event {
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(vec![]),
                Event::Start(Tag::TableCell) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(Runs::default());
                    }
                }
                Event::Text(t) | Event::Code(t) | Event::InlineHtml(t) => {
                    if let Some(cell) = rows.last_mut().and_then(|r| r.last_mut()) {
                        cell.part(bound).push_str(t.as_ref());
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some(cell) = rows.last_mut().and_then(|r| r.last_mut()) {
                        cell.part(bound).push(' ');
                    }
                }
                Event::End(TagEnd::Table) => {
                    let rows = std::mem::take(rows);
                    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let indent = if quote > 0 {
                        (quote as f32) * 14.0_f32
                    } else {
                        0.0_f32
                    };
                    let avail = (ui.available_width() - indent - if quote > 0 { 10.0_f32 } else { 0.0_f32 })
                        .max(120.0_f32);
                    let col_w = ((avail - 2.0_f32) / columns as f32).clamp(94.0_f32, 300.0_f32);
                    let total_w = (col_w * columns as f32).max(avail - 2.0_f32);
                    let adj_col_w = total_w / columns as f32;
                    let zebra = if dark {
                        p.panel.lerp_to_gamma(p.field, 0.50_f32)
                    } else {
                        p.panel.lerp_to_gamma(p.header, 0.36_f32)
                    };
                    let id = ui.next_auto_id();
                    let render_table = |ui: &mut Ui| {
                        let plate = egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                egui::ScrollArea::horizontal()
                                    .id_salt(("markdown-table", id))
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        ui.set_min_width(total_w);
                                        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                        let row_count = rows.len();
                                        for (n, row) in rows.into_iter().enumerate() {
                                            let bg_slot = ui.painter().add(egui::Shape::Noop);
                                            let mut cells = row.into_iter();
                                            let row_resp = ui.horizontal_top(|ui| {
                                                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                                for _ in 0..columns {
                                                    let cell = cells.next().unwrap_or_default();
                                                    let inner_w = (adj_col_w - 16.0_f32).max(24.0_f32);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(adj_col_w, 0.0_f32),
                                                        egui::Layout::top_down(Align::Min),
                                                        |ui| {
                                                            ui.set_width(adj_col_w);
                                                            egui::Frame::NONE
                                                                .inner_margin(egui::Margin::symmetric(8, 6))
                                                                .show(ui, |ui| {
                                                                    ui.set_max_width(inner_w);
                                                                    if let Some(i) = cell.show_cell(
                                                                        ui,
                                                                        inner_w,
                                                                        names,
                                                                        |s| {
                                                                            let rt = RichText::new(s)
                                                                                .size(theme::SMALL_TEXT);
                                                                            (if n == 0 {
                                                                                rt.strong().color(p.text)
                                                                            } else {
                                                                                rt.color(p.text)
                                                                            })
                                                                            .into()
                                                                        },
                                                                    ) {
                                                                        follow.set(Some(i));
                                                                    }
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
                                            let fill = if n == 0 {
                                                Some(p.header)
                                            } else if n % 2 == 0 {
                                                Some(zebra)
                                            } else {
                                                None
                                            };
                                            if let Some(bg) = fill {
                                                ui.painter().set(
                                                    bg_slot,
                                                    egui::epaint::RectShape::filled(
                                                        row_rect,
                                                        CornerRadius::ZERO,
                                                        bg,
                                                    ),
                                                );
                                            }
                                            for col_i in 1..columns {
                                                let vx = row_rect.left() + (col_i as f32) * adj_col_w;
                                                ui.painter().line_segment(
                                                    [
                                                        egui::pos2(vx, row_rect.top()),
                                                        egui::pos2(vx, row_rect.bottom()),
                                                    ],
                                                    Stroke::new(
                                                        0.75_f32,
                                                        p.hairline.gamma_multiply(0.80_f32),
                                                    ),
                                                );
                                            }
                                            if n + 1 < row_count {
                                                let rule_stroke = if n == 0 {
                                                    Stroke::new(1.0_f32, p.border)
                                                } else {
                                                    Stroke::new(
                                                        0.75_f32,
                                                        p.hairline.gamma_multiply(0.85_f32),
                                                    )
                                                };
                                                ui.painter().line_segment(
                                                    [
                                                        egui::pos2(row_rect.left(), row_rect.bottom()),
                                                        egui::pos2(row_rect.right(), row_rect.bottom()),
                                                    ],
                                                    rule_stroke,
                                                );
                                            }
                                        }
                                    });
                            });
                        design::specimen_card_chrome(
                            ui.painter(),
                            plate.response.rect,
                            6.0_f32,
                            None,
                            p,
                            dark,
                        );
                    };
                    if quote > 0 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            ui.add_space(indent);
                            ui.vertical(|ui| {
                                ui.set_width(avail);
                                render_table(ui);
                            });
                        });
                    } else {
                        render_table(ui);
                    }
                    ui.add_space(5.0_f32);
                    table = None;
                }
                _ => {}
            }
            continue;
        }

        let format_for = |mono: bool, sample: &str| {
            let font_id = if mono {
                FontId::monospace(13.5_f32)
            } else if let Some(level) = heading {
                match level {
                    HeadingLevel::H1 => {
                        if is_serif_safe(sample) {
                            FontId::new(
                                if preserve_lines { 24.0_f32 } else { 29.0_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(if preserve_lines { 20.0_f32 } else { 23.0_f32 })
                        }
                    }
                    HeadingLevel::H2 => {
                        if is_serif_safe(sample) {
                            FontId::new(
                                if preserve_lines { 20.5_f32 } else { 23.5_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(if preserve_lines { 18.0_f32 } else { 20.0_f32 })
                        }
                    }
                    HeadingLevel::H3 => FontId::proportional(17.5_f32),
                    HeadingLevel::H4 => FontId::proportional(16.0_f32),
                    HeadingLevel::H5 => FontId::proportional(15.0_f32),
                    HeadingLevel::H6 => FontId::proportional(14.0_f32),
                }
            } else {
                FontId::proportional(theme::BODY_TEXT + if strong > 0 { 0.5_f32 } else { 0.0_f32 })
            };
            let color = if bound.is_some() || (issued.is_none() && link.is_some()) {
                link_color
            } else if mono {
                p.ink(p.accent)
            } else if matches!(heading, Some(HeadingLevel::H5 | HeadingLevel::H6)) {
                p.muted
            } else if quote > 0 {
                p.text.lerp_to_gamma(p.muted, 0.25_f32)
            } else {
                p.text
            };
            let line_height = if heading.is_none() && !mono {
                Some(theme::BODY_TEXT * 1.40_f32)
            } else {
                None
            };
            egui::TextFormat {
                font_id,
                line_height,
                color,
                italics: emphasis > 0 || (quote > 0 && heading.is_none() && !mono),
                strikethrough: if strike > 0 {
                    Stroke::new(1.0_f32, p.muted)
                } else {
                    Stroke::NONE
                },
                background: if mono {
                    if dark { p.plinth } else { p.header }
                } else {
                    Color32::TRANSPARENT
                },
                expand_bg: if mono { 2.0_f32 } else { 0.0_f32 },
                ..Default::default()
            }
        };

        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(ui, &mut job, &mut links, quote);
                let language = match kind {
                    CodeBlockKind::Fenced(l) => {
                        l.split_whitespace().next().unwrap_or("").to_string()
                    }
                    _ => String::new(),
                };
                code_block = Some((language, String::new()));
            }
            Event::Start(Tag::Table(_)) => {
                flush(ui, &mut job, &mut links, quote);
                table = Some(vec![]);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let level = *level;
                flush(ui, &mut job, &mut links, quote);
                heading = Some(level);
                ui.add_space(match level {
                    HeadingLevel::H1 => 10.0_f32,
                    HeadingLevel::H2 => 8.0_f32,
                    _ => 5.0_f32,
                });
            }
            Event::End(TagEnd::Heading(level)) => {
                flush(ui, &mut job, &mut links, quote);
                heading = None;
                if matches!(*level, HeadingLevel::H1) && !preserve_lines && quote == 0 {
                    paint_heading_underline(ui, p);
                }
                ui.add_space(4.0_f32);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                flush(ui, &mut job, &mut links, quote);
                ui.add_space(3.0_f32);
            }
            Event::Start(Tag::Strong) => strong += 1,
            Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis += 1,
            Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
            Event::Start(Tag::BlockQuote(_)) => {
                flush(ui, &mut job, &mut links, quote);
                quote += 1;
                ui.add_space(3.0_f32);
                let slot = ui.painter().add(egui::Shape::Noop);
                let top_y = ui.cursor().top();
                quote_frames.push((slot, top_y, quote));
                ui.add_space(5.0_f32);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(ui, &mut job, &mut links, quote);
                ui.add_space(3.0_f32);
                if let Some((slot, top_y, depth)) = quote_frames.pop() {
                    let bottom_y = ui.cursor().top().max(top_y + 20.0_f32);
                    let left = ui.max_rect().left() + ((depth.saturating_sub(1)) as f32) * 14.0_f32;
                    let right = ui.max_rect().right().max(left + 20.0_f32);
                    let plate_rect =
                        Rect::from_min_max(egui::pos2(left, top_y), egui::pos2(right, bottom_y));
                    let rail_rect = Rect::from_min_max(
                        egui::pos2(left, top_y),
                        egui::pos2((left + 3.0_f32).min(right), bottom_y),
                    );
                    let rail_color = if depth == 1 { p.accent } else { p.amber };
                    let plate_fill = p.panel.lerp_to_gamma(
                        rail_color,
                        if dark { 0.07_f32 } else { 0.055_f32 },
                    );
                    let corners = CornerRadius {
                        nw: 2,
                        sw: 2,
                        ne: 5,
                        se: 5,
                    };
                    ui.painter().set(
                        slot,
                        egui::Shape::Vec(vec![
                            egui::epaint::RectShape::filled(plate_rect, corners, plate_fill).into(),
                            egui::epaint::RectShape::stroke(
                                plate_rect,
                                corners,
                                Stroke::new(0.75_f32, p.hairline),
                                egui::StrokeKind::Inside,
                            )
                            .into(),
                            egui::epaint::RectShape::filled(
                                rail_rect,
                                CornerRadius::same(2),
                                rail_color,
                            )
                            .into(),
                        ]),
                    );
                }
                quote = quote.saturating_sub(1);
                ui.add_space(4.0_f32);
            }
            Event::Start(Tag::List(start)) => {
                flush(ui, &mut job, &mut links, quote);
                lists.push(*start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(ui, &mut job, &mut links, quote);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(ui, &mut job, &mut links, quote);
                let depth = lists.len().saturating_sub(1);
                let (prefix, is_ordered) = if let Some(Some(n)) = lists.last_mut() {
                    let s = format!("{n}. ");
                    *n += 1;
                    (s, true)
                } else {
                    ("• ".into(), false)
                };
                let marker_fmt = egui::TextFormat {
                    font_id: if is_ordered {
                        FontId::monospace(13.5_f32)
                    } else {
                        FontId::proportional(theme::BODY_TEXT)
                    },
                    line_height: Some(theme::BODY_TEXT * 1.40_f32),
                    color: if is_ordered {
                        p.muted
                    } else {
                        p.accent.gamma_multiply(0.90_f32)
                    },
                    ..Default::default()
                };
                job.part(None).append(
                    &format!("{}{prefix}", "    ".repeat(depth)),
                    0.0_f32,
                    marker_fmt,
                );
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                link = Some((String::new(), dest_url.as_ref().to_owned()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((label, target)) = link.take() {
                    if let Some(uri) = base.and_then(|b| resolve_local_image_uri(b, &target)) {
                        record_local_image_uri(&uri);
                        flush(ui, &mut job, &mut links, quote);
                        ui.add(
                            egui::Image::new(uri)
                                .max_width(ui.available_width().max(1.0_f32))
                                .alt_text(label),
                        );
                    } else {
                        links.push((label, target));
                    }
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some(item) = link.take() {
                    // Studio draws exact file/package actions from the full message,
                    // even when the reading preview ends before the link.
                    if !mark.closed_bound_link
                        && (!preserve_lines || edition_links::target(&item.1).is_none())
                    {
                        links.push(item);
                    }
                }
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => {
                let t = t.as_ref();
                job.part(bound).append(t, 0.0_f32, format_for(false, t));
                if let Some((label, _)) = &mut link {
                    label.push_str(t);
                }
            }
            Event::Code(t) => {
                let t = t.as_ref();
                job.part(bound).append(t, 0.0_f32, format_for(true, t));
            }
            Event::SoftBreak => job.part(bound).append(
                if preserve_lines { "\n" } else { " " },
                0.0_f32,
                format_for(false, " "),
            ),
            Event::HardBreak => job.part(bound).append("\n", 0.0_f32, format_for(false, " ")),
            Event::TaskListMarker(done) => {
                let done = *done;
                let marker_fmt = egui::TextFormat {
                    font_id: FontId::monospace(13.5_f32),
                    color: if done { p.ink(theme::GREEN) } else { p.muted },
                    background: if dark { p.plinth } else { p.header },
                    expand_bg: 1.5_f32,
                    ..Default::default()
                };
                job.part(None)
                    .append(if done { "[x] " } else { "[ ] " }, 0.0_f32, marker_fmt);
            }
            Event::Rule => {
                flush(ui, &mut job, &mut links, quote);
                paint_markdown_rule(ui, p);
            }
            _ => {}
        }
    }
    flush(ui, &mut job, &mut links, quote);
    follow.get()
}
