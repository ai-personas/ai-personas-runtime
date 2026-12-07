//! Shared, selectable Markdown and source presentation for messages and files.
use super::{design, theme};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Stroke, Ui,
};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
pub(crate) mod edition_links;
mod issued_text;
pub(crate) use issued_text::Files;
use issued_text::Runs;

const MAX_CACHED_MARKDOWN_BYTES: usize = 256 * 1024;
const MAX_LARGE_MARKDOWN_ENTRIES: usize = 2;
const MAX_LARGE_MARKDOWN_BYTES: usize = 32 * 1024 * 1024;
const MAX_EXCERPT_CACHE_ENTRIES: usize = 512;
const MAX_PARSED_MARKDOWN_ENTRIES: usize = 128;
const MAX_TRACKED_LOCAL_IMAGE_URIS: usize = 512;
const MAX_CODE_GALLEY_CACHE_ENTRIES: usize = 16;
const MAX_CODE_GALLEY_SINGLE_BYTES: usize = 2 * 1024 * 1024;
const MAX_CODE_GALLEY_TOTAL_BYTES: usize = 1024 * 1024;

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

fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

fn parse_markdown_events(text: &str) -> ParsedEvents {
    Parser::new_ext(text, markdown_options())
        .into_offset_iter()
        .map(|(event, span)| (event.into_static(), span))
        .collect::<Vec<_>>()
        .into()
}

fn large_markdown_cache() -> &'static Mutex<VecDeque<((u64, usize), Arc<str>, ParsedEvents)>> {
    static CACHE: OnceLock<Mutex<VecDeque<((u64, usize), Arc<str>, ParsedEvents)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LARGE_MARKDOWN_ENTRIES)))
}

fn cached_markdown_events(text: &str) -> ParsedEvents {
    let key = (content_digest(text), text.len());
    if text.len() > MAX_CACHED_MARKDOWN_BYTES {
        if text.len() > MAX_LARGE_MARKDOWN_BYTES {
            return parse_markdown_events(text);
        }
        {
            let mut guard = large_markdown_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(pos) = guard
                .iter()
                .position(|(k, src, _)| *k == key && src.as_ref() == text)
            {
                if let Some(entry) = guard.remove(pos) {
                    let events = Arc::clone(&entry.2);
                    guard.push_back(entry);
                    return events;
                }
            }
        }
        let events = parse_markdown_events(text);
        let mut guard = large_markdown_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pos) = guard
            .iter()
            .position(|(k, src, _)| *k == key && src.as_ref() == text)
        {
            if let Some(entry) = guard.remove(pos) {
                let existing = Arc::clone(&entry.2);
                guard.push_back(entry);
                return existing;
            }
        }
        while guard.len() >= MAX_LARGE_MARKDOWN_ENTRIES {
            guard.pop_front();
        }
        guard.push_back((key, Arc::from(text), Arc::clone(&events)));
        return events;
    }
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

fn local_image_uris() -> &'static Mutex<VecDeque<String>> {
    static URIS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    URIS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn has_explicit_uri_scheme(target: &str) -> bool {
    let before_slash = target.split(['/', '\\', '?', '#']).next().unwrap_or("");
    before_slash.contains(':') || url::Url::parse(target).is_ok()
}

fn resolve_local_image_uri(base: &std::path::Path, target: &str) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| b <= 0x1F || b == 0x7F)
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || has_explicit_uri_scheme(trimmed)
    {
        return None;
    }
    let canon_base = std::fs::canonicalize(base).ok()?;
    let base_url = url::Url::from_directory_path(&canon_base).ok()?;
    let resolved = base_url.join(trimmed).ok()?;
    if resolved.scheme() != "file" {
        return None;
    }
    let candidate = resolved.to_file_path().ok()?;
    let canon_target = std::fs::canonicalize(&candidate).ok()?;
    if !canon_target.starts_with(&canon_base) || !canon_target.is_file() {
        return None;
    }
    url::Url::from_file_path(&canon_target)
        .ok()
        .map(|u| u.to_string())
}

fn resolve_local_image_uri_for_forget(base: &std::path::Path, target: &str) -> Option<String> {
    if let Some(uri) = resolve_local_image_uri(base, target) {
        return Some(uri);
    }
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || has_explicit_uri_scheme(trimmed)
    {
        return None;
    }
    let canon_base = std::fs::canonicalize(base).ok()?;
    let base_url = url::Url::from_directory_path(&canon_base).ok()?;
    let resolved = base_url.join(trimmed).ok()?;
    if resolved.scheme() != "file" {
        return None;
    }
    let candidate = resolved.to_file_path().ok()?;
    if !candidate.starts_with(&canon_base) {
        return None;
    }
    url::Url::from_file_path(&candidate)
        .ok()
        .map(|u| u.to_string())
}

fn record_local_image_uri(ctx: &egui::Context, uri: &str) {
    let evicted = {
        let mut guard = local_image_uris()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pos) = guard.iter().position(|u| u == uri) {
            if let Some(existing) = guard.remove(pos) {
                guard.push_back(existing);
            }
            None
        } else {
            let evicted = if guard.len() >= MAX_TRACKED_LOCAL_IMAGE_URIS {
                guard.pop_front()
            } else {
                None
            };
            guard.push_back(uri.to_owned());
            evicted
        }
    };
    if let Some(evicted_uri) = evicted {
        ctx.forget_image(&evicted_uri);
    }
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
            if let Some(uri) = resolve_local_image_uri_for_forget(base, dest_url.as_ref()) {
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
        guard.retain(|tracked| !uris.iter().any(|u| u == tracked));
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
    let mut in_metadata = false;
    for event in Parser::new_ext(text, markdown_options()) {
        match event {
            Event::Start(Tag::MetadataBlock(_)) => in_metadata = true,
            Event::End(TagEnd::MetadataBlock(_)) => in_metadata = false,
            _ if in_metadata => {}
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => plain.push_str(&text),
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SyntaxMode {
    family: SyntaxFamily,
    char_single_quotes: bool,
    is_rust: bool,
}

fn ascii_lower_stack<'a>(input: &str, buf: &'a mut [u8; 16]) -> Option<&'a str> {
    let bytes = input.trim().as_bytes();
    if bytes.len() > buf.len() || !bytes.is_ascii() {
        return None;
    }
    for (dst, &src) in buf.iter_mut().zip(bytes) {
        *dst = src.to_ascii_lowercase();
    }
    std::str::from_utf8(&buf[..bytes.len()]).ok()
}

impl SyntaxMode {
    fn from_language(language: &str) -> Self {
        let mut buf = [0_u8; 16];
        let Some(norm) = ascii_lower_stack(language, &mut buf) else {
            return Self {
                family: SyntaxFamily::Plain,
                char_single_quotes: false,
                is_rust: false,
            };
        };
        let family = match norm {
            "json" | "jsonl" | "geojson" | "kicad_pro" => SyntaxFamily::Json,
            "py" | "python" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "ini"
            | "cfg" | "conf" | "env" | "makefile" | "mk" | "cmake" | "dockerfile" | "r" | "rb"
            | "pl" | "nix" | "tf" => SyntaxFamily::HashComments,
            "rs" | "rust" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "js" | "jsx"
            | "mjs" | "cjs" | "ts" | "tsx" | "java" | "go" | "cs" | "swift" | "kt" | "zig"
            | "glsl" | "wgsl" | "css" | "scss" | "v" | "sv" | "vh" | "ld" | "s" | "asm" => {
                SyntaxFamily::CStyle
            }
            "html" | "htm" | "xml" | "svg" | "xaml" | "plist" | "kicad_wks" => SyntaxFamily::Markup,
            "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym" | "lisp" | "scm" | "clj"
            | "sexp" => SyntaxFamily::SExpr,
            "sql" => SyntaxFamily::Sql,
            "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp"
            | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" | "vcd" | "spice" | "cir"
            | "sp" | "net" => SyntaxFamily::CamTrace,
            _ => SyntaxFamily::Plain,
        };
        let char_single_quotes = matches!(
            norm,
            "rs" | "rust"
                | "c"
                | "h"
                | "cc"
                | "cpp"
                | "cxx"
                | "hpp"
                | "hh"
                | "java"
                | "go"
                | "cs"
                | "zig"
                | "v"
                | "sv"
                | "vh"
        );
        let is_rust = matches!(norm, "rs" | "rust");
        Self {
            family,
            char_single_quotes,
            is_rust,
        }
    }
}

fn language_label_cow(language: &str) -> Cow<'static, str> {
    let mut buf = [0_u8; 16];
    if let Some(norm) = ascii_lower_stack(language, &mut buf) {
        let label = match norm {
            "" | "txt" | "text" => Some("TEXT"),
            "rs" | "rust" => Some("RUST"),
            "py" | "python" => Some("PYTHON"),
            "c" => Some("C"),
            "h" => Some("C HEADER"),
            "cc" | "cpp" | "cxx" => Some("C++"),
            "hpp" | "hh" => Some("C++ HEADER"),
            "js" | "mjs" | "cjs" => Some("JAVASCRIPT"),
            "ts" => Some("TYPESCRIPT"),
            "tsx" => Some("TSX"),
            "jsx" => Some("JSX"),
            "json" | "jsonl" => Some("JSON"),
            "md" | "markdown" => Some("MARKDOWN"),
            "sh" | "bash" | "zsh" => Some("SHELL"),
            "toml" => Some("TOML"),
            "yaml" | "yml" => Some("YAML"),
            "sql" => Some("SQL"),
            "html" | "htm" => Some("HTML"),
            "xml" => Some("XML"),
            "svg" => Some("SVG"),
            "csv" => Some("CSV"),
            "tsv" => Some("TSV"),
            "kicad_sch" => Some("KICAD SCH"),
            "kicad_pcb" => Some("KICAD PCB"),
            "kicad_pro" => Some("KICAD PRO"),
            "vcd" => Some("VCD TRACE"),
            "cir" | "sp" | "spice" => Some("SPICE"),
            _ => None,
        };
        if let Some(static_label) = label {
            return Cow::Borrowed(static_label);
        }
    }
    Cow::Owned(
        language
            .trim()
            .chars()
            .take(12)
            .flat_map(char::to_uppercase)
            .collect(),
    )
}

