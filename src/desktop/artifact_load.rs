//! Decode local artifacts on the file worker, never on the UI thread.
use super::*;
use crate::desktop::renderers::{
    self, FileProbe, ProbeConfidence, RenderInput, RenderProfile, RendererGroup, RendererRegistry,
};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Cursor, Read, Seek, Write};

const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ARCHIVE_LIST_ENTRIES: usize = 100_000;

pub(crate) fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| e.to_string())?
    };
    #[cfg(not(unix))]
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("This path is not a regular file.".into());
    }
    if meta.len() > MAX_DECODE_BYTES {
        return Err(format!(
            "File ({}) exceeds the {} preview memory limit.",
            size_label(meta.len()),
            size_label(MAX_DECODE_BYTES)
        ));
    }
    read_all(&mut file)
}

fn read_capped(reader: &mut impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "File exceeds the {} preview memory limit.",
            size_label(limit)
        ));
    }
    Ok(bytes)
}

fn read_all(reader: &mut impl Read) -> Result<Vec<u8>, String> {
    read_capped(reader, MAX_DECODE_BYTES)
}

fn svg(source: &Source, bytes: &[u8], maximum_upscale: f32) -> Result<Body, String> {
    let resources = match source {
        Source::File(path) => path.parent(),
        _ => None,
    };
    let preview = ai_personas::vector_preview::render(bytes, maximum_upscale, resources)?;
    let pixmap = preview.pixels;
    let (width, height) = (pixmap.width(), pixmap.height());
    Ok(Body::Image(
        egui::ColorImage::from_rgba_premultiplied([width as usize, height as usize], pixmap.data()),
        format!("SVG preview · {width} × {height} px"),
    ))
}

pub(super) fn native_drawing(
    source: &Source,
    cancel: &native_preview::Cancellation,
) -> Result<Decoded, String> {
    if cancel.is_cancelled() {
        return Err("Preview request cancelled.".into());
    }
    // Small physical drawing dimensions must not cap the readable page resolution.
    // Reuse the SVG renderer; the derived page still has a 2400-pixel longest side.
    let body = svg(source, &source.bytes(cancel)?, f32::INFINITY)?;
    if cancel.is_cancelled() {
        return Err("Preview request cancelled.".into());
    }
    Ok(Decoded {
        body,
        note: String::new(),
        meta: None,
    })
}

impl Source {
    pub(super) fn name(&self) -> String {
        match self {
            Self::File(p) | Self::Snapshot { path: p, .. } => p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Member { name, .. } => name.clone(),
        }
    }
    pub(super) fn label(&self) -> String {
        match self {
            Self::File(p) => p.display().to_string(),
            Self::Snapshot { .. } => format!("Recorded: {}", self.name()),
            Self::Member {
                container, name, ..
            } => format!("{} / {name}", container.label()),
        }
    }
    pub(super) fn bytes(&self, cancel: &native_preview::Cancellation) -> Result<Vec<u8>, String> {
        let mut file = self.open_input(cancel)?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        if len > MAX_DECODE_BYTES {
            return Err(format!(
                "File ({}) exceeds the {} preview memory limit.",
                size_label(len),
                size_label(MAX_DECODE_BYTES)
            ));
        }
        read_all(&mut file)
    }
    fn companion(&self, cancel: &native_preview::Cancellation) -> Option<Self> {
        for extension in ["stl", "glb", "obj", "3mf"] {
            match self {
                Self::File(p) => {
                    let p = p.with_extension(extension);
                    if p.is_file() {
                        return Some(Self::File(p));
                    }
                }
                Self::Member {
                    container,
                    format,
                    name,
                    ..
                } => {
                    let name = Path::new(name)
                        .with_extension(extension)
                        .to_string_lossy()
                        .into_owned();
                    let mut file = container.open_input(cancel).ok()?;
                    let entries = format.entries(&mut file, cancel).ok()?;
                    if let Some(entry) = entries
                        .iter()
                        .find(|entry| entry.name == name && entry.note.is_none())
                    {
                        return Some(Self::Member {
                            container: container.clone(),
                            format: *format,
                            name,
                            index: entry.index,
                        });
                    }
                }
                _ => {}
            }
        }
        None
    }
}

impl ArchiveFormat {
    pub(super) fn for_name(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        if [".zip", ".whl", ".jar"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            return Some(Self::Zip);
        }
        if [
            ".tar",
            ".tar.gz",
            ".tgz",
            ".tar.bz2",
            ".tbz",
            ".tbz2",
            ".tar.xz",
            ".txz",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        {
            return Some(Self::Tar);
        }
        [
            "7z", "rar", "iso", "ar", "deb", "cpio", "cab", "gz", "bz2", "xz", "lz", "lzma",
            "lzh", "xar",
        ]
        .contains(&extension(Path::new(&name)).as_str())
        .then_some(Self::System)
    }

    fn entries(
        &self,
        file: &mut File,
        cancel: &native_preview::Cancellation,
    ) -> Result<Vec<ArchiveEntry>, String> {
        file.rewind().map_err(|e| e.to_string())?;
        let mut entries = match self {
            Self::Zip => {
                let mut zip = ai_personas::neural::issued_zip::file_directory(file)
                    .map_err(|e| e.to_string())?;
                let entry_count = zip.len();
                if entry_count > MAX_ARCHIVE_LIST_ENTRIES {
                    return Err(format!(
                        "Archive has {entry_count} entries, exceeding the {MAX_ARCHIVE_LIST_ENTRIES} preview entry limit."
                    ));
                }
                let mut entries = Vec::new();
                for index in 0..entry_count {
                    if cancel.is_cancelled() {
                        return Err("Preview request cancelled.".into());
                    }
                    let f = zip.by_index_raw(index).map_err(|e| e.to_string())?;
                    if !f.is_dir() {
                        let regular = f.is_file()
                            && matches!(f.unix_mode().unwrap_or(0) & 0o170000, 0 | 0o100000);
                        entries.push(ArchiveEntry {
                            index,
                            name: f.name().into(),
                            size: f.size(),
                            note: (!regular).then(|| "Link or special entry".into()),
                        });
                    }
                }
                entries
            }
            Self::Tar | Self::System => {
                serde_json::from_reader(native_preview::archive(file, *self, None, cancel)?)
                    .map_err(|e| format!("Could not read the archive directory: {e}"))?
            }
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.index.cmp(&b.index)));
        Ok(entries)
    }
}

