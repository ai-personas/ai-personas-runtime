//! Prefer positive signatures. Only infer unmarked text formats when a filename
//! provides no more specific meaning (a JSON fixture can also be source code).
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(super) fn generic(ext: &str) -> bool {
    matches!(ext, "" | "bin" | "data" | "dat" | "blob" | "tmp")
}

pub(super) fn identify(header: &[u8], ext: &str, file: &File) -> String {
    let signature = if header.starts_with(b"PK\x03\x04") || header.starts_with(b"PK\x05\x06") {
        zip_type(file, ext)
    } else if header.starts_with(b"%PDF-")
        || (generic(ext) && ai_personas::pdf_preview::is_pdf(header))
    {
        "pdf"
    } else if header.starts_with(b"RIFF") {
        match header.get(8..12) {
            Some(b"WEBP") => "webp",
            Some(b"WAVE") => "wav",
            Some(b"AVI ") => "avi",
            _ => ext,
        }
    } else if header.get(4..8) == Some(b"ftyp") {
        match header.get(8..12) {
            Some(b"avif" | b"avis") => "avif",
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") => "heic",
            Some(b"M4A " | b"M4B ") => "m4a",
            Some(b"M4V ") => "m4v",
            Some(b"qt  ") => "mov",
            _ if ext == "m4a" => "m4a",
            _ if ext == "m4v" => "m4v",
            _ if ext == "mov" => "mov",
            _ => "mp4",
        }
    } else if header.get(257..262) == Some(b"ustar") {
        "tar"
    } else if crate::desktop::renderers::probe::is_bmp_magic(header) {
        "bmp"
    } else if let Some((_, kind)) = [
        (&b"\x89PNG\r\n\x1a\n"[..], "png"),
        (b"\xff\xd8\xff", "jpeg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"II*\0", "tiff"),
        (b"MM\0*", "tiff"),
        (b"OTTO", "otf"),
        (b"ttcf", "ttc"),
        (b"wOFF", "woff"),
        (b"wOF2", "woff2"),
        (b"8BPS", "psd"),
        (b"qoif", "qoi"),
        (b"DDS ", "dds"),
        (b"farbfeld", "ff"),
        (b"#?RADIANCE", "hdr"),
        (b"\0asm", "wasm"),
        (b"glTF", "glb"),
        (b"MThd", "mid"),
        (b"OggS", "ogg"),
        (b"fLaC", "flac"),
        (b"ID3", "mp3"),
        (b"\x1a\x45\xdf\xa3", "mkv"),
        (b"\x89HDF\r\n\x1a\n", "h5"),
        (b"{\\rtf", "rtf"),
        (b"SQLite format 3\0", "sqlite"),
        (b"7z\xbc\xaf\x27\x1c", "7z"),
        (b"Rar!\x1a\x07", "rar"),
        (b"\x1f\x8b", "gz"),
        (b"BZh", "bz2"),
        (b"\xfd7zXZ\0", "xz"),
        (b"\x28\xb5\x2f\xfd", "zst"),
    ]
    .iter()
    .find(|(magic, _)| header.starts_with(magic))
    {
        kind
    } else if header.len() >= 2
        && header[0] == 0xff
        && matches!(header[1], 0xfb | 0xf3 | 0xf2)
        && (ext == "mp3" || generic(ext))
    {
        "mp3"
    } else if header.len() >= 2
        && header[0] == 0xff
        && matches!(header[1], 0xf1 | 0xf9)
        && ext == "aac"
    {
        "aac"
    } else {
        let start = header
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(header)
            .trim_ascii_start();
        sniff_text(start, ext)
    };
    signature.to_owned()
}

fn sniff_text<'a>(start: &[u8], ext: &'a str) -> &'a str {
    let raw = String::from_utf8_lossy(&start[..start.len().min(8192)]);
    let lead = raw.to_ascii_lowercase();
    if lead.starts_with("<svg") || (lead.starts_with("<?xml") && lead.contains("<svg")) {
        return "svg";
    }
    if lead.starts_with("<!doctype html") || lead.starts_with("<html") {
        return "html";
    }
    if start.starts_with(b"{")
        && (generic(ext) || matches!(ext, "json" | "txt" | "ipynb" | "gbrjob" | "kicad_pro"))
    {
        if (ext == "ipynb" && raw.contains("\"nbformat\""))
            || crate::desktop::renderers::probe::is_top_level_notebook_json(raw.trim_start())
        {
            return "ipynb";
        }
        if raw.contains("\"Header\"")
            && (raw.contains("\"GenerationSoftware\"")
                || raw.contains("\"FilesAttributes\"")
                || raw.contains("\"GeneralSpecs\"")
                || raw.contains("\"GbrJob\""))
        {
            return "gbrjob";
        }
        if raw.contains(".kicad_pro")
            || (raw.contains("\"board\"")
                && (raw.contains("\"net_settings\"")
                    || raw.contains("\"design_settings\"")
                    || raw.contains("\"pcbnew\"")))
            || (raw.contains("\"schematic\"")
                && raw.contains("\"erc\"")
                && raw.contains("\"libraries\""))
        {
            return "kicad_pro";
        }
        if generic(ext) {
            return "json";
        }
    }
    if generic(ext) && start.starts_with(b"[") {
        return "json";
    }
    if start.starts_with(b"(")
        && (generic(ext)
            || matches!(
                ext,
                "txt"
                    | "sexp"
                    | "kicad_pcb"
                    | "kicad_sch"
                    | "kicad_mod"
                    | "kicad_sym"
                    | "kicad_wks"
                    | "net"
            ))
    {
        if starts_sexp(&lead, "kicad_pcb") {
            return "kicad_pcb";
        }
        if starts_sexp(&lead, "kicad_sch") {
            return "kicad_sch";
        }
        if starts_sexp(&lead, "kicad_symbol_lib") {
            return "kicad_sym";
        }
        if starts_sexp(&lead, "kicad_wks") {
            return "kicad_wks";
        }
        if (starts_sexp(&lead, "footprint") || starts_sexp(&lead, "module"))
            && (lead.contains("(layer ") || lead.contains("(pad ") || lead.contains("(at "))
        {
            return "kicad_mod";
        }
        if starts_sexp(&lead, "export")
            && lead.contains("(design")
            && lead.contains("(components")
        {
            return "net";
        }
    }
    if (generic(ext) || matches!(ext, "txt" | "diff" | "patch" | "log")) && is_diff(&raw) {
        return if ext == "patch" { "patch" } else { "diff" };
    }
    if (generic(ext)
        || matches!(
            ext,
            "txt"
                | "gbr"
                | "ger"
                | "gerber"
                | "pho"
                | "art"
                | "top"
                | "bot"
                | "sol"
                | "cmp"
                | "plc"
                | "pls"
                | "stc"
                | "sts"
                | "oln"
                | "fab"
        ))
        && is_gerber(&raw)
    {
        return "gbr";
    }
    if (generic(ext)
        || matches!(
            ext,
            "txt" | "drl" | "xln" | "exc" | "ncd" | "tap" | "drill"
        ))
        && is_excellon(&raw)
    {
        return "drl";
    }
    if (generic(ext) || matches!(ext, "txt" | "dot" | "gv")) && is_dot(&raw) {
        return if ext == "gv" { "gv" } else { "dot" };
    }
    if (generic(ext) || matches!(ext, "txt" | "mmd" | "mermaid")) && is_mermaid(&raw) {
        return if ext == "mermaid" { "mermaid" } else { "mmd" };
    }
    ext
}

