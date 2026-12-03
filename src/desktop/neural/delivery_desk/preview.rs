//! A bounded in-page preview of a single immutable package member.
use super::super::super::data_view;
use super::{issued_document, *};
use ai_personas::neural::issued_files::{Edition, Source};
use std::{
    io::Cursor,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::desktop::html_view as html;
#[path = "archive.rs"]
mod archive;
#[path = "straight_paths.rs"]
mod straight_paths;
pub(in crate::desktop::neural) use archive::Member as ZipFile;
use super::super::pdf_pages as pdf;

// These bounds apply to the inline preview only. The original revision stays
// available in the full file viewer and in the package.
pub(super) const SOURCE_LIMIT: u64 = 24 * 1024 * 1024;
const RASTER_PIXELS: u64 = 24_000_000;
const TEXT_CHARS: usize = 6400;
const TEXT_LINES: usize = 65;
const MIN_IMAGE_ZOOM: f32 = 0.10_f32;
const MAX_IMAGE_ZOOM: f32 = 8.0_f32;
const IMAGE_ZOOM_STEP: f32 = 1.25_f32;
const DARK_PCB_BG: [u8; 3] = [15, 22, 27];
const CAM_BADGE_EMERALD: Color32 = Color32::from_rgb(82, 206, 152);
const ZOOM_GESTURE_HINT: &str =
    "Drag to pan · Ctrl+scroll to zoom · Double-click to toggle 100%/Fit";

#[derive(Clone, Copy)]
enum Kind {
    Pdf,
    Vector,
    Raster,
    Cam(bool), // true = Excellon drill, false = Gerber layer
    Html,
    Archive,
    Table(bool), // true for TSV
    Markdown,
    Text,
    Other,
}

#[derive(Clone, Copy)]
struct TextMeta {
    bytes: usize,
    total_lines: usize,
    shown_lines: usize,
    truncated: bool,
}

#[derive(Clone, Copy)]
struct ImageZoom {
    fit: bool,
    scale: f32,
    pan: egui::Vec2,
}

impl Default for ImageZoom {
    fn default() -> Self {
        Self {
            fit: true,
            scale: 1.0_f32,
            pan: egui::Vec2::ZERO,
        }
    }
}

impl ImageZoom {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn effective(&self, fit_scale: f32) -> f32 {
        if self.fit {
            fit_scale
        } else {
            self.scale
        }
    }

    fn set_actual(&mut self) {
        self.fit = false;
        self.scale = 1.0_f32;
        self.pan = egui::Vec2::ZERO;
    }

    fn zoom_by(&mut self, current_scale: f32, factor: f32, anchor: egui::Vec2) {
        let next = (current_scale * factor).clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM);
        let ratio = next / current_scale.max(1e-4_f32);
        self.pan = anchor * (1.0_f32 - ratio) + self.pan * ratio;
        self.scale = next;
        self.fit = false;
    }
}

pub(super) struct Format {
    pub label: String,
    kind: Kind,
}

impl Format {
    pub fn identify(path: &str, media: &str) -> Self {
        let ext = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = media
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let kind = match (ext.as_str(), mime.as_str()) {
            ("zip", _) | (_, "application/zip") => Kind::Archive,
            ("pdf", _) | (_, "application/pdf") => Kind::Pdf,
            ("svg", _) | (_, "image/svg+xml") => Kind::Vector,
            ("csv", _) | (_, "text/csv") => Kind::Table(false),
            ("tsv", _) | (_, "text/tab-separated-values") => Kind::Table(true),
            ("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico", _)
            | (
                _,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/tiff"
                | "image/bmp" | "image/x-icon",
            ) => Kind::Raster,
            _ if print_preview::is_html(path, media) => Kind::Html,
            ("md" | "markdown", _) | (_, "text/markdown") => Kind::Markdown,
            (
                "txt" | "json" | "yaml" | "yml" | "xml" | "net" | "kicad_sch"
                | "kicad_pcb" | "cir" | "spice" | "py" | "rs" | "sh" | "js" | "ts" | "toml"
                | "sha256" | "scad",
                _,
            ) => Kind::Text,
            (
                "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp"
                | "gbp" | "gko" | "gml" | "gm1",
                _,
            ) => Kind::Cam(false),
            ("drl" | "xln" | "exc", _) => Kind::Cam(true),
            (other, _)
                if other
                    .strip_prefix('g')
                    .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())) =>
            {
                Kind::Cam(false)
            }
            // Text-encoded geometry and digital traces need the full native
            // decoder, not a truncated text/plain excerpt.
            ("stl" | "obj" | "gltf" | "glb" | "vcd" | "dxf", _) => Kind::Other,
            (_, mime) if mime.starts_with("text/") || mime == "application/json" => Kind::Text,
            _ => Kind::Other,
        };
        let label = match (kind, ext.as_str()) {
            (Kind::Pdf, _) => "PDF document".into(),
            (Kind::Vector, _) => "SVG drawing".into(),
            (Kind::Raster, _) => "Raster image".into(),
            (Kind::Cam(false), _) => "Gerber layer".into(),
            (Kind::Cam(true), _) => "Excellon drill".into(),
            (Kind::Html, _) => "HTML document".into(),
            (Kind::Archive, _) => "ZIP archive".into(),
            (Kind::Table(false), _) => "CSV table".into(),
            (Kind::Table(true), _) => "TSV table".into(),
            (Kind::Markdown, _) => "Markdown".into(),
            (Kind::Text, "kicad_sch") => "KiCad schematic".into(),
            (Kind::Text, "kicad_pcb") => "KiCad PCB".into(),
            (Kind::Other, "vcd") => "Digital logic trace".into(),
            (Kind::Text, "py") => "Python source".into(),
            (Kind::Text, "txt" | "") => "Text file".into(),
            (_, "") => {
                if mime.is_empty() {
                    "File".into()
                } else {
                    mime.into()
                }
            }
            (_, ext) => format!("{} file", ext.to_uppercase()),
        };
        Self { label, kind }
    }
    pub fn visual(&self) -> bool {
        matches!(
            self.kind,
            Kind::Vector | Kind::Raster | Kind::Pdf | Kind::Cam(_)
        )
    }
    pub fn inline(&self) -> bool {
        !matches!(self.kind, Kind::Other)
    }
    pub fn html(&self) -> bool {
        matches!(self.kind, Kind::Html)
    }
    pub fn markdown(&self) -> bool {
        matches!(self.kind, Kind::Markdown)
    }
    pub fn archive(&self) -> bool {
        matches!(self.kind, Kind::Archive)
    }
}

struct Job {
    root: PathBuf,
    edition: String,
    reference: String,
    file_path: String,
    file_digest: String,
    path: String,
    kind: Kind,
    page: u32,
    serial: u64,
    ctx: egui::Context,
    member: Option<archive::Member>,
    cam_cancel: Arc<artifacts::PreviewCancellation>,
}
struct CamMeta {
    excellon: bool,
    function: String,
    role: &'static str,
    negative: bool,
    tint: Color32,
    width_mm: f64,
    height_mm: f64,
    objects: usize,
    drill_hits: usize,
    drill_tools: usize,
}