pub(super) fn language_label(language: &str) -> String {
    language_label_cow(language).into_owned()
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
        let bg = p.field;
        let type_seed = if dark {
            Color32::from_rgb(132, 186, 240)
        } else {
            theme::BLUE
        };
        Self {
            plain: p.ink_on(p.text, bg),
            comment: p.ink_on(p.muted, bg),
            keyword: p.ink_on(p.accent, bg),
            string: p.ink_on(theme::GREEN, bg),
            number: p.ink_on(p.amber, bg),
            type_or_key: p.ink_on(type_seed, bg),
            punct: p.ink_on(
                p.muted
                    .lerp_to_gamma(p.text, if dark { 0.30_f32 } else { 0.25_f32 }),
                bg,
            ),
        }
    }
}

fn is_keyword(family: SyntaxFamily, word: &str) -> bool {
    match family {
        SyntaxFamily::Json => matches!(word, "true" | "false" | "null"),
        SyntaxFamily::Sql => {
            let bytes = word.as_bytes();
            if bytes.len() > 8 || !bytes.is_ascii() {
                return false;
            }
            let mut upper = [0_u8; 8];
            for (dst, &src) in upper.iter_mut().zip(bytes) {
                *dst = src.to_ascii_uppercase();
            }
            matches!(
                &upper[..bytes.len()],
                b"SELECT"
                    | b"FROM"
                    | b"WHERE"
                    | b"JOIN"
                    | b"LEFT"
                    | b"RIGHT"
                    | b"INNER"
                    | b"OUTER"
                    | b"ON"
                    | b"AS"
                    | b"CREATE"
                    | b"TABLE"
                    | b"INDEX"
                    | b"INSERT"
                    | b"INTO"
                    | b"VALUES"
                    | b"UPDATE"
                    | b"SET"
                    | b"DELETE"
                    | b"ORDER"
                    | b"GROUP"
                    | b"BY"
                    | b"HAVING"
                    | b"LIMIT"
                    | b"OFFSET"
                    | b"AND"
                    | b"OR"
                    | b"NOT"
                    | b"NULL"
                    | b"IS"
                    | b"IN"
                    | b"DISTINCT"
                    | b"PRIMARY"
                    | b"KEY"
                    | b"BEGIN"
                    | b"COMMIT"
                    | b"PRAGMA"
            )
        }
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

fn scan_char_literal(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let i = start + 1;
    let &first = bytes.get(i)?;
    if matches!(first, b'\n' | b'\r' | b'\'') {
        return None;
    }
    if first == b'\\' {
        let mut j = i + 1;
        if j >= bytes.len() || matches!(bytes[j], b'\n' | b'\r') {
            return None;
        }
        if bytes[j] == b'u' && bytes.get(j + 1) == Some(&b'{') {
            j += 2;
            let hex_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
                j += 1;
            }
            if j == hex_start || bytes.get(j) != Some(&b'}') {
                return None;
            }
            j += 1;
        } else if bytes[j] == b'x' {
            j += 1;
            for _ in 0..2 {
                if j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                    j += 1;
                } else {
                    return None;
                }
            }
        } else {
            j += if bytes[j] < 128 {
                1
            } else {
                text[j..].chars().next().map_or(1, char::len_utf8)
            };
        }
        (bytes.get(j) == Some(&b'\'')).then_some(j + 1)
    } else {
        let step = if first < 128 {
            1
        } else {
            text[i..].chars().next().map_or(1, char::len_utf8)
        };
        (bytes.get(i + step) == Some(&b'\'')).then_some(i + step + 1)
    }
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenStyle {
    Plain,
    Comment,
    Keyword,
    String,
    Number,
    Type,
    Punct,
}

fn highlight_code_job(
    text: &str,
    mode: SyntaxMode,
    p: theme::Palette,
    dark: bool,
    max_width: f32,
) -> egui::text::LayoutJob {
    let family = mode.family;
    let colors = SyntaxColors::new(p, dark);
    let font = FontId::monospace(theme::MONO_TEXT);
    let make_fmt = |color: Color32, italics: bool| egui::TextFormat {
        font_id: font.clone(),
        color,
        italics,
        ..Default::default()
    };
    let formats = [
        make_fmt(colors.plain, false),
        make_fmt(colors.comment, true),
        make_fmt(colors.keyword, false),
        make_fmt(colors.string, false),
        make_fmt(colors.number, false),
        make_fmt(colors.type_or_key, false),
        make_fmt(colors.punct, false),
    ];

    let mut sections: Vec<egui::text::LayoutSection> =
        Vec::with_capacity((text.len() / 16).clamp(1, 4096));
    let mut last_style: Option<TokenStyle> = None;
    let mut push_span = |start: usize, end: usize, style: TokenStyle| {
        if start >= end {
            return;
        }
        if last_style == Some(style) {
            if let Some(prev) = sections.last_mut() {
                if prev.byte_range.end == start {
                    prev.byte_range.end = end;
                    return;
                }
            }
        }
        sections.push(egui::text::LayoutSection {
            leading_space: 0.0_f32,
            byte_range: start..end,
            format: formats[style as usize].clone(),
        });
        last_style = Some(style);
    };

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
            push_span(start, i, TokenStyle::Comment);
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
            push_span(start, i, TokenStyle::Comment);
            at_line_start = text[start..i].ends_with('\n');
            continue;
        }

        let b = bytes[i];
        if b >= 128 {
            let start = i;
            while i < len && bytes[i] >= 128 {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
            }
            push_span(start, i, TokenStyle::Plain);
            at_line_start = false;
            after_open_paren = false;
            continue;
        }

        if b == b'\n' {
            push_span(i, i + 1, TokenStyle::Plain);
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
            push_span(start, i, TokenStyle::Plain);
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
            push_span(start, i, TokenStyle::Comment);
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
            push_span(start, i, TokenStyle::Comment);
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
            push_span(start, i, TokenStyle::Comment);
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
            push_span(start, i, TokenStyle::Comment);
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
            push_span(start, i, TokenStyle::Type);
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
            push_span(start, i, TokenStyle::Type);
            at_line_start = false;
            continue;
        }
        if family == SyntaxFamily::CamTrace && (b == b'$' || b == b'%') {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            push_span(start, i, TokenStyle::Type);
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
            push_span(start, i, TokenStyle::Type);
            at_line_start = false;
            continue;
        }

        // Quoted strings, char literals, and Rust lifetimes/labels
        if b == b'"' {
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
            push_span(
                start,
                end,
                if is_json_key {
                    TokenStyle::Type
                } else {
                    TokenStyle::String
                },
            );
            at_line_start = false;
            after_open_paren = false;
            continue;
        }
        if b == b'\'' && family != SyntaxFamily::Plain {
            if mode.char_single_quotes {
                if let Some(end) = scan_char_literal(text, i) {
                    push_span(i, end, TokenStyle::String);
                    i = end;
                    at_line_start = false;
                    after_open_paren = false;
                    continue;
                }
                if mode.is_rust && bytes.get(i + 1).is_some_and(|&c| is_ident_start(c)) {
                    let start = i;
                    i += 2;
                    while i < len && is_ident_cont(bytes[i]) {
                        i += 1;
                    }
                    push_span(start, i, TokenStyle::Type);
                    at_line_start = false;
                    after_open_paren = false;
                    continue;
                }
                push_span(i, i + 1, TokenStyle::Punct);
                i += 1;
                at_line_start = false;
                after_open_paren = false;
                continue;
            }
            let start = i;
            let end = scan_quoted(text, start, b);
            i = end;
            push_span(start, end, TokenStyle::String);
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
            push_span(start, end, TokenStyle::Number);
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
            let style = if is_keyword(family, word) {
                TokenStyle::Keyword
            } else if after_open_paren && family == SyntaxFamily::SExpr {
                TokenStyle::Type
            } else if is_mapping_key
                || is_primitive_type(word)
                || is_pascal_type
                || is_macro
                || (family == SyntaxFamily::Markup && bytes.get(look) == Some(&b'='))
            {
                TokenStyle::Type
            } else {
                TokenStyle::Plain
            };
            push_span(start, i, style);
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
        push_span(start, i, TokenStyle::Punct);
        at_line_start = false;
    }

    let mut job = egui::text::LayoutJob {
        text: text.to_owned(),
        sections,
        halign: Align::LEFT,
        ..Default::default()
    };
    job.wrap.max_width = max_width;
    job
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CodeGalleyKey {
    text_digest: u64,
    text_len: usize,
    syntax: SyntaxMode,
    dark: bool,
    wrap_width_px: u32,
    font_size_bits: u32,
    pixels_per_point_bits: u32,
    first_line: usize,
}

#[derive(Clone)]
struct CodeGalleyEntry {
    galley: Arc<egui::Galley>,
    line_count: usize,
    stamp: u64,
}

#[derive(Clone, Default)]
struct CodeGalleyCache {
    clock: u64,
    total_text_bytes: usize,
    max_texture_side: usize,
    text_alpha_from_coverage: Option<egui::epaint::AlphaFromCoverage>,
    max_fill_ratio: f32,
    max_atlas_height: usize,
    families_ptr_hash: u64,
    last_pass_nr: u64,
    last_viewport_id: Option<egui::ViewportId>,
    last_ppp_bits: u32,
    last_digit_uv: Option<([u16; 2], [u16; 2])>,
    last_digit_galley: Option<Arc<egui::Galley>>,
    entries: HashMap<CodeGalleyKey, CodeGalleyEntry>,
}

fn font_families_identity(defs: &egui::FontDefinitions) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    defs.families.len().hash(&mut hasher);
    for (family, names) in &defs.families {
        family.hash(&mut hasher);
        names.len().hash(&mut hasher);
        (names.as_ptr() as usize).hash(&mut hasher);
        for name in names {
            (name.as_ptr() as usize).hash(&mut hasher);
            name.len().hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn decimal_digits(mut n: usize) -> usize {
    let mut digits = 1_usize;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

fn code_galley_cache_id() -> egui::Id {
    egui::Id::new("studio/document/code_galley_cache")
}

impl CodeGalleyCache {
    #[allow(clippy::too_many_arguments)]
    fn sync_atlas(
        &mut self,
        max_texture_side: usize,
        alpha_mode: egui::epaint::AlphaFromCoverage,
        fill_ratio: f32,
        atlas_height: usize,
        families_ptr_hash: u64,
        pass_nr: u64,
        viewport_id: egui::ViewportId,
        ppp_bits: u32,
        digit_galley: &Arc<egui::Galley>,
    ) {
        let digit_uv = digit_galley
            .rows
            .first()
            .and_then(|r| r.glyphs.first())
            .map(|g| (g.uv_rect.min, g.uv_rect.max));
        let same_ppp = self.last_ppp_bits == ppp_bits;
        let consecutive_pass = self.last_viewport_id == Some(viewport_id)
            && (pass_nr == self.last_pass_nr || pass_nr == self.last_pass_nr.wrapping_add(1));
        let probe_reallocated = same_ppp
            && consecutive_pass
            && self
                .last_digit_galley
                .as_ref()
                .is_some_and(|prev| !Arc::ptr_eq(prev, digit_galley));
        let atlas_reset = self.text_alpha_from_coverage != Some(alpha_mode)
            || self.max_texture_side != max_texture_side
            || self.families_ptr_hash != families_ptr_hash
            || fill_ratio + 1e-6_f32 < self.max_fill_ratio
            || atlas_height < self.max_atlas_height
            || (same_ppp && self.last_digit_uv.is_some() && self.last_digit_uv != digit_uv)
            || probe_reallocated;
        if atlas_reset {
            self.entries.clear();
            self.total_text_bytes = 0;
            self.max_fill_ratio = fill_ratio;
            self.max_atlas_height = atlas_height;
        } else {
            self.max_fill_ratio = self.max_fill_ratio.max(fill_ratio);
            self.max_atlas_height = self.max_atlas_height.max(atlas_height);
        }
        self.max_texture_side = max_texture_side;
        self.text_alpha_from_coverage = Some(alpha_mode);
        self.families_ptr_hash = families_ptr_hash;
        self.last_pass_nr = pass_nr;
        self.last_viewport_id = Some(viewport_id);
        self.last_ppp_bits = ppp_bits;
        self.last_digit_uv = digit_uv;
        self.last_digit_galley = Some(Arc::clone(digit_galley));
    }

    fn get(&mut self, key: CodeGalleyKey, display_text: &str) -> Option<(Arc<egui::Galley>, usize)> {
        let entry = self.entries.get_mut(&key)?;
        if entry.galley.job.text.as_str() != display_text {
            return None;
        }
        self.clock = self.clock.wrapping_add(1);
        entry.stamp = self.clock;
        Some((Arc::clone(&entry.galley), entry.line_count))
    }

    fn insert(
        &mut self,
        key: CodeGalleyKey,
        galley: Arc<egui::Galley>,
        line_count: usize,
        post_fill_ratio: f32,
        post_atlas_height: usize,
    ) {
        self.max_fill_ratio = self.max_fill_ratio.max(post_fill_ratio);
        self.max_atlas_height = self.max_atlas_height.max(post_atlas_height);
        let new_bytes = galley.job.text.len();
        if new_bytes > MAX_CODE_GALLEY_SINGLE_BYTES {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_text_bytes = self
                .total_text_bytes
                .saturating_sub(prev.galley.job.text.len());
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_CODE_GALLEY_CACHE_ENTRIES
                || self.total_text_bytes.saturating_add(new_bytes) > MAX_CODE_GALLEY_TOTAL_BYTES)
        {
            let Some(&oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.stamp)
                .map(|(k, _)| k)
            else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest_key) {
                self.total_text_bytes = self
                    .total_text_bytes
                    .saturating_sub(evicted.galley.job.text.len());
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.total_text_bytes = self.total_text_bytes.saturating_add(new_bytes);
        self.entries.insert(
            key,
            CodeGalleyEntry {
                galley,
                line_count,
                stamp: self.clock,
            },
        );
    }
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
    let first_line = start_line.max(1);
    let mono_font = FontId::monospace(theme::MONO_TEXT);
    let (digit_galley, max_texture_side, fill_ratio, atlas_height, families_ptr_hash) =
        ui.fonts_mut(|fonts| {
            let max_texture_side = fonts.max_texture_side();
            let families_ptr_hash = font_families_identity(fonts.definitions());
            let digit_galley =
                fonts.layout_no_wrap("0".to_owned(), mono_font.clone(), Color32::WHITE);
            let fill_ratio = fonts.font_atlas_fill_ratio();
            let atlas_height = fonts.font_image_size()[1];
            (
                digit_galley,
                max_texture_side,
                fill_ratio,
                atlas_height,
                families_ptr_hash,
            )
        });
    let digit_w = digit_galley.size().x.max(7.5_f32);
    let syntax = SyntaxMode::from_language(language);
    let text_digest = content_digest(display_text);
    let alpha_mode = ui.visuals().text_alpha_from_coverage;
    let pass_nr = ui.ctx().cumulative_pass_nr();
    let viewport_id = ui.ctx().viewport_id();
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let font_size_bits = mono_font.size.to_bits();

    let (line_count_known, wrap_width_px) = if wrap {
        let line_count = display_text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1;
        let max_line = first_line.saturating_add(line_count.saturating_sub(1));
        let digits = decimal_digits(max_line).max(2);
        let gutter_w = ((digits as f32) * digit_w + 18.0_f32).max(38.0_f32);
        let code_max_w = (ui.available_width() - gutter_w - 14.0_f32).max(140.0_f32);
        let bucket_px = if code_max_w.is_finite() {
            code_max_w.round().clamp(1.0_f32, (u32::MAX - 1) as f32) as u32
        } else {
            u32::MAX
        };
        (Some(line_count), bucket_px)
    } else {
        (None, u32::MAX)
    };

    let cache_key = CodeGalleyKey {
        text_digest,
        text_len: display_text.len(),
        syntax,
        dark,
        wrap_width_px,
        font_size_bits,
        pixels_per_point_bits: ppp_bits,
        first_line,
    };

    let cached = ui.ctx().data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<CodeGalleyCache>(code_galley_cache_id());
        cache.sync_atlas(
            max_texture_side,
            alpha_mode,
            fill_ratio,
            atlas_height,
            families_ptr_hash,
            pass_nr,
            viewport_id,
            ppp_bits,
            &digit_galley,
        );
        cache.get(cache_key, display_text)
    });

    let (galley, line_count) = if let Some(hit) = cached {
        hit
    } else {
        let line_count = line_count_known.unwrap_or_else(|| {
            display_text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1
        });
        let max_width = if wrap_width_px == u32::MAX {
            f32::INFINITY
        } else {
            wrap_width_px as f32
        };
        let job = highlight_code_job(display_text, syntax, p, dark, max_width);
        let (galley, post_fill_ratio, post_atlas_height) = ui.fonts_mut(|fonts| {
            let galley = fonts.layout_job(job);
            (
                galley,
                fonts.font_atlas_fill_ratio(),
                fonts.font_image_size()[1],
            )
        });
        ui.ctx().data_mut(|data| {
            let cache = data.get_temp_mut_or_default::<CodeGalleyCache>(code_galley_cache_id());
            cache.insert(
                cache_key,
                Arc::clone(&galley),
                line_count,
                post_fill_ratio,
                post_atlas_height,
            );
        });
        (galley, line_count)
    };

    let max_line = first_line.saturating_add(line_count.saturating_sub(1));
    let digits = decimal_digits(max_line).max(2);
    let gutter_w = ((digits as f32) * digit_w + 18.0_f32).max(38.0_f32);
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
                if row_top > clip.bottom() + 4.0_f32 {
                    break;
                }
                let row_bottom = row_top + placed.size.y;
                if row_bottom >= clip.top() - 4.0_f32 {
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
    let _ = render_markdown_inner(ui, text, Reading::File(base), MarkdownViewOptions::default());
}

pub fn message_markdown(ui: &mut Ui, text: &str) {
    let _ = render_markdown_inner(ui, text, Reading::Message, MarkdownViewOptions::default());
}

#[derive(Clone, Debug)]
pub(crate) struct MarkdownHeading {
    pub level: u8,
    pub title: String,
    pub ordinal: usize,
}

pub(crate) fn markdown_headings(text: &str) -> Vec<MarkdownHeading> {
    let events = cached_markdown_events(text);
    let mut out = Vec::new();
    let mut active: Option<(u8, usize, String)> = None;
    let mut h13_ordinal = 0_usize;
    for (event, _) in events.iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let lvl = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                if lvl <= 3 {
                    let ord = h13_ordinal;
                    h13_ordinal += 1;
                    active = Some((lvl, ord, String::new()));
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, ordinal, raw_title)) = active.take() {
                    let title = raw_title.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !title.is_empty() {
                        out.push(MarkdownHeading {
                            level,
                            title,
                            ordinal,
                        });
                    }
                }
            }
            Event::Text(t) | Event::Code(t) | Event::InlineMath(t) => {
                if let Some((_, _, buf)) = &mut active {
                    buf.push_str(t.as_ref());
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, _, buf)) = &mut active {
                    buf.push(' ');
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MarkdownViewOptions<'a> {
    pub find_query: &'a str,
    pub active_match: usize,
    pub scroll_to_match: bool,
    pub scroll_to_heading: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MarkdownRenderReport {
    pub match_count: usize,
}

pub(crate) fn markdown_document(
    ui: &mut Ui,
    text: &str,
    base: Option<&std::path::Path>,
    options: MarkdownViewOptions<'_>,
) -> MarkdownRenderReport {
    let (_, report) = render_markdown_inner(ui, text, Reading::File(base), options);
    report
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
    render_markdown_inner(
        ui,
        text,
        Reading::Issued(section, files),
        MarkdownViewOptions::default(),
    )
    .0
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineTarget<'a> {
    Plain,
    IssuedFile(usize),
    WebLink(&'a str),
    PassiveLink(&'a str),
}

#[derive(Default)]
struct InlineParagraph<'a> {
    segments: Vec<(InlineTarget<'a>, egui::text::LayoutJob)>,
}

impl<'a> InlineParagraph<'a> {
    fn is_empty(&self) -> bool {
        self.segments.iter().all(|(_, job)| job.is_empty())
    }

    fn part(&mut self, target: InlineTarget<'a>) -> &mut egui::text::LayoutJob {
        if self.segments.last().is_none_or(|(last, _)| *last != target) {
            self.segments.push((target, egui::text::LayoutJob::default()));
        }
        &mut self.segments.last_mut().expect("just added or matched").1
    }

    fn has_external_links(&self) -> bool {
        self.segments.iter().any(|(target, job)| {
            !job.is_empty()
                && matches!(
                    target,
                    InlineTarget::WebLink(_) | InlineTarget::PassiveLink(_)
                )
        })
    }

    fn into_runs(self) -> Runs<egui::text::LayoutJob> {
        let mut runs = Runs::<egui::text::LayoutJob>::default();
        for (target, job) in self.segments {
            if job.is_empty() {
                continue;
            }
            let bound = match target {
                InlineTarget::IssuedFile(idx) => Some(idx),
                _ => None,
            };
            let dst = runs.part(bound);
            if dst.is_empty() {
                *dst = job;
            } else {
                for sec in job.sections {
                    let slice = &job.text[sec.byte_range];
                    dst.append(slice, sec.leading_space, sec.format);
                }
            }
        }
        runs
    }

    fn show(self, ui: &mut Ui, files: &[(String, String)]) -> Option<usize> {
        if self.is_empty() {
            return None;
        }
        if !self.has_external_links() {
            return self.into_runs().show(ui, files, Into::into);
        }
        let mut follow = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for (target, job) in self.segments {
                if job.is_empty() {
                    continue;
                }
                match target {
                    InlineTarget::Plain => {
                        ui.add(egui::Label::new(job).wrap().selectable(true));
                    }
                    InlineTarget::IssuedFile(idx) => {
                        if let Some((path, reference)) = files.get(idx) {
                            if ui
                                .add(egui::Link::new(job))
                                .on_hover_text(format!(
                                    "Inspect in this edition\n{path}\n{reference}"
                                ))
                                .clicked()
                            {
                                follow = Some(idx);
                            }
                        } else {
                            ui.add(egui::Label::new(job).wrap().selectable(true));
                        }
                    }
                    InlineTarget::WebLink(url) => {
                        let resp = ui.add(egui::Link::new(job));
                        resp.context_menu(|ui| {
                            if ui.button("Copy link URL").clicked() {
                                ui.ctx().copy_text(url.to_owned());
                                ui.close();
                            }
                        });
                        if resp.clicked_with_open_in_background() {
                            if let Some(validated) = validated_external_http_url(url) {
                                ui.ctx().open_url(egui::OpenUrl {
                                    url: validated,
                                    new_tab: true,
                                });
                            }
                        } else if resp.clicked() {
                            if let Some(validated) = validated_external_http_url(url) {
                                ui.ctx().open_url(egui::OpenUrl {
                                    url: validated,
                                    new_tab: false,
                                });
                            }
                        }
                        resp.on_hover_text(url);
                    }
                    InlineTarget::PassiveLink(url) => {
                        let resp = ui.add(egui::Label::new(job).wrap().selectable(true));
                        if !url.is_empty() {
                            resp.on_hover_text(url);
                        }
                    }
                }
            }
        });
        follow
    }

    fn show_cell(self, ui: &mut Ui, width: f32, files: &[(String, String)]) -> Option<usize> {
        if !self.has_external_links() {
            return self.into_runs().show_cell(ui, width, files, Into::into);
        }
        let cross = ui.layout().cross_align();
        ui.with_layout(egui::Layout::top_down(cross), |ui| {
            ui.set_max_width(width);
            self.show(ui, files)
        })
        .inner
    }
}

struct TableCell<'a> {
    content: InlineParagraph<'a>,
    plain_len: usize,
    max_word_len: usize,
    is_header: bool,
}

impl TableCell<'_> {
    fn new(is_header: bool) -> Self {
        Self {
            content: InlineParagraph::default(),
            plain_len: 0,
            max_word_len: 0,
            is_header,
        }
    }

    fn record_metrics(&mut self, text: &str) {
        self.plain_len += text.chars().count();
        for word in text.split_whitespace() {
            self.max_word_len = self.max_word_len.max(word.chars().count());
        }
    }
}

struct TableState<'a> {
    alignments: &'a [Alignment],
    rows: Vec<Vec<TableCell<'a>>>,
    in_head: bool,
    hit_active: bool,
}

fn compute_table_column_widths(rows: &[Vec<TableCell<'_>>], columns: usize, avail: f32) -> Vec<f32> {
    let mut metrics = vec![(3_usize, 3_usize); columns];
    for row in rows {
        for (c, cell) in row.iter().enumerate().take(columns) {
            metrics[c].0 = metrics[c].0.max(cell.plain_len);
            metrics[c].1 = metrics[c].1.max(cell.max_word_len);
        }
    }
    let char_w = 7.4_f32;
    let mut natural: Vec<f32> = metrics
        .iter()
        .map(|&(max_chars, max_word)| {
            let content_w = (max_chars.min(52) as f32) * char_w + 22.0_f32;
            let word_w = (max_word.min(18) as f32) * char_w + 20.0_f32;
            content_w.max(word_w).clamp(56.0_f32, 340.0_f32)
        })
        .collect();
    let target_total = (avail - 2.0_f32).max(120.0_f32);
    let sum_nat: f32 = natural.iter().sum();
    if sum_nat < target_total && sum_nat > 0.0_f32 {
        let extra = target_total - sum_nat;
        let sum_w: f32 = metrics
            .iter()
            .map(|&(n, _)| (n.clamp(3, 64) as f32).powf(0.85_f32))
            .sum::<f32>()
            .max(1.0_f32);
        for (w, &(n, _)) in natural.iter_mut().zip(&metrics) {
            let weight = (n.clamp(3, 64) as f32).powf(0.85_f32);
            *w += extra * (weight / sum_w);
        }
    } else if sum_nat > target_total {
        let col_min = |max_word: usize, nat: f32| {
            let word_min = (max_word.min(14) as f32) * char_w + 18.0_f32;
            word_min.min(nat).clamp(54.0_f32, 110.0_f32)
        };
        let sum_min: f32 = metrics
            .iter()
            .zip(&natural)
            .map(|(&(_, max_word), &nat)| col_min(max_word, nat))
            .sum();
        if sum_min <= target_total {
            let flex_total = (sum_nat - sum_min).max(1.0_f32);
            let budget = (target_total - sum_min).max(0.0_f32);
            for (w, &(_, max_word)) in natural.iter_mut().zip(&metrics) {
                let min_w = col_min(max_word, *w);
                let flex = (*w - min_w).max(0.0_f32);
                *w = min_w + budget * (flex / flex_total);
            }
        } else {
            for w in &mut natural {
                *w = w.clamp(68.0_f32, 260.0_f32);
            }
        }
    }
    natural
}

fn alert_style(kind: BlockQuoteKind, p: theme::Palette) -> (&'static str, Color32) {
    match kind {
        BlockQuoteKind::Note => ("NOTE", Color32::from_rgb(96, 156, 224)),
        BlockQuoteKind::Tip => ("TIP", theme::GREEN),
        BlockQuoteKind::Important => ("IMPORTANT", Color32::from_rgb(166, 134, 218)),
        BlockQuoteKind::Warning => ("WARNING", p.amber),
        BlockQuoteKind::Caution => ("CAUTION", Color32::from_rgb(228, 108, 102)),
    }
}

fn math_colors(p: theme::Palette, dark: bool) -> (Color32, Color32, Color32) {
    let seed = Color32::from_rgb(104, 152, 224);
    let bg = p
        .field
        .lerp_to_gamma(seed, if dark { 0.14_f32 } else { 0.085_f32 });
    let fg = p.ink_on(
        if dark {
            Color32::from_rgb(176, 212, 250)
        } else {
            theme::BLUE
        },
        bg,
    );
    let rail = p.ink(seed);
    (bg, fg, rail)
}

fn strong_ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(255, 253, 248)
    } else {
        Color32::from_rgb(10, 11, 9)
    }
}