fn starts_sexp(lead: &str, tag: &str) -> bool {
    let Some(rest) = lead.strip_prefix('(') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(after) = rest.strip_prefix(tag) else {
        return false;
    };
    after.is_empty()
        || after.starts_with(|c: char| c.is_ascii_whitespace() || c == '(' || c == ')')
}

fn is_diff(raw: &str) -> bool {
    if raw.starts_with("diff --git ") || raw.contains("\ndiff --git ") {
        return true;
    }
    if raw.starts_with("@@ ") && raw.contains(" @@") {
        return true;
    }
    let has_old = raw.starts_with("--- ") || raw.contains("\n--- ");
    let has_new = raw.contains("\n+++ ");
    let has_hunk = raw.contains("\n@@ ") || raw.contains("\n@@-");
    has_old && has_new && has_hunk
}

fn is_gerber(raw: &str) -> bool {
    for line in raw.lines().take(64) {
        let t = line.trim();
        if t.starts_with("%FSLA")
            || t.starts_with("%FSTA")
            || t.starts_with("%MOMM*")
            || t.starts_with("%MOIN*")
            || (t.starts_with("%MO") && t.contains("*%"))
        {
            return true;
        }
    }
    false
}

fn is_excellon(raw: &str) -> bool {
    let Some(first) = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with(';'))
    else {
        return false;
    };
    let is_m48 = first == "M48"
        || first
            .strip_prefix("M48")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace() || c == ';'));
    if !is_m48 {
        return false;
    }
    let upper = raw.to_ascii_uppercase();
    upper.contains("METRIC")
        || upper.contains("INCH")
        || upper.contains("FMAT")
        || upper.contains("T01")
        || upper.contains("T1C")
        || upper.contains("\n%")
}