enum Content {
    Image {
        pixels: egui::ColorImage,
        note: Option<String>,
        drawing: Option<straight_paths::Drawing>,
        cam: Option<CamMeta>,
    },
    Pdf(egui::ColorImage, u32),
    Html(html::Preview),
    Archive(archive::Listing),
    Table(Vec<Vec<String>>, TextMeta),
    Studio(Arc<tempfile::TempDir>, PathBuf, String),
    Text(String, TextMeta),
    Document(issued_document::Document),
}
struct Identity {
    source: Source,
    member: Option<(String, usize, String)>,
}
impl Identity {
    fn show(&self, ui: &mut Ui, inner_open: bool) {
        let s = &self.source;
        egui::CollapsingHeader::new(if inner_open { "Verified enclosing archive" } else { "Verified file identity" })
            .id_salt(("issued-file-identity", &s.edition, &s.file))
            .show(ui, |ui| {
                ui.weak("Checked against the issuing decision, the original file write and the retained bytes. Not a quality verdict or physical receipt.");
                let mut details = format!("Edition: {}\nIssue decision: {}\nFile: {}\nPath: {}\nContent revision: {}\nWriter: {}\nWrite decision: {}\nBytes: {}\nSHA-256: {}", s.edition, s.issuing_decision, s.file, s.path, s.content_revision, s.content_author, s.content_decision, s.bytes, s.sha256);
                if let Some((path, bytes, hash)) = &self.member {
                    details.push_str(&format!("\nZIP member: {path}\nMember bytes: {bytes}\nMember SHA-256: {hash}"));
                }
                ui.add(egui::Label::new(RichText::new(&details).small().monospace()).wrap().selectable(true));
                if ui.small_button("Copy file identity").clicked() { ui.ctx().copy_text(details); }
            });
    }
}
type Answer = (u64, ai_personas::neural::Result<(Identity, Content)>);

struct Worker {
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Answer>,
}

