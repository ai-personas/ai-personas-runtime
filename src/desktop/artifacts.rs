//! Produced-file browser, with decoding isolated from the foreground UI.
use super::{data_view, design, document, mesh, theme};
use super::page_view::{self, Orientation};
use eframe::{egui, glow};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
};

#[path = "artifact_load.rs"]
mod loader;
#[path = "artifact_input.rs"]
mod input;
#[path = "byte_view.rs"]
mod byte_view;
#[path = "file_formats.rs"]
mod formats;
#[path = "office_view.rs"]
mod office;
#[path = "logic_trace.rs"]
mod logic_trace;
#[path = "sound_view.rs"]
mod sound;
#[path = "stitch_view.rs"]
mod stitch;
#[path = "image_sequence.rs"]
mod sequence;
#[path = "sqlite_view.rs"]
mod database;
#[path = "drawing_layers.rs"]
mod drawing_layers;
#[path = "native_preview.rs"]
mod native_preview;
#[path = "viewed_member.rs"]
mod viewed_member;
pub(super) use viewed_member::{MemberTarget, ViewedMember};
pub(super) use loader::read_file;
pub(super) use native_preview::{cam_layers, Cancellation as PreviewCancellation};

#[derive(Clone)]
enum Source {
    File(PathBuf),
    Snapshot {
        path: PathBuf,
        sha256: String,
        _directory: Arc<tempfile::TempDir>,
    },
    Member {
        container: Arc<Source>,
        format: ArchiveFormat,
        index: usize,
        name: String,
    },
}
struct Entry {
    path: PathBuf,
    size: u64,
    source: Source,
    details: Option<String>,
    citation_message: Option<String>,
}
struct Catalog {
    files: Vec<Entry>,
    note: String,
}
#[derive(Clone, Copy)]
enum ArchiveFormat { Zip, Tar, System }
#[derive(serde::Deserialize)]
struct ArchiveEntry {
    index: usize,
    name: String,
    size: u64,
    note: Option<String>,
}
static LOCAL_MARKDOWN_IMAGES_CACHED: AtomicBool = AtomicBool::new(false);

struct SupportRoute {
    label: &'static str,
    extensions: String,
    availability: Result<(), String>,
}

fn support_routes() -> &'static [SupportRoute] {
    static ROUTES: OnceLock<Vec<SupportRoute>> = OnceLock::new();
    ROUTES.get_or_init(|| {
        native_preview::ROUTES
            .iter()
            .map(|route| SupportRoute {
                label: route.label,
                extensions: route.extensions.join(", "),
                availability: route.availability(),
            })
            .collect()
    })
}

enum Body {
    Image(egui::ColorImage, String),
    UploadedImage(String),
    Animation(sequence::Sequence),
    Text(String, bool),
    Html(super::html_view::Document),
    Parameters(serde_json::Value, String, Vec<data_view::Dataset>),
    Table(Vec<Vec<String>>, String),
    Mesh(Arc<mesh::Mesh>),
    Archive(ArchiveFormat, Vec<ArchiveEntry>),
    Native(Arc<native_preview::Document>),
    Wasm(ai_personas::computation::ModuleInterface, usize),
    Bytes(byte_view::Page),
    Book(office::Book),
    Database(database::Page),
    Wave(sound::Wave),
    Score(sound::Score),
    Logic(logic_trace::Trace),
    Stitches(stitch::Plan),
}
struct Decoded {
    body: Body,
    note: String,
}
enum Request {
    Scan(u64, PathBuf, bool),
    Recorded(u64, super::helpers::ResultFiles),
    Load(u64, Source, Arc<native_preview::Cancellation>),
    Bytes(u64, Source, Arc<native_preview::Cancellation>),
    BytePage(u64, Arc<std::fs::File>, u64),
    Database(u64, Arc<database::Database>, usize, usize),
    NativePage(u64, Arc<native_preview::Document>, usize, Arc<native_preview::Cancellation>),
}
enum Response {
    Catalog(u64, Result<Catalog, String>),
    Preview(u64, Result<Decoded, String>),
    NativePage(u64, Result<Decoded, String>),
    BytePage(u64, Result<byte_view::Page, String>),
}
enum OpenWith { Default, Choose, Player }
enum ExternalEvent {
    Opened(u64, Result<Option<tempfile::TempDir>, String>),
    Failed(u64, String),
}