fn is_dot(raw: &str) -> bool {
    let mut s = raw.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("/*") {
            let Some(end) = rest.find("*/") else {
                return false;
            };
            s = rest[end + 2..].trim_start();
        } else if s.starts_with("//") || s.starts_with('#') {
            match s.find('\n') {
                Some(nl) => s = s[nl + 1..].trim_start(),
                None => return false,
            }
        } else {
            break;
        }
    }
    let lower = s.to_ascii_lowercase();
    let header_ok = lower.starts_with("digraph ")
        || lower.starts_with("digraph{")
        || lower.starts_with("graph ")
        || lower.starts_with("graph{")
        || lower.starts_with("strict digraph ")
        || lower.starts_with("strict digraph{")
        || lower.starts_with("strict graph ")
        || lower.starts_with("strict graph{");
    header_ok
        && lower.contains('{')
        && (lower.contains("->") || lower.contains("--") || lower.contains('}') || lower.contains('['))
}

fn is_mermaid(raw: &str) -> bool {
    let mut lines = raw.lines().peekable();
    // Skip optional YAML frontmatter (`--- ... ---`)
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        lines.next();
        let mut closed = false;
        for line in lines.by_ref() {
            if line.trim() == "---" {
                closed = true;
                break;
            }
        }
        if !closed {
            return false;
        }
    }
    let Some(first) = lines
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("%%"))
    else {
        return false;
    };
    let lower = first.to_ascii_lowercase();
    if lower.starts_with("flowchart ")
        || lower.starts_with("graph td")
        || lower.starts_with("graph tb")
        || lower.starts_with("graph lr")
        || lower.starts_with("graph rl")
        || lower.starts_with("graph bt")
        || lower.starts_with("sequencediagram")
        || lower.starts_with("classdiagram")
        || lower.starts_with("statediagram")
        || lower.starts_with("erdiagram")
        || lower.starts_with("gitgraph")
        || lower.starts_with("requirementdiagram")
        || lower.starts_with("xychart-beta")
        || lower.starts_with("quadrantchart")
        || lower.starts_with("block-beta")
        || lower.starts_with("sankey-beta")
        || lower.starts_with("c4context")
        || lower.starts_with("c4container")
        || lower.starts_with("c4component")
        || lower == "mindmap"
    {
        return true;
    }
    let body_lower = raw.to_ascii_lowercase();
    if lower == "gantt" && (body_lower.contains("section ") || body_lower.contains("dateformat")) {
        return true;
    }
    if lower == "pie" || lower.starts_with("pie showdata") || lower.starts_with("pie title") {
        return true;
    }
    (lower == "timeline" || lower == "journey")
        && (body_lower.contains("title") || body_lower.contains("section"))
}