impl Worker {
    fn new(latest: Arc<AtomicU64>) -> Self {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (out, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(first) = jobs.recv() {
                let job = jobs.try_iter().last().unwrap_or(first);
                let cancelled = || {
                    latest.load(Ordering::Relaxed) != job.serial || job.cam_cancel.is_cancelled()
                };
                if cancelled() {
                    continue;
                }
                let answer = load(&job, cancelled);
                if cancelled() {
                    continue;
                }
                if out.send((job.serial, answer)).is_err() {
                    break;
                }
                job.ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }
}

#[derive(Default)]
enum View {
    #[default]
    Pending,
    Image {
        texture: egui::TextureHandle,
        note: Option<String>,
        drawing: Option<straight_paths::Drawing>,
        centerlines: bool,
        cam: Option<CamMeta>,
    },
    Pdf(egui::TextureHandle),
    Html(html::Preview),
    Archive(archive::Listing),
    Table(Vec<Vec<String>>, data_view::TableView, TextMeta),
    Text(String, TextMeta),
    Studio,
    Document(issued_document::Document),
    Note(String),
}

#[derive(Default)]
pub(super) struct Inline {
    gl: Option<Arc<eframe::glow::Context>>,
    studio: Option<artifacts::Viewer>,
    worker: Option<Worker>,
    latest: Arc<AtomicU64>,
    cam_cancel: Arc<artifacts::PreviewCancellation>,
    reference: String,
    edition: String,
    file_bytes: Option<u64>,
    identity: Option<Identity>,
    pages: pdf::Pages,
    html_source: bool,
    image_zoom: ImageZoom,
    view: View,
    member: Option<archive::Member>,
    directory: Option<archive::Listing>,
}

impl Drop for Inline {
    fn drop(&mut self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.cam_cancel.cancel();
        self.release();
    }
}

impl Inline {
    pub fn new(gl: Option<&Arc<eframe::glow::Context>>) -> Self {
        Self {
            gl: gl.cloned(),
            studio: None,
            worker: None,
            latest: Arc::default(),
            cam_cancel: Arc::default(),
            reference: String::new(),
            edition: String::new(),
            file_bytes: None,
            identity: None,
            pages: pdf::Pages::default(),
            html_source: false,
            image_zoom: ImageZoom::default(),
            view: View::Pending,
            member: None,
            directory: None,
        }
    }

    pub fn release(&mut self) {
        if let Some(mut viewer) = self.studio.take() { viewer.destroy(); }
    }

    pub fn clear(&mut self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.cam_cancel.cancel();
        self.cam_cancel = Arc::default();
        self.reference.clear();
        self.edition.clear();
        self.file_bytes = None;
        self.identity = None;
        if let Some(viewer) = &mut self.studio { viewer.clear_selection(); }
        self.pages = Default::default();
        self.image_zoom.reset();
        self.view = View::Pending;
        self.member = None;
        self.directory = None;
    }

    pub fn detected_pdf(&self, reference: &str) -> bool {
        self.reference == reference && self.member.is_none() && self.pages.count.is_some()
    }

    pub fn selected_member(&self) -> Option<&ZipFile> {
        self.member.as_ref()
    }

    /// The embedded reader can descend farther than the delivery’s first
    /// ZIP listing. Its actions must follow the visible file at every depth.
    pub fn viewed_member(&self) -> Result<Option<artifacts::ViewedMember>, String> {
        if !matches!(self.view, View::Studio) { return Ok(None); }
        let Some(entry) = self.studio.as_ref().and_then(|viewer| viewer.viewed_member()) else { return Ok(None) };
        let identity = self.identity.as_ref().ok_or("Missing verified archive identity.")?;
        let original = &identity.source;
        match (&identity.member, &self.member) {
            (Some((path, _, digest)), Some(parent)) if path == &parent.path =>
                entry.in_issued_zip(digest, &original.sha256, &original.path, parent.index, path).map(Some),
            (None, None) => { entry.check_archive(&original.sha256)?; Ok(Some(entry)) }
            _ => Err("The selected archive changed. Reopen the member.".into()),
        }
    }

    fn request(&mut self, ui: &Ui, root: &Path, file: &File) {
        let serial = self.latest.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.cam_cancel.cancel();
        self.cam_cancel = Arc::default();
        ui.ctx().request_repaint();
        self.identity = None;
        self.view = match (file.bytes, &file.digest) {
            (None, Some(digest)) => View::Note(format!("Missing retained file bytes for {} (object:{digest})", file.path)),
            (_, None) => View::Note("The file metadata is unavailable.".into()),
            (Some(n), _) if n > SOURCE_LIMIT => {
                View::Note("This file is too large for an inline preview.".into())
            }
            (Some(_), Some(digest)) => {
                let worker = self
                    .worker
                    .get_or_insert_with(|| Worker::new(self.latest.clone()));
                let job = Job {
                    root: root.into(),
                    edition: self.edition.clone(),
                    reference: file.reference.clone(),
                    file_path: file.path.clone(),
                    file_digest: digest.clone(),
                    path: self.member.as_ref().map_or_else(|| file.path.clone(), |m| m.path.clone()),
                    kind: self.member.as_ref().map_or(file.format.kind, |m| m.kind),
                    page: self.pages.page,
                    serial,
                    ctx: ui.ctx().clone(),
                    member: self.member.clone(),
                    cam_cancel: self.cam_cancel.clone(),
                };
                if worker.tx.send(job).is_ok() {
                    View::Pending
                } else {
                    View::Note("The file preview worker is unavailable.".into())
                }
            }
        };
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        edition: &str,
        file: &File,
        stage_height: Option<f32>,
    ) -> Option<(String, String)> {
        if self.reference != file.reference
            || self.edition != edition
            || self.file_bytes != file.bytes
        {
            self.clear();
            self.file_bytes = file.bytes;
            self.reference.clone_from(&file.reference);
            self.edition = edition.into();
            self.html_source = false;
            self.request(ui, root, file);
        }
        let mut back_to_archive = false;
        let member_key = self.member.as_ref().map(|m| m.key(&file.reference));
        let reference = member_key.as_deref().unwrap_or(&file.reference);
        let (path, kind) = match &self.member {
            Some(m) => {
                let p_col = theme::palette(ui);
                let tag = super::classify_artifact(&m.path);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if ui
                        .small_button("← Archive")
                        .on_hover_text("Return to ZIP archive directory")
                        .clicked()
                    {
                        back_to_archive = true;
                    }
                    super::file_tag_pill(ui, tag.label, tag.color, "");
                    ui.add(
                        egui::Label::new(
                            RichText::new(&m.path)
                                .monospace()
                                .size(12.0_f32)
                                .strong()
                                .color(p_col.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&m.path);
                });
                (m.path.clone(), m.kind)
            }
            None => (file.path.clone(), file.format.kind),
        };
        if back_to_archive {
            self.latest.fetch_add(1, Ordering::Relaxed);
            self.member = None;
            if let Some(viewer) = &mut self.studio {
                viewer.clear_selection();
            }
            self.pages = Default::default();
            self.html_source = false;
            self.image_zoom.reset();
            self.request(ui, root, file);
        }
        if let Some(worker) = &self.worker {
            for (serial, result) in worker.rx.try_iter() {
                if serial != self.latest.load(Ordering::Relaxed) {
                    continue;
                }
                self.view = match result.map(|(identity, content)| { self.identity = Some(identity); content }) {
                    Ok(Content::Image {
                        pixels,
                        note,
                        drawing,
                        cam,
                    }) => View::Image {
                        texture: ui.ctx().load_texture(
                            format!("delivery-{reference}"),
                            pixels,
                            egui::TextureOptions::LINEAR,
                        ),
                        note,
                        drawing,
                        centerlines: false,
                        cam,
                    },
                    Ok(Content::Pdf(pixels, pages)) => {
                        if self.pages.count.is_none() && !matches!(kind, Kind::Pdf) {
                            ui.ctx().request_repaint();
                        }
                        self.pages.count = Some(pages);
                        View::Pdf(ui.ctx().load_texture(
                            format!("delivery-{reference}-page-{}", self.pages.page),
                            pixels,
                            pdf::SAMPLING,
                        ))
                    }
                    Ok(Content::Html(page)) => View::Html(page),
                    Ok(Content::Archive(listing)) => View::Archive(self.directory.take().unwrap_or(listing)),
                    Ok(Content::Table(rows, meta)) => View::Table(rows, Default::default(), meta),
                    Ok(Content::Text(body, meta)) => View::Text(body, meta),
                    Ok(Content::Document(doc)) => View::Document(doc),
                    Ok(Content::Studio(directory, path, sha256)) => {
                        let viewer = self.studio.get_or_insert_with(|| artifacts::Viewer::new(ui.ctx(), self.gl.as_ref()));
                        match viewer.open_snapshot(directory, path, sha256, None) {
                            Ok(()) => View::Studio,
                            Err(e) => View::Note(format!("Preview unavailable. {e}")),
                        }
                    }
                    Err(e) => {
                        if let Some(total) = e
                            .downcast_ref::<ai_personas::pdf_preview::RenderError>()
                            .and_then(|e| e.page_count)
                        {
                            self.pages.count = Some(total);
                        }
                        View::Note(format!("Preview unavailable. {e}"))
                    }
                };
            }
        }
        if let Some(identity) = &self.identity {
            let inner_open = matches!(self.view, View::Studio) && self.studio.as_ref().is_some_and(|v| v.inside_archive());
            identity.show(ui, inner_open);
        }
        let document = file.bytes.is_some_and(|n| n <= SOURCE_LIMIT)
            && (matches!(kind, Kind::Pdf) || self.pages.count.is_some());
        if document && self.pages.navigation(ui, reference) {
            self.request(ui, root, file);
        }
        let p = theme::palette(ui);
        let mut selected = None;
        let mut follow = None;
        match &mut self.view {
            View::Pending if document => self.pages.loading(ui),
            View::Pending => {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.weak("Loading exact file…");
                });
            }
            View::Pdf(texture) => self.pages.show(ui, texture, &path, reference),
            View::Html(page) => page.show(ui, reference, &mut self.html_source),
            View::Archive(listing) => selected = listing.show(ui, stage_height),
            View::Table(rows, table, meta) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                let dims = format!("{} × {}", number(rows.len() as u64), number(cols as u64));
                let status = if matches!(kind, Kind::Table(true)) {
                    "TSV table"
                } else {
                    "CSV table"
                };
                text_preview_header(ui, &path, *meta, status, Some(&dims), None);
                ui.add_space(4.0_f32);
                ui.push_id(("issued-table", reference), |ui| {
                    let height = stage_height
                        .map(|h| (h - 62.0_f32).clamp(240.0_f32, 680.0_f32))
                        .unwrap_or_else(|| {
                            let viewport_h = ui.ctx().content_rect().height();
                            440.0_f32.min((viewport_h * 0.54_f32).max(1.0_f32))
                        });
                    let area = egui::vec2(ui.available_width(), height);
                    ui.allocate_ui(area, |ui| table.ui(ui, rows));
                });
            }
            View::Image {
                texture,
                note,
                drawing,
                centerlines,
                cam,
            } => {
                if let Some(drawing) = drawing.as_ref() {
                    drawing.controls(ui, centerlines, &path);
                }
                if let Some(cam_meta) = cam.as_ref() {
                    cam_preview_header(ui, cam_meta);
                    ui.add_space(4.0_f32);
                }
                let centerlines_active = drawing.is_some() && *centerlines;
                let available = ui.available_width();
                let chrome_deduct = if cam.is_some() { 118.0_f32 } else { 82.0_f32 }
                    + if note.is_some() { 22.0_f32 } else { 0.0_f32 }
                    + if drawing.is_some() { 28.0_f32 } else { 0.0_f32 }
                    + if self.member.is_some() { 28.0_f32 } else { 0.0_f32 }
                    + if self.identity.is_some() { 24.0_f32 } else { 0.0_f32 };
                let height = stage_height
                    .map(|h| (h - chrome_deduct).clamp(260.0_f32, 660.0_f32))
                    .unwrap_or_else(|| {
                        let viewport_h = ui.ctx().content_rect().height();
                        (available * 0.72_f32)
                            .clamp(160.0_f32, 440.0_f32)
                            .min((viewport_h * 0.54_f32).max(1.0_f32))
                    });
                let resolution = texture.size_vec2();
                let inner_w = (available - 12.0_f32).max(1.0_f32);
                let inner_h = (height - 12.0_f32).max(1.0_f32);
                let fit_scale = (inner_w / resolution.x.max(1.0_f32))
                    .min(inner_h / resolution.y.max(1.0_f32))
                    .max(0.01_f32);
                let current_scale = self.image_zoom.effective(fit_scale);

                egui::Frame::new()
                    .fill(p.header)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(5)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.scope(|ui| {
                            configure_zoom_toolbar_visuals(ui, p);
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.5_f32);
                            ui.horizontal_wrapped(|ui| {
                                let can_zoom = !centerlines_active;
                                if zoom_toolbar_button(
                                    ui,
                                    "−",
                                    can_zoom && current_scale > MIN_IMAGE_ZOOM + 1e-3_f32,
                                    false,
                                    24.0_f32,
                                    "Zoom out",
                                    if centerlines_active {
                                        "Switch to As drawn to zoom"
                                    } else {
                                        "Minimum zoom reached"
                                    },
                                ) {
                                    self.image_zoom.zoom_by(
                                        current_scale,
                                        1.0_f32 / IMAGE_ZOOM_STEP,
                                        egui::Vec2::ZERO,
                                    );
                                }
                                let at_actual = !centerlines_active
                                    && !self.image_zoom.fit
                                    && (self.image_zoom.scale - 1.0_f32).abs() < 0.01_f32;
                                if zoom_toolbar_button(
                                    ui,
                                    "100%",
                                    can_zoom,
                                    at_actual,
                                    42.0_f32,
                                    "Reset to 100%",
                                    "Switch to As drawn to zoom",
                                ) {
                                    self.image_zoom.set_actual();
                                }
                                if zoom_toolbar_button(
                                    ui,
                                    "+",
                                    can_zoom && current_scale < MAX_IMAGE_ZOOM - 1e-3_f32,
                                    false,
                                    24.0_f32,
                                    "Zoom in",
                                    if centerlines_active {
                                        "Switch to As drawn to zoom"
                                    } else {
                                        "Maximum zoom reached"
                                    },
                                ) {
                                    self.image_zoom.zoom_by(
                                        current_scale,
                                        IMAGE_ZOOM_STEP,
                                        egui::Vec2::ZERO,
                                    );
                                }
                                if zoom_toolbar_button(
                                    ui,
                                    "Fit",
                                    can_zoom,
                                    centerlines_active || self.image_zoom.fit,
                                    34.0_f32,
                                    "Fit to viewport",
                                    "Centerlines always fit the viewport",
                                ) {
                                    self.image_zoom.reset();
                                }
                                let shown_scale = self.image_zoom.effective(fit_scale);
                                let pct = (shown_scale * 100.0_f32).round() as u32;
                                let zoom_tip = if centerlines_active {
                                    "Switch to As drawn to zoom"
                                } else {
                                    ZOOM_GESTURE_HINT
                                };
                                ui.add_space(2.0_f32);
                                ui.label(
                                    RichText::new(if centerlines_active {
                                        "Fit".to_owned()
                                    } else if self.image_zoom.fit {
                                        format!("Fit · {pct}%")
                                    } else {
                                        format!("{pct}%")
                                    })
                                    .monospace()
                                    .small()
                                    .color(p.text),
                                )
                                .on_hover_text(zoom_tip);
                                ui.label(
                                    RichText::new(format!(
                                        "·  {} × {} px",
                                        resolution.x.round() as u32,
                                        resolution.y.round() as u32
                                    ))
                                    .monospace()
                                    .small()
                                    .color(p.muted),
                                );
                                ui.label(
                                    RichText::new(if centerlines_active {
                                        "·  Switch to As drawn to zoom"
                                    } else if !self.image_zoom.fit {
                                        "·  Drag to pan · Double-click to fit"
                                    } else {
                                        "·  Ctrl+scroll or double-click to zoom"
                                    })
                                    .small()
                                    .color(p.muted),
                                )
                                .on_hover_text(zoom_tip);
                            });
                        });
                    });
                ui.add_space(4.0_f32);

                let sense = if centerlines_active {
                    egui::Sense::hover()
                } else {
                    egui::Sense::click_and_drag()
                };
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(available, height), sense);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Image,
                        true,
                        format!("Preview of {path}"),
                    )
                });
                if !centerlines_active {
                    if response.dragged() {
                        if self.image_zoom.fit {
                            self.image_zoom.scale = fit_scale;
                            self.image_zoom.fit = false;
                        }
                        self.image_zoom.pan += response.drag_delta();
                    }
                    if response.hovered() {
                        let zoom_delta = ui.input(|i| i.zoom_delta());
                        if zoom_delta.is_finite() && (zoom_delta - 1.0_f32).abs() > 1e-3_f32 {
                            let cur = self.image_zoom.effective(fit_scale);
                            let anchor = response
                                .hover_pos()
                                .map_or(egui::Vec2::ZERO, |pos| pos - rect.center());
                            self.image_zoom.zoom_by(cur, zoom_delta, anchor);
                        }
                    }
                    if response.double_clicked() {
                        if self.image_zoom.fit {
                            let target = 1.0_f32.max((fit_scale * 2.0_f32).min(MAX_IMAGE_ZOOM));
                            let anchor = response
                                .interact_pointer_pos()
                                .map_or(egui::Vec2::ZERO, |pos| pos - rect.center());
                            let factor = target / fit_scale.max(1e-4_f32);
                            self.image_zoom.zoom_by(fit_scale, factor, anchor);
                        } else {
                            self.image_zoom.reset();
                        }
                    }
                    let scale = self.image_zoom.effective(fit_scale);
                    if self.image_zoom.fit {
                        self.image_zoom.pan = egui::Vec2::ZERO;
                    } else {
                        let display = resolution * scale;
                        let max_x =
                            (display.x - rect.width()).max(0.0_f32) * 0.5_f32 + 32.0_f32;
                        let max_y =
                            (display.y - rect.height()).max(0.0_f32) * 0.5_f32 + 32.0_f32;
                        self.image_zoom.pan.x = self.image_zoom.pan.x.clamp(-max_x, max_x);
                        self.image_zoom.pan.y = self.image_zoom.pan.y.clamp(-max_y, max_y);
                    }
                    if response.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else if response.hovered() && !self.image_zoom.fit {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                }

                let dark_canvas = cam.is_some();
                let painter = ui.painter_at(rect);
                let canvas_bg = if dark_canvas {
                    Color32::from_rgb(DARK_PCB_BG[0], DARK_PCB_BG[1], DARK_PCB_BG[2])
                } else {
                    Color32::WHITE
                };
                painter.rect_filled(rect, 5.0_f32, canvas_bg);
                if let Some(drawing) = drawing.as_ref().filter(|_| *centerlines) {
                    drawing.paint(ui, rect);
                } else {
                    let scale = self.image_zoom.effective(fit_scale);
                    let bounds = egui::Rect::from_center_size(
                        rect.center() + self.image_zoom.pan,
                        resolution * scale,
                    );
                    let uv = egui::Rect::from_min_max(
                        egui::pos2(0.0_f32, 0.0_f32),
                        egui::pos2(1.0_f32, 1.0_f32),
                    );
                    painter.image(texture.id(), bounds, uv, Color32::WHITE);
                }
                let frame_stroke = if dark_canvas {
                    if ui.visuals().dark_mode {
                        Color32::from_rgb(54, 72, 78)
                    } else {
                        Color32::from_rgb(44, 58, 66)
                    }
                } else {
                    p.border
                };
                painter.rect_stroke(
                    rect,
                    5.0_f32,
                    Stroke::new(1.0_f32, frame_stroke),
                    egui::StrokeKind::Inside,
                );
                if let Some(note) = note {
                    ui.add_space(2.0_f32);
                    ui.label(RichText::new(note.as_str()).small().color(p.muted));
                }
            }
            View::Document(doc) => {
                if let Some(identity) = &self.identity {
                    let hash = identity
                        .member
                        .as_ref()
                        .map_or(&identity.source.sha256, |m| &m.2);
                    follow = doc.show(ui, (edition, reference, hash), stage_height);
                }
            }
            View::Text(body, meta) => {
                let status = if meta.truncated && matches!(kind, Kind::Markdown) {
                    "Source excerpt · open the full file for this document"
                } else if meta.truncated {
                    "Source excerpt"
                } else {
                    "File contents"
                };
                text_preview_header(ui, &path, *meta, status, None, Some(body.as_str()));
                ui.add_space(4.0_f32);
                let text_max_h = stage_height
                    .map(|h| (h - 76.0_f32).clamp(240.0_f32, 660.0_f32))
                    .unwrap_or(360.0_f32);
                egui::Frame::new()
                    .fill(p.canvas)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(5)
                    .inner_margin(9)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if body.is_empty() {
                            ui.weak("Empty file");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt(("delivery-text-preview", reference))
                                .max_height(text_max_h)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(body.as_str())
                                                .monospace()
                                                .size(12.0_f32),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        }
                    });
            }
            View::Studio => {
                if let Some(viewer) = &mut self.studio {
                    let height = stage_height
                        .map(|h| (h - 32.0_f32).clamp(240.0_f32, 680.0_f32))
                        .unwrap_or_else(|| {
                            (ui.ctx().content_rect().height() * 0.48_f32)
                                .clamp(200.0_f32, 420.0_f32)
                        });
                    let area = egui::vec2(ui.available_width(), height);
                    ui.push_id(("delivery-studio-preview", reference), |ui| {
                        ui.allocate_ui(area, |ui| viewer.embedded_ui(ui));
                    });
                }
            }
            View::Note(text) => {
                ui.weak(text.as_str());
                if file.digest.is_some() && file.bytes.is_some_and(|n| n <= SOURCE_LIMIT)
                    && ui.small_button(if document { "Retry page" } else { "Retry preview" }).clicked()
                {
                    self.request(ui, root, file);
                }
            }
        }
        if let Some(member) = selected {
            if let View::Archive(listing) = std::mem::take(&mut self.view) {
                self.directory = Some(listing);
            }
            self.member = Some(member);
            self.pages = Default::default();
            self.html_source = false;
            self.image_zoom.reset();
            self.request(ui, root, file);
        }
        follow
    }
}