pub(super) fn scan(root: &Path, show_hidden: bool) -> Result<Catalog, String> {
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    let mut folders = vec![root.clone()];
    let mut issues = 0;
    while let Some(dir) = folders.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(d) => d,
            Err(_) => {
                issues += 1;
                continue;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                issues += 1;
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !show_hidden
                && (name.starts_with('.')
                    || matches!(name.as_ref(), "__pycache__" | "node_modules"))
            {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                issues += 1;
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() || (kind.is_symlink() && path.is_file()) {
                let Ok(meta) = std::fs::metadata(&path) else {
                    issues += 1;
                    continue;
                };
                files.push(Entry {
                    path: path.strip_prefix(&root).unwrap_or(&path).into(),
                    size: meta.len(),
                    source: Source::File(path),
                    details: None,
                    citation_message: None,
                });
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let note = if issues > 0 {
        format!("{issues} folders or files could not be read.")
    } else {
        "Files in this runtime’s working folder; shared across its tasks.".into()
    };
    Ok(Catalog { files, note })
}

pub(super) fn recorded(source: super::super::helpers::ResultFiles) -> Result<Catalog, String> {
    use super::super::journal::{decode, digest, require};
    let directory = Arc::new(
        tempfile::Builder::new()
            .prefix("personas-preview-")
            .tempdir()
            .map_err(|e| e.to_string())?,
    );
    let root = directory.path().join("files");
    let exported = source.export(&root)?;
    let note = "Exact delivered and cited files from replies, with source information. A citation is not a formal release or task completion.";
    if exported["status"] == "no_exportable_files" {
        return Ok(Catalog {
            files: vec![],
            note: note.into(),
        });
    }
    require(
        exported["status"] == "exported" && exported["inference_performed"] == false,
        "The runtime did not return a recorded-file export.",
    )?;
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let manifest = exported["files"]
        .as_array()
        .ok_or("Exported file metadata is missing.")?;
    let read_record = |path: &Path| -> Result<serde_json::Value, String> {
        let entry = manifest
            .iter()
            .find(|entry| entry["path"].as_str().is_some_and(|p| Path::new(p) == path))
            .ok_or("The preview source record is missing from its export.")?;
        let bytes = read_file(path)?;
        require(
            entry["sha256"] == digest(&bytes)
                && entry["bytes"].as_u64() == Some(bytes.len() as u64),
            "The preview source record changed after export.",
        )?;
        decode(&bytes)
    };
    let context = read_record(&root.join("export-context.json"))?;
    let mut files = Vec::new();
    for entry in manifest {
        let path = PathBuf::from(
            entry["path"]
                .as_str()
                .ok_or("Exported file path is missing.")?,
        );
        let relative = path
            .strip_prefix(&root)
            .map_err(|_| "Exported file is outside the preview folder.")?;
        require(
            relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Exported file path is not relative to its preview folder.",
        )?;
        let Some(content) = path
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "content"))
        else {
            continue;
        };
        let group = content
            .parent()
            .ok_or("The recorded file has no source group.")?;
        let is_delivery = relative.components().next().is_some_and(|part| {
            part.as_os_str().to_string_lossy().starts_with("delivery-")
        });
        let source = if is_delivery {
            let receipt = read_record(
                &group
                    .parent()
                    .ok_or("The delivery has no receipt folder.")?
                    .join("receipt.json"),
            )?;
            serde_json::json!({"delivery_receipt":receipt["receipt"],"actor":receipt["body"]["actor"],"release":receipt["body"]["release"]})
        } else {
            read_record(&group.join("source.json"))?
        };
        let history = source["kind"] == "requested_cited_history_export";
        let qualifications = read_record(&if history {
            path.clone()
        } else {
            group.join("qualified-bundle.json")
        })?;
        let sha256 = entry["sha256"]
            .as_str()
            .ok_or("The recorded file digest is missing.")?
            .to_owned();
        let size = entry["bytes"]
            .as_u64()
            .ok_or("The recorded file size is missing.")?;
        let label = if is_delivery {
            "Delivery"
        } else {
            source["citation_message"]["sender_label"]
                .as_str()
                .unwrap_or("Reply")
        }
        .split('/')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" · ");
        let name = path
            .file_name()
            .ok_or("The recorded filename is missing.")?
            .to_string_lossy();
        let display = PathBuf::from(format!("{}. {label} — {name}", files.len() + 1));
        let details = serde_json::to_string_pretty(&serde_json::json!({
            "source": source, "qualifications": qualifications, "export_context": context,
            "content_sha256": sha256, "content_bytes": size,
        }))
        .map_err(|e| e.to_string())?;
        files.push(Entry {
            path: display,
            size,
            source: Source::Snapshot {
                path,
                sha256,
                _directory: directory.clone(),
            },
            details: Some(details),
            citation_message: source["citation_message"]["id"].as_str().map(str::to_owned),
        });
    }
    Ok(Catalog {
        files,
        note: note.into(),
    })
}