fn zip_type<'a>(mut file: &File, ext: &'a str) -> &'a str {
    let saved = file.stream_position().ok();
    let _ = file.rewind();
    let kind = zip_type_inner(file, ext);
    if let Some(pos) = saved {
        let _ = file.seek(SeekFrom::Start(pos));
    } else {
        let _ = file.rewind();
    }
    kind
}

fn zip_type_inner<'a>(file: &File, ext: &'a str) -> &'a str {
    if let Ok(mut zip) = zip::ZipArchive::new(file) {
        if zip.index_for_name("3D/3dmodel.model").is_some()
            || zip
                .file_names()
                .take(64)
                .any(|n| n.eq_ignore_ascii_case("3d/3dmodel.model"))
        {
            return "3mf";
        }
        if zip.index_for_name("[Content_Types].xml").is_some() {
            if zip.index_for_name("word/document.xml").is_some() {
                return "docx";
            }
            if zip.index_for_name("xl/workbook.xml").is_some() {
                return match ext {
                    "xlsm" => "xlsm",
                    "xlam" => "xlam",
                    _ => "xlsx",
                };
            }
            if zip.index_for_name("xl/workbook.bin").is_some() {
                return "xlsb";
            }
            if zip.index_for_name("ppt/presentation.xml").is_some() {
                return "pptx";
            }
        }
        if let Ok(member) = zip.by_name("mimetype") {
            let mut mime = String::new();
            if member.take(256).read_to_string(&mut mime).is_ok() {
                match mime.trim() {
                    "application/vnd.oasis.opendocument.text" => return "odt",
                    "application/vnd.oasis.opendocument.spreadsheet" => return "ods",
                    "application/vnd.oasis.opendocument.presentation" => return "odp",
                    "application/epub+zip" => return "epub",
                    _ => {}
                }
            }
        }
        if zip
            .file_names()
            .take(512)
            .any(|n| n.ends_with(".dist-info/WHEEL"))
        {
            return "whl";
        }
        if zip.index_for_name("META-INF/MANIFEST.MF").is_some()
            && zip.index_for_name("AndroidManifest.xml").is_none()
        {
            return if matches!(ext, "war" | "ear") {
                ext
            } else {
                "jar"
            };
        }
    }
    if matches!(
        ext,
        "fcstd"
            | "docx"
            | "pptx"
            | "xlsx"
            | "xlsm"
            | "xlsb"
            | "xlam"
            | "odt"
            | "ods"
            | "odp"
            | "3mf"
            | "epub"
            | "whl"
            | "jar"
    ) {
        ext
    } else {
        "zip"
    }
}

pub(super) fn detect_encoding(bytes: &[u8]) -> (&'static str, &'static str) {
    if bytes.starts_with(&[0xff, 0xfe]) {
        return ("UTF-16 LE", "");
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return ("UTF-16 BE", "");
    }
    if !looks_text(bytes) {
        return ("Binary", "");
    }
    let has_bom = bytes.starts_with(&[0xef, 0xbb, 0xbf]);
    let body = if has_bom { &bytes[3..] } else { bytes };
    let encoding = if has_bom {
        "UTF-8 BOM"
    } else if body.is_ascii() {
        "ASCII / UTF-8"
    } else {
        "UTF-8"
    };
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    let mut i = 0;
    while i < body.len() {
        if body[i] == b'\r' {
            if body.get(i + 1) == Some(&b'\n') {
                crlf += 1;
                i += 2;
                continue;
            } else {
                cr += 1;
            }
        } else if body[i] == b'\n' {
            lf += 1;
        }
        i += 1;
    }
    let eol = match (crlf > 0, lf > 0, cr > 0) {
        (true, false, false) => "CRLF",
        (false, true, false) => "LF",
        (false, false, true) => "CR",
        (false, false, false) => "",
        _ => "Mixed",
    };
    (encoding, eol)
}