fn configure_zoom_toolbar_visuals(ui: &mut Ui, p: theme::Palette) {
    let dark = ui.visuals().dark_mode;
    let v = ui.visuals_mut();
    if dark {
        v.widgets.inactive.bg_fill = Color32::from_rgb(62, 66, 71);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(62, 66, 71);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(94, 99, 106));
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(245, 244, 236));
        v.widgets.hovered.bg_fill = Color32::from_rgb(75, 80, 86);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(75, 80, 86);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(138, 144, 152));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.active.bg_fill = p.selection;
        v.widgets.active.weak_bg_fill = p.selection;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.selection.bg_fill = Color32::from_rgb(86, 65, 54);
        v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    } else {
        v.widgets.inactive.bg_fill = p.panel;
        v.widgets.inactive.weak_bg_fill = p.panel;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(184, 182, 170));
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
        v.widgets.hovered.bg_fill = Color32::from_rgb(249, 247, 240);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(249, 247, 240);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(132, 130, 118));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(24, 26, 22));
        v.widgets.active.bg_fill = p.selection;
        v.widgets.active.weak_bg_fill = p.selection;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(36, 31, 27));
        v.selection.bg_fill = p.selection;
        v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    }
}

fn zoom_toolbar_button(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    selected: bool,
    min_width: f32,
    hover: &str,
    disabled_hover: &str,
) -> bool {
    let dark = ui.visuals().dark_mode;
    let rich = if selected && enabled {
        RichText::new(label).color(if dark {
            Color32::from_rgb(252, 243, 236)
        } else {
            Color32::from_rgb(82, 33, 18)
        })
    } else {
        RichText::new(label)
    };
    let mut button = egui::Button::new(rich).small().selected(selected);
    if min_width > 0.0_f32 {
        button = button.min_size(egui::vec2(min_width, 20.0_f32));
    }
    let mut resp = ui
        .add_enabled(enabled, button)
        .on_hover_text(hover)
        .on_disabled_hover_text(disabled_hover);
    if enabled {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn cam_layer_badge(ui: &mut Ui, label: &str, tint: Color32, hover: &str) {
    let max_text_w = (ui.max_rect().width() - 36.0_f32).max(48.0_f32);
    let galley = egui::WidgetText::from(RichText::new(label).size(11.5_f32).color(tint)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let dot_d = 7.0_f32;
    let dot_gap = 5.5_f32;
    let pad = egui::vec2(7.0_f32, 2.5_f32);
    let size = egui::vec2(
        (pad.x * 2.0_f32 + dot_d + dot_gap + galley.size().x)
            .min(ui.max_rect().width().max(64.0_f32)),
        (galley.size().y + pad.y * 2.0_f32).max(20.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let bg = Color32::from_rgb(DARK_PCB_BG[0], DARK_PCB_BG[1], DARK_PCB_BG[2]);
    let border = if ui.visuals().dark_mode {
        tint.gamma_multiply(0.58_f32)
    } else {
        Color32::from_rgb(38, 52, 60)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(5),
        bg,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let dot_center = egui::pos2(rect.left() + pad.x + dot_d * 0.5_f32, rect.center().y);
    painter.circle_filled(dot_center, dot_d * 0.5_f32, tint);
    painter.galley(
        egui::pos2(
            rect.left() + pad.x + dot_d + dot_gap,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        tint,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn cam_preview_header(ui: &mut Ui, cam: &CamMeta) {
    let p = theme::palette(ui);
    let (format_tag, format_color) = if cam.excellon {
        ("EXCELLON", theme::BLUE)
    } else {
        ("GERBER", CAM_BADGE_EMERALD)
    };
    let badge_label = if cam.role == "Gerber Layer" && !cam.function.is_empty() {
        cam.function.as_str()
    } else {
        cam.role
    };
    let show_x2_detail =
        !cam.function.is_empty() && !cam.function.eq_ignore_ascii_case(badge_label);
    let badge_hover = if cam.function.is_empty() {
        format!("Detected layer role: {badge_label}")
    } else {
        format!(
            "Layer role: {badge_label}\nGerber X2 FileFunction: {}",
            cam.function
        )
    };

    egui::Frame::new()
        .fill(p.header)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, format_tag, format_color);
                cam_layer_badge(ui, badge_label, cam.tint, &badge_hover);
                if show_x2_detail {
                    ui.label(
                        RichText::new(cam.function.as_str())
                            .monospace()
                            .small()
                            .color(p.muted),
                    )
                    .on_hover_text("Gerber X2 FileFunction");
                }
                if cam.negative {
                    theme::badge(ui, "Negative film", theme::ACCENT);
                }
                ui.label(RichText::new("·").small().color(p.muted));
                let is_outline = cam.role == "Board Outline";
                let extent_prefix = if is_outline { "Outline" } else { "Extent" };
                let extent_hover = if is_outline {
                    "Board-outline layer extent (including stroke widths)"
                } else {
                    "Plotted layer extent including stroke widths (not physical board dimensions unless viewing an outline layer)"
                };
                ui.label(
                    RichText::new(format!(
                        "{extent_prefix} {:.2} × {:.2} mm",
                        cam.width_mm, cam.height_mm
                    ))
                    .monospace()
                    .small()
                    .color(p.text),
                )
                .on_hover_text(extent_hover);
                ui.label(RichText::new("·").small().color(p.muted));
                ui.label(
                    RichText::new(counted(cam.objects as u64, "object", "objects"))
                        .monospace()
                        .small()
                        .color(p.muted),
                );
                if cam.drill_hits > 0 {
                    ui.label(RichText::new("·").small().color(p.muted));
                    ui.label(
                        RichText::new(format!(
                            "{} ({} Ø)",
                            counted(cam.drill_hits as u64, "drill hit", "drill hits"),
                            cam.drill_tools
                        ))
                        .monospace()
                        .small()
                        .color(p.muted),
                    )
                    .on_hover_text("Total round drill hits and distinct tool diameters");
                }
            });
        });
}

fn text_preview_header(
    ui: &mut Ui,
    path: &str,
    meta: TextMeta,
    status: &str,
    extra: Option<&str>,
    copy_body: Option<&str>,
) {
    let p = theme::palette(ui);
    let (tag, col) = ecosystem::format_pill(path);
    egui::Frame::new()
        .fill(p.header)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, tag, col);
                ui.label(RichText::new(status).small().strong().color(p.text));
                ui.label(RichText::new("·").small().color(p.muted));
                let lines_text = if meta.truncated {
                    format!(
                        "{} / {}",
                        number(meta.shown_lines as u64),
                        counted(meta.total_lines as u64, "line", "lines")
                    )
                } else {
                    counted(meta.total_lines as u64, "line", "lines")
                };
                ui.label(RichText::new(lines_text).monospace().small().color(p.muted))
                    .on_hover_text(if meta.truncated {
                        format!(
                            "Showing {} of {} (inline preview excerpt)",
                            counted(meta.shown_lines as u64, "line", "lines"),
                            counted(meta.total_lines as u64, "line", "lines")
                        )
                    } else {
                        counted(meta.total_lines as u64, "line", "lines")
                    });
                ui.label(RichText::new("·").small().color(p.muted));
                ui.label(
                    RichText::new(size(meta.bytes as u64))
                        .monospace()
                        .small()
                        .color(p.muted),
                )
                .on_hover_text(counted(meta.bytes as u64, "byte", "bytes"));
                if let Some(detail) = extra {
                    ui.label(RichText::new("·").small().color(p.muted));
                    ui.label(RichText::new(detail).monospace().small().color(p.muted));
                }
                if ui
                    .small_button("Copy path")
                    .on_hover_text(format!("Copy path:\n{path}"))
                    .clicked()
                {
                    ui.ctx().copy_text(path.to_owned());
                }
                if let Some(body) = copy_body.filter(|s| !s.is_empty()) {
                    let label = if meta.truncated {
                        "Copy excerpt"
                    } else {
                        "Copy text"
                    };
                    if ui
                        .small_button(label)
                        .on_hover_text(if meta.truncated {
                            "Copy visible preview excerpt"
                        } else {
                            "Copy full file text"
                        })
                        .clicked()
                    {
                        ui.ctx().copy_text(body.to_owned());
                    }
                }
            });
        });
}