fn build_meta(
    source: &Source,
    name: &str,
    prefix: &[u8],
    len: u64,
    format_id: &str,
) -> FileMeta {
    let (mut encoding, mut line_ending) = formats::detect_encoding(prefix);
    let mut is_text = formats::looks_text(prefix);
    let mut probe = match source {
        Source::File(path) | Source::Snapshot { path, .. } => {
            renderers::probe_file(path, name, None).unwrap_or_else(|_| {
                let mut p = renderers::probe_bytes(name, prefix, None);
                p.size = len;
                p
            })
        }
        Source::Member { .. } => {
            let mut p = renderers::probe_bytes(name, prefix, None);
            p.size = len;
            p
        }
    };
    probe.size = len;
    if is_text {
        probe.is_text = true;
        probe.encoding = encoding;
        if !line_ending.is_empty() {
            probe.line_ending = line_ending;
        }
    } else if probe.is_text {
        // Preserve probe's Latin-1 / Windows-1252 text classification instead of clobbering it.
        is_text = true;
        encoding = probe.encoding;
        if probe.line_ending != "—" {
            line_ending = probe.line_ending;
        }
    } else {
        probe.encoding = encoding;
        if !line_ending.is_empty() {
            probe.line_ending = line_ending;
        }
    }
    let probe_is_fallback = matches!(
        probe.confidence,
        ProbeConfidence::TextFallback | ProbeConfidence::BinaryFallback
    ) || probe.format_id.is_empty()
        || matches!(probe.format_id.as_str(), "text" | "binary" | "unknown");
    let is_generic_binary_pres = |pres: renderers::FormatPresentation| {
        pres.tag == "BIN" && pres.display_name == "Binary Data"
    };
    if !format_id.is_empty()
        && probe.format_id != format_id
        && (probe_is_fallback
            || (!formats::generic(format_id)
                && probe.format_id == "json"
                && matches!(format_id, "ipynb" | "gbrjob" | "kicad_pro")))
    {
        let canonical = match format_id {
            "gbr" => "gerber",
            "drl" => "excellon",
            "mmd" => "mermaid",
            "gv" => "dot",
            "patch" => "diff",
            "xlam" => "xlsx",
            "cir" | "sp" | "ckt" => "spice",
            other => other,
        };
        probe.format_id = canonical.to_owned();
        let refined = renderers::probe::presentation_for_format(&probe.format_id);
        if is_generic_binary_pres(refined) && probe.is_text {
            // Keep a clean text presentation instead of mislabeling custom text
            // formats (e.g. `.typ`, `.adoc`, `.org`) as `BIN / Binary Data`.
            if is_generic_binary_pres(probe.presentation) {
                probe.presentation = renderers::probe::presentation_for_format("txt");
            }
        } else {
            probe.presentation = refined;
        }
    }
    if probe_is_fallback && probe.is_text && is_generic_binary_pres(probe.presentation) {
        probe.presentation = renderers::probe::presentation_for_format("txt");
    }
    let offers = RendererRegistry::standard().match_all(&probe, RenderProfile::FullDesk);
    let provenance = match source {
        Source::File(_) => "Local file".to_owned(),
        Source::Snapshot { sha256, .. } => {
            format!("Verified snapshot · {}", &sha256[..sha256.len().min(8)])
        }
        Source::Member { format, .. } => match format {
            ArchiveFormat::Zip => "ZIP member".to_owned(),
            ArchiveFormat::Tar => "TAR member".to_owned(),
            ArchiveFormat::System => "Archive member".to_owned(),
        },
    };
    let converter_label = native_preview::route(format_id).map(|r| r.label.to_owned());
    FileMeta {
        size: len,
        format_id: format_id.to_owned(),
        encoding,
        line_ending,
        is_text,
        provenance,
        probe,
        offers,
        converter_label,
    }
}

fn build_render_input(
    source: &Source,
    name: &str,
    probe: FileProbe,
    bytes: Option<Arc<[u8]>>,
) -> RenderInput {
    let (path, allow_adjacent_resources) = match source {
        Source::File(p) => (Some(p.clone()), true),
        Source::Snapshot { path, .. } => (Some(path.clone()), false),
        Source::Member { .. } => (None, false),
    };
    RenderInput {
        path,
        display_name: name.to_owned(),
        probe,
        bytes,
        allow_adjacent_resources,
    }
}

fn zst_inner_name(name: &str, prefix: &[u8]) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".tzst") && name.len() > 5 {
        return format!("{}.tar", &name[..name.len() - 5]);
    }
    if lower.ends_with(".zst") && name.len() > 4 {
        let stripped = &name[..name.len() - 4];
        if !stripped.is_empty() {
            return stripped.to_owned();
        }
    }
    if prefix.get(257..262) == Some(b"ustar") {
        "archive.tar".to_owned()
    } else {
        "decompressed.bin".to_owned()
    }
}