fn body_ink(p: theme::Palette, dark: bool, is_strong: bool) -> Color32 {
    if is_strong {
        strong_ink(dark)
    } else {
        p.text.lerp_to_gamma(p.muted, 0.10_f32)
    }
}

fn parse_frontmatter_entries(raw: &str) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let item = trim_yaml_quotes(item.trim());
            if let Some((_, val)) = entries.last_mut() {
                if val.is_empty() {
                    val.push_str(item);
                } else {
                    val.push_str(", ");
                    val.push_str(item);
                }
                continue;
            }
        }
        if let Some((key, rest)) = trimmed.split_once(':') {
            let key = key.trim();
            if !key.is_empty() {
                let val = trim_yaml_quotes(rest.trim()).to_owned();
                entries.push((key.to_owned(), val));
            }
        } else if let Some((_, val)) = entries.last_mut() {
            if !val.is_empty() {
                val.push(' ');
            }
            val.push_str(trimmed);
        }
    }
    entries
}

fn trim_yaml_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn count_frontmatter_entries(raw: &str) -> usize {
    let mut count = 0_usize;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if count > 0 && trimmed.starts_with("- ") {
            continue;
        }
        if let Some((key, _)) = trimmed.split_once(':') {
            if !key.trim().is_empty() {
                count += 1;
            }
        }
    }
    count
}