fn load(job: &Job, cancelled: impl Fn() -> bool) -> ai_personas::neural::Result<(Identity, Content)> {
    let db = data::open(&job.root)?;
    let edition = Edition::open(&db, &job.edition)?;
    let (source, bytes) = edition.read(&job.reference, Some(SOURCE_LIMIT))?;
    if source.path != job.file_path || source.sha256 != job.file_digest {
        return Err(ai_personas::neural::failure("The file differs from the selection on the delivery desk."));
    }
    let paths = (matches!(job.kind, Kind::Markdown)
        && job.member.is_none()
        && bytes.len() <= issued_document::LIMIT)
        .then(|| edition.into_paths());
    drop(db);
    let (member, bytes) = match &job.member {
        Some(entry) => {
            let bytes = entry.contents(&bytes)?;
            (Some((entry.path.clone(), bytes.len(), ai_personas::store::sha256_bytes(&bytes))), bytes)
        }
        None => (None, bytes),
    };
    Ok((
        Identity { source, member },
        render(job, bytes, paths.as_ref(), cancelled)?,
    ))
}

#[derive(Deserialize)]
struct CamLayerInfo {
    #[serde(default)]
    function: String,
    #[serde(default)]
    polarity: String,
    #[serde(default)]
    objects: usize,
    #[serde(default)]
    round_hits: Vec<(f64, usize)>,
}