fn decompress_zstd(
    file: &mut File,
    name: &str,
    cancel: &native_preview::Cancellation,
) -> Result<(Source, u64, String), String> {
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    file.rewind().map_err(|e| e.to_string())?;
    let mut decoder = zstd::stream::Decoder::new(&mut *file)
        .map_err(|e| format!("Could not initialize Zstandard decoder: {e}"))?;
    let mut first = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    while first.len() < 8192 {
        if cancel.is_cancelled() {
            return Err("Preview cancelled.".into());
        }
        let n = decoder
            .read(&mut buf)
            .map_err(|e| format!("Could not decompress Zstandard stream: {e}"))?;
        if n == 0 {
            break;
        }
        first.extend_from_slice(&buf[..n]);
        if first.len() as u64 > MAX_DECODE_BYTES {
            return Err(format!(
                "Decompressed Zstandard payload exceeds the {} preview limit.",
                size_label(MAX_DECODE_BYTES)
            ));
        }
    }
    let inner_name = zst_inner_name(name, &first);
    let safe_name = Path::new(&inner_name)
        .file_name()
        .filter(|n| !n.is_empty())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "decompressed.bin".to_owned());
    let dir = Arc::new(
        tempfile::Builder::new()
            .prefix("personas-zst-")
            .tempdir()
            .map_err(|e| e.to_string())?,
    );
    let inner_path = dir.path().join(&safe_name);
    let mut out = File::create(&inner_path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    if !first.is_empty() {
        out.write_all(&first).map_err(|e| e.to_string())?;
        hash.update(&first);
    }
    let mut written = first.len() as u64;
    loop {
        if cancel.is_cancelled() {
            return Err("Preview cancelled.".into());
        }
        let n = decoder
            .read(&mut buf)
            .map_err(|e| format!("Could not decompress Zstandard stream: {e}"))?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > MAX_DECODE_BYTES {
            return Err(format!(
                "Decompressed Zstandard payload exceeds the {} preview limit.",
                size_label(MAX_DECODE_BYTES)
            ));
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
    }
    out.flush().map_err(|e| e.to_string())?;
    let sha256 = hex::encode(hash.finalize());
    Ok((
        Source::Snapshot {
            path: inner_path,
            sha256,
            _directory: dir,
        },
        written,
        safe_name,
    ))
}

pub(super) fn raw(
    source: &Source,
    cancel: &native_preview::Cancellation,
) -> Result<Decoded, String> {
    let file = source.open_input(cancel)?;
    let name = source.name();
    let named = extension(Path::new(&name));
    let prefix = input::read_at(&file, 0, 8192)?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let format = formats::identify(&prefix, &named, &file);
    let meta = build_meta(source, &name, &prefix, len, &format);
    raw_input(file, String::new(), Some(meta))
}

pub(super) fn source_text(
    source: &Source,
    cancel: &native_preview::Cancellation,
) -> Result<Decoded, String> {
    let mut file = source.open_input(cancel)?;
    let name = source.name();
    let named = extension(Path::new(&name));
    let prefix = input::read_at(&file, 0, 8192)?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let format = formats::identify(&prefix, &named, &file);
    let meta = build_meta(source, &name, &prefix, len, &format);
    if len > MAX_DECODE_BYTES {
        let mut decoded = raw_input(
            file,
            format!(
                "Large file ({}) · showing paged text inspection.",
                size_label(len)
            ),
            Some(meta),
        )?;
        if let Body::Bytes(page) = &mut decoded.body {
            page.prefer_text = true;
        }
        return Ok(decoded);
    }
    if !meta.is_text {
        return raw_input(
            file,
            "Binary content · showing paged bytes.".into(),
            Some(meta),
        );
    }
    file.rewind().map_err(|e| e.to_string())?;
    let bytes = read_capped(&mut file, MAX_DECODE_BYTES)?;
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    match formats::text(&bytes).or_else(|| renderers::decode_text_bytes(&bytes)) {
        Some(text) => Ok(Decoded {
            body: Body::Text(text, false),
            note: String::new(),
            meta: Some(meta),
        }),
        None => raw_input(
            file,
            "Could not decode as UTF-8/UTF-16 text · showing paged bytes.".into(),
            Some(meta),
        ),
    }
}

pub(super) fn render_registry(
    source: &Source,
    renderer_id: &str,
    cancel: &native_preview::Cancellation,
) -> Result<Decoded, String> {
    let mut file = source.open_input(cancel)?;
    let name = source.name();
    let named = extension(Path::new(&name));
    let prefix = input::read_at(&file, 0, 8192)?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let format = formats::identify(&prefix, &named, &file);
    let meta = build_meta(source, &name, &prefix, len, &format);
    let bytes = if matches!(source, Source::Member { .. }) {
        if len > MAX_DECODE_BYTES {
            return Err(format!(
                "Archive member ({}) exceeds the {} preview memory limit.",
                size_label(len),
                size_label(MAX_DECODE_BYTES)
            ));
        }
        file.rewind().map_err(|e| e.to_string())?;
        Some(Arc::from(read_capped(&mut file, MAX_DECODE_BYTES)?))
    } else {
        None
    };
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    let input = build_render_input(source, &name, meta.probe.clone(), bytes);
    let outcome = renderers::plugins::with_active_cancel(cancel.flag(), || {
        RendererRegistry::standard().render_with_fallback(
            &input,
            Some(renderer_id),
            RenderProfile::FullDesk,
        )
    })?;
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    Ok(Decoded {
        body: Body::Registry(outcome.view),
        note: outcome.fallback_note.unwrap_or_default(),
        meta: Some(meta),
    })
}

fn raw_input(file: File, note: String, meta: Option<FileMeta>) -> Result<Decoded, String> {
    Ok(Decoded {
        body: Body::Bytes(byte_view::Page::read(Arc::new(file), 0)?),
        note,
        meta,
    })
}

fn is_kicad_canvas_format(ext: &str, format_id: &str) -> bool {
    matches!(ext, "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym")
        || matches!(
            format_id,
            "kicad_sch" | "kicad_pcb" | "kicad_mod" | "kicad_sym"
        )
}

fn is_gerber_canvas_format(ext: &str, format_id: &str) -> bool {
    matches!(
        format_id,
        "gerber"
            | "excellon"
            | "gbr"
            | "ger"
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
    ) || matches!(
        ext,
        "gerber"
            | "excellon"
            | "gbr"
            | "ger"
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
    ) || renderers::probe::is_numbered_gerber_ext(ext)
}

fn is_html_registry_format(ext: &str, format_id: &str) -> bool {
    matches!(ext, "html" | "htm" | "xhtml") || matches!(format_id, "html" | "htm" | "xhtml")
}

fn is_pdf_registry_format(ext: &str, format_id: &str) -> bool {
    ext.eq_ignore_ascii_case("pdf") || format_id.eq_ignore_ascii_case("pdf")
}

fn is_compressed_audio_format(ext: &str, format_id: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "flac" | "aif" | "aiff" | "wma" | "ac3"
    ) || matches!(
        format_id.to_ascii_lowercase().as_str(),
        "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "flac" | "aif" | "aiff" | "wma" | "ac3"
    )
}