pub struct Viewer {
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Response>,
    serial: u64,
    cancel: Arc<native_preview::Cancellation>,
    native_page: usize,
    page_jump: String,
    orientation: Orientation,
    native_info: String,
    drawing_layers: drawing_layers::View,
    context: String,
    recorded: bool,
    recorded_revision: String,
    initialized: bool,
    loading: bool,
    cancelled: bool,
    catalog: Catalog,
    folder: PathBuf,
    filter: String,
    kind: usize,
    show_hidden: bool,
    selected: Option<PathBuf>,
    source: Option<Source>,
    trail: Vec<(Source, super::folder_nav::Folders, String)>,
    decoded: Option<Decoded>,
    native_document: Option<Arc<native_preview::Document>>,
    texture: Option<egui::TextureHandle>,
    animation: sequence::Player,
    show_stitch_travel: bool,
    image_zoom: f32,
    image_pan: egui::Vec2,
    white_paper: bool,
    source_text: bool,
    code_wrap: bool,
    text_page: usize,
    data_mode: usize,
    dataset: usize,
    office: office::View,
    logic: logic_trace::View,
    citation_filter: Option<String>,
    citation_request: Option<String>,
    archive_filter: String,
    archive_folders: super::folder_nav::Folders,
    details: Option<String>,
    error: Option<String>,
    model: mesh::Viewport,
    table: data_view::TableView,
    external_tx: mpsc::Sender<ExternalEvent>,
    external_rx: mpsc::Receiver<ExternalEvent>,
    external_serial: u64,
    external_pending: Option<u64>,
    external_files: Vec<tempfile::TempDir>,
    external_error: Option<String>,
}
impl Viewer {
    pub fn new(ctx: &egui::Context, gl: Option<&Arc<glow::Context>>) -> Self {
        let (tx, requests) = mpsc::channel();
        let (external_tx, external_rx) = mpsc::channel();
        let (responses, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(mut request) = requests.recv() {
                // Only the latest queued selection needs decoding. Running
                // work can finish, but its generation cannot replace a newer view.
                while let Ok(next) = requests.try_recv() {
                    request = next;
                }
                let response = match request {
                    Request::Scan(id, root, hidden) => {
                        Response::Catalog(id, loader::scan(&root, hidden))
                    }
                    Request::Recorded(id, source) => Response::Catalog(id, loader::recorded(source)),
                    Request::Load(id, source, cancel) => Response::Preview(id, loader::decode(&source, &cancel)),
                    Request::Bytes(id, source, cancel) => Response::Preview(id, loader::raw(&source, &cancel)),
                    Request::Database(id, db, table, page) => Response::Preview(id, database::Page::read(db, table, page)
                        .map(|page| Decoded { body: Body::Database(page), note: String::new() })),
                    Request::BytePage(id, file, page) => Response::BytePage(id, byte_view::Page::read(file, page)),
                    Request::NativePage(id, document, page, cancel) => Response::NativePage(id, native_preview::page(&document, page, &cancel)),
                };
                if responses.send(response).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            tx,
            rx,
            serial: 0,
            cancel: Arc::new(native_preview::Cancellation::default()),
            native_page: 0,
            page_jump: String::new(),
            orientation: Orientation::Original,
            native_info: String::new(),
            drawing_layers: Default::default(),
            context: String::new(),
            recorded: true,
            recorded_revision: String::new(),
            initialized: false,
            loading: false,
            cancelled: false,
            catalog: Catalog {
                files: Vec::new(),
                note: String::new(),
            },
            folder: PathBuf::new(),
            filter: String::new(),
            kind: 0,
            show_hidden: false,
            selected: None,
            source: None,
            trail: Vec::new(),
            decoded: None,
            native_document: None,
            texture: None,
            animation: Default::default(),
            show_stitch_travel: false,
            image_zoom: 1.0_f32,
            image_pan: egui::Vec2::ZERO,
            white_paper: true,
            source_text: false,
            code_wrap: false,
            text_page: 0,
            data_mode: 0,
            dataset: 0,
            office: office::View::default(),
            logic: Default::default(),
            citation_filter: None,
            citation_request: None,
            archive_filter: String::new(),
            archive_folders: Default::default(),
            details: None,
            error: None,
            model: mesh::Viewport::new(gl),
            table: data_view::TableView::default(),
            external_tx,
            external_rx,
            external_serial: 0,
            external_pending: None,
            external_files: vec![],
            external_error: None,
        }
    }
    pub fn destroy(&mut self) {
        self.cancel.cancel();
        self.model.destroy();
    }
    /// Open an exact retained artifact supplied by the indexed workspace's
    /// read worker. The existing decoder and native renderers stay off the UI
    /// thread; Snapshot checks the retained digest again before rendering.
    pub(super) fn open_snapshot(&mut self, directory: Arc<tempfile::TempDir>, path: PathBuf, sha256: String, member: Option<MemberTarget>) -> Result<(), String> {
        self.trail.clear();
        self.details = None;
        let source = Source::Snapshot { path, sha256, _directory: directory };
        if let Some(member) = member {
            match member.resolve(source, |parent, name| {
                let directory = ai_personas::library_folders::split(name).0.to_owned();
                self.trail.push((parent.clone(), super::folder_nav::Folders { directory }, String::new()));
            }) {
                Ok(source) => self.load(source),
                Err(error) => { self.clear_selection(); return Err(error); }
            }
        } else { self.load(source); }
        Ok(())
    }
    pub(super) fn inside_archive(&self) -> bool {
        matches!(self.source, Some(Source::Member { .. }))
    }
    pub fn open_file(&mut self, path: PathBuf) {
        self.trail.clear();
        self.details = None;
        self.load(Source::File(path));
    }
    pub fn clear_selection(&mut self) {
        self.serial += 1;
        self.reset_preview();
        self.source = None;
        self.trail.clear();
        self.loading = false;
    }
    pub fn preview_ui(&mut self, ui: &mut egui::Ui) {
        self.poll(ui.ctx());
        self.preview(ui, true);
    }
    pub fn embedded_ui(&mut self, ui: &mut egui::Ui) {
        self.poll(ui.ctx());
        self.preview(ui, false);
    }
    pub(super) fn preview_kind_label(&self) -> &str {
        self.preview_kind()
    }
    pub(super) fn current_source_name(&self) -> Option<String> {
        self.source.as_ref().map(|s| s.name())
    }
    pub(super) fn can_open_external(&self) -> bool {
        self.source.is_some() && self.external_pending.is_none()
    }
    pub(super) fn open_current_external(&mut self, ctx: &egui::Context, choose: bool) {
        if self.external_pending.is_none() {
            if let Some(source) = self.source.clone() {
                self.open_external(ctx, source, choose);
            }
        }
    }
    pub(super) fn reload_current(&mut self) {
        if let Some(source) = self.source.clone() {
            self.load(source);
        }
    }
    pub(super) fn inspect_current_bytes(&mut self) {
        if let Some(source) = self.source.clone() {
            self.open_bytes(source);
        }
    }
    pub fn workspace_mode(&mut self) {
        if self.recorded {
            self.recorded = false;
            self.initialized = false;
        }
    }
    pub fn focus_citation(&mut self, message: String) {
        self.recorded = true;
        self.initialized = false;
        self.filter.clear();
        self.kind = 0;
        self.citation_request = Some(message);
    }
    pub fn deactivate(&mut self, ctx: &egui::Context) {
        if self.initialized {
            self.serial += 1;
            self.initialized = false;
            self.loading = false;
            self.catalog.files.clear();
            self.catalog.note.clear();
            self.selected = None;
            self.source = None;
            self.trail.clear();
            self.details = None;
            self.citation_filter = None;
            self.reset_preview();
        }
        // Drop late snapshots from a closed view; they must not retain exports
        // or replace a newer selection when the file panel is opened again.
        self.poll(ctx);
    }
    fn reset_preview(&mut self) {
        self.cancel.cancel();
        self.cancel = Arc::new(native_preview::Cancellation::default());
        self.native_page = 0;
        self.page_jump.clear();
        self.orientation = Orientation::Original;
        self.drawing_layers = Default::default();
        self.native_info.clear();
        self.decoded = None;
        self.native_document = None;
        self.texture = None;
        self.error = None;
        self.animation = Default::default();
        self.show_stitch_travel = false;
        self.image_zoom = 1.0_f32;
        self.image_pan = egui::Vec2::ZERO;
        self.source_text = false;
        self.code_wrap = false;
        self.text_page = 0;
        self.data_mode = 0;
        self.dataset = 0;
        self.office = office::View::default();
        self.logic = Default::default();
        self.cancelled = false;
        self.archive_filter.clear();
        self.archive_folders.directory.clear();
        self.model.reset();
        self.table = data_view::TableView::default();
    }
    fn load(&mut self, source: Source) {
        self.reset_preview();
        self.serial += 1;
        self.loading = true;
        self.source = Some(source.clone());
        if self.tx.send(Request::Load(self.serial, source, self.cancel.clone())).is_err() {
            self.loading = false;
            self.error = Some("The preview worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn open_bytes(&mut self, source: Source) {
        self.reset_preview();
        self.serial += 1;
        self.loading = true;
        if self.tx.send(Request::Bytes(self.serial, source, self.cancel.clone())).is_err() {
            self.loading = false;
            self.error = Some("The file reader is unavailable.".into());
        }
    }
    fn native_document(&self) -> Option<Arc<native_preview::Document>> {
        self.native_document.clone()
    }
    fn load_native_page(&mut self, document: Arc<native_preview::Document>, page: usize) {
        self.cancel.cancel();
        self.cancel = Arc::new(native_preview::Cancellation::default());
        self.serial += 1;
        self.native_page = page;
        self.loading = true;
        self.cancelled = false;
        self.error = None;
        self.texture = None;
        self.native_info.clear();
        self.image_zoom = 1.0_f32;
        self.image_pan = egui::Vec2::ZERO;
        if self.tx.send(Request::NativePage(self.serial, document, page, self.cancel.clone())).is_err() {
            self.loading = false;
            self.error = Some("The preview worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn scan(&mut self, root: &Path, recorded: Option<&super::helpers::ResultFiles>) {
        self.serial += 1;
        self.loading = true;
        self.initialized = true;
        self.catalog.files.clear();
        self.catalog.note.clear();
        self.folder.clear();
        self.selected = None;
        self.source = None;
        self.trail.clear();
        self.details = None;
        self.reset_preview();
        let request = if self.recorded {
            let Some(source) = recorded else {
                self.loading = false;
                self.error = Some("Recorded files are unavailable until the task records load.".into());
                return;
            };
            self.recorded_revision = source.revision.clone();
            Request::Recorded(self.serial, source.clone())
        } else {
            Request::Scan(self.serial, root.into(), self.show_hidden)
        };
        if self.tx.send(request).is_err() {
            self.loading = false;
            self.error = Some("The file worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(result) = self.external_rx.try_recv() {
            match result {
                ExternalEvent::Opened(id, result) => {
                    if self.external_pending == Some(id) {
                        self.external_pending = None;
                    }
                    match result {
                        Ok(Some(dir)) => self.external_files.push(dir),
                        Ok(None) => {}
                        Err(error) if id == self.external_serial => self.external_error = Some(error),
                        Err(_) => {}
                    }
                }
                ExternalEvent::Failed(id, error) if id == self.external_serial => {
                    self.external_error = Some(error);
                }
                ExternalEvent::Failed(_, _) => {}
            }
        }
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Response::Catalog(id, result) if id == self.serial => {
                    self.loading = false;
                    match result {
                        Ok(c) => self.catalog = c,
                        Err(e) => self.error = Some(e),
                    }
                }
                Response::Preview(id, result) if id == self.serial => {
                    self.loading = false;
                    match result {
                        Ok(Decoded { body, note }) => {
                            if let Body::Parameters(_, _, datasets) = &body {
                                self.table = data_view::TableView::with_header(datasets.first().and_then(|d| d.header));
                            }
                            if let Body::Bytes(page) = &body { self.source_text = page.prefer_text; }
                            if matches!(&body, Body::Database(_)) {
                                self.table = data_view::TableView::with_header(Some(true));
                            }
                            // Only workspace Markdown renders local `file://` images via egui's
                            // global image cache; drop stale cached bytes before re-rendering it.
                            if matches!(&body, Body::Text(_, true))
                                && matches!(&self.source, Some(Source::File(_)))
                                && LOCAL_MARKDOWN_IMAGES_CACHED.swap(false, Ordering::AcqRel)
                            {
                                ctx.forget_all_images();
                            }
                            let body = match body {
                                Body::Image(image, info) => {
                                    self.texture = Some(ctx.load_texture("artifact-preview", image, egui::TextureOptions::LINEAR));
                                    Body::UploadedImage(info)
                                }
                                other => other,
                            };
                            self.native_document = match &body { Body::Native(document) => Some(document.clone()), _ => None };
                            self.decoded = Some(Decoded { body, note });
                            if let Some(document) = self.native_document() {
                                self.white_paper = document.white_background;
                                self.load_native_page(document, 0);
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Response::BytePage(id, result) if id == self.serial => {
                    self.loading = false;
                    match (result, &mut self.decoded) {
                        (Ok(page), Some(view)) => view.body = Body::Bytes(page),
                        (Err(reason), _) => self.error = Some(reason),
                        _ => {}
                    }
                }
                Response::NativePage(id, result) if id == self.serial => {
                    self.loading = false;
                    match result {
                        Ok(Decoded { body, note }) => {
                            let body = match body {
                                Body::Image(image, info) => {
                                    let sampling = if self.native_document.as_ref().is_some_and(|doc| doc.pdf_count().is_some()) {
                                        page_view::SAMPLING
                                    } else { egui::TextureOptions::LINEAR };
                                    self.texture = Some(ctx.load_texture("native-page", image, sampling));
                                    self.native_info = info.clone();
                                    Body::UploadedImage(info)
                                }
                                other => {
                                    self.texture = None;
                                    self.model.reset();
                                    if let Body::Parameters(_, _, datasets) = &other {
                                        self.table = data_view::TableView::with_header(datasets.first().and_then(|d| d.header));
                                    }
                                    other
                                }
                            };
                            self.decoded = Some(Decoded { body, note });
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                _ => {}
            }
        }
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        root: &Path,
        context: &str,
        recorded: Option<&super::helpers::ResultFiles>,
    ) {
        self.poll(ui.ctx());
        if self.context != context {
            self.context = context.into();
            self.initialized = false;
            self.filter.clear();
            self.kind = 0;
            self.citation_filter = None;
        }
        if let Some(message) = self.citation_request.take() {
            self.citation_filter = Some(message);
        }
        if self.recorded && !self.cancelled && recorded.is_some_and(|source| source.revision != self.recorded_revision) {
            self.initialized = false;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open local file…").clicked() { super::file_desk::request(ui.ctx(), true); }
            ui.menu_button("Viewer support", |ui| {
                ui.label("Built-in views include images and animation, documents and code, workbook sheets, JSON, CSV, SQLite tables, 3D geometry, WAV, MIDI and ZIP.");
                ui.label("Any readable file can be inspected in pages of hexadecimal bytes or text.");
                ui.label("TAR packages use Python 3. Additional archive formats use the system libarchive library.");
                ui.separator();
                for route in support_routes() {
                    ui.strong(route.label);
                    ui.weak(route.extensions.as_str());
                    match &route.availability {
                        Ok(()) => { ui.label("Executable found; rendering is checked when the file opens."); }
                        Err(reason) => { ui.label(reason.as_str()); }
                    }
                }
                ui.weak("Every regular file can be inspected as paged bytes. Use Actions to open the original in another application.");
            });
            let changed = ui
                .selectable_value(&mut self.recorded, false, "Workspace files")
                .changed()
                | ui.selectable_value(&mut self.recorded, true, "Recorded files")
                    .changed();
            if changed {
                self.filter.clear();
                self.kind = 0;
                self.citation_filter = None;
            }
            if changed
                || theme::icon_button(ui, theme::Icon::Refresh, "Refresh file list").clicked()
            {
                self.initialized = false;
            }
            if self.loading && self.source.is_none() {
                ui.weak("Preparing file list…");
            } else if self.error.is_none() && !self.cancelled {
                let n = self.catalog.files.len();
                ui.weak(format!("{n} {}", if n == 1 { "file" } else { "files" }));
            }
            if !self.recorded
                && ui
                    .checkbox(&mut self.show_hidden, "Include hidden & cache files")
                    .changed()
            {
                self.initialized = false;
            }
        });
        if let Some(message) = self.citation_filter.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Exported citations from message {message}"));
                if ui.small_button("Show all recorded files").clicked() {
                    self.citation_filter = None;
                }
            });
        }
        if !self.initialized {
            if LOCAL_MARKDOWN_IMAGES_CACHED.swap(false, Ordering::AcqRel) {
                ui.ctx().forget_all_images();
            }
            self.scan(root, recorded);
        }
        ui.add(egui::Label::new(egui::RichText::new(&self.catalog.note).small().weak()).truncate())
            .on_hover_text(if self.recorded {
                self.catalog.note.clone()
            } else {
                format!("{}\n{}", root.display(), self.catalog.note)
            });
        ui.separator();
        let mut open = None;
        egui::SidePanel::left("produced-file-browser").default_width(205.0_f32).width_range(155.0_f32..=350.0_f32).frame(egui::Frame::new().inner_margin(6).fill(theme::palette(ui).panel)).show_inside(ui,|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Find files…").desired_width(f32::INFINITY));
            let kinds=["All formats","Images & drawings","3D geometry","Documents & code","Data & parameters","Packages","Other formats","Electronics","Audio & video"];
            egui::ComboBox::from_id_salt("artifact-kind").selected_text(kinds[self.kind]).width(ui.available_width()).show_ui(ui,|ui|{for (i,name) in kinds.iter().enumerate(){ui.selectable_value(&mut self.kind,i,*name);}});
            ui.horizontal(|ui|{
                if ui.add_enabled(!self.folder.as_os_str().is_empty(),egui::Button::new("Up")).clicked(){self.folder.pop();}
                if ui.button("Root").clicked(){self.folder.clear();self.filter.clear();self.kind=0;}
                ui.add(egui::Label::new(self.folder.file_name().map(|n|n.to_string_lossy()).unwrap_or("Files".into())).truncate()).on_hover_text(self.folder.display().to_string());
            });
            ui.separator();
            let filtered=!self.filter.trim().is_empty() || self.kind!=0;
            let query=self.filter.to_lowercase();
            let mut folders=BTreeSet::new();
            let mut entries=Vec::new();
            for (i,entry) in self.catalog.files.iter().enumerate() {
                if self.citation_filter.as_ref().is_some_and(|id| entry.citation_message.as_ref() != Some(id)) { continue; }
                if filtered {
                    if entry.path.to_string_lossy().to_lowercase().contains(&query) && (self.kind==0 || category(&entry.path)==self.kind) {entries.push(i);}
                } else if let Ok(relative)=entry.path.strip_prefix(&self.folder) {
                    let mut parts=relative.components();let first=parts.next();
                    if parts.next().is_some(){if let Some(c)=first{folders.insert(self.folder.join(c));}}
                    else {entries.push(i);}
                }
            }
            egui::ScrollArea::vertical().id_salt("artifact-list").show(ui,|ui|{
                if folders.is_empty() && entries.is_empty() && !self.catalog.files.is_empty() { ui.weak("No files match the current search, format, and citation filters."); }
                for folder in folders {
                    ui.horizontal(|ui|{
                        theme::glyph(ui,theme::Icon::Folder,theme::ACCENT);
                        let name=folder.file_name().unwrap_or_default().to_string_lossy();
                        if ui.add_sized([ui.available_width(), 22.0_f32], egui::Button::new(name).right_text("").frame(false).truncate()).clicked(){self.folder=folder;}
                    });
                }
                for index in entries {
                    let e=&self.catalog.files[index];
                    let label=e.path.file_name().unwrap_or_default().to_string_lossy();
                    let selected=self.selected.as_ref()==Some(&e.path);
                    let response=ui.add_sized([ui.available_width(), 23.0_f32], egui::Button::new(label).right_text(egui::RichText::new(size_label(e.size)).small().weak()).selected(selected).frame(selected).truncate());
                    if response.on_hover_text(format!("{}\n{}",e.path.display(),size_label(e.size))).clicked(){open=Some(index);}
                }
                if self.catalog.files.is_empty() && !self.loading && self.error.is_none() && !self.cancelled {ui.weak(if self.recorded{"No delivered or cited files yet. Check Workspace files for other produced work."}else{"No visible files in the working folder."});}
            });
        });
        if let Some(index) = open {
            let entry = &self.catalog.files[index];
            self.selected = Some(entry.path.clone());
            self.details = entry.details.clone();
            let source = entry.source.clone();
            self.trail.clear();
            self.load(source);
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .inner_margin(8)
                    .fill(theme::palette(ui).canvas),
            )
            .show_inside(ui, |ui| self.preview(ui, true));
    }
    fn preview_kind(&self) -> &str {
        if let Some(doc) = &self.native_document {
            return doc.kind;
        }
        match self.decoded.as_ref().map(|d| &d.body) {
            Some(Body::Animation(_)) => "Animated image",
            Some(Body::Image(..) | Body::UploadedImage(_)) => "Image",
            Some(Body::Text(_, true)) => "Markdown document",
            Some(Body::Html(_)) => "HTML document",
            Some(Body::Text(..)) => "Source text",
            Some(Body::Parameters(..)) => "Structured data",
            Some(Body::Table(..)) => "Data table",
            Some(Body::Mesh(_)) => "3D model",
            Some(Body::Archive(..)) => "Archive",
            Some(Body::Wasm(..)) => "WebAssembly interface",
            Some(Body::Database(_)) => "SQLite database",
            Some(Body::Bytes(_)) => "Byte inspector",
            Some(Body::Book(book)) => book.kind,
            Some(Body::Wave(_)) => "Audio waveform",
            Some(Body::Logic(_)) => "Digital logic trace",
            Some(Body::Score(_)) => "MIDI piano roll",
            Some(Body::Stitches(_)) => "Tajima stitch plan",
            _ => "File preview",
        }
    }

    fn preview(&mut self, ui: &mut egui::Ui, show_header: bool) {
        let mut back = false;
        let mut external = None;
        let mut reload = false;
        let mut bytes = false;
        if !self.trail.is_empty() {
            if !show_header {
                if let Some(Source::Member { name, .. }) = &self.source {
                    ui.add(egui::Label::new(egui::RichText::new(name).strong()).wrap());
                }
            }
            back = ui.button("←  Back to archive").clicked();
            ui.add_space(4.0_f32);
        }
        if show_header {
            ui.horizontal(|ui| {
                if let Some(source) = &self.source {
                    let p = theme::palette(ui);
                    let name = source.name();
                    let (stamp, _) = ui.allocate_exact_size(egui::vec2(39.0_f32, 43.0_f32), egui::Sense::hover());
                    design::file_stamp(ui, stamp, &extension(Path::new(&name)));
                    let available = (ui.available_width() - 82.0_f32).max(18.0_f32);
                    ui.allocate_ui_with_layout(egui::vec2(available, 43.0_f32), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_min_width(available);
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        ui.label(design::caption(self.preview_kind(), p.muted));
                        let title_text = if is_display_safe(&name) {
                            design::display(&name, 27.0_f32)
                        } else {
                            egui::RichText::new(&name).size(20.0_f32).strong()
                        };
                        ui.add(egui::Label::new(title_text).truncate())
                            .on_hover_text(source.label());
                    });
                    ui.menu_button("Actions", |ui| {
                        if ui.button("Reload preview").clicked() {
                            reload = true;
                            ui.close();
                        }
                        if ui.button("Inspect bytes").clicked() {
                            bytes = true;
                            ui.close();
                        }
                        if ui.button("Copy file location").clicked() {
                            ui.ctx().copy_text(source.label());
                            ui.close();
                        }
                        if ui.add_enabled(self.external_pending.is_none(), egui::Button::new("Open in external application")).clicked() {
                            external = Some((source.clone(), false));
                            ui.close();
                        }
                        if ui.add_enabled(self.external_pending.is_none(), egui::Button::new("Open with…")).clicked() {
                            external = Some((source.clone(), true));
                            ui.close();
                        }
                        if let Source::File(path) = source {
                            if ui.add_enabled(self.external_pending.is_none(), egui::Button::new("Open containing folder")).clicked() {
                                if let Some(parent) = path.parent() {
                                    external = Some((Source::File(parent.into()), false));
                                }
                                ui.close();
                            }
                        }
                    });
                }
            });
            if self.source.is_some() { ui.add_space(6.0_f32); }
        }
        if self.source.as_ref().is_some_and(|s| category(Path::new(&s.name())) == 8)
            || self.native_document.as_ref().is_some_and(|d| d.media) || matches!(self.decoded.as_ref().map(|d|&d.body), Some(Body::Wave(_))) {
            if ui.add_enabled(self.external_pending.is_none(), egui::Button::new("Play in media player")).clicked() {
                if let Some(source) = self.source.clone() {
                    let how = if matches!(self.decoded.as_ref().map(|d| &d.body), Some(Body::Score(_))) { OpenWith::Default } else { OpenWith::Player };
                    self.open_in(ui.ctx(), source, how);
                }
            }
        }
        if bytes {
            if let Some(source) = self.source.clone() { self.open_bytes(source); }
        }
        if reload {
            if let Some(source) = self.source.clone() {
                self.load(source);
            }
        }
        if let Some((source, choose)) = external.take() {
            self.open_external(ui.ctx(), source, choose);
        }
        if self.external_pending.is_some() {
            ui.weak("Opening externally or waiting for application selection…");
        }
        if let Some(error) = self.external_error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(theme::palette(ui).ink(theme::ACCENT), error);
                if ui.small_button("Dismiss").clicked() {
                    self.external_error = None;
                }
            });
        }
        if back {
            if let Some((source, folders, filter)) = self.trail.pop() {
                self.load(source);
                self.archive_folders = folders;
                self.archive_filter = filter;
            }
            return;
        }
        if let Some(details) = &self.details {
            ui.collapsing("Source & qualifications", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(170.0_f32)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(details).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    });
            });
        }
        if let Some(document) = self.native_document() {
            let mut page = self.native_page;
            ui.horizontal_wrapped(|ui| {
                if let Some(count) = document.pdf_count() {
                    let mut number = page + 1;
                    ui.push_id(("page-reader", self.serial), |ui| {
                        page_view::navigation(ui, &mut number, Some(count), &mut self.page_jump);
                        if self.orientation.control(ui) { self.image_pan = egui::Vec2::ZERO; }
                    });
                    page = number - 1;
                } else if document.layers.is_some() {
                    ui.selectable_value(&mut self.drawing_layers.open, false, "Drawing");
                    ui.selectable_value(&mut self.drawing_layers.open, true, "Layer register");
                } else if document.labels.len() > 1 {
                    if ui.add_enabled(page > 0, egui::Button::new("Previous")).clicked() { page -= 1; }
                    egui::ComboBox::from_id_salt("native-preview-page")
                        .selected_text(&document.labels[page])
                        .show_ui(ui, |ui| {
                            for (index, label) in document.labels.iter().enumerate() {
                                ui.selectable_value(&mut page, index, label);
                            }
                        });
                    if ui.add_enabled(page + 1 < document.labels.len(), egui::Button::new("Next")).clicked() { page += 1; }
                    ui.weak(format!("{} / {}", page + 1, document.labels.len()));
                } else {
                    ui.weak(&document.labels[0]);
                }
                ui.menu_button("Rendering details", |ui| {
                    ui.set_max_width(440.0_f32);
                    ui.add(egui::Label::new(&document.summary).wrap());
                    if !document.diagnostics.trim().is_empty() {
                        ui.separator();
                        egui::ScrollArea::vertical().max_height(150.0_f32).show(ui, |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&document.diagnostics).monospace()).wrap().selectable(true));
                        });
                    }
                });
            });
            if let Some(register) = document.layers.as_ref().filter(|_| self.drawing_layers.open) {
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("drawing-register", self.serial)).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if let Some(source) = &self.source {
                        self.drawing_layers.show(ui, register, &source.name());
                    }
                });
                return;
            }
            if page != self.native_page { self.load_native_page(document, page); }
        }
        if self.loading {
            ui.horizontal_wrapped(|ui| {
                ui.label(if self.source.is_some() {
                    "Preparing preview…"
                } else if self.recorded {
                    "Preparing recorded file list…"
                } else {
                    "Reading workspace file list…"
                });
                if ui.button("Cancel loading")
                    .on_hover_text("Stop an owned native converter and dismiss this request. Other decoding may finish, but its result will not open.")
                    .clicked()
                {
                    self.cancel.cancel();
                    self.serial += 1;
                    self.loading = false;
                    self.cancelled = true;
                }
            });
            return;
        }
        if self.error.is_some() || self.cancelled {
            if let Some(error) = &self.error {
                ui.colored_label(theme::palette(ui).ink(theme::ACCENT), error);
            } else {
                ui.label("Preview request cancelled.");
            }
            if self.source.is_some() && ui.button("Inspect bytes").clicked() {
                self.open_bytes(self.source.clone().unwrap());
                return;
            }
            if ui.button("Retry").clicked() {
                if let Some(document) = self.native_document() {
                    self.load_native_page(document, self.native_page);
                } else if let Some(source) = self.source.clone() {
                    self.load(source);
                } else {
                    self.initialized = false;
                }
            }
            return;
        }
        let Some(decoded) = &self.decoded else {
            let dark = ui.visuals().dark_mode;
            let p = theme::palette(ui);
            ui.add_space(24.0_f32);
            let card = egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(20, 18))
                .show(ui, |ui| {
                    ui.set_max_width(540.0_f32);
                    ui.label(design::caption("Universal Inspector", p.accent));
                    ui.add_space(2.0_f32);
                    ui.label(design::display("Preview produced files", 28.0_f32));
                    ui.add_space(4.0_f32);
                    ui.label(
                        egui::RichText::new(
                            "Select an image, drawing, BOM table, code module, document, 3D model, or archive.",
                        )
                        .color(p.muted),
                    );
                    ui.add_space(10.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        for tag in [
                            "CSV / BOM",
                            "CODE / JSON",
                            "SVG / PNG",
                            "GERBER / CAD",
                            "MARKDOWN",
                            "PDF",
                            "3D MESH",
                            "ARCHIVES",
                        ] {
                            viewer_pill(ui, tag, p.muted, p);
                        }
                    });
                });
            design::specimen_card_chrome(
                ui.painter(),
                card.response.rect,
                8.0_f32,
                Some(p.accent),
                p,
                dark,
            );
            return;
        };
        if self.native_document.is_none() && !decoded.note.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&decoded.note)
                        .small()
                        .color(theme::palette(ui).ink(theme::ACCENT)),
                )
                .wrap(),
            );
        }
        ui.separator();
        let mut archive_entry = None;
        match &decoded.body {
            Body::Animation(sequence) => sequence.ui(ui, &mut self.animation, &mut self.texture, &mut self.image_zoom, &mut self.image_pan, &mut self.white_paper),
            Body::Image(_, info) | Body::UploadedImage(info) => image_preview(ui, self.texture.as_ref(), &mut self.image_zoom, &mut self.image_pan, &mut self.white_paper, info, self.orientation),
            Body::Native(_) => image_preview(ui, self.texture.as_ref(), &mut self.image_zoom, &mut self.image_pan, &mut self.white_paper, &self.native_info, self.orientation),
            Body::Mesh(mesh) => self.model.ui(ui, mesh),
            Body::Wasm(module, size) => {
                ui.heading("WebAssembly module");
                ui.small(format!(
                    "{size} {} · Static interface",
                    if *size == 1 { "byte" } else { "bytes" }
                ));
                if module.compute_exports && module.imports.is_empty() {
                    ui.label("Declares the compute.wasm.v1 interface");
                }
                egui::ScrollArea::vertical().id_salt("module-interface").show(ui, |ui| {
                    for (heading, entries) in [("Exports", &module.exports),("Imports", &module.imports)] {
                        ui.add_space(8.0_f32);
                        ui.strong(format!("{heading} · {}",entries.len()));
                        ui.separator();
                        for (name, kind) in entries {
                            ui.horizontal_wrapped(|ui| {ui.monospace(name);ui.weak(kind);});
                        }
                    }
                });
            }
            Body::Html(document) => document.show(ui, &mut self.source_text, &mut self.text_page),
            Body::Text(text, markdown) => {
                let dark = ui.visuals().dark_mode;
                let p = theme::palette(ui);
                let paged = text.len() > 64 * 1024;
                let language = self
                    .source
                    .as_ref()
                    .map(|s| extension(Path::new(&s.name())))
                    .unwrap_or_default();
                let lang_badge = if *markdown {
                    "MARKDOWN".to_owned()
                } else {
                    document::language_label(&language)
                };
                let total_lines = text
                    .strip_suffix('\n')
                    .unwrap_or(text)
                    .split('\n')
                    .count()
                    .max(1);
                let show_code = !*markdown || self.source_text;
                viewer_toolbar(ui, |ui| {
                    if *markdown {
                        ui.selectable_value(
                            &mut self.source_text,
                            false,
                            if paged { "Rendered excerpt" } else { "Document" },
                        );
                        ui.selectable_value(&mut self.source_text, true, "Source");
                        ui.separator();
                    }
                    viewer_pill(ui, &lang_badge, p.accent, p);
                    viewer_pill(
                        ui,
                        &format!(
                            "{} {} · {}",
                            total_lines,
                            if total_lines == 1 { "line" } else { "lines" },
                            size_label(text.len() as u64)
                        ),
                        p.muted,
                        p,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Copy")
                            .on_hover_text("Copy complete file source")
                            .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                        }
                        if show_code {
                            let wrap_text = egui::RichText::new("Wrap")
                                .size(theme::SMALL_TEXT)
                                .color(if self.code_wrap { p.accent } else { p.text });
                            if ui
                                .add(
                                    egui::Button::new(wrap_text)
                                        .small()
                                        .selected(self.code_wrap),
                                )
                                .on_hover_text("Toggle soft line wrapping")
                                .clicked()
                            {
                                self.code_wrap = !self.code_wrap;
                            }
                        }
                    });
                });
                ui.add_space(5.0_f32);
                if *markdown && !self.source_text && !matches!(&self.source, Some(Source::File(_))) {
                    ui.weak("Local images resolve in workspace Markdown. Recorded and packaged Markdown retain image references without resolving adjacent files.");
                    ui.add_space(3.0_f32);
                }
                let (shown, start_line) = if paged {
                    source_page_with_line(ui, text, &mut self.text_page)
                } else {
                    (text.as_str(), 1)
                };
                if *markdown && !self.source_text {
                    let doc_frame = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(18, 14))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(("artifact-markdown", self.serial, self.text_page))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width().max(1.0_f32));
                                    let base = match &self.source {
                                        Some(Source::File(path)) => path.parent(),
                                        _ => None,
                                    };
                                    if base.is_some() && shown.contains("![") {
                                        LOCAL_MARKDOWN_IMAGES_CACHED
                                            .store(true, Ordering::Relaxed);
                                    }
                                    document::markdown_at(ui, shown, base);
                                    ui.add_space(8.0_f32);
                                });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        doc_frame.response.rect,
                        6.0_f32,
                        None,
                        p,
                        dark,
                    );
                } else {
                    let plate = egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(0)
                        .show(ui, |ui| {
                            if self.code_wrap {
                                egui::ScrollArea::vertical()
                                    .id_salt(("artifact-code-wrap", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, &language, true, start_line);
                                    });
                            } else {
                                egui::ScrollArea::both()
                                    .id_salt(("artifact-code", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, &language, false, start_line);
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
                }
            }
            Body::Table(rows, text) => {
                let dark = ui.visuals().dark_mode;
                let p = theme::palette(ui);
                let ext = self
                    .source
                    .as_ref()
                    .map(|s| extension(Path::new(&s.name())))
                    .unwrap_or_else(|| "csv".into());
                let badge = document::language_label(&ext);
                viewer_toolbar(ui, |ui| {
                    ui.selectable_value(&mut self.source_text, false, "Table / plot");
                    ui.selectable_value(&mut self.source_text, true, "Raw source");
                    ui.separator();
                    viewer_pill(ui, &badge, p.accent, p);
                    viewer_pill(ui, &size_label(text.len() as u64), p.muted, p);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Copy")
                            .on_hover_text("Copy complete raw table source")
                            .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                        }
                        if self.source_text {
                            let wrap_text = egui::RichText::new("Wrap")
                                .size(theme::SMALL_TEXT)
                                .color(if self.code_wrap { p.accent } else { p.text });
                            if ui
                                .add(
                                    egui::Button::new(wrap_text)
                                        .small()
                                        .selected(self.code_wrap),
                                )
                                .on_hover_text("Toggle soft line wrapping")
                                .clicked()
                            {
                                self.code_wrap = !self.code_wrap;
                            }
                        }
                    });
                });
                ui.add_space(5.0_f32);
                if self.source_text {
                    let paged = text.len() > 64 * 1024;
                    let (shown, start_line) = if paged {
                        source_page_with_line(ui, text, &mut self.text_page)
                    } else {
                        (text.as_str(), 1)
                    };
                    let plate = egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(0)
                        .show(ui, |ui| {
                            if self.code_wrap {
                                egui::ScrollArea::vertical()
                                    .id_salt(("table-source-wrap", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, "text", true, start_line);
                                    });
                            } else {
                                egui::ScrollArea::both()
                                    .id_salt(("table-source", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, "text", false, start_line);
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
                } else {
                    self.table.ui(ui, rows);
                }
            }
            Body::Parameters(value, text, datasets) => {
                let dark = ui.visuals().dark_mode;
                let p = theme::palette(ui);
                let total_lines = text
                    .strip_suffix('\n')
                    .unwrap_or(text)
                    .split('\n')
                    .count()
                    .max(1);
                viewer_toolbar(ui, |ui| {
                    ui.selectable_value(&mut self.data_mode, 0, "Parameters");
                    if !datasets.is_empty() {
                        ui.selectable_value(&mut self.data_mode, 1, "Table / plot");
                    }
                    ui.selectable_value(&mut self.data_mode, 2, "JSON source");
                    ui.separator();
                    viewer_pill(ui, "JSON", p.accent, p);
                    viewer_pill(
                        ui,
                        &format!(
                            "{} {} · {}",
                            total_lines,
                            if total_lines == 1 { "line" } else { "lines" },
                            size_label(text.len() as u64)
                        ),
                        p.muted,
                        p,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Copy")
                            .on_hover_text("Copy complete JSON source")
                            .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                        }
                        if self.data_mode == 2 {
                            let wrap_text = egui::RichText::new("Wrap")
                                .size(theme::SMALL_TEXT)
                                .color(if self.code_wrap { p.accent } else { p.text });
                            if ui
                                .add(
                                    egui::Button::new(wrap_text)
                                        .small()
                                        .selected(self.code_wrap),
                                )
                                .on_hover_text("Toggle soft line wrapping")
                                .clicked()
                            {
                                self.code_wrap = !self.code_wrap;
                            }
                        }
                    });
                });
                ui.add_space(5.0_f32);
                if self.data_mode == 1 {
                    let before = self.dataset;
                    let label = |dataset: &data_view::Dataset| {
                        if dataset.pointer.is_empty() {
                            "Document root".to_owned()
                        } else {
                            dataset.pointer.clone()
                        }
                    };
                    if let Some(dataset) = datasets.get(self.dataset) {
                        egui::ComboBox::from_id_salt("json-dataset")
                            .selected_text(label(dataset))
                            .show_ui(ui, |ui| {
                                for (index, dataset) in datasets.iter().enumerate() {
                                    ui.selectable_value(&mut self.dataset, index, label(dataset));
                                }
                            });
                    }
                    if let Some(dataset) = datasets.get(self.dataset) {
                        if before != self.dataset {
                            self.table = data_view::TableView::with_header(dataset.header);
                        }
                        ui.weak("Dataset locations are exact JSON Pointers. Column names and values retain their source meaning; no simulation is executed.");
                        self.table.ui(ui, &dataset.rows);
                    }
                } else if self.data_mode == 2 {
                    let paged = text.len() > 64 * 1024;
                    let (shown, start_line) = if paged {
                        source_page_with_line(ui, text, &mut self.text_page)
                    } else {
                        (text.as_str(), 1)
                    };
                    let plate = egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(0)
                        .show(ui, |ui| {
                            if self.code_wrap {
                                egui::ScrollArea::vertical()
                                    .id_salt(("json-source-wrap", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, "json", true, start_line);
                                    });
                            } else {
                                egui::ScrollArea::both()
                                    .id_salt(("json-source", self.serial, self.text_page))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        document::code_view(ui, shown, "json", false, start_line);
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
                } else {
                    let tree_plate = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            egui::ScrollArea::both()
                                .id_salt(("parameters", self.serial))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    data_view::parameters(ui, value);
                                });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        tree_plate.response.rect,
                        6.0_f32,
                        None,
                        p,
                        dark,
                    );
                }
            }
            Body::Archive(format, entries) => {
                let n = entries.len();
                ui.label(format!(
                    "{n} {} in this package",
                    if n == 1 { "entry" } else { "entries" }
                ));
                ui.add(
                    egui::TextEdit::singleline(&mut self.archive_filter)
                        .hint_text("Find a file inside the package…")
                        .desired_width(f32::INFINITY),
                );
                use ai_personas::library_folders::{self, Entry};
                let filter = self.archive_filter.trim().to_lowercase();
                self.archive_folders.location(ui, "Package folders", !filter.is_empty());
                let rows = library_folders::entries(filter.is_empty().then_some(&self.archive_folders.directory),
                    entries.iter().enumerate().filter(|(_,e)| filter.is_empty() || e.name.to_lowercase().contains(&filter)).map(|(i,e)| (i,e.name.as_str())));
                if rows.is_empty() { ui.weak("No matching entries."); }
                egui::ScrollArea::vertical()
                    .id_salt(("archive", self.serial, &self.archive_folders.directory, &filter))
                    .show(ui, |ui| {
                        for row in rows {
                            let entry = match row {
                                Entry::Folder { name, files } => {
                                    self.archive_folders.open_button(ui, &name, files);
                                    continue;
                                }
                                Entry::File(i) => &entries[i],
                            };
                            ui.push_id(entry.index, |ui| ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(size_label(entry.size)).small().weak(),
                                );
                                ui.vertical(|ui| {
                                    let (parent, name) = library_folders::split(&entry.name);
                                    if ui
                                        .add_enabled(entry.note.is_none(), egui::Button::new(name).frame(false).truncate())
                                        .on_hover_text(&entry.name)
                                        .clicked()
                                    {
                                        archive_entry = Some((*format, entry.index, entry.name.clone()));
                                    }
                                    if !filter.is_empty() && !parent.is_empty() {
                                        ui.add(egui::Label::new(egui::RichText::new(parent).small().weak()).truncate()).on_hover_text(parent);
                                    }
                                    if let Some(note) = &entry.note { ui.weak(note); }
                                });
                            }));
                        }
                    });
            }
            Body::Database(page) => {
                if let Some((table, index)) = page.ui(ui, &mut self.table) {
                    self.serial += 1;
                    self.table = data_view::TableView::with_header(Some(true));
                    self.loading = self.tx.send(Request::Database(self.serial,page.db.clone(),table,index)).is_ok();
                    if !self.loading { self.error = Some("The database reader is unavailable.".into()); }
                }
            }
            Body::Book(book) => book.ui(ui, &mut self.office, &mut self.table),
            Body::Wave(wave) => wave.ui(ui),
            Body::Score(score) => score.ui(ui),
            Body::Logic(trace) => ui.push_id(("logic-timing", self.serial), |ui| {
                self.logic.show(ui, trace, &self.source.as_ref().map(Source::name).unwrap_or_default());
            }).inner,
            Body::Stitches(plan) => plan.ui(ui, &mut self.show_stitch_travel, &mut self.texture),
            Body::Bytes(page) => {
                if let Some(index) = page.ui(ui, &mut self.source_text) {
                    self.serial += 1;
                    self.loading = self.tx.send(Request::BytePage(self.serial, page.file.clone(), index)).is_ok();
                    if !self.loading { self.error = Some("The file reader is unavailable.".into()); }
                }
            }
        }
        if let Some((format, index, name)) = archive_entry {
            if let Some(source) = self.source.clone() {
                self.trail.push((source.clone(), self.archive_folders.clone(), self.archive_filter.clone()));
                self.load(Source::Member {
                    container: Arc::new(source),
                    format,
                    index,
                    name,
                });
            }
        }
    }
    fn open_external(&mut self, ctx: &egui::Context, source: Source, choose: bool) {
        self.open_in(ctx, source, if choose { OpenWith::Choose } else { OpenWith::Default });
    }
    fn open_in(&mut self, ctx: &egui::Context, source: Source, how: OpenWith) {
        if self.external_pending.is_some() {
            return;
        }
        self.external_serial += 1;
        let id = self.external_serial;
        self.external_pending = Some(id);
        self.external_error = None;
        let tx = self.external_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Option<tempfile::TempDir>, String> {
                let application = if matches!(how, OpenWith::Choose) {
                    let Some(path) = rfd::FileDialog::new()
                        .set_title("Choose an application to open this file")
                        .pick_file()
                    else {
                        return Ok(None);
                    };
                    Some(path)
                } else {
                    None
                };
                let mut temporary = None;
                let path = match &source {
                    Source::File(path) => path.clone(),
                    _ => {
                        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                        let name = source.name();
                        let name = Path::new(&name)
                            .file_name()
                            .filter(|n| !n.is_empty())
                            .unwrap_or(std::ffi::OsStr::new("artifact"));
                        let path = dir.path().join(name);
                        let cancel = native_preview::Cancellation::default();
                        input::copy(&mut source.open_input(&cancel)?, &mut std::fs::File::create(&path).map_err(|e|e.to_string())?, &cancel)?;
                        temporary = Some(dir);
                        path
                    }
                };
                let command = application.unwrap_or_else(|| {
                    if cfg!(target_os = "macos") {
                        "open".into()
                    } else {
                        "xdg-open".into()
                    }
                });
                let player = matches!(how,OpenWith::Player).then(||native_preview::executable("ffplay")).flatten();
                let mut playback = if let Some(player) = player {
                    let mut command = std::process::Command::new(player);
                    command.args(["-autoexit","-loglevel","error","-protocol_whitelist","file,pipe","-window_title","Persona Studio · Playback","-i"]);
                    command
                } else { std::process::Command::new(command) };
                let mut child = playback.arg(&path)
                    .spawn()
                    .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
                let errors = tx.clone();
                let repaint = ctx.clone();
                let label = source.label();
                std::thread::spawn(move || {
                    if let Ok(status) = child.wait() {
                        if !status.success() {
                            let _=errors.send(ExternalEvent::Failed(id, format!("The external application for {label} exited with {status}. Choose another application with Open with…")));
                            repaint.request_repaint();
                        }
                    }
                });
                Ok(temporary)
            })();
            let _ = tx.send(ExternalEvent::Opened(id, result));
            ctx.request_repaint();
        });
    }
}
fn is_display_safe(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii() || matches!(c, '·' | '×' | '—' | '–' | '•' | '…' | '°')
    })
}