pub(super) fn looks_text(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return true;
    }
    !bytes
        .iter()
        .any(|b| matches!(b, 0..=7 | 14..=26 | 28..=31 | 127))
        && match std::str::from_utf8(bytes) {
            Ok(_) => true,
            Err(e) => e.error_len().is_none(),
        }
}

pub(super) fn text(bytes: &[u8]) -> Option<String> {
    if let Some((rest, le)) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .map(|s| (s, true))
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]).map(|s| (s, false)))
    {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|b| {
                if le {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        return String::from_utf16(&units).ok();
    }
    if !looks_text(bytes) {
        return None;
    }
    std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
        .ok()
        .map(str::to_owned)
}

pub(super) fn structured(ext: &str) -> bool {
    matches!(
        ext,
        "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tif"
            | "tiff"
            | "ico"
            | "stl"
            | "obj"
            | "glb"
            | "gltf"
            | "3mf"
            | "wasm"
            | "json"
            | "csv"
            | "tsv"
            | "html"
            | "htm"
            | "xhtml"
            | "docx"
            | "pptx"
            | "xlsx"
            | "xls"
            | "xlsm"
            | "xlsb"
            | "xlam"
            | "odt"
            | "odp"
            | "ods"
            | "pgm"
            | "ppm"
            | "pbm"
            | "pnm"
            | "pam"
            | "tga"
            | "hdr"
            | "qoi"
            | "dds"
            | "ff"
            | "mid"
            | "midi"
            | "wav"
    )
}

/// Local pages can refer to adjacent assets. Only explicitly referenced local
/// paths within the document folder enter the printer's virtual filesystem.
pub(super) fn html_resources(
    source: &super::Source,
    html: &[u8],
) -> Result<Vec<ai_personas::document_print::Resource>, String> {
    use scraper::{Html, Selector};
    let super::Source::File(path) = source else {
        return Ok(Vec::new());
    };
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let Some(parent) = path.parent() else {
        return Ok(Vec::new());
    };
    let base = url::Url::from_file_path(&path).map_err(|_| "Invalid document path.")?;
    let doc = Html::parse_document(std::str::from_utf8(html).map_err(|e| e.to_string())?);
    let selector =
        Selector::parse("img[src], link[rel=stylesheet][href]").expect("static selector");
    let mut seen = std::collections::BTreeSet::new();
    let mut resources = Vec::new();
    let mut total = 0;
    for element in doc.select(&selector) {
        let Some(value) = element.attr("src").or_else(|| element.attr("href")) else {
            continue;
        };
        if value.starts_with('/') || url::Url::parse(value).is_ok() {
            continue;
        }
        let Some(file) = base.join(value).ok().and_then(|u| u.to_file_path().ok()) else {
            continue;
        };
        let Some(relative) = file.strip_prefix(parent).ok().and_then(|p| p.to_str()) else {
            continue;
        };
        let Ok(real) = file.canonicalize() else {
            continue;
        };
        if !real.starts_with(parent) || !real.is_file() || !seen.insert(relative.to_owned()) {
            continue;
        }
        total += real.metadata().map_err(|e| e.to_string())?.len();
        if total > 64 * 1024 * 1024 {
            return Err("The page’s linked resources exceed the print preview size.".into());
        }
        resources.push(ai_personas::document_print::Resource {
            path: relative.to_owned(),
            bytes: std::fs::read(real).map_err(|e| e.to_string())?,
        });
    }
    Ok(resources)
}