fn is_video_container_format(ext: &str, format_id: &str) -> bool {
    if is_compressed_audio_format(ext, format_id) {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "mpeg" | "mpg" | "ogv" | "vob" | "wmv" | "flv"
    ) || matches!(
        format_id.to_ascii_lowercase().as_str(),
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "mpeg" | "mpg" | "ogv" | "vob" | "wmv" | "flv"
    )
}

fn is_native_derived_hdf5_json(source: &Source, ext: &str) -> bool {
    if ext != "json" {
        return false;
    }
    let Source::File(path) = source else {
        return false;
    };
    let file_ok = path.file_name().and_then(|n| n.to_str()) == Some("datasets.json");
    let parent_ok = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|dir| dir.starts_with("personas-render-"));
    file_ok && parent_ok
}

fn select_rich_offers(meta: &FileMeta) -> Vec<(String, String)> {
    meta.offers
        .iter()
        .filter(|o| {
            matches!(
                o.group,
                RendererGroup::Primary | RendererGroup::Visual | RendererGroup::Structured
            )
        })
        .map(|o| (o.id.clone(), o.label.clone()))
        .collect()
}

fn combine_notes(reason: String, fallback_note: Option<String>) -> String {
    match (reason.is_empty(), fallback_note) {
        (true, None) => String::new(),
        (true, Some(fb)) => fb,
        (false, None) => reason,
        (false, Some(fb)) => format!("{reason}\n{fb}"),
    }
}

fn append_reason(reason: String, err: String) -> String {
    if reason.is_empty() {
        err
    } else {
        format!("{reason}\n{err}")
    }
}

fn try_render_rich_offers(
    registry: &RendererRegistry,
    input: &RenderInput,
    rich_offers: &[(String, String)],
    cancel: &native_preview::Cancellation,
) -> Result<Option<(Box<dyn renderers::RenderedView>, Option<String>)>, String> {
    let mut errors: Vec<String> = Vec::new();
    for (id, label) in rich_offers {
        if cancel.is_cancelled() {
            return Err("Preview cancelled.".into());
        }
        match renderers::plugins::with_active_cancel(cancel.flag(), || {
            registry.render_by_id_hosted(id, input, true)
        }) {
            Ok(view) => {
                let fallback_note = (!errors.is_empty()).then(|| errors.join(" · "));
                return Ok(Some((view, fallback_note)));
            }
            Err(err) => {
                errors.push(format!("{label}: {err}"));
            }
        }
    }
    if errors.is_empty() {
        Ok(None)
    } else {
        Err(errors.join(" · "))
    }
}

pub(super) fn decode(
    source: &Source,
    cancel: &native_preview::Cancellation,
) -> Result<Decoded, String> {
    decode_with_depth(source, cancel, 0)
}