fn viewer_pill(ui: &mut egui::Ui, text: &str, color: egui::Color32, p: theme::Palette) {
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(egui::Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .monospace()
                        .size(11.5_f32)
                        .color(color),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

fn viewer_toolbar(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let bar = egui::Frame::new()
        .fill(p.header)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            ui.horizontal_wrapped(add);
        });
    design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
}

fn paint_viewport_hud_pill(
    painter: &egui::Painter,
    anchor: egui::Pos2,
    align: egui::Align2,
    text: &str,
    white_stage: bool,
    fg: egui::Color32,
) {
    let font = egui::FontId::monospace(11.0_f32);
    let galley = painter.layout_no_wrap(text.to_owned(), font, fg);
    let size = galley.size() + egui::vec2(12.0_f32, 6.0_f32);
    let min = egui::pos2(
        match align.x() {
            egui::Align::Min => anchor.x,
            egui::Align::Center => anchor.x - size.x * 0.5_f32,
            egui::Align::Max => anchor.x - size.x,
        },
        match align.y() {
            egui::Align::Min => anchor.y,
            egui::Align::Center => anchor.y - size.y * 0.5_f32,
            egui::Align::Max => anchor.y - size.y,
        },
    );
    let pill = egui::Rect::from_min_size(min, size);
    let (bg, border) = if white_stage {
        (
            egui::Color32::from_rgba_unmultiplied(248, 246, 240, 228),
            egui::Color32::from_rgba_unmultiplied(154, 150, 140, 180),
        )
    } else {
        (
            egui::Color32::from_rgba_unmultiplied(22, 24, 27, 224),
            egui::Color32::from_rgba_unmultiplied(84, 88, 94, 180),
        )
    };
    painter.rect_filled(pill, 4, bg);
    painter.rect_stroke(
        pill,
        4,
        egui::Stroke::new(0.75_f32, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            pill.left() + 6.0_f32,
            pill.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
}

fn image_preview(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    zoom: &mut f32,
    pan: &mut egui::Vec2,
    white: &mut bool,
    info: &str,
    orientation: Orientation,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let grid_id = egui::Id::new("studio-viewer-grid-overlay");
    let mut show_grid = ui.data(|d| d.get_temp::<bool>(grid_id)).unwrap_or(false);

    let oriented_size = texture.map(|t| orientation.size(t.size_vec2()));
    let fit_id = ui.id().with((
        "studio-viewer-fit-factor",
        oriented_size.map(|sz| (sz.x.to_bits(), sz.y.to_bits())),
    ));
    let est_avail = ui.available_size();
    let est_stage_w = (est_avail.x - 36.0_f32).max(40.0_f32);
    let est_stage_h = (est_avail.y - 76.0_f32).max(40.0_f32);
    let est_fit = oriented_size
        .map(|sz| (est_stage_w / sz.x.max(1.0_f32)).min(est_stage_h / sz.y.max(1.0_f32)))
        .unwrap_or(1.0_f32)
        .max(0.01_f32);
    let cached_fit = ui
        .data(|d| d.get_temp::<f32>(fit_id))
        .filter(|v| v.is_finite() && *v > 0.001_f32)
        .unwrap_or(est_fit);

    let effective_pct = (cached_fit * *zoom * 100.0_f32).round().max(1.0_f32) as i32;
    let is_fit = (*zoom - 1.0_f32).abs() < 0.02_f32 && pan.length_sq() < 4.0_f32;
    let is_actual = (cached_fit * *zoom - 1.0_f32).abs() < 0.02_f32;

    let dim_readout = match oriented_size {
        Some(sz) => {
            let w = sz.x.round().max(1.0_f32) as u32;
            let h = sz.y.round().max(1.0_f32) as u32;
            let trimmed = info.trim();
            if trimmed.is_empty() {
                format!("{w} × {h} px")
            } else if trimmed.contains('×') {
                trimmed.to_owned()
            } else {
                format!("{trimmed} · {w} × {h} px")
            }
        }
        None => info.trim().to_owned(),
    };

    viewer_toolbar(ui, |ui| {
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new("Fit")
                        .size(theme::SMALL_TEXT)
                        .color(if is_fit { p.accent } else { p.text }),
                )
                .small()
                .selected(is_fit),
            )
            .on_hover_text("Fit full specimen inside viewport")
            .clicked()
        {
            *zoom = 1.0_f32;
            *pan = egui::Vec2::ZERO;
        }
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new("100%")
                        .monospace()
                        .size(12.0_f32)
                        .color(if is_actual { p.accent } else { p.text }),
                )
                .small()
                .selected(is_actual),
            )
            .on_hover_text("Inspect at 1:1 native pixel scale")
            .clicked()
        {
            *zoom = (1.0_f32 / cached_fit).clamp(0.15_f32, 16.0_f32);
            *pan = egui::Vec2::ZERO;
        }
        if ui
            .small_button("-")
            .on_hover_text("Zoom out")
            .clicked()
        {
            *zoom = (*zoom / 1.25_f32).clamp(0.15_f32, 16.0_f32);
        }
        ui.add(
            egui::Slider::new(&mut *zoom, 0.15_f32..=16.0_f32)
                .logarithmic(true)
                .show_value(false),
        );
        if ui
            .small_button("+")
            .on_hover_text("Zoom in")
            .clicked()
        {
            *zoom = (*zoom * 1.25_f32).clamp(0.15_f32, 16.0_f32);
        }
        viewer_pill(
            ui,
            &format!("{effective_pct}%"),
            if is_fit { p.text } else { p.accent },
            p,
        );
        ui.separator();
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new("Grid")
                        .size(theme::SMALL_TEXT)
                        .color(if show_grid { p.accent } else { p.text }),
                )
                .small()
                .selected(show_grid),
            )
            .on_hover_text("Toggle precision pixel calibration grid and reticle")
            .clicked()
        {
            show_grid = !show_grid;
        }
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new(if *white { "Paper" } else { "Dark" })
                        .size(theme::SMALL_TEXT)
                        .color(p.text),
                )
                .small(),
            )
            .on_hover_text("Switch viewport mat between archival paper and dark stage")
            .clicked()
        {
            *white = !*white;
        }
        if !dim_readout.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                viewer_pill(ui, &dim_readout, p.muted, p);
            });
        }
    });
    ui.data_mut(|d| d.insert_temp(grid_id, show_grid));
    ui.add_space(5.0_f32);

    let (rect, response) = ui.allocate_exact_size(
        ui.available_size().max(egui::vec2(40.0_f32, 40.0_f32)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    let surface = if *white {
        egui::Color32::from_rgb(233, 230, 222)
    } else if dark {
        egui::Color32::from_rgb(24, 26, 29)
    } else {
        egui::Color32::from_rgb(38, 40, 44)
    };
    painter.rect_filled(rect, 8, surface);

    let pad = (rect.width().min(rect.height()) * 0.04_f32).clamp(12.0_f32, 22.0_f32);
    let stage = rect.shrink(pad);
    let actual_fit = oriented_size
        .map(|sz| {
            (stage.width() / sz.x.max(1.0_f32))
                .min(stage.height() / sz.y.max(1.0_f32))
                .max(0.01_f32)
        })
        .unwrap_or(1.0_f32);
    ui.data_mut(|d| d.insert_temp(fit_id, actual_fit));

    if response.dragged() {
        *pan += ui.input(|i| i.pointer.delta());
    }
    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.01_f32 {
            let prev_zoom = *zoom;
            let next_zoom = (prev_zoom * (scroll_y * 0.003_f32).exp()).clamp(0.15_f32, 16.0_f32);
            if let Some(cursor) = response.hover_pos() {
                let anchor = cursor - rect.center();
                let ratio = next_zoom / prev_zoom.max(1e-4_f32);
                *pan = anchor * (1.0_f32 - ratio) + *pan * ratio;
            }
            *zoom = next_zoom;
        }
    }
    if response.double_clicked() {
        if (*zoom - 1.0_f32).abs() < 0.03_f32 && pan.length_sq() < 9.0_f32 {
            *zoom = (1.0_f32 / actual_fit).clamp(0.15_f32, 16.0_f32);
        } else {
            *zoom = 1.0_f32;
        }
        *pan = egui::Vec2::ZERO;
    }

    let mut grid_pitch_px: Option<u32> = None;
    let mut hover_px: Option<(u32, u32)> = None;

    if let Some(texture) = texture {
        let size = orientation.size(texture.size_vec2());
        let factor = actual_fit * *zoom;
        let target = egui::Rect::from_center_size(rect.center() + *pan, size * factor);
        if *white {
            painter.rect_filled(target, 0, egui::Color32::WHITE);
        }
        orientation.paint(&painter, texture.id(), target);
        painter.rect_stroke(
            target,
            0,
            egui::Stroke::new(
                0.75_f32,
                if *white {
                    egui::Color32::from_rgba_unmultiplied(120, 116, 108, 120)
                } else {
                    egui::Color32::from_rgba_unmultiplied(245, 240, 232, 42)
                },
            ),
            egui::StrokeKind::Outside,
        );

        // Delicate specimen corner crop marks when specimen fits cleanly inside stage.
        if target.width() + 18.0_f32 < rect.width() && target.height() + 18.0_f32 < rect.height() {
            let crop_col = if *white {
                egui::Color32::from_rgba_unmultiplied(92, 88, 80, 110)
            } else {
                egui::Color32::from_rgba_unmultiplied(210, 206, 198, 72)
            };
            let crop_stroke = egui::Stroke::new(0.85_f32, crop_col);
            let gap = 3.0_f32;
            let arm = 6.0_f32;
            for (cx, cy, sx, sy) in [
                (target.left(), target.top(), -1.0_f32, -1.0_f32),
                (target.right(), target.top(), 1.0_f32, -1.0_f32),
                (target.left(), target.bottom(), -1.0_f32, 1.0_f32),
                (target.right(), target.bottom(), 1.0_f32, 1.0_f32),
            ] {
                painter.line_segment(
                    [
                        egui::pos2(cx + sx * gap, cy),
                        egui::pos2(cx + sx * (gap + arm), cy),
                    ],
                    crop_stroke,
                );
                painter.line_segment(
                    [
                        egui::pos2(cx, cy + sy * gap),
                        egui::pos2(cx, cy + sy * (gap + arm)),
                    ],
                    crop_stroke,
                );
            }
        }

        // Precision pixel calibration grid overlay locked to image coordinates.
        if show_grid && factor > 1e-3_f32 {
            let mut step_img = 512.0_f32;
            for candidate in [8.0_f32, 16.0_f32, 32.0_f32, 64.0_f32, 128.0_f32, 256.0_f32, 512.0_f32] {
                if candidate * factor >= 26.0_f32 {
                    step_img = candidate;
                    break;
                }
            }
            grid_pitch_px = Some(step_img as u32);
            let step_scr = (step_img * factor).max(16.0_f32);
            let minor = egui::Stroke::new(
                0.65_f32,
                if *white {
                    egui::Color32::from_rgba_unmultiplied(40, 56, 78, 40)
                } else {
                    egui::Color32::from_rgba_unmultiplied(196, 214, 232, 30)
                },
            );
            let major = egui::Stroke::new(
                0.95_f32,
                if *white {
                    egui::Color32::from_rgba_unmultiplied(40, 56, 78, 82)
                } else {
                    egui::Color32::from_rgba_unmultiplied(196, 214, 232, 62)
                },
            );
            let first_ix = ((rect.left() - target.left()) / step_scr).floor() as i32;
            let last_ix = ((rect.right() - target.left()) / step_scr).ceil() as i32;
            if (last_ix - first_ix).abs() <= 160 {
                for ix in first_ix..=last_ix {
                    let gx = target.left() + (ix as f32) * step_scr;
                    let stroke = if ix.rem_euclid(4) == 0 { major } else { minor };
                    painter.line_segment(
                        [egui::pos2(gx, rect.top()), egui::pos2(gx, rect.bottom())],
                        stroke,
                    );
                }
            }
            let first_iy = ((rect.top() - target.top()) / step_scr).floor() as i32;
            let last_iy = ((rect.bottom() - target.top()) / step_scr).ceil() as i32;
            if (last_iy - first_iy).abs() <= 160 {
                for iy in first_iy..=last_iy {
                    let gy = target.top() + (iy as f32) * step_scr;
                    let stroke = if iy.rem_euclid(4) == 0 { major } else { minor };
                    painter.line_segment(
                        [egui::pos2(rect.left(), gy), egui::pos2(rect.right(), gy)],
                        stroke,
                    );
                }
            }
            // Center optical reticle crosshair
            let center = target.center();
            let reticle = egui::Stroke::new(1.0_f32, p.accent.gamma_multiply(0.55_f32));
            let arm = 16.0_f32;
            painter.line_segment(
                [
                    egui::pos2(center.x - arm, center.y),
                    egui::pos2(center.x + arm, center.y),
                ],
                reticle,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x, center.y - arm),
                    egui::pos2(center.x, center.y + arm),
                ],
                reticle,
            );
        }

        if let Some(cursor) = response.hover_pos() {
            if target.contains(cursor) && factor > 1e-4_f32 {
                let px = ((cursor.x - target.left()) / factor)
                    .floor()
                    .clamp(0.0_f32, (size.x - 1.0_f32).max(0.0_f32)) as u32;
                let py = ((cursor.y - target.top()) / factor)
                    .floor()
                    .clamp(0.0_f32, (size.y - 1.0_f32).max(0.0_f32)) as u32;
                hover_px = Some((px, py));
            }
        }
    }

    // Precision viewfinder calibration corner brackets + mid-edge vernier ticks.
    if rect.width() > 64.0_f32 && rect.height() > 64.0_f32 {
        let inset = 9.0_f32;
        let arm = 11.0_f32;
        let bracket_col = if *white {
            egui::Color32::from_rgb(138, 72, 48).gamma_multiply(0.75_f32)
        } else {
            p.accent.gamma_multiply(0.72_f32)
        };
        let tick_col = if *white {
            egui::Color32::from_rgba_unmultiplied(92, 88, 80, 120)
        } else {
            egui::Color32::from_rgba_unmultiplied(192, 194, 198, 92)
        };
        let bracket = egui::Stroke::new(1.25_f32, bracket_col);
        let vernier = egui::Stroke::new(1.0_f32, tick_col);
        for (cx, cy, dx, dy) in [
            (rect.left() + inset, rect.top() + inset, arm, arm),
            (rect.right() - inset, rect.top() + inset, -arm, arm),
            (rect.left() + inset, rect.bottom() - inset, arm, -arm),
            (rect.right() - inset, rect.bottom() - inset, -arm, -arm),
        ] {
            painter.line_segment([egui::pos2(cx, cy), egui::pos2(cx + dx, cy)], bracket);
            painter.line_segment([egui::pos2(cx, cy), egui::pos2(cx, cy + dy)], bracket);
        }
        let vtick = 5.0_f32;
        let mid_x = rect.center().x;
        let mid_y = rect.center().y;
        painter.line_segment(
            [
                egui::pos2(mid_x, rect.top() + 3.0_f32),
                egui::pos2(mid_x, rect.top() + 3.0_f32 + vtick),
            ],
            vernier,
        );
        painter.line_segment(
            [
                egui::pos2(mid_x, rect.bottom() - 3.0_f32 - vtick),
                egui::pos2(mid_x, rect.bottom() - 3.0_f32),
            ],
            vernier,
        );
        painter.line_segment(
            [
                egui::pos2(rect.left() + 3.0_f32, mid_y),
                egui::pos2(rect.left() + 3.0_f32 + vtick, mid_y),
            ],
            vernier,
        );
        painter.line_segment(
            [
                egui::pos2(rect.right() - 3.0_f32 - vtick, mid_y),
                egui::pos2(rect.right() - 3.0_f32, mid_y),
            ],
            vernier,
        );
    }

    // Subtle floating HUD pills inside viewport (grid pitch / live hover px readout).
    let hud_fg = if *white {
        egui::Color32::from_rgb(44, 43, 39)
    } else {
        egui::Color32::from_rgb(232, 230, 224)
    };
    if let Some(pitch) = grid_pitch_px {
        if rect.width() > 160.0_f32 && rect.height() > 90.0_f32 {
            paint_viewport_hud_pill(
                &painter,
                egui::pos2(rect.left() + 18.0_f32, rect.bottom() - 16.0_f32),
                egui::Align2::LEFT_BOTTOM,
                &format!("GRID {pitch} px"),
                *white,
                hud_fg,
            );
        }
    }
    if let Some((px, py)) = hover_px {
        if rect.width() > 210.0_f32 && rect.height() > 90.0_f32 {
            paint_viewport_hud_pill(
                &painter,
                egui::pos2(rect.right() - 18.0_f32, rect.bottom() - 16.0_f32),
                egui::Align2::RIGHT_BOTTOM,
                &format!("X {px} · Y {py} px"),
                *white,
                hud_fg,
            );
        }
    }

    painter.rect_stroke(
        rect,
        8,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
}
impl Drop for Viewer {
    fn drop(&mut self) { self.cancel.cancel(); }
}
fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn category(path: &Path) -> usize {
    if ArchiveFormat::for_name(&path.to_string_lossy()).is_some() { return 5; }
    match extension(path).as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tiff" | "tif" | "ico" | "dxf" | "qoi" | "tga" | "hdr" | "dds" | "avif" | "heic" | "exr" | "jxl" | "psd" | "jp2" | "pcx" | "ppm" | "pgm" => 1,
        "stl" | "obj" | "glb" | "gltf" | "step" | "stp" | "iges" | "igs" | "blend" | "fcstd" => 2,
        "csv" | "tsv" | "json" | "h5" | "hdf5" | "hdf" | "sqlite" | "sqlite3" | "db" | "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" => 4,
        "vcd" | "kicad_pcb" | "kicad_sch" | "brd" | "sch" | "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" => 7,
        ext if ext.strip_prefix('g').is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())) => 7,
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "mp4" | "mov" | "webm" | "avi" | "mkv" | "m4v" | "mid" | "midi" | "opus" | "aif" | "aiff" | "mpg" | "mpeg" | "ogv" | "wmv" | "flv" => 8,
        "bin" | "dwg" | "wasm" => 6,
        _ => 3,
    }
}
// Each boundary depends only on its page number. Nearby line endings give
// readable excerpts, including when the source contains a single long line.
fn source_page_with_line<'a>(ui: &mut egui::Ui, text: &'a str, page: &mut usize) -> (&'a str, usize) {
    const CHUNK: usize = 12 * 1024;
    let pages = text.len().div_ceil(CHUNK).max(1);
    *page = (*page).min(pages - 1);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(*page > 0, egui::Button::new("Previous page").small())
            .clicked()
        {
            *page -= 1;
        }
        let mut number = *page + 1;
        ui.label("Page");
        if ui
            .add(egui::DragValue::new(&mut number).range(1..=pages))
            .changed()
        {
            *page = number - 1;
        }
        ui.label(format!("of {pages}"));
        if ui
            .add_enabled(*page + 1 < pages, egui::Button::new("Next page").small())
            .clicked()
        {
            *page += 1;
        }
    });
    let bound = |n: usize| {
        if n == 0 {
            return 0;
        }
        if n >= pages {
            return text.len();
        }
        let mut end = n * CHUNK;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.as_bytes()[end.saturating_sub(512)..end]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(end, |i| end.saturating_sub(512) + i + 1)
    };
    let (start, end) = (bound(*page), bound(*page + 1));
    let start_line = text[..start].bytes().filter(|&b| b == b'\n').count() + 1;
    ui.small(format!(
        "Source bytes {}–{} of {} · starting at line {}",
        start + 1,
        end,
        text.len(),
        start_line
    ));
    (&text[start..end], start_line)
}

pub(super) fn source_page<'a>(ui: &mut egui::Ui, text: &'a str, page: &mut usize) -> &'a str {
    source_page_with_line(ui, text, page).0
}

fn size_label(size: u64) -> String {
    if size >= 1024 * 1024 {
        format!("{:.1} MiB", size as f64 / 1_048_576.0_f64)
    } else if size >= 1024 {
        format!("{:.1} KiB", size as f64 / 1024.0_f64)
    } else {
        format!("{size} B")
    }
}