#[derive(Deserialize)]
struct CamPlot {
    renderer: String,
    bounds: [[f64; 2]; 2],
    layers: Vec<CamLayerInfo>,
}

fn cam_layer_style(info: &CamLayerInfo, path: &str, excellon: bool) -> (&'static str, [u8; 3]) {
    if excellon {
        return ("Excellon Drill", [250, 251, 249]);
    }
    if !info.function.is_empty() {
        let parts: Vec<String> = info
            .function
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let kind = parts.first().map(String::as_str).unwrap_or("");
        let top = parts.iter().any(|s| s.as_str() == "top");
        let bot = parts.iter().any(|s| matches!(s.as_str(), "bot" | "bottom"));
        let inr = parts.iter().any(|s| matches!(s.as_str(), "inr" | "inner"));
        let x2 = match kind {
            "plated" | "nonplated" | "drill" | "drillmap" | "mixedplating" => {
                Some(("Drill", [250, 251, 249]))
            }
            "profile" | "outline" => Some(("Board Outline", [202, 218, 234])),
            "legend" | "silkscreen" if bot => Some(("Bottom Silk", [208, 224, 138])),
            "legend" | "silkscreen" if top => Some(("Top Silk", [242, 205, 105])),
            "legend" | "silkscreen" => Some(("Silkscreen", [242, 205, 105])),
            "paste" if top => Some(("Top Paste", [238, 122, 144])),
            "paste" if bot => Some(("Bottom Paste", [126, 176, 238])),
            "paste" => Some(("Solder Paste", [218, 152, 184])),
            "copper" if top => Some(("Top Copper", [245, 153, 101])),
            "copper" if bot => Some(("Bottom Copper", [92, 198, 221])),
            "copper" if inr => Some(("Inner Copper", [224, 188, 92])),
            "copper" => Some(("Copper", [245, 153, 101])),
            "soldermask" if top => Some(("Top Mask", [139, 204, 119])),
            "soldermask" if bot => Some(("Bottom Mask", [180, 149, 223])),
            "soldermask" => Some(("Soldermask", [139, 204, 119])),
            _ => None,
        };
        if let Some(style) = x2 {
            return style;
        }
    }

    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name.as_str(), ""), |(s, e)| (s, e));
    match ext {
        "drl" | "xln" | "exc" => return ("Excellon Drill", [250, 251, 249]),
        "gtl" => return ("Top Copper", [245, 153, 101]),
        "gbl" => return ("Bottom Copper", [92, 198, 221]),
        "gts" => return ("Top Mask", [139, 204, 119]),
        "gbs" => return ("Bottom Mask", [180, 149, 223]),
        "gto" => return ("Top Silk", [242, 205, 105]),
        "gbo" => return ("Bottom Silk", [208, 224, 138]),
        "gtp" => return ("Top Paste", [238, 122, 144]),
        "gbp" => return ("Bottom Paste", [126, 176, 238]),
        "gko" | "gml" | "gm1" => return ("Board Outline", [202, 218, 234]),
        _ if ext
            .strip_prefix('g')
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
        {
            return ("Inner Copper", [224, 188, 92]);
        }
        _ => {}
    }

    #[derive(Clone, Copy)]
    enum Side {
        Top,
        Bottom,
        Inner,
    }
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_tok = |list: &[&str]| tokens.iter().any(|t| list.contains(t));
    let is_inner = |t: &str| {
        t == "inner"
            || t == "inr"
            || t.strip_prefix("in")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
            || t.strip_prefix("inner")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    };
    let is_layer_kw = |t: &str| {
        matches!(
            t,
            "cu" | "copper"
                | "mask"
                | "soldermask"
                | "silk"
                | "silks"
                | "silkscreen"
                | "legend"
                | "paste"
                | "solderpaste"
                | "overlay"
        )
    };
    let mut side = None;
    for pair in tokens.windows(2) {
        if is_layer_kw(pair[1]) {
            match pair[0] {
                "f" | "front" | "t" | "top" => {
                    side = Some(Side::Top);
                    break;
                }
                "b" | "back" | "bot" | "bottom" => {
                    side = Some(Side::Bottom);
                    break;
                }
                t if is_inner(t) => {
                    side = Some(Side::Inner);
                    break;
                }
                _ => {}
            }
        }
    }
    if side.is_none() {
        side = if has_tok(&[
            "top",
            "front",
            "toplayer",
            "topcopper",
            "topmask",
            "topsilk",
            "topsilkscreen",
            "toppaste",
            "topoverlay",
            "tstop",
            "tcream",
            "tplace",
            "tsm",
            "gtl",
            "gts",
            "gto",
            "gtp",
            "cmp",
        ]) {
            Some(Side::Top)
        } else if has_tok(&[
            "bot",
            "bottom",
            "back",
            "bottomlayer",
            "botlayer",
            "bottomcopper",
            "botcopper",
            "bottommask",
            "botmask",
            "bottomsilk",
            "botsilk",
            "bottomsilkscreen",
            "bottompaste",
            "botpaste",
            "bottomoverlay",
            "bstop",
            "bcream",
            "bplace",
            "bsm",
            "gbl",
            "gbs",
            "gbo",
            "gbp",
            "sol",
        ]) {
            Some(Side::Bottom)
        } else if tokens.iter().any(|&t| is_inner(t)) {
            Some(Side::Inner)
        } else if stem.contains("bottom")
            || stem.contains("bstop")
            || stem.contains("bcream")
            || stem.contains("back")
        {
            Some(Side::Bottom)
        } else if stem.contains("front")
            || stem.contains("tstop")
            || stem.contains("tcream")
            || (stem.contains("top") && !stem.contains("stop"))
        {
            Some(Side::Top)
        } else {
            None
        };
    }

    if has_tok(&[
        "drl", "drill", "pth", "npth", "ncdrill", "excellon", "xln", "exc",
    ]) || stem.contains("drill")
        || stem.contains("npth")
        || (stem.contains("pth") && !stem.contains("depth"))
    {
        ("Drill", [250, 251, 249])
    } else if has_tok(&[
        "edge",
        "cuts",
        "edgecuts",
        "outline",
        "profile",
        "keepout",
        "border",
        "milling",
        "cutout",
        "mech",
        "mechanical",
        "gm1",
        "gko",
        "gml",
    ]) || stem.contains("edgecuts")
        || stem.contains("outline")
        || stem.contains("profile")
        || stem.contains("keepout")
    {
        ("Board Outline", [202, 218, 234])
    } else if has_tok(&[
        "paste",
        "solderpaste",
        "tcream",
        "bcream",
        "gtp",
        "gbp",
        "crc",
        "crs",
    ]) || stem.contains("paste")
        || stem.contains("cream")
    {
        match side {
            Some(Side::Top) => ("Top Paste", [238, 122, 144]),
            Some(Side::Bottom) => ("Bottom Paste", [126, 176, 238]),
            _ => ("Solder Paste", [218, 152, 184]),
        }
    } else if has_tok(&[
        "mask",
        "soldermask",
        "tstop",
        "bstop",
        "tsm",
        "bsm",
        "gts",
        "gbs",
        "stc",
        "sts",
    ]) || stem.contains("mask")
        || stem.contains("tstop")
        || stem.contains("bstop")
    {
        match side {
            Some(Side::Top) => ("Top Mask", [139, 204, 119]),
            Some(Side::Bottom) => ("Bottom Mask", [180, 149, 223]),
            _ => ("Soldermask", [139, 204, 119]),
        }
    } else if has_tok(&[
        "silk",
        "silks",
        "silkscreen",
        "legend",
        "overlay",
        "tplace",
        "bplace",
        "gto",
        "gbo",
        "plc",
        "pls",
    ]) || stem.contains("silk")
        || stem.contains("legend")
        || stem.contains("overlay")
    {
        match side {
            Some(Side::Top) => ("Top Silk", [242, 205, 105]),
            Some(Side::Bottom) => ("Bottom Silk", [208, 224, 138]),
            _ => ("Silkscreen", [242, 205, 105]),
        }
    } else if has_tok(&[
        "cu",
        "copper",
        "gtl",
        "gbl",
        "cmp",
        "sol",
        "toplayer",
        "bottomlayer",
        "botlayer",
        "signal",
        "gnd",
        "pwr",
        "plane",
    ]) || stem.contains("copper")
    {
        match side {
            Some(Side::Top) => ("Top Copper", [245, 153, 101]),
            Some(Side::Bottom) => ("Bottom Copper", [92, 198, 221]),
            Some(Side::Inner) => ("Inner Copper", [224, 188, 92]),
            _ => ("Copper", [245, 153, 101]),
        }
    } else {
        ("Gerber Layer", [76, 209, 201])
    }
}