fn decode_with_depth(
    source: &Source,
    cancel: &native_preview::Cancellation,
    depth: u8,
) -> Result<Decoded, String> {
    let mut file = source.open_input(cancel)?;
    let name = source.name();
    let named = extension(Path::new(&name));
    let prefix = input::read_at(&file, 0, 8192)?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let format = formats::identify(&prefix, &named, &file);
    let ext = format.as_str();
    let mut meta = build_meta(source, &name, &prefix, len, ext);
    let mut reason = String::new();

    // Native Rust Zstandard decompression (no Python / libarchive shell-out).
    if (ext == "zst" || named == "tzst") && depth < 2 {
        match decompress_zstd(&mut file, &name, cancel) {
            Ok((inner_source, decompressed_len, inner_name)) => {
                match decode_with_depth(&inner_source, cancel, depth + 1) {
                    Ok(mut inner_decoded) => {
                        if let Body::Archive(_, _, container) = &mut inner_decoded.body {
                            if container.is_none() {
                                *container = Some(inner_source.clone());
                            }
                        }
                        let inner_fmt = inner_decoded
                            .meta
                            .as_ref()
                            .map(|m| m.format_id.as_str())
                            .unwrap_or("");
                        if !inner_fmt.is_empty() && inner_fmt != "zst" {
                            meta.format_id = format!("zst → {inner_fmt}");
                        }
                        meta.offers.clear();
                        let summary = format!(
                            "Zstandard stream ({inner_name} · {} → {})",
                            size_label(len),
                            size_label(decompressed_len)
                        );
                        inner_decoded.note = if inner_decoded.note.is_empty() {
                            summary
                        } else {
                            format!("{summary} · {}", inner_decoded.note)
                        };
                        inner_decoded.meta = Some(meta);
                        return Ok(inner_decoded);
                    }
                    Err(err) if cancel.is_cancelled() => return Err(err),
                    Err(err) => {
                        return raw_input(file, err, Some(meta));
                    }
                }
            }
            Err(err) if cancel.is_cancelled() => return Err(err),
            Err(err) => {
                return raw_input(file, err, Some(meta));
            }
        }
    }

    if ext == "vcd" {
        if len <= logic_trace::MAX_BYTES as u64 {
            file.rewind().map_err(|e| e.to_string())?;
            let bytes = read_capped(&mut file, logic_trace::MAX_BYTES as u64);
            // A local file can grow after stat. Never present a bounded
            // prefix as a complete source file or compute timings from it.
            if let Ok(bytes) = bytes {
                return match logic_trace::Trace::read(&bytes, cancel) {
                    Ok(trace) => Ok(Decoded {
                        body: Body::Logic(trace),
                        note: String::new(),
                        meta: Some(meta),
                    }),
                    Err(_) if cancel.is_cancelled() => Err("Preview cancelled.".into()),
                    Err(note) => match formats::text(&bytes) {
                        Some(text) => Ok(Decoded {
                            body: Body::Text(text, false),
                            note,
                            meta: Some(meta),
                        }),
                        None => raw_input(file, note, Some(meta)),
                    },
                };
            }
        }
        let mut view = raw_input(
            file,
            "VCD timing preview limit: 8 MiB. Showing paged source bytes.".into(),
            Some(meta),
        )?;
        if let Body::Bytes(page) = &mut view.body {
            page.prefer_text = formats::looks_text(&prefix);
        }
        return Ok(view);
    }
    if ext == "dst" {
        if len > stitch::MAX_BYTES as u64 {
            return raw_input(
                file,
                "Design exceeds the stitch preview limit · paged bytes".into(),
                Some(meta),
            );
        }
        file.rewind().map_err(|e| e.to_string())?;
        let bytes = match read_capped(&mut file, stitch::MAX_BYTES as u64) {
            Ok(b) => b,
            Err(note) => return raw_input(file, note, Some(meta)),
        };
        return match stitch::Plan::read(&bytes, &name, cancel) {
            Ok(plan) => Ok(Decoded {
                body: Body::Stitches(plan),
                note: String::new(),
                meta: Some(meta),
            }),
            Err(reason) => raw_input(file, reason, Some(meta)),
        };
    }
    if ext == "sqlite" {
        match database::Page::open(source, &mut file, cancel) {
            Ok(page) => {
                return Ok(Decoded {
                    body: Body::Database(page),
                    note: String::new(),
                    meta: Some(meta),
                })
            }
            Err(error) => return raw_input(file, error, Some(meta)),
        }
    }
    if matches!(ext, "xlsx" | "xls" | "xlsb" | "xlsm" | "xlam" | "ods") {
        if len > MAX_DECODE_BYTES {
            return raw_input(
                file,
                format!(
                    "Workbook ({}) exceeds the {} preview limit · showing paged bytes.",
                    size_label(len),
                    size_label(MAX_DECODE_BYTES)
                ),
                Some(meta),
            );
        }
        file.rewind().map_err(|e| e.to_string())?;
        let bytes = match read_capped(&mut file, MAX_DECODE_BYTES) {
            Ok(b) => b,
            Err(error) => return raw_input(file, error, Some(meta)),
        };
        // A failed stored-cell read is not permission to load the workbook in
        // an office calculation engine. Keep the exact bytes available instead.
        return match office::Book::workbook(&bytes) {
            Ok(book) => Ok(Decoded {
                body: Body::Book(book),
                note: String::new(),
                meta: Some(meta),
            }),
            Err(error) => raw_input(
                file,
                format!(
                    "Cannot read stored workbook cells: {error}. Showing bytes without recalculation."
                ),
                Some(meta),
            ),
        };
    }
    if ext == "wav" {
        file.rewind().map_err(|e| e.to_string())?;
        if let Ok(wave) = sound::Wave::read(std::io::BufReader::new(&mut file), cancel) {
            return Ok(Decoded {
                body: Body::Wave(wave),
                note: String::new(),
                meta: Some(meta),
            });
        }
    }
    let is_compressed_audio = is_compressed_audio_format(ext, meta.probe.format_id.as_str());
    let is_video_container = is_video_container_format(ext, meta.probe.format_id.as_str());
    if is_video_container {
        if let Source::File(path) | Source::Snapshot { path, .. } = source {
            let _ = renderers::plugins::with_active_cancel(cancel.flag(), || {
                renderers::plugins::probe_media_file(path, &name, len)
            });
            if cancel.is_cancelled() {
                return Err("Preview cancelled.".into());
            }
        }
        if let Some(info) = renderers::plugins::cached_media_probe_info(&name, len) {
            meta.offers =
                RendererRegistry::standard().match_all(&meta.probe, RenderProfile::FullDesk);
            if info.stream_kind() == renderers::plugins::MediaStreamKind::AudioOnly {
                meta.converter_label = None;
            }
        }
    }
    let mut rich_offers = select_rich_offers(&meta);
    let has_builtin_html = rich_offers.iter().any(|(id, _)| id == "builtin.html");
    let has_builtin_pdf = rich_offers.iter().any(|(id, _)| id == "builtin.pdf");
    let has_builtin_ffmpeg_audio = rich_offers
        .iter()
        .any(|(id, _)| id == "builtin.ffmpeg_audio_wave");
    let is_audio_only_video = is_video_container
        && renderers::plugins::cached_media_probe_info(&name, len)
            .is_some_and(|info| info.stream_kind() == renderers::plugins::MediaStreamKind::AudioOnly);
    if has_builtin_ffmpeg_audio && (is_compressed_audio || is_audio_only_video) {
        meta.converter_label = None;
    }
    let prefer_registry_over_native = !rich_offers.is_empty()
        && (is_kicad_canvas_format(ext, meta.probe.format_id.as_str())
            || is_gerber_canvas_format(ext, meta.probe.format_id.as_str())
            || (has_builtin_html && is_html_registry_format(ext, meta.probe.format_id.as_str()))
            || (has_builtin_pdf && is_pdf_registry_format(ext, meta.probe.format_id.as_str()))
            || (has_builtin_ffmpeg_audio && (is_compressed_audio || is_audio_only_video)));

    if !prefer_registry_over_native {
        if let Some(route) = native_preview::route(ext) {
            match native_preview::prepare(source, &mut file, ext, route, cancel) {
                Ok(document) => {
                    let note = document.summary.clone();
                    return Ok(Decoded {
                        body: Body::Native(document),
                        note,
                        meta: Some(meta),
                    });
                }
                Err(error) => {
                    if cancel.is_cancelled() {
                        return Err("Preview cancelled.".into());
                    }
                    let became_audio_only = is_video_container
                        && renderers::plugins::cached_media_probe_info(&name, len).is_some_and(
                            |info| {
                                info.stream_kind()
                                    == renderers::plugins::MediaStreamKind::AudioOnly
                            },
                        );
                    if became_audio_only {
                        meta.offers = RendererRegistry::standard()
                            .match_all(&meta.probe, RenderProfile::FullDesk);
                        rich_offers = select_rich_offers(&meta);
                        meta.converter_label = None;
                        reason.clear();
                    } else {
                        reason = error;
                    }
                    if matches!(ext, "step" | "stp") {
                        if let Some(companion) = source.companion(cancel) {
                            if let Ok(mut view) = decode_with_depth(&companion, cancel, depth + 1) {
                                view.note = format!(
                                    "Companion mesh {}. STEP preview unavailable. {reason}",
                                    companion.name()
                                );
                                return Ok(view);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut rich_offers_tried = false;
    let archive = if matches!(ext, "zip" | "whl" | "jar" | "epub") {
        Some(ArchiveFormat::Zip)
    } else if ext == "tar" {
        Some(ArchiveFormat::Tar)
    } else if ext == "zst" || named == "tzst" {
        None
    } else {
        ArchiveFormat::for_name(&name).or_else(|| ArchiveFormat::for_name(&format!("file.{ext}")))
    };
    if let Some(archive) = archive {
        // Before hijacking `.epub` or any ZIP/archive-wrapped container into `Body::Archive`,
        // give matching Primary/Visual/Structured registry renderers (e.g. `builtin.office`
        // for `.epub` or custom ZIP-based plugin renderers) first refusal.
        if !rich_offers.is_empty() {
            let member_bytes: Option<Arc<[u8]>> = if matches!(source, Source::Member { .. }) {
                if len <= MAX_DECODE_BYTES {
                    file.rewind().map_err(|e| e.to_string())?;
                    match read_capped(&mut file, MAX_DECODE_BYTES) {
                        Ok(bytes) => Some(Arc::from(bytes)),
                        Err(err) => {
                            reason = append_reason(reason, err);
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if !matches!(source, Source::Member { .. }) || member_bytes.is_some() {
                rich_offers_tried = true;
                let render_input =
                    build_render_input(source, &name, meta.probe.clone(), member_bytes);
                let registry = RendererRegistry::standard();
                match try_render_rich_offers(&registry, &render_input, &rich_offers, cancel) {
                    Ok(Some((view, fallback_note))) => {
                        if cancel.is_cancelled() {
                            return Err("Preview cancelled.".into());
                        }
                        let note = combine_notes(reason, fallback_note);
                        return Ok(Decoded {
                            body: Body::Registry(view),
                            note,
                            meta: Some(meta),
                        });
                    }
                    Ok(None) => {}
                    Err(err) => {
                        if cancel.is_cancelled() {
                            return Err("Preview cancelled.".into());
                        }
                        reason = append_reason(reason, err);
                    }
                }
            }
        }
        match archive.entries(&mut file, cancel) {
            Ok(entries) => {
                return Ok(Decoded {
                    body: Body::Archive(archive, entries, None),
                    note: reason,
                    meta: Some(meta),
                })
            }
            Err(error) => reason = append_reason(reason, error),
        }
    }
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    let textual = meta.is_text;
    let known = formats::structured(ext);
    let allow_rich_registry = !rich_offers.is_empty() && !rich_offers_tried;
    // Enforce the explicit 128 MiB cap BEFORE reading ANY file into memory,
    // including structured binary formats (PNG, JSON, STL, CSV, DOCX, 3MF).
    if len > MAX_DECODE_BYTES {
        if allow_rich_registry && !matches!(source, Source::Member { .. }) {
            let render_input = build_render_input(source, &name, meta.probe.clone(), None);
            let registry = RendererRegistry::standard();
            match try_render_rich_offers(&registry, &render_input, &rich_offers, cancel) {
                Ok(Some((view, fallback_note))) => {
                    if cancel.is_cancelled() {
                        return Err("Preview cancelled.".into());
                    }
                    let note = combine_notes(reason, fallback_note);
                    return Ok(Decoded {
                        body: Body::Registry(view),
                        note,
                        meta: Some(meta),
                    });
                }
                Ok(None) => {}
                Err(err) => {
                    if cancel.is_cancelled() {
                        return Err("Preview cancelled.".into());
                    }
                    reason = append_reason(reason, err);
                }
            }
        }
        if reason.is_empty() {
            reason = format!(
                "Large file ({}) · paged inspection (exceeds {} preview cap)",
                size_label(len),
                size_label(MAX_DECODE_BYTES)
            );
        }
        let mut decoded = raw_input(file, reason, Some(meta))?;
        if let Body::Bytes(page) = &mut decoded.body {
            page.prefer_text = textual;
        }
        return Ok(decoded);
    }
    if !known && !textual && !allow_rich_registry {
        let mut decoded = raw_input(file, reason, Some(meta))?;
        if let Body::Bytes(page) = &mut decoded.body {
            page.prefer_text = textual;
        }
        return Ok(decoded);
    }
    if !known && !textual && allow_rich_registry && !matches!(source, Source::Member { .. }) {
        let render_input = build_render_input(source, &name, meta.probe.clone(), None);
        let registry = RendererRegistry::standard();
        match try_render_rich_offers(&registry, &render_input, &rich_offers, cancel) {
            Ok(Some((view, fallback_note))) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                let note = combine_notes(reason, fallback_note);
                return Ok(Decoded {
                    body: Body::Registry(view),
                    note,
                    meta: Some(meta),
                });
            }
            Ok(None) => {}
            Err(err) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                reason = append_reason(reason, err);
            }
        }
        return raw_input(file, reason, Some(meta));
    }
    file.rewind().map_err(|e| e.to_string())?;
    let bytes = match read_capped(&mut file, MAX_DECODE_BYTES) {
        Ok(b) => b,
        Err(cap_err) => {
            let mut decoded = raw_input(file, cap_err, Some(meta))?;
            if let Body::Bytes(page) = &mut decoded.body {
                page.prefer_text = textual;
            }
            return Ok(decoded);
        }
    };
    let shared_bytes: Arc<[u8]> = Arc::from(bytes);
    let prefer_registry_over_structured = allow_rich_registry
        && !is_native_derived_hdf5_json(source, ext)
        && matches!(ext, "csv" | "tsv" | "json" | "html" | "htm" | "xhtml");
    let mut registry_attempted = false;
    if prefer_registry_over_structured {
        registry_attempted = true;
        let render_input =
            build_render_input(source, &name, meta.probe.clone(), Some(shared_bytes.clone()));
        let registry = RendererRegistry::standard();
        match try_render_rich_offers(&registry, &render_input, &rich_offers, cancel) {
            Ok(Some((view, fallback_note))) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                let note = combine_notes(reason, fallback_note);
                return Ok(Decoded {
                    body: Body::Registry(view),
                    note,
                    meta: Some(meta),
                });
            }
            Ok(None) => {}
            Err(err) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                reason = append_reason(reason, err);
            }
        }
    }
    match structured(source, shared_bytes.as_ref(), ext, cancel) {
        Ok(Some(body)) => {
            return Ok(Decoded {
                body,
                note: String::new(),
                meta: Some(meta),
            })
        }
        Err(error) => reason = error,
        Ok(None) => {}
    }
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    if allow_rich_registry && !registry_attempted {
        let render_input =
            build_render_input(source, &name, meta.probe.clone(), Some(shared_bytes.clone()));
        let registry = RendererRegistry::standard();
        match try_render_rich_offers(&registry, &render_input, &rich_offers, cancel) {
            Ok(Some((view, fallback_note))) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                let note = combine_notes(reason, fallback_note);
                return Ok(Decoded {
                    body: Body::Registry(view),
                    note,
                    meta: Some(meta),
                });
            }
            Ok(None) => {}
            Err(err) => {
                if cancel.is_cancelled() {
                    return Err("Preview cancelled.".into());
                }
                reason = append_reason(reason, err);
            }
        }
    }
    if matches!(ext, "gbrjob" | "kicad_pro" | "ipynb") {
        if let Some(text) = formats::text(shared_bytes.as_ref()) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                let datasets = data_view::json_datasets(&value);
                return Ok(Decoded {
                    body: Body::Parameters(value, text, datasets),
                    note: reason,
                    meta: Some(meta),
                });
            }
        }
    }
    if let Some(text) = formats::text(shared_bytes.as_ref()).or_else(|| {
        textual
            .then(|| renderers::decode_text_bytes(shared_bytes.as_ref()))
            .flatten()
    }) {
        return Ok(Decoded {
            body: Body::Text(text, matches!(ext, "md" | "markdown" | "mdown")),
            note: reason,
            meta: Some(meta),
        });
    }
    raw_input(file, reason, Some(meta))
}

fn structured(
    source: &Source,
    bytes: &[u8],
    ext: &str,
    cancel: &native_preview::Cancellation,
) -> Result<Option<Body>, String> {
    let body = match ext {
        "svg" => svg(source, bytes, 2.0)?,
        "mid" | "midi" => Body::Score(sound::Score::read(bytes)?),
        "docx" | "pptx" | "odt" | "odp" => Body::Book(office::Book::document(bytes, ext)?),
        "html" | "htm" | "xhtml" => {
            let html = formats::text(bytes).ok_or("Could not decode the HTML document.")?;
            Body::Html(super::super::html_view::Document::new(html))
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "pgm"
        | "ppm" | "pbm" | "pnm" | "pam" | "qoi" | "tga" | "hdr" | "dds" | "ff" => {
            let make_reader = || {
                let mut reader = image::ImageReader::new(Cursor::new(bytes));
                if let Some(format) = image::ImageFormat::from_extension(ext) {
                    reader.set_format(format);
                }
                reader.with_guessed_format().map_err(|e| e.to_string())
            };
            let (w, h) = make_reader()?
                .into_dimensions()
                .map_err(|e| e.to_string())?;
            if u64::from(w) * u64::from(h) > 64 * 1024 * 1024 {
                return Err(format!(
                    "{w} × {h} px exceeds the raster preview memory budget."
                ));
            }
            if w.max(h) <= 4096 {
                if let Some(animated) = sequence::animated(bytes, ext, cancel)? {
                    return Ok(Some(animated));
                }
            }
            let decoded = make_reader()?.decode().map_err(|e| e.to_string())?;
            let scaled = w.max(h) > 4096;
            let display = if scaled {
                decoded.thumbnail(4096, 4096)
            } else {
                decoded
            }
            .into_rgba8();
            let info = format!(
                "{w} × {h} px{}",
                if scaled { " · Scaled preview" } else { "" }
            );
            Body::Image(
                egui::ColorImage::from_rgba_unmultiplied(
                    [display.width() as usize, display.height() as usize],
                    display.as_raw(),
                ),
                info,
            )
        }
        "stl" | "obj" | "glb" | "gltf" | "3mf" => Body::Mesh(super::super::mesh::load(
            bytes,
            ext,
            if let Source::File(p) = source {
                Some(p)
            } else {
                None
            },
        )?),
        "wasm" => Body::Wasm(
            ai_personas::computation::module_interface(bytes)
                .map_err(|code| format!("Could not decode the WebAssembly module ({code})."))?,
            bytes.len(),
        ),
        "csv" | "tsv" => {
            let text = formats::text(bytes).ok_or("Could not decode the table as text.")?;
            let rows = data_view::delimited_rows(&text, ext == "tsv").map_err(|e| e.to_string())?;
            Body::Table(rows, text)
        }
        "json" => {
            let text = formats::text(bytes).ok_or("Could not decode JSON as text.")?;
            let value = serde_json::from_str(&text).map_err(|e| format!("Invalid JSON. {e}"))?;
            let datasets = data_view::json_datasets(&value);
            Body::Parameters(value, text, datasets)
        }
        _ => return Ok(None),
    };
    if cancel.is_cancelled() {
        return Err("Preview cancelled.".into());
    }
    Ok(Some(body))
}