fn render_frontmatter_card(
    ui: &mut Ui,
    raw: &str,
    meta_index: usize,
    p: theme::Palette,
    dark: bool,
) {
    let entry_count = count_frontmatter_entries(raw);
    let header_label = if entry_count == 0 {
        Cow::Borrowed("FRONTMATTER")
    } else {
        Cow::Owned(format!(
            "FRONTMATTER  ·  {} {}",
            entry_count,
            if entry_count == 1 { "field" } else { "fields" }
        ))
    };
    let card = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            egui::CollapsingHeader::new(
                RichText::new(header_label.as_ref())
                    .monospace()
                    .size(11.5_f32)
                    .color(p.muted),
            )
            .id_salt(("md-frontmatter", meta_index, raw.len()))
            .default_open(false)
            .show(ui, |ui| {
                let entries = parse_frontmatter_entries(raw);
                ui.add_space(3.0_f32);
                if entries.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(raw.trim())
                                .monospace()
                                .size(12.5_f32)
                                .color(p.muted),
                        )
                        .wrap()
                        .selectable(true),
                    );
                } else {
                    let max_key = entries
                        .iter()
                        .map(|(k, _)| k.chars().count())
                        .max()
                        .unwrap_or(6)
                        .clamp(6, 22);
                    let key_w = (max_key as f32 * 7.6_f32 + 12.0_f32).clamp(64.0_f32, 180.0_f32);
                    for (key, val) in &entries {
                        ui.horizontal_top(|ui| {
                            ui.add_sized(
                                [key_w, 18.0_f32],
                                egui::Label::new(
                                    RichText::new(key)
                                        .monospace()
                                        .size(12.0_f32)
                                        .color(p.ink(p.accent)),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if val.is_empty() { "—" } else { val.as_str() })
                                        .size(theme::SMALL_TEXT)
                                        .color(p.text),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        });
                    }
                }
            });
        });
    design::specimen_card_chrome(ui.painter(), card.response.rect, 6.0_f32, None, p, dark);
    ui.add_space(6.0_f32);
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