fn render_cam_layer(
    job: &Job,
    bytes: &[u8],
    excellon: bool,
    cancelled: &impl Fn() -> bool,
    cam_cancel: &artifacts::PreviewCancellation,
) -> Option<Content> {
    if cancelled() {
        return None;
    }
    let folder = tempfile::Builder::new()
        .prefix("studio-cam-preview-")
        .tempdir()
        .ok()?;
    std::fs::write(folder.path().join("0.cam"), bytes).ok()?;
    let inputs = serde_json::json!([{
        "path": job.path,
        "format": if excellon { "Excellon" } else { "Gerber" },
    }]);
    std::fs::write(
        folder.path().join("inputs.json"),
        serde_json::to_vec(&inputs).ok()?,
    )
    .ok()?;
    artifacts::cam_layers(folder.path(), cam_cancel).ok()?;
    if cancelled() {
        return None;
    }
    let parsed: CamPlot =
        serde_json::from_slice(&std::fs::read(folder.path().join("plots.json")).ok()?).ok()?;
    let info = parsed.layers.first()?;
    let [[l, b], [r, t]] = parsed.bounds;
    let (w, h) = (r - l, t - b);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><g transform="matrix(1 0 0 -1 {} {t})">"#,
        -l
    )
    .into_bytes();
    svg.extend_from_slice(&std::fs::read(folder.path().join("0.geometry")).ok()?);
    svg.extend_from_slice(b"</g></svg>");
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default()).ok()?;
    let max_side = f64::from(job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32);
    let scale = max_side / w.max(h);
    let pw = (w * scale).round().max(1.0) as u32;
    let ph = (h * scale).round().max(1.0) as u32;
    let mut pix = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        pw as f32 / tree.size().width(),
        ph as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut pix.as_mut());
    if cancelled() {
        return None;
    }
    let (role, fg) = cam_layer_style(info, &job.path, excellon);
    let bg = DARK_PCB_BG;
    let pixels = egui::ColorImage::new(
        [pw as usize, ph as usize],
        pix.data()
            .chunks_exact(4)
            .map(|px| {
                let a = f32::from(px[0]) / 255.0_f32;
                let inv = 1.0_f32 - a;
                Color32::from_rgb(
                    (f32::from(bg[0]) * inv + f32::from(fg[0]) * a).round() as u8,
                    (f32::from(bg[1]) * inv + f32::from(fg[1]) * a).round() as u8,
                    (f32::from(bg[2]) * inv + f32::from(fg[2]) * a).round() as u8,
                )
            })
            .collect(),
    );
    let drill_hits: usize = info.round_hits.iter().map(|(_, n)| *n).sum();
    let cam = CamMeta {
        excellon,
        function: info.function.clone(),
        role,
        negative: info.polarity == "Negative",
        tint: Color32::from_rgb(fg[0], fg[1], fg[2]),
        width_mm: w,
        height_mm: h,
        objects: info.objects,
        drill_hits,
        drill_tools: info.round_hits.len(),
    };
    let note = format!(
        "{} · Single-layer artwork in file coordinates (X right, Y up)",
        parsed.renderer
    );
    Some(Content::Image {
        pixels,
        note: Some(note),
        drawing: None,
        cam: Some(cam),
    })
}