#[allow(clippy::too_many_arguments)]
fn append_with_find(
    job: &mut egui::text::LayoutJob,
    text: &str,
    base_fmt: egui::TextFormat,
    query: &str,
    active_match: usize,
    match_counter: &mut usize,
    hit_active: &mut bool,
    p: theme::Palette,
    dark: bool,
) {
    if query.is_empty() || text.is_empty() {
        job.append(text, 0.0_f32, base_fmt);
        return;
    }
    let spans = find_matches_ci(text, query);
    if spans.is_empty() {
        job.append(text, 0.0_f32, base_fmt);
        return;
    }
    let mut cursor = 0_usize;
    for (start, end) in spans {
        if start > cursor {
            job.append(&text[cursor..start], 0.0_f32, base_fmt.clone());
        }
        let is_active = *match_counter == active_match;
        *match_counter += 1;
        if is_active {
            *hit_active = true;
        }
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
        let mut hl_fmt = base_fmt.clone();
        hl_fmt.background = bg;
        hl_fmt.color = fg;
        hl_fmt.expand_bg = hl_fmt.expand_bg.max(1.5_f32);
        job.append(&text[start..end], 0.0_f32, hl_fmt);
        cursor = end;
    }
    if cursor < text.len() {
        job.append(&text[cursor..], 0.0_f32, base_fmt);
    }
}

fn validated_external_http_url(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let parsed = url::Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(parsed.into())
}

fn current_inline_target<'a>(
    bound: Option<usize>,
    active_link: Option<(&'a str, bool)>,
    is_issued: bool,
    preserve_lines: bool,
) -> InlineTarget<'a> {
    if let Some(idx) = bound {
        return InlineTarget::IssuedFile(idx);
    }
    if let Some((url, _)) = active_link {
        if !is_issued
            && validated_external_http_url(url).is_some()
            && (!preserve_lines || edition_links::target(url).is_none())
        {
            return InlineTarget::WebLink(url);
        }
        return InlineTarget::PassiveLink(url);
    }
    InlineTarget::Plain
}

fn display_font_family() -> FontFamily {
    static FAMILY: OnceLock<FontFamily> = OnceLock::new();
    FAMILY
        .get_or_init(|| FontFamily::Name("Studio display".into()))
        .clone()
}

#[allow(clippy::too_many_arguments)]
fn table_cell_format(
    p: theme::Palette,
    dark: bool,
    is_header: bool,
    mono: bool,
    math: bool,
    strong: usize,
    emphasis: usize,
    strike: usize,
    is_link: bool,
    link_color: Color32,
) -> egui::TextFormat {
    let is_strong = is_header || strong > 0;
    let font_id = if mono || math {
        FontId::monospace(12.5_f32)
    } else {
        FontId::proportional(theme::SMALL_TEXT + if is_strong { 0.6_f32 } else { 0.0_f32 })
    };
    let (background, color) = if math {
        let (math_bg, math_fg, _) = math_colors(p, dark);
        (math_bg, if is_link { link_color } else { math_fg })
    } else if mono {
        let bg = if dark { p.plinth } else { p.header };
        (
            bg,
            if is_link {
                link_color
            } else {
                p.ink_on(p.accent, bg)
            },
        )
    } else {
        (
            Color32::TRANSPARENT,
            if is_link {
                link_color
            } else {
                body_ink(p, dark, is_strong)
            },
        )
    };
    egui::TextFormat {
        font_id,
        extra_letter_spacing: if is_strong && !mono && !math {
            0.12_f32
        } else {
            0.0_f32
        },
        color,
        italics: emphasis > 0,
        underline: if is_link {
            Stroke::new(0.8_f32, link_color.gamma_multiply(0.55_f32))
        } else {
            Stroke::NONE
        },
        strikethrough: if strike > 0 {
            Stroke::new(1.0_f32, p.muted)
        } else {
            Stroke::NONE
        },
        background,
        expand_bg: if mono || math { 1.5_f32 } else { 0.0_f32 },
        ..Default::default()
    }
}

fn render_markdown_inner(
    ui: &mut Ui,
    text: &str,
    reading: Reading<'_>,
    options: MarkdownViewOptions<'_>,
) -> (Option<usize>, MarkdownRenderReport) {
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
    let parsed_events = cached_markdown_events(text);
    let mut cursor = issued_text::Cursor::default();
    let mut para = InlineParagraph::default();
    let mut heading: Option<HeadingLevel> = None;
    let mut h13_ordinal = 0_usize;
    let mut strong = 0_usize;
    let mut emphasis = 0_usize;
    let mut strike = 0_usize;
    let mut quote = 0_usize;
    let mut quote_frames: Vec<(egui::layers::ShapeIdx, f32, usize, Option<BlockQuoteKind>)> =
        Vec::new();
    let mut lists: Vec<Option<u64>> = vec![];
    let mut active_link: Option<(&str, bool)> = None;
    let mut active_image: Option<(String, &str)> = None;
    let mut code_block: Option<(&str, Cow<'_, str>)> = None;
    let mut metadata_block: Option<Cow<'_, str>> = None;
    let mut table: Option<TableState<'_>> = None;
    let mut code_index = 0_usize;
    let mut math_index = 0_usize;
    let mut meta_index = 0_usize;
    let mut match_counter = 0_usize;
    let mut hit_active_in_para = false;
    let query = options.find_query;

    let flush = |ui: &mut Ui,
                 para: &mut InlineParagraph<'_>,
                 quote_depth: usize,
                 scroll_hit: &mut bool| {
        if *scroll_hit && options.scroll_to_match {
            ui.scroll_to_cursor(Some(Align::Center));
        }
        *scroll_hit = false;
        let current = std::mem::take(para);
        if current.is_empty() {
            return;
        }
        if quote_depth == 0 {
            if let Some(i) = current.show(ui, names) {
                follow.set(Some(i));
            }
        } else {
            let indent = (quote_depth as f32) * 14.0_f32;
            let max_w = (ui.available_width() - indent - 10.0_f32).max(80.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0_f32;
                ui.add_space(indent);
                ui.vertical(|ui| {
                    ui.set_max_width(max_w);
                    if let Some(i) = current.show(ui, names) {
                        follow.set(Some(i));
                    }
                });
            });
        }
    };

    for (event, span) in parsed_events.iter() {
        if matches!(&reading, Reading::Issued(section, _) if !section.contains(&span.start)) {
            continue;
        }
        let Some(mark) = cursor.mark(event, span.start, issued) else {
            continue;
        };
        let bound = mark.file;

        if let Some(raw_meta) = &mut metadata_block {
            match event {
                Event::End(TagEnd::MetadataBlock(_)) => {
                    meta_index += 1;
                    render_frontmatter_card(ui, raw_meta.as_ref(), meta_index, p, dark);
                    metadata_block = None;
                }
                Event::Text(t) => {
                    if raw_meta.is_empty() {
                        *raw_meta = Cow::Borrowed(t.as_ref());
                    } else {
                        raw_meta.to_mut().push_str(t.as_ref());
                    }
                }
                _ => {}
            }
            continue;
        }

        if let Some((language, source)) = &mut code_block {
            match event {
                Event::End(TagEnd::CodeBlock) => {
                    code_index += 1;
                    let block_id = ui.id().with(("md-code-block", code_index));
                    let wrap_id = block_id.with("wrap");
                    let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);
                    let lang_badge = language_label_cow(language);
                    let source_str = source.as_ref();
                    let lines_n = source_str
                        .strip_suffix('\n')
                        .unwrap_or(source_str)
                        .as_bytes()
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count()
                        + 1;
                    let line_stat = if lines_n == 1 {
                        Cow::Borrowed("1 line")
                    } else {
                        Cow::Owned(format!("{lines_n} lines"))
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
                                                        RichText::new(lang_badge.as_ref())
                                                            .monospace()
                                                            .size(10.5_f32)
                                                            .color(p.accent),
                                                    );
                                                });
                                            ui.label(
                                                RichText::new(line_stat.as_ref())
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
                                                        ui.ctx().copy_text(source_str.to_owned());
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
                                    code_view(ui, source_str, language, true, 1);
                                } else {
                                    egui::ScrollArea::horizontal()
                                        .id_salt(("code-plate", code_index, source_str.len()))
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            code_view(ui, source_str, language, false, 1)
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
                Event::Text(t) => {
                    if source.is_empty() {
                        *source = Cow::Borrowed(t.as_ref());
                    } else {
                        source.to_mut().push_str(t.as_ref());
                    }
                }
                _ => {}
            }
            continue;
        }

        if let Some(tbl) = &mut table {
            match event {
                Event::Start(Tag::TableHead) => {
                    tbl.in_head = true;
                    tbl.rows.push(vec![]);
                }
                Event::End(TagEnd::TableHead) => {
                    tbl.in_head = false;
                }
                Event::Start(Tag::TableRow) => {
                    tbl.rows.push(vec![]);
                }
                Event::Start(Tag::TableCell) => {
                    let is_header = tbl.in_head;
                    if let Some(row) = tbl.rows.last_mut() {
                        row.push(TableCell::new(is_header));
                    }
                }
                Event::Start(Tag::Strong) => strong += 1,
                Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
                Event::Start(Tag::Emphasis) => emphasis += 1,
                Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
                Event::Start(Tag::Strikethrough) => strike += 1,
                Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    active_link = Some((dest_url.as_ref(), false));
                }
                Event::End(TagEnd::Link) => {
                    if let Some((url, had_text)) = active_link.take() {
                        if !had_text && !url.is_empty() {
                            if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                                let target = current_inline_target(
                                    bound,
                                    Some((url, true)),
                                    issued.is_some(),
                                    preserve_lines,
                                );
                                let fmt = table_cell_format(
                                    p,
                                    dark,
                                    cell.is_header,
                                    false,
                                    false,
                                    strong,
                                    emphasis,
                                    strike,
                                    true,
                                    link_color,
                                );
                                cell.record_metrics(url);
                                append_with_find(
                                    cell.content.part(target),
                                    url,
                                    fmt,
                                    query,
                                    options.active_match,
                                    &mut match_counter,
                                    &mut tbl.hit_active,
                                    p,
                                    dark,
                                );
                            }
                        }
                    }
                }
                Event::Text(t) | Event::InlineHtml(t) => {
                    let t = t.as_ref();
                    if let Some((_, had_text)) = &mut active_link {
                        *had_text = true;
                    }
                    if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                        let target = current_inline_target(
                            bound,
                            active_link,
                            issued.is_some(),
                            preserve_lines,
                        );
                        let is_link = !matches!(target, InlineTarget::Plain);
                        let fmt = table_cell_format(
                            p,
                            dark,
                            cell.is_header,
                            false,
                            false,
                            strong,
                            emphasis,
                            strike,
                            is_link,
                            link_color,
                        );
                        cell.record_metrics(t);
                        append_with_find(
                            cell.content.part(target),
                            t,
                            fmt,
                            query,
                            options.active_match,
                            &mut match_counter,
                            &mut tbl.hit_active,
                            p,
                            dark,
                        );
                    }
                }
                Event::Code(t) => {
                    let t = t.as_ref();
                    if let Some((_, had_text)) = &mut active_link {
                        *had_text = true;
                    }
                    if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                        let target = current_inline_target(
                            bound,
                            active_link,
                            issued.is_some(),
                            preserve_lines,
                        );
                        let is_link = !matches!(target, InlineTarget::Plain);
                        let fmt = table_cell_format(
                            p,
                            dark,
                            cell.is_header,
                            true,
                            false,
                            strong,
                            emphasis,
                            strike,
                            is_link,
                            link_color,
                        );
                        cell.record_metrics(t);
                        append_with_find(
                            cell.content.part(target),
                            t,
                            fmt,
                            query,
                            options.active_match,
                            &mut match_counter,
                            &mut tbl.hit_active,
                            p,
                            dark,
                        );
                    }
                }
                Event::InlineMath(t) | Event::DisplayMath(t) => {
                    let t = t.as_ref();
                    if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                        let fmt = table_cell_format(
                            p,
                            dark,
                            cell.is_header,
                            false,
                            true,
                            strong,
                            emphasis,
                            strike,
                            false,
                            link_color,
                        );
                        cell.record_metrics(t);
                        append_with_find(
                            cell.content.part(InlineTarget::Plain),
                            t,
                            fmt,
                            query,
                            options.active_match,
                            &mut match_counter,
                            &mut tbl.hit_active,
                            p,
                            dark,
                        );
                    }
                }
                Event::FootnoteReference(label) => {
                    if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                        let tag = format!("[{}]", label.as_ref());
                        cell.record_metrics(&tag);
                        cell.content.part(InlineTarget::Plain).append(
                            &tag,
                            0.0_f32,
                            egui::TextFormat {
                                font_id: FontId::monospace(10.5_f32),
                                color: p.ink(p.accent),
                                valign: Align::TOP,
                                ..Default::default()
                            },
                        );
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some(cell) = tbl.rows.last_mut().and_then(|r| r.last_mut()) {
                        let fmt = table_cell_format(
                            p,
                            dark,
                            cell.is_header,
                            false,
                            false,
                            strong,
                            emphasis,
                            strike,
                            false,
                            link_color,
                        );
                        cell.content.part(InlineTarget::Plain).append(" ", 0.0_f32, fmt);
                    }
                }
                Event::End(TagEnd::Table) => {
                    if tbl.hit_active && options.scroll_to_match {
                        ui.scroll_to_cursor(Some(Align::Center));
                    }
                    let alignments = tbl.alignments;
                    let rows = std::mem::take(&mut tbl.rows);
                    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let indent = if quote > 0 {
                        (quote as f32) * 14.0_f32
                    } else {
                        0.0_f32
                    };
                    let avail = (ui.available_width()
                        - indent
                        - if quote > 0 { 10.0_f32 } else { 0.0_f32 })
                    .max(120.0_f32);
                    let col_widths = compute_table_column_widths(&rows, columns, avail);
                    let total_w: f32 = col_widths.iter().sum();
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
                                                for col_i in 0..columns {
                                                    let col_w = col_widths[col_i];
                                                    let cell = cells
                                                        .next()
                                                        .unwrap_or_else(|| TableCell::new(n == 0));
                                                    let inner_w = (col_w - 16.0_f32).max(24.0_f32);
                                                    let col_align = match alignments
                                                        .get(col_i)
                                                        .copied()
                                                        .unwrap_or(Alignment::None)
                                                    {
                                                        Alignment::Center => Align::Center,
                                                        Alignment::Right => Align::Max,
                                                        Alignment::Left | Alignment::None => {
                                                            Align::Min
                                                        }
                                                    };
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(col_w, 0.0_f32),
                                                        egui::Layout::top_down(col_align),
                                                        |ui| {
                                                            ui.set_width(col_w);
                                                            egui::Frame::NONE
                                                                .inner_margin(
                                                                    egui::Margin::symmetric(8, 6),
                                                                )
                                                                .show(ui, |ui| {
                                                                    ui.set_width(inner_w);
                                                                    if let Some(i) = cell
                                                                        .content
                                                                        .show_cell(
                                                                            ui, inner_w, names,
                                                                        )
                                                                    {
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
                                            let mut vx = row_rect.left();
                                            for &col_w in
                                                col_widths.iter().take(columns.saturating_sub(1))
                                            {
                                                vx += col_w;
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
                                                        egui::pos2(
                                                            row_rect.left(),
                                                            row_rect.bottom(),
                                                        ),
                                                        egui::pos2(
                                                            row_rect.right(),
                                                            row_rect.bottom(),
                                                        ),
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

        if let Some((alt_buf, _)) = &mut active_image {
            match event {
                Event::Text(t) | Event::Code(t) | Event::InlineMath(t) => {
                    alt_buf.push_str(t.as_ref());
                    continue;
                }
                Event::SoftBreak | Event::HardBreak => {
                    alt_buf.push(' ');
                    continue;
                }
                Event::End(TagEnd::Image) => {}
                _ => continue,
            }
        }

        let in_alert = quote_frames.last().and_then(|f| f.3).is_some();
        let format_for = move |mono: bool, sample: &str, is_link: bool| {
            let font_id = if mono {
                FontId::monospace(13.5_f32)
            } else if let Some(level) = heading {
                match level {
                    HeadingLevel::H1 => {
                        if is_serif_safe(sample) {
                            FontId::new(
                                if preserve_lines { 24.0_f32 } else { 29.0_f32 },
                                display_font_family(),
                            )
                        } else {
                            FontId::proportional(if preserve_lines { 20.0_f32 } else { 23.0_f32 })
                        }
                    }
                    HeadingLevel::H2 => {
                        if is_serif_safe(sample) {
                            FontId::new(
                                if preserve_lines { 20.5_f32 } else { 23.5_f32 },
                                display_font_family(),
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
                FontId::proportional(
                    theme::BODY_TEXT + if strong > 0 { 0.85_f32 } else { 0.0_f32 },
                )
            };
            let code_bg = if dark { p.plinth } else { p.header };
            let color = if is_link {
                link_color
            } else if mono {
                p.ink_on(p.accent, code_bg)
            } else if matches!(heading, Some(HeadingLevel::H5 | HeadingLevel::H6)) {
                if strong > 0 {
                    p.text
                } else {
                    p.muted
                }
            } else if heading.is_some() {
                if strong > 0 {
                    strong_ink(dark)
                } else {
                    p.text
                }
            } else if quote > 0 && !in_alert {
                if strong > 0 {
                    strong_ink(dark)
                } else {
                    p.text.lerp_to_gamma(p.muted, 0.22_f32)
                }
            } else {
                body_ink(p, dark, strong > 0)
            };
            let line_height = if heading.is_none() && !mono {
                Some(theme::BODY_TEXT * 1.42_f32)
            } else {
                None
            };
            egui::TextFormat {
                font_id,
                extra_letter_spacing: if strong > 0 && !mono && heading.is_none() {
                    0.15_f32
                } else {
                    0.0_f32
                },
                line_height,
                color,
                italics: emphasis > 0 || (quote > 0 && !in_alert && heading.is_none() && !mono),
                underline: if is_link {
                    Stroke::new(0.85_f32, link_color.gamma_multiply(0.55_f32))
                } else {
                    Stroke::NONE
                },
                strikethrough: if strike > 0 {
                    Stroke::new(1.0_f32, p.muted)
                } else {
                    Stroke::NONE
                },
                background: if mono {
                    code_bg
                } else {
                    Color32::TRANSPARENT
                },
                expand_bg: if mono { 2.0_f32 } else { 0.0_f32 },
                ..Default::default()
            }
        };

        match event {
            Event::Start(Tag::MetadataBlock(_)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                metadata_block = Some(Cow::Borrowed(""));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                let language = match kind {
                    CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or(""),
                    _ => "",
                };
                code_block = Some((language, Cow::Borrowed("")));
            }
            Event::Start(Tag::Table(alignments)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                table = Some(TableState {
                    alignments: alignments.as_slice(),
                    rows: vec![],
                    in_head: false,
                    hit_active: false,
                });
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let level = *level;
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                heading = Some(level);
                ui.add_space(match level {
                    HeadingLevel::H1 => 10.0_f32,
                    HeadingLevel::H2 => 8.0_f32,
                    _ => 5.0_f32,
                });
                if matches!(level, HeadingLevel::H1 | HeadingLevel::H2 | HeadingLevel::H3) {
                    let ord = h13_ordinal;
                    h13_ordinal += 1;
                    if options.scroll_to_heading == Some(ord) {
                        ui.scroll_to_cursor(Some(Align::TOP));
                    }
                }
            }
            Event::End(TagEnd::Heading(level)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                heading = None;
                if matches!(*level, HeadingLevel::H1) && !preserve_lines && quote == 0 {
                    paint_heading_underline(ui, p);
                }
                ui.add_space(4.0_f32);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                ui.add_space(3.0_f32);
            }
            Event::Start(Tag::Strong) => strong += 1,
            Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis += 1,
            Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
            Event::Start(Tag::BlockQuote(kind)) => {
                let kind = *kind;
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                quote += 1;
                ui.add_space(3.0_f32);
                let slot = ui.painter().add(egui::Shape::Noop);
                let top_y = ui.cursor().top();
                quote_frames.push((slot, top_y, quote, kind));
                ui.add_space(6.0_f32);
                if let Some(alert) = kind {
                    let (tag_label, raw_tone) = alert_style(alert, p);
                    let tone = p.ink(raw_tone);
                    let pill_fill = tone.gamma_multiply(if dark { 0.18_f32 } else { 0.13_f32 });
                    let pill_ink = p.ink_on(raw_tone, pill_fill);
                    let indent = (quote as f32) * 14.0_f32;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0_f32;
                        ui.add_space(indent);
                        egui::Frame::new()
                            .fill(pill_fill)
                            .stroke(Stroke::new(0.75_f32, tone.gamma_multiply(0.38_f32)))
                            .corner_radius(4)
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(tag_label)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(pill_ink),
                                );
                            });
                    });
                    ui.add_space(4.0_f32);
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                ui.add_space(4.0_f32);
                if let Some((slot, top_y, depth, kind)) = quote_frames.pop() {
                    let bottom_y = ui.cursor().top().max(top_y + 20.0_f32);
                    let left = ui.max_rect().left() + ((depth.saturating_sub(1)) as f32) * 14.0_f32;
                    let right = ui.max_rect().right().max(left + 20.0_f32);
                    let plate_rect =
                        Rect::from_min_max(egui::pos2(left, top_y), egui::pos2(right, bottom_y));
                    let rail_w = if kind.is_some() { 3.5_f32 } else { 3.0_f32 };
                    let rail_rect = Rect::from_min_max(
                        egui::pos2(left, top_y),
                        egui::pos2((left + rail_w).min(right), bottom_y),
                    );
                    let (rail_color, plate_fill, border_color) = if let Some(alert) = kind {
                        let (_, raw_tone) = alert_style(alert, p);
                        let rail = p.ink(raw_tone);
                        let fill = p.panel.lerp_to_gamma(
                            raw_tone,
                            if dark { 0.10_f32 } else { 0.065_f32 },
                        );
                        let border =
                            rail.gamma_multiply(if dark { 0.34_f32 } else { 0.28_f32 });
                        (rail, fill, border)
                    } else {
                        let rail = if depth == 1 { p.accent } else { p.amber };
                        let fill = p.panel.lerp_to_gamma(
                            rail,
                            if dark { 0.07_f32 } else { 0.055_f32 },
                        );
                        (rail, fill, p.hairline)
                    };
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
                                Stroke::new(0.75_f32, border_color),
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
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                lists.push(*start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                let depth = lists.len().saturating_sub(1);
                let ordered_num = if let Some(Some(n)) = lists.last_mut() {
                    let current = *n;
                    *n += 1;
                    Some(current)
                } else {
                    None
                };
                let is_ordered = ordered_num.is_some();
                let marker_fmt = egui::TextFormat {
                    font_id: if is_ordered {
                        FontId::monospace(13.5_f32)
                    } else {
                        FontId::proportional(theme::BODY_TEXT)
                    },
                    line_height: Some(theme::BODY_TEXT * 1.42_f32),
                    color: if is_ordered {
                        p.muted
                    } else {
                        p.accent.gamma_multiply(0.90_f32)
                    },
                    ..Default::default()
                };
                let target_job = para.part(InlineTarget::Plain);
                if depth == 0 && !is_ordered {
                    target_job.append("• ", 0.0_f32, marker_fmt);
                } else {
                    use std::fmt::Write as _;
                    let mut marker = String::with_capacity(depth * 4 + 8);
                    for _ in 0..depth {
                        marker.push_str("    ");
                    }
                    if let Some(n) = ordered_num {
                        let _ = write!(marker, "{n}. ");
                    } else {
                        marker.push_str("• ");
                    }
                    target_job.append(&marker, 0.0_f32, marker_fmt);
                }
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                ui.add_space(4.0_f32);
                let tag = format!("[^{}] ", label.as_ref());
                para.part(InlineTarget::Plain).append(
                    &tag,
                    0.0_f32,
                    egui::TextFormat {
                        font_id: FontId::monospace(12.5_f32),
                        color: p.ink(p.accent),
                        ..Default::default()
                    },
                );
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                ui.add_space(3.0_f32);
            }
            Event::FootnoteReference(label) => {
                let tag = format!("[{}]", label.as_ref());
                para.part(InlineTarget::Plain).append(
                    &tag,
                    0.0_f32,
                    egui::TextFormat {
                        font_id: FontId::monospace(11.0_f32),
                        color: p.ink(p.accent),
                        valign: Align::TOP,
                        ..Default::default()
                    },
                );
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                active_link = Some((dest_url.as_ref(), false));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, had_text)) = active_link.take() {
                    if !had_text && !url.is_empty() && !mark.closed_bound_link {
                        let target = current_inline_target(
                            bound,
                            Some((url, true)),
                            issued.is_some(),
                            preserve_lines,
                        );
                        let is_link = !matches!(target, InlineTarget::Plain);
                        let fmt = format_for(false, url, is_link);
                        append_with_find(
                            para.part(target),
                            url,
                            fmt,
                            query,
                            options.active_match,
                            &mut match_counter,
                            &mut hit_active_in_para,
                            p,
                            dark,
                        );
                    }
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                active_image = Some((String::new(), dest_url.as_ref()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((label, target)) = active_image.take() {
                    if let Some(uri) = base.and_then(|b| resolve_local_image_uri(b, target)) {
                        record_local_image_uri(ui.ctx(), &uri);
                        flush(ui, &mut para, quote, &mut hit_active_in_para);
                        ui.add(
                            egui::Image::new(uri)
                                .max_width(ui.available_width().max(1.0_f32))
                                .alt_text(label),
                        );
                    } else {
                        let caption = if label.trim().is_empty() {
                            format!("[image: {target}]")
                        } else {
                            format!("[image: {}]", label.trim())
                        };
                        let img_target = if active_link.is_some() {
                            if let Some((_, had_text)) = &mut active_link {
                                *had_text = true;
                            }
                            current_inline_target(
                                bound,
                                active_link,
                                issued.is_some(),
                                preserve_lines,
                            )
                        } else if issued.is_none() && validated_external_http_url(target).is_some()
                        {
                            InlineTarget::WebLink(target)
                        } else {
                            InlineTarget::PassiveLink(target)
                        };
                        let is_link = matches!(
                            img_target,
                            InlineTarget::WebLink(_) | InlineTarget::IssuedFile(_)
                        );
                        para.part(img_target).append(
                            &caption,
                            0.0_f32,
                            egui::TextFormat {
                                font_id: FontId::monospace(12.5_f32),
                                color: if is_link { link_color } else { p.muted },
                                background: if dark { p.plinth } else { p.header },
                                expand_bg: 1.5_f32,
                                ..Default::default()
                            },
                        );
                    }
                }
            }
            Event::InlineMath(t) => {
                let t = t.as_ref();
                let (math_bg, math_fg, _) = math_colors(p, dark);
                let fmt = egui::TextFormat {
                    font_id: FontId::monospace(13.5_f32),
                    color: math_fg,
                    background: math_bg,
                    expand_bg: 2.0_f32,
                    ..Default::default()
                };
                append_with_find(
                    para.part(InlineTarget::Plain),
                    t,
                    fmt,
                    query,
                    options.active_match,
                    &mut match_counter,
                    &mut hit_active_in_para,
                    p,
                    dark,
                );
            }
            Event::DisplayMath(t) => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                math_index += 1;
                let expr = t.as_ref().trim();
                let (math_bg, math_fg, math_rail) = math_colors(p, dark);
                let mut math_job = egui::text::LayoutJob::default();
                let mut hit_here = false;
                append_with_find(
                    &mut math_job,
                    expr,
                    egui::TextFormat {
                        font_id: FontId::monospace(14.5_f32),
                        color: math_fg,
                        ..Default::default()
                    },
                    query,
                    options.active_match,
                    &mut match_counter,
                    &mut hit_here,
                    p,
                    dark,
                );
                if hit_here && options.scroll_to_match {
                    ui.scroll_to_cursor(Some(Align::Center));
                }
                let render_math_plate = |ui: &mut Ui| {
                    let plate = egui::Frame::new()
                        .fill(math_bg)
                        .stroke(Stroke::new(1.0_f32, math_rail.gamma_multiply(0.32_f32)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("MATH")
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(math_rail),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("Copy")
                                            .on_hover_text("Copy TeX math expression")
                                            .clicked()
                                        {
                                            ui.ctx().copy_text(expr.to_owned());
                                        }
                                    },
                                );
                            });
                            ui.add_space(2.0_f32);
                            egui::ScrollArea::horizontal()
                                .id_salt(("md-math-plate", math_index, expr.len()))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(math_job)
                                            .selectable(true)
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                });
                        });
                    let rect = plate.response.rect;
                    let rail_rect = Rect::from_min_max(
                        rect.min,
                        egui::pos2((rect.left() + 3.0_f32).min(rect.right()), rect.bottom()),
                    );
                    ui.painter().rect_filled(
                        rail_rect,
                        CornerRadius {
                            nw: 6,
                            sw: 6,
                            ne: 0,
                            se: 0,
                        },
                        math_rail.gamma_multiply(0.75_f32),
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
                            render_math_plate(ui);
                        });
                    });
                } else {
                    render_math_plate(ui);
                }
                ui.add_space(5.0_f32);
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => {
                let t = t.as_ref();
                if let Some((_, had_text)) = &mut active_link {
                    *had_text = true;
                }
                let target = current_inline_target(
                    bound,
                    active_link,
                    issued.is_some(),
                    preserve_lines,
                );
                let is_link = !matches!(target, InlineTarget::Plain);
                let fmt = format_for(false, t, is_link);
                append_with_find(
                    para.part(target),
                    t,
                    fmt,
                    query,
                    options.active_match,
                    &mut match_counter,
                    &mut hit_active_in_para,
                    p,
                    dark,
                );
            }
            Event::Code(t) => {
                let t = t.as_ref();
                if let Some((_, had_text)) = &mut active_link {
                    *had_text = true;
                }
                let target = current_inline_target(
                    bound,
                    active_link,
                    issued.is_some(),
                    preserve_lines,
                );
                let is_link = !matches!(target, InlineTarget::Plain);
                let fmt = format_for(true, t, is_link);
                append_with_find(
                    para.part(target),
                    t,
                    fmt,
                    query,
                    options.active_match,
                    &mut match_counter,
                    &mut hit_active_in_para,
                    p,
                    dark,
                );
            }
            Event::SoftBreak => {
                let target = current_inline_target(
                    bound,
                    active_link,
                    issued.is_some(),
                    preserve_lines,
                );
                let is_link = !matches!(target, InlineTarget::Plain);
                para.part(target).append(
                    if preserve_lines { "\n" } else { " " },
                    0.0_f32,
                    format_for(false, " ", is_link),
                );
            }
            Event::HardBreak => {
                let target = current_inline_target(
                    bound,
                    active_link,
                    issued.is_some(),
                    preserve_lines,
                );
                let is_link = !matches!(target, InlineTarget::Plain);
                para.part(target)
                    .append("\n", 0.0_f32, format_for(false, " ", is_link));
            }
            Event::TaskListMarker(done) => {
                let done = *done;
                let bg = if dark { p.plinth } else { p.header };
                let marker_fmt = egui::TextFormat {
                    font_id: FontId::monospace(13.5_f32),
                    color: if done {
                        p.ink_on(theme::GREEN, bg)
                    } else {
                        p.ink_on(p.muted, bg)
                    },
                    background: bg,
                    expand_bg: 1.5_f32,
                    ..Default::default()
                };
                para.part(InlineTarget::Plain)
                    .append(if done { "[x] " } else { "[ ] " }, 0.0_f32, marker_fmt);
            }
            Event::Rule => {
                flush(ui, &mut para, quote, &mut hit_active_in_para);
                paint_markdown_rule(ui, p);
            }
            _ => {}
        }
    }
    flush(ui, &mut para, quote, &mut hit_active_in_para);
    (
        follow.get(),
        MarkdownRenderReport {
            match_count: match_counter,
        },
    )
}