fn studio_snapshot(job: &Job, bytes: Vec<u8>) -> ai_personas::neural::Result<Content> {
    use sha2::{Digest, Sha256};
    let directory = Arc::new(tempfile::tempdir()?);
    let name = Path::new(&job.path)
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("file"));
    let path = directory.path().join(name);
    let sha256 = hex::encode(Sha256::digest(&bytes));
    std::fs::write(&path, bytes)?;
    Ok(Content::Studio(directory, path, sha256))
}

fn render(
    job: &Job,
    bytes: Vec<u8>,
    paths: Option<&BTreeMap<PathBuf, String>>,
    cancelled: impl Fn() -> bool,
) -> ai_personas::neural::Result<Content> {
    let pdf_header = match job.kind {
        Kind::Other => ai_personas::pdf_preview::is_pdf(&bytes),
        Kind::Text | Kind::Markdown | Kind::Html | Kind::Table(_) => bytes.starts_with(b"%PDF-"),
        _ => false,
    };
    let kind = if pdf_header {
        Kind::Pdf
    } else if job.member.is_some() && matches!(job.kind, Kind::Archive) {
        Kind::Other
    } else { job.kind };
    match kind {
        Kind::Pdf => {
            let max_side = job.ctx.input(|i| i.max_texture_side);
            let (image, count) = pdf::render(&bytes, job.page, max_side, cancelled)?;
            Ok(Content::Pdf(image, count))
        }
        Kind::Vector => {
            let (drawing, tree) =
                ai_personas::vector_preview::render_with_tree(&bytes, 1.5_f32, None)
                    .map_err(ai_personas::neural::failure)?;
            let pixmap = drawing.pixels;
            let (width, height) = (pixmap.width(), pixmap.height());
            let image = image::RgbaImage::from_raw(width, height, pixmap.take())
                .ok_or_else(|| ai_personas::neural::failure("Invalid SVG raster."))?;
            let max_side = job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32;
            let image = sized_thumbnail(image, max_side);
            let pixels = egui::ColorImage::from_rgba_premultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let omitted = drawing.omitted_external_images;
            let note = (omitted > 0).then(|| {
                format!(
                    "{} omitted from this standalone drawing.",
                    counted(omitted as u64, "external image", "external images")
                )
            });
            Ok(Content::Image {
                pixels,
                note,
                drawing: straight_paths::Drawing::inspect(&tree, &bytes),
                cam: None,
            })
        }
        Kind::Raster => {
            let reader =
                || image::ImageReader::new(Cursor::new(bytes.as_slice())).with_guessed_format();
            let (w, h) = reader()?.into_dimensions()?;
            if u64::from(w) * u64::from(h) > RASTER_PIXELS {
                return Err(ai_personas::neural::failure(
                    "The image dimensions exceed the inline preview size.",
                ));
            }
            let reader = reader()?;
            let note = (reader.format() == Some(image::ImageFormat::Gif))
                .then(|| "First frame of the animation.".into());
            let max_side = job.ctx.input(|i| i.max_texture_side).clamp(1, 2048) as u32;
            let image = sized_thumbnail(reader.decode()?.to_rgba8(), max_side);
            Ok(Content::Image {
                pixels: egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                note,
                drawing: None,
                cam: None,
            })
        }
        Kind::Cam(excellon) => {
            if let Some(content) =
                render_cam_layer(job, &bytes, excellon, &cancelled, &job.cam_cancel)
            {
                return Ok(content);
            }
            if cancelled() {
                return Err(ai_personas::neural::failure("Preview cancelled."));
            }
            studio_snapshot(job, bytes)
        }
        Kind::Html => Ok(Content::Html(html::Preview::read(&bytes)?)),
        Kind::Archive => Ok(Content::Archive(archive::Listing::read(&bytes)?)),
        Kind::Table(tsv) => {
            let text = std::str::from_utf8(&bytes)?;
            let total_lines = text.lines().count();
            let meta = TextMeta {
                bytes: bytes.len(),
                total_lines,
                shown_lines: total_lines,
                truncated: false,
            };
            Ok(Content::Table(
                data_view::delimited_rows(text, tsv)?,
                meta,
            ))
        }
        Kind::Text | Kind::Markdown => {
            if matches!(kind, Kind::Markdown) {
                if let Some(doc) = issued_document::Document::read(&bytes, &job.path, paths) {
                    return Ok(Content::Document(doc));
                }
            }
            if bytes.contains(&0) {
                return Err(ai_personas::neural::failure(
                    "The file contains binary data.",
                ));
            }
            let content = std::str::from_utf8(&bytes)?;
            let total_lines = content.lines().count();
            let mut lines = 0usize;
            let mut end = content.len();
            for (count, (at, ch)) in content.char_indices().enumerate() {
                if count == TEXT_CHARS || lines == TEXT_LINES {
                    end = at;
                    break;
                }
                if ch == '\n' {
                    lines += 1;
                }
            }
            let excerpt = content[..end].trim_end_matches(['\n', '\r']);
            let truncated = end < content.len();
            let shown_lines = excerpt.lines().count();
            Ok(Content::Text(
                excerpt.into(),
                TextMeta {
                    bytes: bytes.len(),
                    total_lines,
                    shown_lines,
                    truncated,
                },
            ))
        }
        Kind::Other => studio_snapshot(job, bytes),
    }
}

fn sized_thumbnail(image: image::RgbaImage, maximum: u32) -> image::RgbaImage {
    let (w, h) = image.dimensions();
    let longest = w.max(h);
    if longest <= maximum {
        return image;
    }
    let length = |n| ((u64::from(n) * u64::from(maximum)) / u64::from(longest)).max(1) as u32;
    image::imageops::thumbnail(&image, length(w), length(h))
}
