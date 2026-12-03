//! Produced-file browser, with decoding isolated from the foreground UI.
use super::page_view::{self, Orientation};
use super::renderers::{
    self, FileProbe, MetadataChip, RenderProfile, RenderedView, RendererGroup, RendererOffer,
    ShellAction, ViewCommand,
};
use super::{data_view, design, document, mesh, theme};
use eframe::{egui, glow};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, OnceLock,
    },
    time::{Duration, Instant},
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
pub(super) use loader::read_file;
pub(super) use native_preview::{cam_layers, Cancellation as PreviewCancellation};
pub(super) use viewed_member::{MemberTarget, ViewedMember};

static NEXT_VIEWER_ID: AtomicU64 = AtomicU64::new(1);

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
enum ArchiveFormat {
    Zip,
    Tar,
    System,
}
#[derive(serde::Deserialize)]
struct ArchiveEntry {
    index: usize,
    name: String,
    size: u64,
    note: Option<String>,
}
#[derive(Clone)]
struct FileMeta {
    size: u64,
    format_id: String,
    encoding: &'static str,
    line_ending: &'static str,
    is_text: bool,
    provenance: String,
    probe: FileProbe,
    offers: Vec<RendererOffer>,
    converter_label: Option<String>,
}
#[derive(Clone, PartialEq, Eq)]
enum ViewSlot {
    Primary,
    Registry(String),
    Source,
    Hex,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ImageMat {
    #[default]
    Paper,
    Checker,
    Dark,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ArchiveSort {
    #[default]
    NameAsc,
    NameDesc,
    SizeDesc,
    SizeAsc,
    TypeAsc,
    TypeDesc,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum WasmSort {
    #[default]
    NameAsc,
    NameDesc,
    KindAsc,
    KindDesc,
}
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
    Archive(ArchiveFormat, Vec<ArchiveEntry>, Option<Source>),
    Native(Arc<native_preview::Document>),
    Wasm(ai_personas::computation::ModuleInterface, usize),
    Bytes(byte_view::Page),
    Book(office::Book),
    Database(database::Page),
    Wave(sound::Wave),
    Score(sound::Score),
    Logic(logic_trace::Trace),
    Stitches(stitch::Plan),
    Registry(Box<dyn RenderedView>),
}
struct Decoded {
    body: Body,
    note: String,
    meta: Option<FileMeta>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum BytePageTarget {
    Primary,
    AltHex,
    AltSource,
}
enum Request {
    Scan(u64, PathBuf, bool),
    Recorded(u64, super::helpers::ResultFiles),
    Load(u64, Source, Arc<native_preview::Cancellation>),
    AltRegistry(u64, Source, String, Arc<native_preview::Cancellation>),
    AltSource(u64, Source, Arc<native_preview::Cancellation>),
    AltHex(u64, Source, Arc<native_preview::Cancellation>),
    BytePage(u64, Arc<std::fs::File>, u64, BytePageTarget),
    Database(u64, Arc<database::Database>, usize, usize),
    NativePage(
        u64,
        Arc<native_preview::Document>,
        usize,
        Arc<native_preview::Cancellation>,
    ),
}
enum Response {
    Catalog(u64, Result<Catalog, String>),
    Preview(u64, Result<Decoded, String>),
    AltRegistry(u64, String, Result<Decoded, String>),
    AltSource(u64, Result<Decoded, String>),
    AltHex(u64, Result<Decoded, String>),
    NativePage(u64, Result<Decoded, String>),
    BytePage(u64, BytePageTarget, Result<byte_view::Page, String>),
}
enum OpenWith {
    Default,
    Choose,
    Player,
}
enum ExternalEvent {
    Opened(u64, Result<Option<tempfile::TempDir>, String>),
    Failed(u64, String),
}

pub struct Viewer {
    instance_id: u64,
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Response>,
    serial: u64,
    alt_serial: u64,
    cancel: Arc<native_preview::Cancellation>,
    alt_cancel: Arc<native_preview::Cancellation>,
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
    load_started: Option<Instant>,
    loading_converter: Option<String>,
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
    file_meta: Option<FileMeta>,
    active_slot: ViewSlot,
    primary_renderer_id: Option<String>,
    alt_views: HashMap<String, Box<dyn RenderedView>>,
    alt_source: Option<Decoded>,
    alt_hex: Option<byte_view::Page>,
    alt_loading: bool,
    alt_started: Option<Instant>,
    alt_error: Option<String>,
    alt_hex_text: bool,
    native_document: Option<Arc<native_preview::Document>>,
    texture: Option<egui::TextureHandle>,
    animation: sequence::Player,
    show_stitch_travel: bool,
    image_zoom: f32,
    image_pan: egui::Vec2,
    white_paper: bool,
    image_mat: ImageMat,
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
    archive_sort: ArchiveSort,
    focus_archive_filter: bool,
    wasm_filter: String,
    wasm_sort: WasmSort,
    focus_wasm_filter: bool,
    find_open: bool,
    find_query: String,
    focus_find_input: bool,
    find_match_idx: usize,
    last_dispatched_find: String,
    toast: Option<(String, Instant)>,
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
                    Request::Recorded(id, source) => {
                        Response::Catalog(id, loader::recorded(source))
                    }
                    Request::Load(id, source, cancel) => {
                        Response::Preview(id, loader::decode(&source, &cancel))
                    }
                    Request::AltRegistry(id, source, renderer_id, cancel) => {
                        let res = loader::render_registry(&source, &renderer_id, &cancel);
                        Response::AltRegistry(id, renderer_id, res)
                    }
                    Request::AltSource(id, source, cancel) => {
                        Response::AltSource(id, loader::source_text(&source, &cancel))
                    }
                    Request::AltHex(id, source, cancel) => {
                        Response::AltHex(id, loader::raw(&source, &cancel))
                    }
                    Request::Database(id, db, table, page) => Response::Preview(
                        id,
                        database::Page::read(db, table, page).map(|page| Decoded {
                            body: Body::Database(page),
                            note: String::new(),
                            meta: None,
                        }),
                    ),
                    Request::BytePage(id, file, page, target) => {
                        Response::BytePage(id, target, byte_view::Page::read(file, page))
                    }
                    Request::NativePage(id, document, page, cancel) => {
                        Response::NativePage(id, native_preview::page(&document, page, &cancel))
                    }
                };
                if responses.send(response).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            instance_id: NEXT_VIEWER_ID.fetch_add(1, Ordering::Relaxed),
            tx,
            rx,
            serial: 0,
            alt_serial: 0,
            cancel: Arc::new(native_preview::Cancellation::default()),
            alt_cancel: Arc::new(native_preview::Cancellation::default()),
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
            load_started: None,
            loading_converter: None,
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
            file_meta: None,
            active_slot: ViewSlot::Primary,
            primary_renderer_id: None,
            alt_views: HashMap::new(),
            alt_source: None,
            alt_hex: None,
            alt_loading: false,
            alt_started: None,
            alt_error: None,
            alt_hex_text: false,
            native_document: None,
            texture: None,
            animation: Default::default(),
            show_stitch_travel: false,
            image_zoom: 1.0_f32,
            image_pan: egui::Vec2::ZERO,
            white_paper: true,
            image_mat: ImageMat::Paper,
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
            archive_sort: ArchiveSort::NameAsc,
            focus_archive_filter: false,
            wasm_filter: String::new(),
            wasm_sort: WasmSort::NameAsc,
            focus_wasm_filter: false,
            find_open: false,
            find_query: String::new(),
            focus_find_input: false,
            find_match_idx: 0,
            last_dispatched_find: String::new(),
            toast: None,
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
        self.alt_cancel.cancel();
        self.model.destroy();
    }
    /// Open an exact retained artifact supplied by the indexed workspace's
    /// read worker. The existing decoder and native renderers stay off the UI
    /// thread; Snapshot checks the retained digest again before rendering.
    pub(super) fn open_snapshot(
        &mut self,
        directory: Arc<tempfile::TempDir>,
        path: PathBuf,
        sha256: String,
        member: Option<MemberTarget>,
    ) -> Result<(), String> {
        self.trail.clear();
        self.details = None;
        let source = Source::Snapshot {
            path,
            sha256,
            _directory: directory,
        };
        if let Some(member) = member {
            match member.resolve(source, |parent, name| {
                let directory = ai_personas::library_folders::split(name).0.to_owned();
                self.trail.push((
                    parent.clone(),
                    super::folder_nav::Folders { directory },
                    String::new(),
                ));
            }) {
                Ok(source) => self.load(source),
                Err(error) => {
                    self.clear_selection();
                    return Err(error);
                }
            }
        } else {
            self.load(source);
        }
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
        self.load_started = None;
        self.loading_converter = None;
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
        if self.source.is_some() {
            self.switch_view(ViewSlot::Hex);
        }
    }
    pub(super) fn focus_find(&mut self) {
        match (&self.active_slot, self.decoded.as_ref().map(|d| &d.body)) {
            (ViewSlot::Primary, Some(Body::Archive(..))) => {
                self.focus_archive_filter = true;
            }
            (ViewSlot::Primary, Some(Body::Wasm(..))) => {
                self.focus_wasm_filter = true;
            }
            _ => {
                self.find_open = true;
                self.focus_find_input = true;
            }
        }
    }
    pub(super) fn dismiss_find(&mut self) -> bool {
        if self.find_open {
            self.find_open = false;
            self.find_query.clear();
            self.find_match_idx = 0;
            self.last_dispatched_find.clear();
            return true;
        }
        false
    }
    pub(super) fn breadcrumb_trail(&self) -> Vec<String> {
        let mut items: Vec<String> = self.trail.iter().map(|(s, _, _)| s.name()).collect();
        if let Some(source) = &self.source {
            items.push(source.name());
        }
        items
    }
    pub(super) fn navigate_trail(&mut self, depth: usize) {
        if depth >= self.trail.len() {
            return;
        }
        let target = self.trail.remove(depth);
        self.trail.truncate(depth);
        let (source, folders, filter) = target;
        self.load(source);
        self.archive_folders = folders;
        self.archive_filter = filter;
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
            self.load_started = None;
            self.loading_converter = None;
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
        self.alt_cancel.cancel();
        self.alt_cancel = Arc::new(native_preview::Cancellation::default());
        self.alt_serial += 1;
        self.native_page = 0;
        self.page_jump.clear();
        self.orientation = Orientation::Original;
        self.drawing_layers = Default::default();
        self.native_info.clear();
        self.decoded = None;
        self.file_meta = None;
        self.active_slot = ViewSlot::Primary;
        self.primary_renderer_id = None;
        self.alt_views.clear();
        self.alt_source = None;
        self.alt_hex = None;
        self.alt_loading = false;
        self.alt_started = None;
        self.alt_error = None;
        self.alt_hex_text = false;
        self.native_document = None;
        self.texture = None;
        self.error = None;
        self.animation = Default::default();
        self.show_stitch_travel = false;
        self.image_zoom = 1.0_f32;
        self.image_pan = egui::Vec2::ZERO;
        self.white_paper = true;
        self.image_mat = ImageMat::Paper;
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
        self.archive_sort = ArchiveSort::NameAsc;
        self.focus_archive_filter = false;
        self.wasm_filter.clear();
        self.wasm_sort = WasmSort::NameAsc;
        self.focus_wasm_filter = false;
        self.find_open = false;
        self.find_query.clear();
        self.focus_find_input = false;
        self.find_match_idx = 0;
        self.last_dispatched_find.clear();
        self.toast = None;
        self.model.reset();
        self.table = data_view::TableView::default();
    }
    fn load(&mut self, source: Source) {
        self.reset_preview();
        self.serial += 1;
        self.loading = true;
        self.load_started = Some(Instant::now());
        let name = source.name();
        let ext = extension(Path::new(&name));
        self.loading_converter = native_preview::route(&ext)
            .map(|r| r.label.to_owned())
            .or_else(|| {
                matches!(ext.as_str(), "zst" | "tzst").then(|| "Zstandard stream".to_owned())
            });
        self.source = Some(source.clone());
        if self
            .tx
            .send(Request::Load(self.serial, source, self.cancel.clone()))
            .is_err()
        {
            self.loading = false;
            self.load_started = None;
            self.loading_converter = None;
            self.error =
                Some("The preview worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn switch_view(&mut self, slot: ViewSlot) {
        if self.active_slot == slot && !self.alt_loading && self.alt_error.is_none() {
            return;
        }
        self.alt_cancel.cancel();
        self.alt_cancel = Arc::new(native_preview::Cancellation::default());
        self.alt_serial += 1;
        self.alt_loading = false;
        self.alt_started = None;
        self.alt_error = None;
        self.last_dispatched_find.clear();
        match &slot {
            ViewSlot::Primary => {
                self.active_slot = ViewSlot::Primary;
                if matches!(
                    self.decoded.as_ref().map(|d| &d.body),
                    Some(Body::Text(_, true) | Body::Html(_) | Body::Table(..))
                ) {
                    self.source_text = false;
                }
                if matches!(
                    self.decoded.as_ref().map(|d| &d.body),
                    Some(Body::Parameters(..))
                ) && self.data_mode == 2
                {
                    self.data_mode = 0;
                }
            }
            ViewSlot::Source => {
                self.active_slot = ViewSlot::Source;
                let primary_has_source = matches!(
                    self.decoded.as_ref().map(|d| &d.body),
                    Some(
                        Body::Text(..)
                            | Body::Table(..)
                            | Body::Parameters(..)
                            | Body::Html(_)
                    )
                );
                if primary_has_source {
                    self.text_page = 0;
                    return;
                }
                if self.alt_source.is_none() {
                    if let Some(source) = self.source.clone() {
                        self.alt_loading = true;
                        self.alt_started = Some(Instant::now());
                        if self
                            .tx
                            .send(Request::AltSource(
                                self.alt_serial,
                                source,
                                self.alt_cancel.clone(),
                            ))
                            .is_err()
                        {
                            self.alt_loading = false;
                            self.alt_started = None;
                            self.alt_error = Some("The file reader is unavailable.".into());
                        }
                    }
                }
            }
            ViewSlot::Hex => {
                self.active_slot = ViewSlot::Hex;
                self.alt_hex_text = false;
                if matches!(self.decoded.as_ref().map(|d| &d.body), Some(Body::Bytes(_))) {
                    self.active_slot = ViewSlot::Primary;
                    self.source_text = false;
                    return;
                }
                if self.alt_hex.is_none() {
                    if let Some(source) = self.source.clone() {
                        self.alt_loading = true;
                        self.alt_started = Some(Instant::now());
                        if self
                            .tx
                            .send(Request::AltHex(
                                self.alt_serial,
                                source,
                                self.alt_cancel.clone(),
                            ))
                            .is_err()
                        {
                            self.alt_loading = false;
                            self.alt_started = None;
                            self.alt_error = Some("The file reader is unavailable.".into());
                        }
                    }
                }
            }
            ViewSlot::Registry(id) => {
                if self.primary_renderer_id.as_deref() == Some(id.as_str()) {
                    self.active_slot = ViewSlot::Primary;
                    return;
                }
                self.active_slot = ViewSlot::Registry(id.clone());
                if !self.alt_views.contains_key(id) {
                    if let Some(source) = self.source.clone() {
                        self.alt_loading = true;
                        self.alt_started = Some(Instant::now());
                        if self
                            .tx
                            .send(Request::AltRegistry(
                                self.alt_serial,
                                source,
                                id.clone(),
                                self.alt_cancel.clone(),
                            ))
                            .is_err()
                        {
                            self.alt_loading = false;
                            self.alt_started = None;
                            self.alt_error = Some("The preview worker is unavailable.".into());
                        }
                    }
                }
            }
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
        self.load_started = Some(Instant::now());
        self.loading_converter = Some(document.kind.to_owned());
        self.cancelled = false;
        self.error = None;
        self.texture = None;
        self.native_info.clear();
        self.image_zoom = 1.0_f32;
        self.image_pan = egui::Vec2::ZERO;
        if self
            .tx
            .send(Request::NativePage(
                self.serial,
                document,
                page,
                self.cancel.clone(),
            ))
            .is_err()
        {
            self.loading = false;
            self.load_started = None;
            self.loading_converter = None;
            self.error =
                Some("The preview worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn scan(&mut self, root: &Path, recorded: Option<&super::helpers::ResultFiles>) {
        self.serial += 1;
        self.loading = true;
        self.load_started = Some(Instant::now());
        self.loading_converter = None;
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
                self.load_started = None;
                self.error =
                    Some("Recorded files are unavailable until the task records load.".into());
                return;
            };
            self.recorded_revision = source.revision.clone();
            Request::Recorded(self.serial, source.clone())
        } else {
            Request::Scan(self.serial, root.into(), self.show_hidden)
        };
        if self.tx.send(request).is_err() {
            self.loading = false;
            self.load_started = None;
            self.error =
                Some("The file worker is unavailable. Reopen the desktop to retry.".into());
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some((_, at)) = &self.toast {
            if at.elapsed() >= Duration::from_secs(3) {
                self.toast = None;
            }
        }
        while let Ok(result) = self.external_rx.try_recv() {
            match result {
                ExternalEvent::Opened(id, result) => {
                    if self.external_pending == Some(id) {
                        self.external_pending = None;
                    }
                    match result {
                        Ok(Some(dir)) => self.external_files.push(dir),
                        Ok(None) => {}
                        Err(error) if id == self.external_serial => {
                            self.external_error = Some(error)
                        }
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
                    self.load_started = None;
                    self.loading_converter = None;
                    match result {
                        Ok(c) => self.catalog = c,
                        Err(e) => self.error = Some(e),
                    }
                }
                Response::Preview(id, result) if id == self.serial => {
                    self.loading = false;
                    self.load_started = None;
                    self.loading_converter = None;
                    match result {
                        Ok(Decoded { body, note, meta }) => {
                            if let Some(m) = meta {
                                self.file_meta = Some(m);
                            }
                            if let Body::Parameters(_, _, datasets) = &body {
                                self.table = data_view::TableView::with_header(
                                    datasets.first().and_then(|d| d.header),
                                );
                            }
                            if let Body::Bytes(page) = &body {
                                self.source_text = page.prefer_text;
                            }
                            if matches!(&body, Body::Database(_)) {
                                self.table = data_view::TableView::with_header(Some(true));
                            }
                            // Only workspace Markdown renders local `file://` images via egui's
                            // image cache; invalidate only the URIs referenced by this document.
                            if let (Body::Text(text, true), Some(Source::File(path))) =
                                (&body, &self.source)
                            {
                                if let Some(parent) = path.parent() {
                                    document::forget_local_images_for(ctx, text, parent);
                                }
                            }
                            self.primary_renderer_id = match &body {
                                Body::Registry(view) => Some(view.renderer_id().to_owned()),
                                _ => None,
                            };
                            let body = match body {
                                Body::Image(image, info) => {
                                    self.texture = Some(ctx.load_texture(
                                        "artifact-preview",
                                        image,
                                        egui::TextureOptions::LINEAR,
                                    ));
                                    Body::UploadedImage(info)
                                }
                                other => other,
                            };
                            self.native_document = match &body {
                                Body::Native(document) => Some(document.clone()),
                                _ => None,
                            };
                            self.decoded = Some(Decoded {
                                body,
                                note,
                                meta: None,
                            });
                            if let Some(document) = self.native_document() {
                                self.white_paper = document.white_background;
                                self.image_mat = if document.white_background {
                                    ImageMat::Paper
                                } else {
                                    ImageMat::Dark
                                };
                                self.load_native_page(document, 0);
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Response::AltRegistry(id, renderer_id, result) if id == self.alt_serial => {
                    self.alt_loading = false;
                    self.alt_started = None;
                    match result {
                        Ok(Decoded {
                            body: Body::Registry(view),
                            meta,
                            ..
                        }) => {
                            if self.file_meta.is_none() {
                                self.file_meta = meta;
                            }
                            self.alt_views.insert(renderer_id, view);
                            self.alt_error = None;
                        }
                        Ok(_) => {
                            self.alt_error =
                                Some("Renderer returned an unexpected view type.".into());
                        }
                        Err(e) => self.alt_error = Some(e),
                    }
                }
                Response::AltSource(id, result) if id == self.alt_serial => {
                    self.alt_loading = false;
                    self.alt_started = None;
                    match result {
                        Ok(decoded) => {
                            if self.file_meta.is_none() {
                                self.file_meta = decoded.meta.clone();
                            }
                            self.alt_source = Some(decoded);
                            self.alt_error = None;
                        }
                        Err(e) => self.alt_error = Some(e),
                    }
                }
                Response::AltHex(id, result) if id == self.alt_serial => {
                    self.alt_loading = false;
                    self.alt_started = None;
                    match result {
                        Ok(Decoded {
                            body: Body::Bytes(page),
                            meta,
                            ..
                        }) => {
                            if self.file_meta.is_none() {
                                self.file_meta = meta;
                            }
                            self.alt_hex = Some(page);
                            self.alt_error = None;
                        }
                        Ok(_) => {
                            self.alt_error = Some("Could not load raw byte page.".into());
                        }
                        Err(e) => self.alt_error = Some(e),
                    }
                }
                Response::BytePage(id, target, result)
                    if (target == BytePageTarget::Primary && id == self.serial)
                        || (target != BytePageTarget::Primary && id == self.alt_serial) =>
                {
                    match target {
                        BytePageTarget::AltHex => {
                            self.alt_loading = false;
                            self.alt_started = None;
                            match result {
                                Ok(page) => {
                                    self.alt_hex = Some(page);
                                    self.alt_error = None;
                                }
                                Err(reason) => self.alt_error = Some(reason),
                            }
                        }
                        BytePageTarget::AltSource => {
                            self.alt_loading = false;
                            self.alt_started = None;
                            match (result, &mut self.alt_source) {
                                (Ok(mut page), Some(view)) => {
                                    page.prefer_text = true;
                                    view.body = Body::Bytes(page);
                                    self.alt_error = None;
                                }
                                (Err(reason), _) => self.alt_error = Some(reason),
                                _ => {}
                            }
                        }
                        BytePageTarget::Primary => {
                            self.loading = false;
                            self.load_started = None;
                            self.loading_converter = None;
                            match (result, &mut self.decoded) {
                                (Ok(page), Some(view)) => view.body = Body::Bytes(page),
                                (Err(reason), _) => self.error = Some(reason),
                                _ => {}
                            }
                        }
                    }
                }
                Response::NativePage(id, result) if id == self.serial => {
                    self.loading = false;
                    self.load_started = None;
                    self.loading_converter = None;
                    match result {
                        Ok(Decoded { body, note, .. }) => {
                            let body = match body {
                                Body::Image(image, info) => {
                                    let sampling = if self
                                        .native_document
                                        .as_ref()
                                        .is_some_and(|doc| doc.pdf_count().is_some())
                                    {
                                        page_view::SAMPLING
                                    } else {
                                        egui::TextureOptions::LINEAR
                                    };
                                    self.texture =
                                        Some(ctx.load_texture("native-page", image, sampling));
                                    self.native_info = info.clone();
                                    Body::UploadedImage(info)
                                }
                                other => {
                                    self.texture = None;
                                    self.model.reset();
                                    if let Body::Parameters(_, _, datasets) = &other {
                                        self.table = data_view::TableView::with_header(
                                            datasets.first().and_then(|d| d.header),
                                        );
                                    }
                                    other
                                }
                            };
                            self.decoded = Some(Decoded {
                                body,
                                note,
                                meta: None,
                            });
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
                ui.label("Built-in views include images and animation, documents and code, notebooks, diffs, diagrams, structured YAML/TOML/XML, workbook sheets, JSON, CSV, SQLite tables, 3D geometry (STL/OBJ/GLB/3MF), WAV, MIDI, ZIP, and native Zstandard.");
                ui.label("Any readable file can switch non-destructively between rendered, structured, source, and paged hexadecimal views.");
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
            document::forget_local_images(ui.ctx());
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
                let folder_ink = theme::palette(ui).ink(theme::ACCENT);
                for folder in folders {
                    ui.horizontal(|ui|{
                        theme::glyph(ui,theme::Icon::Folder,folder_ink);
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
        match &self.active_slot {
            ViewSlot::Hex => return "Byte inspector",
            ViewSlot::Source => return "Source text",
            ViewSlot::Registry(id) => {
                if let Some(view) = self.alt_views.get(id) {
                    return view.label();
                }
            }
            ViewSlot::Primary => {}
        }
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
            Some(Body::Registry(view)) => view.label(),
            _ => "File preview",
        }
    }

    fn active_registry_chips(&self) -> Vec<MetadataChip> {
        match &self.active_slot {
            ViewSlot::Primary => match self.decoded.as_ref().map(|d| &d.body) {
                Some(Body::Registry(view)) => view.metadata_chips(),
                _ => Vec::new(),
            },
            ViewSlot::Registry(id) => self
                .alt_views
                .get(id)
                .map(|view| view.metadata_chips())
                .unwrap_or_default(),
            ViewSlot::Source | ViewSlot::Hex => Vec::new(),
        }
    }

    fn build_view_pills(&self) -> Vec<(ViewSlot, String, String)> {
        let mut pills: Vec<(ViewSlot, String, String)> = Vec::new();
        let format_id = self
            .file_meta
            .as_ref()
            .map(|m| m.format_id.as_str())
            .unwrap_or("");
        if let Some(decoded) = &self.decoded {
            let (label, tip) = if let (
                Some(doc),
                Body::Native(_) | Body::Image(..) | Body::UploadedImage(_),
            ) = (&self.native_document, &decoded.body)
            {
                ("Rendered".to_owned(), doc.kind.to_owned())
            } else {
                match &decoded.body {
                    Body::Native(doc) => ("Rendered".to_owned(), doc.kind.to_owned()),
                    Body::Image(..) | Body::UploadedImage(_) => {
                        if format_id == "svg" {
                            ("Vector".to_owned(), "Rendered SVG vector preview".to_owned())
                        } else {
                            ("Image".to_owned(), "Raster image viewport".to_owned())
                        }
                    }
                    Body::Animation(_) => {
                        ("Animation".to_owned(), "Animated frame player".to_owned())
                    }
                    Body::Mesh(_) => {
                        ("3D Model".to_owned(), "Interactive 3D mesh viewport".to_owned())
                    }
                    Body::Table(..) => (
                        "Table / Plot".to_owned(),
                        "Interactive table, record inspector, and numeric plot".to_owned(),
                    ),
                    Body::Parameters(..) => (
                        "Parameters".to_owned(),
                        "Structured tree and discovered datasets".to_owned(),
                    ),
                    Body::Archive(..) => {
                        ("Archive".to_owned(), "Browsable package catalog".to_owned())
                    }
                    Body::Wasm(..) => (
                        "Interface".to_owned(),
                        "WebAssembly exports and imports".to_owned(),
                    ),
                    Body::Html(_) => (
                        "Document".to_owned(),
                        "Structured HTML reading view".to_owned(),
                    ),
                    Body::Text(_, true) => ("Document".to_owned(), "Rendered Markdown".to_owned()),
                    Body::Text(_, false) => {
                        ("Source".to_owned(), "Syntax-highlighted source".to_owned())
                    }
                    Body::Book(book) => {
                        (book.kind.to_owned(), format!("Built-in {} view", book.kind))
                    }
                    Body::Database(_) => ("Tables".to_owned(), "Read-only SQLite browser".to_owned()),
                    Body::Wave(_) => ("Waveform".to_owned(), "PCM audio waveform".to_owned()),
                    Body::Score(_) => ("Piano Roll".to_owned(), "MIDI note sequence".to_owned()),
                    Body::Logic(_) => {
                        ("Logic Trace".to_owned(), "Digital waveform trace".to_owned())
                    }
                    Body::Stitches(_) => {
                        ("Stitches".to_owned(), "Tajima DST stitch plan".to_owned())
                    }
                    Body::Bytes(_) => {
                        ("Hex".to_owned(), "Paged hexadecimal and text bytes".to_owned())
                    }
                    Body::Registry(view) => (
                        view.label().to_owned(),
                        format!("Renderer: {}", view.renderer_id()),
                    ),
                }
            };
            pills.push((ViewSlot::Primary, label, tip));
        }

        // Always query the live RendererRegistry alongside the active built-in viewer.
        let mut live_offers: Vec<RendererOffer> = Vec::new();
        if let Some(meta) = &self.file_meta {
            live_offers = renderers::RendererRegistry::standard()
                .match_all(&meta.probe, RenderProfile::FullDesk);
        }
        let primary_body = self.decoded.as_ref().map(|d| &d.body);
        let native_active = self.native_document.is_some();
        for offer in live_offers {
            if self.primary_renderer_id.as_deref() == Some(offer.id.as_str()) {
                continue;
            }
            if matches!(offer.group, RendererGroup::Binary | RendererGroup::Source) {
                continue;
            }
            let duplicated_builtin = match (offer.id.as_str(), primary_body) {
                ("builtin.json_tree", Some(Body::Parameters(..))) => true,
                ("builtin.office", Some(Body::Book(_))) => true,
                ("builtin.csv_table", Some(Body::Table(..))) => true,
                (
                    "builtin.image" | "builtin.svg",
                    Some(Body::Image(..) | Body::UploadedImage(_) | Body::Animation(_)),
                ) if !native_active => true,
                ("builtin.markdown", Some(Body::Text(_, true))) => true,
                ("builtin.html", Some(Body::Html(_))) => true,
                _ => false,
            };
            if duplicated_builtin {
                continue;
            }
            if pills
                .iter()
                .any(|(_, existing, _)| existing.eq_ignore_ascii_case(&offer.label))
            {
                continue;
            }
            pills.push((ViewSlot::Registry(offer.id), offer.label, offer.description));
        }

        let primary_has_text = matches!(
            self.decoded.as_ref().map(|d| &d.body),
            Some(
                Body::Text(_, true)
                    | Body::Html(_)
                    | Body::Table(..)
                    | Body::Parameters(..)
                    | Body::Registry(_)
            )
        );
        let meta_is_text = self.file_meta.as_ref().is_some_and(|m| m.is_text);
        if (meta_is_text || primary_has_text)
            && !pills
                .iter()
                .any(|(_, existing, _)| existing.eq_ignore_ascii_case("source"))
        {
            pills.push((
                ViewSlot::Source,
                "Source".to_owned(),
                "Inspect syntax-highlighted raw source text".to_owned(),
            ));
        }
        if !pills
            .iter()
            .any(|(_, existing, _)| existing.eq_ignore_ascii_case("hex"))
        {
            pills.push((
                ViewSlot::Hex,
                "Hex".to_owned(),
                "Inspect paged hexadecimal bytes without losing the primary view".to_owned(),
            ));
        }
        pills
    }

    fn active_supports_find(&self) -> bool {
        match &self.active_slot {
            ViewSlot::Source => true,
            ViewSlot::Hex => false,
            ViewSlot::Registry(id) => self
                .alt_views
                .get(id)
                .is_some_and(|v| v.capabilities().searchable),
            ViewSlot::Primary => match self.decoded.as_ref().map(|d| &d.body) {
                Some(Body::Text(..) | Body::Archive(..) | Body::Wasm(..)) => true,
                Some(Body::Registry(v)) => v.capabilities().searchable,
                _ => false,
            },
        }
    }

    fn render_switcher_bar(&mut self, ui: &mut egui::Ui) {
        if self.source.is_none() || (self.decoded.is_none() && self.file_meta.is_none() && self.error.is_none()) {
            return;
        }
        let pills = self.build_view_pills();
        if pills.is_empty() {
            return;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let searchable = self.active_supports_find();
        let mut clicked_slot: Option<ViewSlot> = None;
        let mut toggle_find = false;

        let bar = egui::Frame::new()
            .fill(p.header)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.spacing_mut().interact_size.y = 22.0_f32;
                egui::Sides::new()
                    .height(22.0_f32)
                    .shrink_left()
                    .spacing(8.0_f32)
                    .show(
                    ui,
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            for (slot, label, tip) in &pills {
                                let active = &self.active_slot == slot;
                                let fill = if active { p.selection } else { p.plinth };
                                let fg = if active {
                                    p.ink_on(p.accent, fill)
                                } else {
                                    p.ink_on(p.text, fill)
                                };
                                let stroke_col = if active {
                                    fg.gamma_multiply(0.55_f32)
                                } else {
                                    p.hairline
                                };
                                let mut rt = egui::RichText::new(label)
                                    .size(12.0_f32)
                                    .color(fg);
                                if active {
                                    rt = rt.strong();
                                }
                                let resp = ui
                                    .add(
                                        egui::Button::new(rt)
                                            .small()
                                            .fill(fill)
                                            .stroke(egui::Stroke::new(
                                                if active { 1.0_f32 } else { 0.75_f32 },
                                                stroke_col,
                                            ))
                                            .corner_radius(5),
                                    )
                                    .on_hover_text(tip);
                                if resp.clicked() {
                                    clicked_slot = Some(slot.clone());
                                }
                            }
                        });
                    },
                    |ui| {
                        if searchable {
                            let active = self.find_open;
                            let fill = if active { p.selection } else { p.plinth };
                            let fg = if active {
                                p.ink_on(p.accent, fill)
                            } else {
                                p.ink_on(p.muted, fill)
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Find")
                                            .size(11.5_f32)
                                            .color(fg),
                                    )
                                    .small()
                                    .fill(fill)
                                    .stroke(egui::Stroke::new(0.75_f32, p.hairline))
                                    .corner_radius(5),
                                )
                                .on_hover_text("Find in view (Ctrl+F)")
                                .clicked()
                            {
                                toggle_find = true;
                            }
                        }
                    },
                );
            });
        design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
        ui.add_space(5.0_f32);

        if let Some(slot) = clicked_slot {
            self.switch_view(slot);
        }
        if toggle_find {
            if self.find_open {
                self.dismiss_find();
            } else {
                self.focus_find();
            }
        }
    }

    fn active_searchable_text(&self) -> Option<&str> {
        match &self.active_slot {
            ViewSlot::Primary => match self.decoded.as_ref().map(|d| &d.body) {
                Some(Body::Text(text, _)) => Some(text.as_str()),
                _ => None,
            },
            ViewSlot::Source => match self.decoded.as_ref().map(|d| &d.body) {
                Some(Body::Text(text, _))
                | Some(Body::Table(_, text))
                | Some(Body::Parameters(_, text, _)) => Some(text.as_str()),
                _ => match self.alt_source.as_ref().map(|d| &d.body) {
                    Some(Body::Text(text, _)) => Some(text.as_str()),
                    _ => None,
                },
            },
            _ => None,
        }
    }

    fn render_find_bar(&mut self, ui: &mut egui::Ui) {
        if !self.find_open {
            return;
        }
        let p = theme::palette(ui);
        let mut close_find = false;
        let mut step: i32 = 0;
        let mut query_changed = false;

        let match_info: Option<(usize, usize, usize, String)> =
            self.active_searchable_text().and_then(|text| {
                let q = self.find_query.trim();
                if q.is_empty() {
                    return None;
                }
                let hits = find_matching_lines(text, q, 5000);
                if hits.is_empty() {
                    return Some((0, 0, 0, String::new()));
                }
                let idx = self.find_match_idx % hits.len();
                let (line_no, byte_off, excerpt) = hits[idx];
                Some((hits.len(), line_no, byte_off, excerpt.chars().take(90).collect()))
            });

        egui::Frame::new()
            .fill(p.panel)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Find")
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.find_query)
                            .hint_text("Search in view…")
                            .desired_width(210.0_f32.min((ui.available_width() - 120.0_f32).max(90.0_f32))),
                    );
                    if self.focus_find_input {
                        resp.request_focus();
                        self.focus_find_input = false;
                    }
                    if resp.changed() {
                        self.find_match_idx = 0;
                        query_changed = true;
                    }
                    if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_find = true;
                    }
                    if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if ui.input(|i| i.modifiers.shift) {
                            step = -1;
                        } else {
                            step = 1;
                        }
                    }
                    if let Some((total, line_no, _, ref excerpt)) = match_info {
                        if total == 0 {
                            viewer_pill(ui, "No matches", p.ink_on(theme::ACCENT, p.plinth), p);
                        } else {
                            let current = (self.find_match_idx % total) + 1;
                            viewer_pill(
                                ui,
                                &format!("{current} / {total} · L{line_no}"),
                                p.accent,
                                p,
                            );
                            if ui.small_button("Prev").clicked() {
                                step = -1;
                            }
                            if ui.small_button("Next").clicked() {
                                step = 1;
                            }
                            if !excerpt.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(excerpt)
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    )
                                    .truncate(),
                                );
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Close find (Esc)").clicked() {
                            close_find = true;
                        }
                    });
                });
            });
        ui.add_space(4.0_f32);

        if step != 0 {
            if let Some((total, _, _, _)) = match_info {
                if total > 0 {
                    self.find_match_idx = if step > 0 {
                        (self.find_match_idx + 1) % total
                    } else {
                        (self.find_match_idx + total - 1) % total
                    };
                    if let Some(text) = self.active_searchable_text() {
                        let hits = find_matching_lines(text, &self.find_query, 5000);
                        if let Some(&(_, offset, _)) = hits.get(self.find_match_idx) {
                            if text.len() > 64 * 1024 {
                                self.text_page = offset / (12 * 1024);
                            }
                        }
                    }
                }
            }
        } else if query_changed {
            if let Some((total, _, offset, _)) = match_info {
                if total > 0 {
                    if let Some(text) = self.active_searchable_text() {
                        if text.len() > 64 * 1024 {
                            self.text_page = offset / (12 * 1024);
                        }
                    }
                }
            }
        }

        if close_find {
            self.dismiss_find();
            // Propagate empty query to any active RenderedView
            match &self.active_slot {
                ViewSlot::Primary => {
                    if let Some(Body::Registry(view)) = self.decoded.as_mut().map(|d| &mut d.body) {
                        view.on_command(ViewCommand::Find(String::new()), ui.ctx());
                    }
                }
                ViewSlot::Registry(id) => {
                    if let Some(view) = self.alt_views.get_mut(id) {
                        view.on_command(ViewCommand::Find(String::new()), ui.ctx());
                    }
                }
                _ => {}
            }
        }
    }

    fn render_bottom_metadata_bar(&self, ui: &mut egui::Ui) {
        if self.source.is_none() || ui.available_height() < 90.0_f32 {
            return;
        }
        let Some(meta) = &self.file_meta else {
            return;
        };
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let chips = self.active_registry_chips();
        let source_label = self
            .source
            .as_ref()
            .map(Source::label)
            .unwrap_or_default();
        let toast_msg = self.toast.as_ref().map(|(msg, _)| msg.clone());

        egui::TopBottomPanel::bottom(egui::Id::new(("artifact-meta-bar", self.instance_id)))
            .show_separator_line(false)
            .default_height(34.0_f32)
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(egui::Stroke::new(0.75_f32, p.hairline))
                    .corner_radius(5)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show_inside(ui, |ui| {
                ui.spacing_mut().interact_size.y = 20.0_f32;
                egui::Sides::new()
                    .height(20.0_f32)
                    .shrink_left()
                    .spacing(8.0_f32)
                    .show(
                        ui,
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                                let fmt_tag = if meta.format_id.is_empty() {
                                    meta.probe.presentation.tag.to_owned()
                                } else {
                                    meta.format_id.to_uppercase()
                                };
                                format_tag_pill(
                                    ui,
                                    &fmt_tag,
                                    meta.probe.presentation.color,
                                    p,
                                    dark,
                                );
                                ui.label(
                                    egui::RichText::new(size_label(meta.size))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.text),
                                )
                                .on_hover_text(format!("{} bytes", format_u64(meta.size)));
                                ui.label(egui::RichText::new("·").size(11.5_f32).color(p.muted));
                                let enc = if meta.line_ending.is_empty() {
                                    meta.encoding.to_owned()
                                } else {
                                    format!("{} · {}", meta.encoding, meta.line_ending)
                                };
                                ui.label(
                                    egui::RichText::new(enc)
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                                if let Some(conv) = &meta.converter_label {
                                    if self.native_document.is_some()
                                        && self.active_slot == ViewSlot::Primary
                                    {
                                        ui.label(
                                            egui::RichText::new("·").size(11.5_f32).color(p.muted),
                                        );
                                        ui.label(
                                            egui::RichText::new(conv)
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    }
                                }
                                for chip in &chips {
                                    let col = chip.tone.unwrap_or(p.muted);
                                    viewer_pill(ui, &chip.label, col, p);
                                }
                            });
                        },
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            if let Some(msg) = &toast_msg {
                                viewer_pill(ui, msg, theme::GREEN, p);
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&meta.provenance)
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&source_label);
                        },
                    );
            });
    }

    fn preview(&mut self, ui: &mut egui::Ui, show_header: bool) {
        ui.push_id(("studio-viewer-instance", self.instance_id), |ui| {
            self.preview_inner(ui, show_header);
        });
    }

    fn preview_inner(&mut self, ui: &mut egui::Ui, show_header: bool) {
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
            if let Some(source) = self.source.clone() {
                let p = theme::palette(ui);
                let name = source.name();
                let ext = extension(Path::new(&name));
                let kind_caption = self.preview_kind().to_owned();
                let source_label = source.label();
                let can_ext = self.external_pending.is_none();
                egui::Sides::new()
                    .height(44.0_f32)
                    .shrink_left()
                    .spacing(8.0_f32)
                    .show(
                    ui,
                    |ui| {
                        let (stamp, _) = ui.allocate_exact_size(
                            egui::vec2(39.0_f32, 43.0_f32),
                            egui::Sense::hover(),
                        );
                        design::file_stamp(ui, stamp, &ext);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0_f32;
                            ui.label(design::caption(&kind_caption, p.muted));
                            let title_text = if is_display_safe(&name) {
                                design::display(&name, 27.0_f32)
                            } else {
                                egui::RichText::new(&name).size(20.0_f32).strong()
                            };
                            ui.add(egui::Label::new(title_text).truncate())
                                .on_hover_text(&source_label);
                        });
                    },
                    |ui| {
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
                                ui.ctx().copy_text(source_label.clone());
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    can_ext,
                                    egui::Button::new("Open in external application"),
                                )
                                .clicked()
                            {
                                external = Some((source.clone(), false));
                                ui.close();
                            }
                            if ui
                                .add_enabled(can_ext, egui::Button::new("Open with…"))
                                .clicked()
                            {
                                external = Some((source.clone(), true));
                                ui.close();
                            }
                            if let Source::File(path) = &source {
                                if ui
                                    .add_enabled(
                                        can_ext,
                                        egui::Button::new("Open containing folder"),
                                    )
                                    .clicked()
                                {
                                    if let Some(parent) = path.parent() {
                                        external = Some((Source::File(parent.into()), false));
                                    }
                                    ui.close();
                                }
                            }
                        });
                    },
                );
                ui.add_space(6.0_f32);
            }
        }
        if self.source.as_ref().is_some_and(|s| category(Path::new(&s.name())) == 8)
            || self.native_document.as_ref().is_some_and(|d| d.media)
            || matches!(self.decoded.as_ref().map(|d| &d.body), Some(Body::Wave(_)))
        {
            if ui
                .add_enabled(
                    self.external_pending.is_none(),
                    egui::Button::new("Play in media player"),
                )
                .clicked()
            {
                if let Some(source) = self.source.clone() {
                    let how = if matches!(
                        self.decoded.as_ref().map(|d| &d.body),
                        Some(Body::Score(_))
                    ) {
                        OpenWith::Default
                    } else {
                        OpenWith::Player
                    };
                    self.open_in(ui.ctx(), source, how);
                }
            }
        }
        if bytes {
            self.switch_view(ViewSlot::Hex);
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
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Opening externally or waiting for application selection…");
            });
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

        // Multi-View Switcher Pill Bar + optional inline Find bar
        self.render_switcher_bar(ui);
        self.render_find_bar(ui);

        // Anchor the calm bottom metadata bar BEFORE drawing the body so available_size()
        // reserves its height cleanly for images, meshes, tables, and scroll areas.
        self.render_bottom_metadata_bar(ui);

        // Native document controls (only when Primary view is active)
        if self.active_slot == ViewSlot::Primary {
            if let Some(document) = self.native_document() {
                let mut page = self.native_page;
                ui.horizontal_wrapped(|ui| {
                    if let Some(count) = document.pdf_count() {
                        let mut number = page + 1;
                        ui.push_id(("page-reader", self.serial), |ui| {
                            page_view::navigation(ui, &mut number, Some(count), &mut self.page_jump);
                            if self.orientation.control(ui) {
                                self.image_pan = egui::Vec2::ZERO;
                            }
                        });
                        page = number - 1;
                    } else if document.layers.is_some() {
                        ui.selectable_value(&mut self.drawing_layers.open, false, "Drawing");
                        ui.selectable_value(&mut self.drawing_layers.open, true, "Layer register");
                    } else if document.labels.len() > 1 {
                        if ui
                            .add_enabled(page > 0, egui::Button::new("Previous"))
                            .clicked()
                        {
                            page -= 1;
                        }
                        egui::ComboBox::from_id_salt("native-preview-page")
                            .selected_text(&document.labels[page])
                            .show_ui(ui, |ui| {
                                for (index, label) in document.labels.iter().enumerate() {
                                    ui.selectable_value(&mut page, index, label);
                                }
                            });
                        if ui
                            .add_enabled(
                                page + 1 < document.labels.len(),
                                egui::Button::new("Next"),
                            )
                            .clicked()
                        {
                            page += 1;
                        }
                        ui.weak(format!("{} / {}", page + 1, document.labels.len()));
                    } else if let Some(first) = document.labels.first() {
                        ui.weak(first);
                    }
                    ui.menu_button("Rendering details", |ui| {
                        ui.set_max_width(440.0_f32);
                        ui.add(egui::Label::new(&document.summary).wrap());
                        if !document.diagnostics.trim().is_empty() {
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .max_height(150.0_f32)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&document.diagnostics).monospace(),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        }
                    });
                });
                if let Some(register) = document.layers.as_ref().filter(|_| self.drawing_layers.open)
                {
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt(("drawing-register", self.serial))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if let Some(source) = &self.source {
                                self.drawing_layers.show(ui, register, &source.name());
                            }
                        });
                    return;
                }
                if page != self.native_page {
                    self.load_native_page(document, page);
                }
            }
        }

        // Secondary slot rendering (Hex / Source / Registry) — NEVER destroys primary!
        let active_slot = self.active_slot.clone();
        if active_slot != ViewSlot::Primary {
            let mut deferred_switch: Option<ViewSlot> = None;
            let mut deferred_actions: Vec<ShellAction> = Vec::new();
            let mut deferred_alt_byte_page: Option<(Arc<std::fs::File>, u64, BytePageTarget)> =
                None;
            let mut retry_alt = false;
            let mut open_ext = false;

            if self.alt_loading {
                let converter_hint = match &active_slot {
                    ViewSlot::Registry(id) => Some(id.as_str()),
                    ViewSlot::Source => Some("Source reader"),
                    ViewSlot::Hex => Some("Byte inspector"),
                    ViewSlot::Primary => None,
                };
                if render_loading_card(
                    ui,
                    "Preparing view…",
                    converter_hint,
                    self.alt_started,
                    "Cancel loading this alternate view and return to the primary view.",
                ) {
                    self.alt_cancel.cancel();
                    self.alt_serial += 1;
                    self.alt_loading = false;
                    self.alt_started = None;
                    deferred_switch = Some(ViewSlot::Primary);
                }
            } else if let Some(err) = self.alt_error.clone() {
                let has_primary = self.decoded.is_some();
                match render_diagnostics_card(
                    ui,
                    "Alternate view unavailable",
                    &err,
                    active_slot != ViewSlot::Source
                        && self.file_meta.as_ref().is_some_and(|m| m.is_text),
                    active_slot != ViewSlot::Hex && self.source.is_some(),
                    has_primary,
                    self.source.is_some() && self.external_pending.is_none(),
                ) {
                    DiagAction::BackPrimary => deferred_switch = Some(ViewSlot::Primary),
                    DiagAction::InspectSource => deferred_switch = Some(ViewSlot::Source),
                    DiagAction::InspectHex => deferred_switch = Some(ViewSlot::Hex),
                    DiagAction::Retry => retry_alt = true,
                    DiagAction::OpenExternal => open_ext = true,
                    DiagAction::None => {}
                }
            } else {
                match active_slot.clone() {
                    ViewSlot::Hex => {
                        if let Some(page) = &self.alt_hex {
                            if let Some(index) = page.ui(ui, &mut self.alt_hex_text) {
                                deferred_alt_byte_page =
                                    Some((page.file.clone(), index, BytePageTarget::AltHex));
                            }
                        } else if let Some(Body::Bytes(page)) =
                            self.decoded.as_ref().map(|d| &d.body)
                        {
                            if let Some(index) = page.ui(ui, &mut self.source_text) {
                                deferred_alt_byte_page =
                                    Some((page.file.clone(), index, BytePageTarget::Primary));
                            }
                        }
                    }
                    ViewSlot::Source => {
                        let lang = self
                            .source
                            .as_ref()
                            .map(|s| extension(Path::new(&s.name())))
                            .unwrap_or_default();
                        let badge = document::language_label(&lang);
                        let serial = self.serial;
                        match self.decoded.as_ref().map(|d| &d.body) {
                            Some(Body::Html(doc)) => {
                                let mut show_src = true;
                                doc.show(ui, &mut show_src, &mut self.text_page);
                                if !show_src {
                                    deferred_switch = Some(ViewSlot::Primary);
                                }
                            }
                            Some(Body::Text(text, _)) => {
                                render_code_plate(
                                    ui,
                                    text,
                                    &lang,
                                    &badge,
                                    serial,
                                    &mut self.text_page,
                                    &mut self.code_wrap,
                                );
                            }
                            Some(Body::Table(_, text)) => {
                                render_code_plate(
                                    ui,
                                    text,
                                    "text",
                                    &badge,
                                    serial,
                                    &mut self.text_page,
                                    &mut self.code_wrap,
                                );
                            }
                            Some(Body::Parameters(_, text, _)) => {
                                render_code_plate(
                                    ui,
                                    text,
                                    "json",
                                    "JSON",
                                    serial,
                                    &mut self.text_page,
                                    &mut self.code_wrap,
                                );
                            }
                            _ => {
                                if let Some(alt) = &self.alt_source {
                                    if !alt.note.is_empty() {
                                        render_note_banner(ui, &alt.note, false);
                                    }
                                    match &alt.body {
                                        Body::Text(text, _) => {
                                            render_code_plate(
                                                ui,
                                                text,
                                                &lang,
                                                &badge,
                                                serial,
                                                &mut self.text_page,
                                                &mut self.code_wrap,
                                            );
                                        }
                                        Body::Bytes(page) => {
                                            let mut text_mode = true;
                                            if let Some(index) = page.ui(ui, &mut text_mode) {
                                                deferred_alt_byte_page = Some((
                                                    page.file.clone(),
                                                    index,
                                                    BytePageTarget::AltSource,
                                                ));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    ViewSlot::Registry(id) => {
                        if let Some(view) = self.alt_views.get_mut(&id) {
                            if self.find_open && self.find_query != self.last_dispatched_find {
                                view.on_command(
                                    ViewCommand::Find(self.find_query.clone()),
                                    ui.ctx(),
                                );
                                self.last_dispatched_find = self.find_query.clone();
                            }
                            view.ui(ui, &mut deferred_actions);
                        }
                    }
                    ViewSlot::Primary => {}
                }
            }

            if let Some((file, index, target)) = deferred_alt_byte_page {
                if target == BytePageTarget::Primary {
                    self.serial += 1;
                    self.loading = self
                        .tx
                        .send(Request::BytePage(self.serial, file, index, target))
                        .is_ok();
                    self.load_started = self.loading.then(Instant::now);
                    if !self.loading {
                        self.error = Some("The file reader is unavailable.".into());
                    }
                } else {
                    self.alt_serial += 1;
                    self.alt_loading = self
                        .tx
                        .send(Request::BytePage(self.alt_serial, file, index, target))
                        .is_ok();
                    self.alt_started = self.alt_loading.then(Instant::now);
                    if !self.alt_loading {
                        self.alt_error = Some("The file reader is unavailable.".into());
                    }
                }
            }
            if retry_alt {
                let target = active_slot.clone();
                if let ViewSlot::Registry(id) = &target {
                    self.alt_views.remove(id);
                } else if target == ViewSlot::Source {
                    self.alt_source = None;
                } else if target == ViewSlot::Hex {
                    self.alt_hex = None;
                }
                self.alt_error = None;
                self.switch_view(target);
            }
            if open_ext {
                if let Some(source) = self.source.clone() {
                    self.open_external(ui.ctx(), source, false);
                }
            }
            if let Some(slot) = deferred_switch {
                self.switch_view(slot);
            }
            self.handle_shell_actions(ui.ctx(), deferred_actions);
            return;
        }

        // Primary loading state (with spinner + active converter + elapsed seconds)
        if self.loading {
            let label = if self.source.is_some() {
                "Preparing preview…"
            } else if self.recorded {
                "Preparing recorded file list…"
            } else {
                "Reading workspace file list…"
            };
            if render_loading_card(
                ui,
                label,
                self.loading_converter.as_deref(),
                self.load_started,
                "Stop an owned native converter and dismiss this request. Other decoding may finish, but its result will not open.",
            ) {
                self.cancel.cancel();
                self.serial += 1;
                self.loading = false;
                self.load_started = None;
                self.loading_converter = None;
                self.cancelled = true;
            }
            return;
        }

        // Primary error / cancelled state (collapsible diagnostics card + automatic fallbacks)
        if self.error.is_some() || self.cancelled {
            let title = if self.cancelled {
                "Preview request cancelled"
            } else {
                "Preview unavailable"
            };
            let raw_err = self
                .error
                .clone()
                .unwrap_or_else(|| "Preview request cancelled.".into());
            let show_source = self.source.is_some()
                && self
                    .file_meta
                    .as_ref()
                    .map(|m| m.is_text)
                    .unwrap_or(true);
            match render_diagnostics_card(
                ui,
                title,
                &raw_err,
                show_source,
                self.source.is_some(),
                false,
                self.source.is_some() && self.external_pending.is_none(),
            ) {
                DiagAction::InspectSource => self.switch_view(ViewSlot::Source),
                DiagAction::InspectHex => self.switch_view(ViewSlot::Hex),
                DiagAction::OpenExternal => {
                    if let Some(source) = self.source.clone() {
                        self.open_external(ui.ctx(), source, false);
                    }
                }
                DiagAction::Retry => {
                    if let Some(document) = self.native_document() {
                        self.load_native_page(document, self.native_page);
                    } else if let Some(source) = self.source.clone() {
                        self.load(source);
                    } else {
                        self.initialized = false;
                    }
                }
                DiagAction::BackPrimary | DiagAction::None => {}
            }
            return;
        }

        // Empty state
        if self.decoded.is_none() {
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
                    ui.label(design::caption(
                        "Universal Inspector",
                        p.ink_on(p.accent, p.panel),
                    ));
                    ui.add_space(2.0_f32);
                    ui.label(design::display("Preview produced files", 28.0_f32));
                    ui.add_space(4.0_f32);
                    ui.label(
                        egui::RichText::new(
                            "Select an image, drawing, BOM table, notebook, diff, diagram, code module, document, 3D model, or archive.",
                        )
                        .color(p.muted),
                    );
                    ui.add_space(10.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        for tag in [
                            "CSV / BOM",
                            "CODE / JSON",
                            "NOTEBOOK",
                            "DIFF / DIAGRAM",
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
        }

        // Always surface `decoded.note`, even when `native_document.is_some()`!
        let note_text = self
            .decoded
            .as_ref()
            .map(|d| d.note.clone())
            .unwrap_or_default();
        if !note_text.is_empty() {
            render_note_banner(ui, &note_text, self.native_document.is_some());
        }
        ui.separator();

        // Prepare read-only metadata before borrowing `self.decoded` mutably.
        let source_name = self
            .source
            .as_ref()
            .map(Source::name)
            .unwrap_or_default();
        let source_ext = extension(Path::new(&source_name));
        let is_file_source = matches!(self.source, Some(Source::File(_)));
        let file_parent = match &self.source {
            Some(Source::File(path)) => path.parent().map(Path::to_path_buf),
            _ => None,
        };
        let mut archive_entry: Option<(ArchiveFormat, usize, String, Option<Source>)> = None;
        let mut deferred_switch: Option<ViewSlot> = None;
        let mut deferred_db: Option<(Arc<database::Database>, usize, usize)> = None;
        let mut deferred_byte_page: Option<(Arc<std::fs::File>, u64)> = None;
        let mut shell_actions: Vec<ShellAction> = Vec::new();
        let mut copy_toast: Option<String> = None;

        if let Some(decoded) = self.decoded.as_mut() {
            match &mut decoded.body {
                Body::Registry(view) => {
                    if self.find_open && self.find_query != self.last_dispatched_find {
                        view.on_command(ViewCommand::Find(self.find_query.clone()), ui.ctx());
                        self.last_dispatched_find = self.find_query.clone();
                    }
                    view.ui(ui, &mut shell_actions);
                }
                Body::Animation(sequence) => {
                    sequence.ui(
                        ui,
                        &mut self.animation,
                        &mut self.texture,
                        &mut self.image_zoom,
                        &mut self.image_pan,
                        &mut self.white_paper,
                    );
                }
                Body::Image(_, info) | Body::UploadedImage(info) => {
                    image_preview_mat(
                        ui,
                        self.texture.as_ref(),
                        &mut self.image_zoom,
                        &mut self.image_pan,
                        &mut self.image_mat,
                        info,
                        self.orientation,
                    );
                    self.white_paper = self.image_mat == ImageMat::Paper;
                }
                Body::Native(_) => {
                    image_preview_mat(
                        ui,
                        self.texture.as_ref(),
                        &mut self.image_zoom,
                        &mut self.image_pan,
                        &mut self.image_mat,
                        &self.native_info,
                        self.orientation,
                    );
                    self.white_paper = self.image_mat == ImageMat::Paper;
                }
                Body::Mesh(mesh) => self.model.ui(ui, mesh),
                Body::Wasm(module, size) => {
                    let dark = ui.visuals().dark_mode;
                    let p = theme::palette(ui);
                    viewer_toolbar(ui, |ui| {
                        format_tag_pill(
                            ui,
                            "WASM",
                            egui::Color32::from_rgb(132, 118, 198),
                            p,
                            dark,
                        );
                        viewer_pill(ui, &size_label(*size as u64), p.muted, p);
                        viewer_pill(
                            ui,
                            &format!(
                                "{} {} · {} {}",
                                module.exports.len(),
                                if module.exports.len() == 1 { "export" } else { "exports" },
                                module.imports.len(),
                                if module.imports.len() == 1 { "import" } else { "imports" }
                            ),
                            p.muted,
                            p,
                        );
                        if module.compute_exports && module.imports.is_empty() {
                            format_tag_pill(ui, "compute.wasm.v1", theme::GREEN, p, dark);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.wasm_filter.is_empty() && ui.small_button("×").clicked() {
                                self.wasm_filter.clear();
                            }
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.wasm_filter)
                                    .hint_text("Filter symbols…")
                                    .desired_width(180.0_f32),
                            );
                            if self.focus_wasm_filter {
                                resp.request_focus();
                                self.focus_wasm_filter = false;
                            }
                        });
                    });
                    ui.add_space(6.0_f32);
                    let filter_q = self.wasm_filter.trim().to_lowercase();
                    egui::ScrollArea::vertical()
                        .id_salt(("module-interface", self.serial))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (section_idx, (heading, entries)) in [
                                ("Exports", &module.exports),
                                ("Imports", &module.imports),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                if section_idx > 0 {
                                    ui.add_space(10.0_f32);
                                }
                                let mut filtered: Vec<(&str, &str)> = entries
                                    .iter()
                                    .filter(|(n, k)| {
                                        filter_q.is_empty()
                                            || n.to_lowercase().contains(&filter_q)
                                            || k.to_lowercase().contains(&filter_q)
                                    })
                                    .map(|(n, k)| (n.as_str(), k.as_str()))
                                    .collect();
                                match self.wasm_sort {
                                    WasmSort::NameAsc => filtered.sort_by(|a, b| a.0.cmp(b.0)),
                                    WasmSort::NameDesc => filtered.sort_by(|a, b| b.0.cmp(a.0)),
                                    WasmSort::KindAsc => {
                                        filtered.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)))
                                    }
                                    WasmSort::KindDesc => {
                                        filtered.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)))
                                    }
                                }
                                let frame = egui::Frame::new()
                                    .fill(p.panel)
                                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                                    .corner_radius(6)
                                    .inner_margin(0)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width().max(1.0_f32));
                                        // Table header bar
                                        egui::Frame::new()
                                            .fill(p.header)
                                            .inner_margin(egui::Margin::symmetric(10, 6))
                                            .show(ui, |ui| {
                                                let cur_sort = self.wasm_sort;
                                                let (left_sort, right_sort) = egui::Sides::new()
                                                    .height(20.0_f32)
                                                    .shrink_left()
                                                    .spacing(8.0_f32)
                                                    .show(
                                                        ui,
                                                        |ui| -> Option<WasmSort> {
                                                            let name_lbl = match cur_sort {
                                                                WasmSort::NameAsc => {
                                                                    format!(
                                                                        "{heading} ({})  ▲",
                                                                        filtered.len()
                                                                    )
                                                                }
                                                                WasmSort::NameDesc => {
                                                                    format!(
                                                                        "{heading} ({})  ▼",
                                                                        filtered.len()
                                                                    )
                                                                }
                                                                _ => format!(
                                                                    "{heading} ({})",
                                                                    filtered.len()
                                                                ),
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        egui::RichText::new(
                                                                            name_lbl,
                                                                        )
                                                                        .size(12.0_f32)
                                                                        .strong()
                                                                        .color(p.text),
                                                                    )
                                                                    .frame(false),
                                                                )
                                                                .clicked()
                                                            {
                                                                Some(match cur_sort {
                                                                    WasmSort::NameAsc => {
                                                                        WasmSort::NameDesc
                                                                    }
                                                                    _ => WasmSort::NameAsc,
                                                                })
                                                            } else {
                                                                None
                                                            }
                                                        },
                                                        |ui| -> Option<WasmSort> {
                                                            let kind_lbl = match cur_sort {
                                                                WasmSort::KindAsc => "Signature  ▲",
                                                                WasmSort::KindDesc => "Signature  ▼",
                                                                _ => "Signature",
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        egui::RichText::new(kind_lbl)
                                                                            .size(12.0_f32)
                                                                            .color(p.muted),
                                                                    )
                                                                    .frame(false),
                                                                )
                                                                .clicked()
                                                            {
                                                                Some(match cur_sort {
                                                                    WasmSort::KindAsc => WasmSort::KindDesc,
                                                                    _ => WasmSort::KindAsc,
                                                                })
                                                            } else {
                                                                None
                                                            }
                                                        },
                                                    );
                                                if let Some(next) = left_sort.or(right_sort) {
                                                    self.wasm_sort = next;
                                                }
                                            });
                                        if filtered.is_empty() {
                                            egui::Frame::new()
                                                .inner_margin(egui::Margin::symmetric(10, 8))
                                                .show(ui, |ui| {
                                                    ui.weak(if entries.is_empty() {
                                                        format!("No {} declared.", heading.to_lowercase())
                                                    } else {
                                                        "No matching symbols.".into()
                                                    });
                                                });
                                        }
                                        for (row_idx, (sym_name, sym_kind)) in
                                            filtered.into_iter().enumerate()
                                        {
                                            let row_bg = if row_idx % 2 == 1 {
                                                p.field
                                            } else {
                                                p.panel
                                            };
                                            let (k_tag, k_hue) = wasm_kind_tag(sym_kind);
                                            egui::Frame::new()
                                                .fill(row_bg)
                                                .inner_margin(egui::Margin::symmetric(10, 5))
                                                .show(ui, |ui| {
                                                    egui::Sides::new()
                                                        .height(20.0_f32)
                                                        .shrink_left()
                                                        .spacing(10.0_f32)
                                                        .show(
                                                            ui,
                                                            |ui| {
                                                                format_tag_pill(
                                                                    ui, k_tag, k_hue, p, dark,
                                                                );
                                                                let resp = ui
                                                                    .add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(
                                                                                sym_name,
                                                                            )
                                                                            .monospace()
                                                                            .size(12.5_f32)
                                                                            .color(p.text),
                                                                        )
                                                                        .truncate()
                                                                        .sense(egui::Sense::click()),
                                                                    )
                                                                    .on_hover_text(format!(
                                                                        "{sym_name}\nClick to copy symbol"
                                                                    ));
                                                                if resp.clicked() {
                                                                    ui.ctx().copy_text(
                                                                        sym_name.to_owned(),
                                                                    );
                                                                    copy_toast = Some(format!(
                                                                        "Copied {sym_name}"
                                                                    ));
                                                                }
                                                            },
                                                            |ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(sym_kind)
                                                                            .monospace()
                                                                            .size(11.5_f32)
                                                                            .color(p.muted),
                                                                    )
                                                                    .truncate(),
                                                                )
                                                                .on_hover_text(sym_kind);
                                                            },
                                                        );
                                                });
                                        }
                                    });
                                design::specimen_card_chrome(
                                    ui.painter(),
                                    frame.response.rect,
                                    6.0_f32,
                                    None,
                                    p,
                                    dark,
                                );
                            }
                        });
                }
                Body::Html(document) => {
                    let mut show_src = false;
                    document.show(ui, &mut show_src, &mut self.text_page);
                    if show_src {
                        deferred_switch = Some(ViewSlot::Source);
                    }
                }
                Body::Text(text, markdown) => {
                    let dark = ui.visuals().dark_mode;
                    let p = theme::palette(ui);
                    let paged = text.len() > 64 * 1024;
                    let lang_badge = if *markdown {
                        "MARKDOWN".to_owned()
                    } else {
                        document::language_label(&source_ext)
                    };
                    if *markdown {
                        let total_lines = text
                            .strip_suffix('\n')
                            .unwrap_or(text)
                            .split('\n')
                            .count()
                            .max(1);
                        viewer_toolbar(ui, |ui| {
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
                                    .on_hover_text("Copy complete Markdown source")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(text.clone());
                                    copy_toast = Some("Copied source".into());
                                }
                            });
                        });
                        ui.add_space(5.0_f32);
                        if !is_file_source {
                            ui.weak("Local images resolve in workspace Markdown. Recorded and packaged Markdown retain image references without resolving adjacent files.");
                            ui.add_space(3.0_f32);
                        }
                        let (shown, _) = if paged {
                            source_page_with_line(ui, text, &mut self.text_page)
                        } else {
                            (text.as_str(), 1)
                        };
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
                                        document::markdown_at(ui, shown, file_parent.as_deref());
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
                        render_code_plate(
                            ui,
                            text,
                            &source_ext,
                            &lang_badge,
                            self.serial,
                            &mut self.text_page,
                            &mut self.code_wrap,
                        );
                    }
                }
                Body::Table(rows, text) => {
                    let p = theme::palette(ui);
                    let badge = document::language_label(if source_ext.is_empty() {
                        "csv"
                    } else {
                        &source_ext
                    });
                    viewer_toolbar(ui, |ui| {
                        viewer_pill(ui, &badge, p.accent, p);
                        viewer_pill(ui, &size_label(text.len() as u64), p.muted, p);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Copy")
                                .on_hover_text("Copy complete raw table source")
                                .clicked()
                            {
                                ui.ctx().copy_text(text.clone());
                                copy_toast = Some("Copied raw table".into());
                            }
                        });
                    });
                    ui.add_space(5.0_f32);
                    self.table.ui(ui, rows);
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
                    if self.data_mode == 2 {
                        self.data_mode = 0;
                    }
                    viewer_toolbar(ui, |ui| {
                        ui.selectable_value(&mut self.data_mode, 0, "Parameters");
                        if !datasets.is_empty() {
                            ui.selectable_value(&mut self.data_mode, 1, "Table / plot");
                        }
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
                                copy_toast = Some("Copied JSON".into());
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
                                        ui.selectable_value(
                                            &mut self.dataset,
                                            index,
                                            label(dataset),
                                        );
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
                Body::Archive(format, entries, container_override) => {
                    let dark = ui.visuals().dark_mode;
                    let p = theme::palette(ui);
                    let n = entries.len();
                    let total_uncompressed: u64 = entries.iter().map(|e| e.size).sum();
                    let pkg_tag = match format {
                        ArchiveFormat::Zip => "ZIP",
                        ArchiveFormat::Tar => "TAR",
                        ArchiveFormat::System => "ARCHIVE",
                    };
                    viewer_toolbar(ui, |ui| {
                        format_tag_pill(
                            ui,
                            pkg_tag,
                            egui::Color32::from_rgb(177, 124, 54),
                            p,
                            dark,
                        );
                        viewer_pill(
                            ui,
                            &format!(
                                "{} {} · {}",
                                n,
                                if n == 1 { "entry" } else { "entries" },
                                size_label(total_uncompressed)
                            ),
                            p.muted,
                            p,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.archive_filter.is_empty() && ui.small_button("×").clicked() {
                                self.archive_filter.clear();
                            }
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.archive_filter)
                                    .hint_text("Filter archive entries…")
                                    .desired_width(210.0_f32),
                            );
                            if self.focus_archive_filter {
                                resp.request_focus();
                                self.focus_archive_filter = false;
                            }
                        });
                    });
                    ui.add_space(5.0_f32);

                    // Clickable breadcrumb trail inside archive
                    use ai_personas::library_folders::{self, Entry as FolderEntry};
                    let filter = self.archive_filter.trim().to_lowercase();
                    if filter.is_empty() {
                        let mut nav_dir: Option<String> = None;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            if !self.archive_folders.directory.is_empty()
                                && ui
                                    .small_button("↑ Up")
                                    .on_hover_text("Parent folder")
                                    .clicked()
                            {
                                nav_dir = Some(
                                    self.archive_folders
                                        .directory
                                        .rsplit_once('/')
                                        .map_or("", |pair| pair.0)
                                        .to_owned(),
                                );
                            }
                            let at_root = self.archive_folders.directory.is_empty();
                            let root_txt = egui::RichText::new("Package root")
                                .size(theme::SMALL_TEXT)
                                .color(if at_root {
                                    p.text
                                } else {
                                    p.ink_on(p.accent, p.canvas)
                                });
                            let root_txt = if at_root { root_txt.strong() } else { root_txt };
                            if ui
                                .add(egui::Button::new(root_txt).frame(false))
                                .clicked()
                                && !at_root
                            {
                                nav_dir = Some(String::new());
                            }
                            if !at_root {
                                let parts: Vec<&str> =
                                    self.archive_folders.directory.split('/').collect();
                                let mut accum = String::new();
                                for (i, part) in parts.iter().enumerate() {
                                    if !accum.is_empty() {
                                        accum.push('/');
                                    }
                                    accum.push_str(part);
                                    ui.label(
                                        egui::RichText::new("›")
                                            .size(theme::SMALL_TEXT)
                                            .color(p.muted),
                                    );
                                    let is_last = i + 1 == parts.len();
                                    let seg_txt = egui::RichText::new(*part)
                                        .size(theme::SMALL_TEXT)
                                        .color(if is_last {
                                            p.text
                                        } else {
                                            p.ink_on(p.accent, p.canvas)
                                        });
                                    let seg_txt = if is_last { seg_txt.strong() } else { seg_txt };
                                    if ui
                                        .add(egui::Button::new(seg_txt).frame(false))
                                        .clicked()
                                        && !is_last
                                    {
                                        nav_dir = Some(accum.clone());
                                    }
                                }
                            }
                        });
                        if let Some(dir) = nav_dir {
                            self.archive_folders.directory = dir;
                        }
                    } else {
                        ui.horizontal(|ui| {
                            viewer_pill(ui, "SEARCH ALL FOLDERS", p.accent, p);
                        });
                    }
                    ui.add_space(4.0_f32);

                    let rows = library_folders::entries(
                        filter
                            .is_empty()
                            .then_some(self.archive_folders.directory.as_str()),
                        entries
                            .iter()
                            .enumerate()
                            .filter(|(_, e)| {
                                filter.is_empty() || e.name.to_lowercase().contains(&filter)
                            })
                            .map(|(i, e)| (i, e.name.as_str())),
                    );

                    let mut folders_out: Vec<(String, usize)> = Vec::new();
                    let mut files_out: Vec<usize> = Vec::new();
                    for row in rows {
                        match row {
                            FolderEntry::Folder { name, files } => folders_out.push((name, files)),
                            FolderEntry::File(i) => files_out.push(i),
                        }
                    }
                    if matches!(self.archive_sort, ArchiveSort::NameDesc) {
                        folders_out.reverse();
                    }
                    files_out.sort_by(|&a, &b| {
                        let ea = &entries[a];
                        let eb = &entries[b];
                        let na = library_folders::split(&ea.name).1;
                        let nb = library_folders::split(&eb.name).1;
                        match self.archive_sort {
                            ArchiveSort::NameAsc => na
                                .to_ascii_lowercase()
                                .cmp(&nb.to_ascii_lowercase())
                                .then(ea.index.cmp(&eb.index)),
                            ArchiveSort::NameDesc => nb
                                .to_ascii_lowercase()
                                .cmp(&na.to_ascii_lowercase())
                                .then(ea.index.cmp(&eb.index)),
                            ArchiveSort::SizeDesc => eb
                                .size
                                .cmp(&ea.size)
                                .then(na.to_ascii_lowercase().cmp(&nb.to_ascii_lowercase())),
                            ArchiveSort::SizeAsc => ea
                                .size
                                .cmp(&eb.size)
                                .then(na.to_ascii_lowercase().cmp(&nb.to_ascii_lowercase())),
                            ArchiveSort::TypeAsc => {
                                let ta = renderers::probe_path(&ea.name, None).tag;
                                let tb = renderers::probe_path(&eb.name, None).tag;
                                ta.cmp(tb)
                                    .then(na.to_ascii_lowercase().cmp(&nb.to_ascii_lowercase()))
                            }
                            ArchiveSort::TypeDesc => {
                                let ta = renderers::probe_path(&ea.name, None).tag;
                                let tb = renderers::probe_path(&eb.name, None).tag;
                                tb.cmp(ta)
                                    .then(na.to_ascii_lowercase().cmp(&nb.to_ascii_lowercase()))
                            }
                        }
                    });

                    let mut enter_folder: Option<String> = None;
                    let catalog_frame = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            // Sortable header bar
                            egui::Frame::new()
                                .fill(p.header)
                                .inner_margin(egui::Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    let cur_sort = self.archive_sort;
                                    let (left_sort, right_sort) = egui::Sides::new()
                                        .height(20.0_f32)
                                        .shrink_left()
                                        .spacing(8.0_f32)
                                        .show(
                                            ui,
                                            |ui| -> Option<ArchiveSort> {
                                                let name_lbl = match cur_sort {
                                                    ArchiveSort::NameAsc => "Name  ▲",
                                                    ArchiveSort::NameDesc => "Name  ▼",
                                                    _ => "Name",
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(name_lbl)
                                                                .size(12.0_f32)
                                                                .strong()
                                                                .color(p.text),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    Some(match cur_sort {
                                                        ArchiveSort::NameAsc => {
                                                            ArchiveSort::NameDesc
                                                        }
                                                        _ => ArchiveSort::NameAsc,
                                                    })
                                                } else {
                                                    None
                                                }
                                            },
                                            |ui| -> Option<ArchiveSort> {
                                                let mut next = None;
                                                ui.spacing_mut().item_spacing.x = 12.0_f32;
                                                let type_lbl = match cur_sort {
                                                    ArchiveSort::TypeAsc => "Type  ▲",
                                                    ArchiveSort::TypeDesc => "Type  ▼",
                                                    _ => "Type",
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(type_lbl)
                                                                .size(12.0_f32)
                                                                .color(p.muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    next = Some(match cur_sort {
                                                        ArchiveSort::TypeAsc => {
                                                            ArchiveSort::TypeDesc
                                                        }
                                                        _ => ArchiveSort::TypeAsc,
                                                    });
                                                }
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(76.0_f32, 18.0_f32),
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let size_lbl = match cur_sort {
                                                            ArchiveSort::SizeDesc => "Size  ▼",
                                                            ArchiveSort::SizeAsc => "Size  ▲",
                                                            _ => "Size",
                                                        };
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new(size_lbl)
                                                                        .size(12.0_f32)
                                                                        .color(p.muted),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .clicked()
                                                        {
                                                            next = Some(match cur_sort {
                                                                ArchiveSort::SizeDesc => {
                                                                    ArchiveSort::SizeAsc
                                                                }
                                                                _ => ArchiveSort::SizeDesc,
                                                            });
                                                        }
                                                    },
                                                );
                                                next
                                            },
                                        );
                                    if let Some(next) = left_sort.or(right_sort) {
                                        self.archive_sort = next;
                                    }
                                });

                            egui::ScrollArea::vertical()
                                .id_salt((
                                    "archive",
                                    self.serial,
                                    &self.archive_folders.directory,
                                    &filter,
                                ))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if folders_out.is_empty() && files_out.is_empty() {
                                        egui::Frame::new()
                                            .inner_margin(egui::Margin::symmetric(10, 10))
                                            .show(ui, |ui| {
                                                ui.weak("No matching entries.");
                                            });
                                        return;
                                    }
                                    let mut row_num = 0usize;
                                    for (fname, fcount) in folders_out {
                                        let row_bg = if row_num % 2 == 1 {
                                            p.field
                                        } else {
                                            p.panel
                                        };
                                        row_num += 1;
                                        let next_path = library_folders::child(
                                            &self.archive_folders.directory,
                                            &fname,
                                        );
                                        egui::Frame::new()
                                            .fill(row_bg)
                                            .inner_margin(egui::Margin::symmetric(10, 5))
                                            .show(ui, |ui| {
                                                egui::Sides::new()
                                                    .height(22.0_f32)
                                                    .shrink_left()
                                                    .spacing(8.0_f32)
                                                    .show(
                                                        ui,
                                                        |ui| {
                                                            theme::glyph(
                                                                ui,
                                                                theme::Icon::Folder,
                                                                p.ink_on(theme::ACCENT, row_bg),
                                                            );
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        egui::RichText::new(&fname)
                                                                            .strong()
                                                                            .color(p.text),
                                                                    )
                                                                    .frame(false)
                                                                    .truncate(),
                                                                )
                                                                .on_hover_text(format!(
                                                                    "{next_path}/ · {fcount} {}",
                                                                    if fcount == 1 {
                                                                        "file"
                                                                    } else {
                                                                        "files"
                                                                    }
                                                                ))
                                                                .clicked()
                                                            {
                                                                enter_folder =
                                                                    Some(next_path.clone());
                                                            }
                                                        },
                                                        |ui| {
                                                            ui.spacing_mut().item_spacing.x =
                                                                12.0_f32;
                                                            format_tag_pill(
                                                                ui,
                                                                "DIR",
                                                                theme::ACCENT,
                                                                p,
                                                                dark,
                                                            );
                                                            ui.allocate_ui_with_layout(
                                                                egui::vec2(76.0_f32, 18.0_f32),
                                                                egui::Layout::right_to_left(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.label(
                                                                        egui::RichText::new(
                                                                            format!(
                                                                                "{fcount} {}",
                                                                                if fcount == 1 {
                                                                                    "file"
                                                                                } else {
                                                                                    "files"
                                                                                }
                                                                            ),
                                                                        )
                                                                        .monospace()
                                                                        .size(11.5_f32)
                                                                        .color(p.muted),
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    );
                                            });
                                    }
                                    for i in files_out {
                                        let entry = &entries[i];
                                        let row_bg = if row_num % 2 == 1 {
                                            p.field
                                        } else {
                                            p.panel
                                        };
                                        row_num += 1;
                                        let (parent, name) = library_folders::split(&entry.name);
                                        let pres = renderers::probe_path(&entry.name, None);
                                        ui.push_id(entry.index, |ui| {
                                            egui::Frame::new()
                                                .fill(row_bg)
                                                .inner_margin(egui::Margin::symmetric(10, 5))
                                                .show(ui, |ui| {
                                                    egui::Sides::new()
                                                        .height(22.0_f32)
                                                        .shrink_left()
                                                        .spacing(10.0_f32)
                                                        .show(
                                                            ui,
                                                            |ui| {
                                                                ui.vertical(|ui| {
                                                                    ui.spacing_mut().item_spacing.y = 1.0_f32;
                                                                    if ui
                                                                        .add_enabled(
                                                                            entry.note.is_none(),
                                                                            egui::Button::new(
                                                                                egui::RichText::new(name)
                                                                                    .color(if entry.note.is_none() {
                                                                                        p.text
                                                                                    } else {
                                                                                        p.muted
                                                                                    }),
                                                                            )
                                                                            .frame(false)
                                                                            .truncate(),
                                                                        )
                                                                        .on_hover_text(&entry.name)
                                                                        .clicked()
                                                                    {
                                                                        archive_entry = Some((
                                                                            *format,
                                                                            entry.index,
                                                                            entry.name.clone(),
                                                                            container_override.clone(),
                                                                        ));
                                                                    }
                                                                    if !filter.is_empty() && !parent.is_empty() {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                egui::RichText::new(parent)
                                                                                    .monospace()
                                                                                    .size(11.0_f32)
                                                                                    .color(p.muted),
                                                                            )
                                                                            .truncate(),
                                                                        )
                                                                        .on_hover_text(parent);
                                                                    }
                                                                    if let Some(note) = &entry.note {
                                                                        ui.label(
                                                                            egui::RichText::new(note)
                                                                                .size(11.0_f32)
                                                                                .color(p.muted),
                                                                        );
                                                                    }
                                                                });
                                                            },
                                                            |ui| {
                                                                ui.spacing_mut().item_spacing.x =
                                                                    12.0_f32;
                                                                format_tag_pill(
                                                                    ui,
                                                                    pres.tag,
                                                                    pres.color,
                                                                    p,
                                                                    dark,
                                                                );
                                                                ui.allocate_ui_with_layout(
                                                                    egui::vec2(76.0_f32, 18.0_f32),
                                                                    egui::Layout::right_to_left(
                                                                        egui::Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        ui.label(
                                                                            egui::RichText::new(
                                                                                size_label(
                                                                                    entry.size,
                                                                                ),
                                                                            )
                                                                            .monospace()
                                                                            .size(11.5_f32)
                                                                            .color(p.muted),
                                                                        )
                                                                        .on_hover_text(format!(
                                                                            "{} bytes",
                                                                            format_u64(entry.size)
                                                                        ));
                                                                    },
                                                                );
                                                            },
                                                        );
                                                });
                                        });
                                    }
                                });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        catalog_frame.response.rect,
                        6.0_f32,
                        None,
                        p,
                        dark,
                    );
                    if let Some(dir) = enter_folder {
                        self.archive_folders.directory = dir;
                    }
                }
                Body::Database(page) => {
                    if let Some((table, index)) = page.ui(ui, &mut self.table) {
                        deferred_db = Some((page.db.clone(), table, index));
                    }
                }
                Body::Book(book) => book.ui(ui, &mut self.office, &mut self.table),
                Body::Wave(wave) => wave.ui(ui),
                Body::Score(score) => score.ui(ui),
                Body::Logic(trace) => {
                    ui.push_id(("logic-timing", self.serial), |ui| {
                        self.logic.show(ui, trace, &source_name);
                    });
                }
                Body::Stitches(plan) => {
                    plan.ui(ui, &mut self.show_stitch_travel, &mut self.texture)
                }
                Body::Bytes(page) => {
                    if let Some(index) = page.ui(ui, &mut self.source_text) {
                        deferred_byte_page = Some((page.file.clone(), index));
                    }
                }
            }
        }

        if let Some(msg) = copy_toast {
            self.toast = Some((msg, Instant::now()));
        }
        if let Some((db, table, index)) = deferred_db {
            self.serial += 1;
            self.table = data_view::TableView::with_header(Some(true));
            self.loading = self
                .tx
                .send(Request::Database(self.serial, db, table, index))
                .is_ok();
            self.load_started = self.loading.then(Instant::now);
            if !self.loading {
                self.error = Some("The database reader is unavailable.".into());
            }
        }
        if let Some((file, index)) = deferred_byte_page {
            self.serial += 1;
            self.loading = self
                .tx
                .send(Request::BytePage(
                    self.serial,
                    file,
                    index,
                    BytePageTarget::Primary,
                ))
                .is_ok();
            self.load_started = self.loading.then(Instant::now);
            if !self.loading {
                self.error = Some("The file reader is unavailable.".into());
            }
        }
        if let Some((format, index, name, container_override)) = archive_entry {
            if let Some(source) = self.source.clone() {
                let container = container_override.unwrap_or_else(|| source.clone());
                self.trail.push((
                    source,
                    self.archive_folders.clone(),
                    self.archive_filter.clone(),
                ));
                self.load(Source::Member {
                    container: Arc::new(container),
                    format,
                    index,
                    name,
                });
            }
        }
        if let Some(slot) = deferred_switch {
            self.switch_view(slot);
        }
        self.handle_shell_actions(ui.ctx(), shell_actions);
    }

    fn handle_shell_actions(&mut self, ctx: &egui::Context, actions: Vec<ShellAction>) {
        for action in actions {
            match action {
                ShellAction::CopyText(text) => {
                    ctx.copy_text(text);
                    self.toast = Some(("Copied to clipboard".into(), Instant::now()));
                }
                ShellAction::OpenExternal => {
                    if let Some(source) = self.source.clone() {
                        self.open_external(ctx, source, false);
                    }
                }
                ShellAction::SwitchRenderer(id) => {
                    if id.eq_ignore_ascii_case("hex") {
                        self.switch_view(ViewSlot::Hex);
                    } else if id.eq_ignore_ascii_case("source") {
                        self.switch_view(ViewSlot::Source);
                    } else if self.primary_renderer_id.as_deref() == Some(id.as_str()) {
                        self.switch_view(ViewSlot::Primary);
                    } else {
                        self.switch_view(ViewSlot::Registry(id));
                    }
                }
                ShellAction::OpenMember { name } => {
                    let target = match self.decoded.as_ref().map(|d| &d.body) {
                        Some(Body::Archive(fmt, entries, container_override)) => entries
                            .iter()
                            .find(|e| e.name == name && e.note.is_none())
                            .map(|e| (*fmt, e.index, e.name.clone(), container_override.clone())),
                        _ => None,
                    };
                    if let (Some((format, index, member_name, container_override)), Some(source)) =
                        (target, self.source.clone())
                    {
                        let container = container_override.unwrap_or_else(|| source.clone());
                        self.trail.push((
                            source,
                            self.archive_folders.clone(),
                            self.archive_filter.clone(),
                        ));
                        self.load(Source::Member {
                            container: Arc::new(container),
                            format,
                            index,
                            name: member_name,
                        });
                    }
                }
                ShellAction::NavigateLink(link) => {
                    ctx.copy_text(link.clone());
                    self.toast = Some((format!("Copied link: {link}"), Instant::now()));
                }
                ShellAction::Toast(msg) => {
                    self.toast = Some((msg, Instant::now()));
                }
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
    let fg = p.ink_on(color, p.plinth);
    let font = egui::FontId::monospace(11.5_f32);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let size = galley.size() + egui::vec2(14.0_f32, 4.0_f32);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 5, p.plinth);
        painter.rect_stroke(
            rect,
            5,
            egui::Stroke::new(0.75_f32, p.hairline),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                rect.left() + 7.0_f32,
                rect.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            fg,
        );
    }
}

fn format_tag_pill(
    ui: &mut egui::Ui,
    text: &str,
    hue: egui::Color32,
    p: theme::Palette,
    dark: bool,
) {
    let fill = p
        .panel
        .lerp_to_gamma(hue, if dark { 0.24_f32 } else { 0.14_f32 });
    let fg = p.ink_on(hue, fill);
    let border = fg.gamma_multiply(0.32_f32);
    let font = egui::FontId::monospace(10.5_f32);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let size = galley.size() + egui::vec2(10.0_f32, 3.0_f32);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 4, fill);
        painter.rect_stroke(
            rect,
            4,
            egui::Stroke::new(0.75_f32, border),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                rect.left() + 5.0_f32,
                rect.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            fg,
        );
    }
}

fn wasm_kind_tag(kind: &str) -> (&'static str, egui::Color32) {
    let lower = kind.to_ascii_lowercase();
    if lower.contains("func") || lower.starts_with('(') || lower.contains("->") {
        ("FUNC", theme::BLUE)
    } else if lower.contains("mem") {
        ("MEM", theme::GREEN)
    } else if lower.contains("global") {
        ("GLOB", theme::ACCENT)
    } else if lower.contains("table") {
        ("TBL", egui::Color32::from_rgb(148, 122, 198))
    } else {
        ("SYM", egui::Color32::from_rgb(138, 178, 212))
    }
}

fn find_matching_lines<'a>(
    text: &'a str,
    query: &str,
    max_hits: usize,
) -> Vec<(usize, usize, &'a str)> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut offset = 0usize;
    for (idx, line) in text.split('\n').enumerate() {
        if line.to_lowercase().contains(&needle) {
            hits.push((idx + 1, offset, line.trim_end_matches('\r')));
            if hits.len() >= max_hits {
                break;
            }
        }
        offset += line.len() + 1;
    }
    hits
}

fn render_code_plate(
    ui: &mut egui::Ui,
    text: &str,
    language: &str,
    badge: &str,
    serial: u64,
    text_page: &mut usize,
    code_wrap: &mut bool,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let paged = text.len() > 64 * 1024;
    let total_lines = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .count()
        .max(1);
    viewer_toolbar(ui, |ui| {
        viewer_pill(ui, badge, p.accent, p);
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
                .on_hover_text("Copy complete source")
                .clicked()
            {
                ui.ctx().copy_text(text.to_owned());
            }
            let wrap_color = if *code_wrap {
                p.ink_on(p.accent, p.selection)
            } else {
                p.text
            };
            let wrap_text = egui::RichText::new("Wrap")
                .size(theme::SMALL_TEXT)
                .color(wrap_color);
            if ui
                .add(egui::Button::new(wrap_text).small().selected(*code_wrap))
                .on_hover_text("Toggle soft line wrapping")
                .clicked()
            {
                *code_wrap = !*code_wrap;
            }
        });
    });
    ui.add_space(5.0_f32);
    let (shown, start_line) = if paged {
        source_page_with_line(ui, text, text_page)
    } else {
        (text, 1)
    };
    let plate = egui::Frame::new()
        .fill(p.field)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(0)
        .show(ui, |ui| {
            if *code_wrap {
                egui::ScrollArea::vertical()
                    .id_salt(("artifact-code-wrap", serial, *text_page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        document::code_view(ui, shown, language, true, start_line);
                    });
            } else {
                egui::ScrollArea::both()
                    .id_salt(("artifact-code", serial, *text_page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        document::code_view(ui, shown, language, false, start_line);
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

fn render_loading_card(
    ui: &mut egui::Ui,
    label: &str,
    converter: Option<&str>,
    started: Option<Instant>,
    cancel_tip: &str,
) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let mut cancelled = false;
    let card = egui::Frame::new()
        .fill(p.panel)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new(label).strong().color(p.text));
                if let Some(conv) = converter {
                    viewer_pill(ui, conv, p.accent, p);
                }
                if let Some(t0) = started {
                    let secs = t0.elapsed().as_secs_f32();
                    viewer_pill(ui, &format!("{secs:.1} s"), p.muted, p);
                    ui.ctx()
                        .request_repaint_after(Duration::from_millis(200));
                }
                if ui
                    .button("Cancel loading")
                    .on_hover_text(cancel_tip)
                    .clicked()
                {
                    cancelled = true;
                }
            });
        });
    design::specimen_card_chrome(ui.painter(), card.response.rect, 8.0_f32, None, p, dark);
    cancelled
}

fn split_diagnostics(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ("Preview unavailable.".into(), None);
    }
    let lines: Vec<&str> = trimmed.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() <= 1 && !trimmed.contains("Traceback") {
        return (trimmed.to_owned(), None);
    }
    let first = lines[0].trim();
    let headline = if trimmed.contains("Traceback (most recent call last):") {
        let last = lines.last().map(|l| l.trim()).unwrap_or(first);
        if last != first && !last.is_empty() {
            format!("{first} — {last}")
        } else {
            first.to_owned()
        }
    } else {
        first.to_owned()
    };
    (headline, Some(trimmed.to_owned()))
}

enum DiagAction {
    None,
    InspectSource,
    InspectHex,
    BackPrimary,
    Retry,
    OpenExternal,
}

fn render_diagnostics_card(
    ui: &mut egui::Ui,
    title: &str,
    raw_error: &str,
    show_source_btn: bool,
    show_hex_btn: bool,
    show_back_primary_btn: bool,
    show_external_btn: bool,
) -> DiagAction {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let (headline, details) = split_diagnostics(raw_error);
    let accent_ink = p.ink_on(theme::ACCENT, p.panel);
    let mut action = DiagAction::None;
    let card = egui::Frame::new()
        .fill(p.panel)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_max_width(640.0_f32);
            ui.label(design::caption(title, accent_ink));
            ui.add_space(3.0_f32);
            ui.add(
                egui::Label::new(egui::RichText::new(&headline).color(p.text))
                    .wrap()
                    .selectable(true),
            );
            if let Some(full) = &details {
                ui.add_space(6.0_f32);
                egui::CollapsingHeader::new(
                    egui::RichText::new("Converter diagnostics")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                )
                .id_salt(("converter-diag", headline.len(), full.len()))
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(egui::Stroke::new(0.75_f32, p.hairline))
                        .corner_radius(5)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(180.0_f32)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(full)
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                    ui.add_space(4.0_f32);
                    if ui.small_button("Copy diagnostics").clicked() {
                        ui.ctx().copy_text(full.clone());
                    }
                });
            }
            ui.add_space(8.0_f32);
            ui.horizontal_wrapped(|ui| {
                if show_back_primary_btn && ui.button("Return to primary view").clicked() {
                    action = DiagAction::BackPrimary;
                }
                if show_source_btn && ui.button("Inspect source").clicked() {
                    action = DiagAction::InspectSource;
                }
                if show_hex_btn && ui.button("Inspect bytes (Hex)").clicked() {
                    action = DiagAction::InspectHex;
                }
                if ui.button("Retry").clicked() {
                    action = DiagAction::Retry;
                }
                if show_external_btn && ui.button("Open externally").clicked() {
                    action = DiagAction::OpenExternal;
                }
            });
        });
    design::specimen_card_chrome(
        ui.painter(),
        card.response.rect,
        8.0_f32,
        Some(theme::ACCENT),
        p,
        dark,
    );
    action
}

fn render_note_banner(ui: &mut egui::Ui, note: &str, calm: bool) {
    let p = theme::palette(ui);
    let (headline, details) = split_diagnostics(note);
    if details.is_some() {
        let accent_ink = p.ink_on(theme::ACCENT, p.panel);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(egui::Stroke::new(0.75_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&headline)
                            .size(theme::SMALL_TEXT)
                            .color(accent_ink),
                    )
                    .wrap(),
                );
                if let Some(full) = &details {
                    egui::CollapsingHeader::new(
                        egui::RichText::new("Converter diagnostics")
                            .size(11.5_f32)
                            .color(p.muted),
                    )
                    .id_salt(("note-diag", headline.len(), full.len()))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(140.0_f32)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(full)
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });
                        if ui.small_button("Copy diagnostics").clicked() {
                            ui.ctx().copy_text(full.clone());
                        }
                    });
                }
            });
    } else if calm {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&headline)
                    .size(11.5_f32)
                    .color(p.muted),
            )
            .truncate(),
        )
        .on_hover_text(&headline);
    } else {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&headline)
                    .small()
                    .color(p.ink(theme::ACCENT)),
            )
            .wrap(),
        );
    }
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
    let checker_id = ui.id().with("studio-viewer-mat-checker");
    let checker = ui.data(|d| d.get_temp::<bool>(checker_id)).unwrap_or(false);
    let mut mat = if checker {
        ImageMat::Checker
    } else if *white {
        ImageMat::Paper
    } else {
        ImageMat::Dark
    };
    image_preview_mat(ui, texture, zoom, pan, &mut mat, info, orientation);
    *white = mat == ImageMat::Paper;
    ui.data_mut(|d| d.insert_temp(checker_id, mat == ImageMat::Checker));
}

fn image_preview_mat(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    zoom: &mut f32,
    pan: &mut egui::Vec2,
    mat: &mut ImageMat,
    info: &str,
    orientation: Orientation,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let selected_ink = p.ink_on(p.accent, p.selection);
    let grid_id = ui.id().with("studio-viewer-grid-overlay");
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
                        .color(if is_fit { selected_ink } else { p.text }),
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
                        .color(if is_actual { selected_ink } else { p.text }),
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
        if ui.small_button("-").on_hover_text("Zoom out").clicked() {
            *zoom = (*zoom / 1.25_f32).clamp(0.15_f32, 16.0_f32);
        }
        let prev_style = ui.style().clone();
        {
            let style = ui.style_mut();
            let rail_bg = if dark {
                p.plinth
            } else {
                p.border.lerp_to_gamma(p.muted, 0.25_f32)
            };
            style.text_styles.insert(
                egui::TextStyle::Body,
                egui::FontId::proportional(11.0_f32),
            );
            style.spacing.interact_size.y = 16.0_f32;
            style.spacing.slider_width = 78.0_f32;
            style.spacing.slider_rail_height = 5.0_f32;
            style.visuals.selection.bg_fill = p.accent;
            style.visuals.widgets.inactive.bg_fill = rail_bg;
            style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(3);
            style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.75_f32, p.accent);
            style.visuals.widgets.hovered.bg_fill = p.selection;
            style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.75_f32, p.accent);
            style.visuals.widgets.active.bg_fill = p.accent;
            style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.5_f32, p.text);
        }
        ui.add(
            egui::Slider::new(&mut *zoom, 0.15_f32..=16.0_f32)
                .logarithmic(true)
                .show_value(false)
                .trailing_fill(true)
                .handle_shape(egui::style::HandleShape::Circle),
        )
        .on_hover_text("Drag to zoom");
        ui.set_style(prev_style);
        if ui.small_button("+").on_hover_text("Zoom in").clicked() {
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
                        .color(if show_grid { selected_ink } else { p.text }),
                )
                .small()
                .selected(show_grid),
            )
            .on_hover_text("Toggle precision pixel calibration grid and reticle")
            .clicked()
        {
            show_grid = !show_grid;
        }
        for (choice, label, tip) in [
            (ImageMat::Paper, "Paper", "Archival paper mat"),
            (ImageMat::Checker, "Checker", "Transparency checkerboard mat"),
            (ImageMat::Dark, "Dark", "Dark drafting stage"),
        ] {
            let active = *mat == choice;
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(label)
                            .size(theme::SMALL_TEXT)
                            .color(if active { selected_ink } else { p.text }),
                    )
                    .small()
                    .selected(active),
                )
                .on_hover_text(tip)
                .clicked()
            {
                *mat = choice;
            }
        }
        if !dim_readout.is_empty() {
            let pill_w = ui
                .painter()
                .layout_no_wrap(
                    dim_readout.clone(),
                    egui::FontId::monospace(11.5_f32),
                    p.muted,
                )
                .size()
                .x
                + 14.0_f32;
            if ui.available_width() >= pill_w + 8.0_f32 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    viewer_pill(ui, &dim_readout, p.muted, p);
                });
            } else {
                viewer_pill(ui, &dim_readout, p.muted, p);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(grid_id, show_grid));
    ui.add_space(5.0_f32);

    let (rect, response) = ui.allocate_exact_size(
        ui.available_size().max(egui::vec2(40.0_f32, 40.0_f32)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    let light_stage = match *mat {
        ImageMat::Paper => true,
        ImageMat::Checker => !dark,
        ImageMat::Dark => false,
    };
    let surface = match *mat {
        ImageMat::Paper => egui::Color32::from_rgb(233, 230, 222),
        ImageMat::Checker => {
            if dark {
                egui::Color32::from_rgb(44, 46, 50)
            } else {
                egui::Color32::from_rgb(210, 208, 202)
            }
        }
        ImageMat::Dark => {
            if dark {
                egui::Color32::from_rgb(24, 26, 29)
            } else {
                egui::Color32::from_rgb(38, 40, 44)
            }
        }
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

    // Clamp pan so the specimen can never drift off-screen.
    if !pan.x.is_finite() || !pan.y.is_finite() {
        *pan = egui::Vec2::ZERO;
    }
    if let Some(size) = oriented_size {
        let factor = actual_fit * *zoom;
        let half_img = size * factor * 0.5_f32;
        let half_rect = rect.size() * 0.5_f32;
        let keep_x = half_img.x.min(48.0_f32);
        let keep_y = half_img.y.min(48.0_f32);
        let max_x = (half_rect.x + half_img.x - keep_x).max(0.0_f32);
        let max_y = (half_rect.y + half_img.y - keep_y).max(0.0_f32);
        pan.x = pan.x.clamp(-max_x, max_x);
        pan.y = pan.y.clamp(-max_y, max_y);
    }

    let mut grid_pitch_px: Option<u32> = None;
    let mut hover_px: Option<(u32, u32)> = None;

    if let Some(texture) = texture {
        let size = orientation.size(texture.size_vec2());
        let factor = actual_fit * *zoom;
        let target = egui::Rect::from_center_size(rect.center() + *pan, size * factor);
        match *mat {
            ImageMat::Paper => {
                painter.rect_filled(target, 0, egui::Color32::WHITE);
            }
            ImageMat::Checker => {
                let vis = target.intersect(rect);
                if vis.width() > 0.0_f32 && vis.height() > 0.0_f32 {
                    let cell =
                        14.0_f32.max(((vis.width() * vis.height()) / 2400.0_f32).sqrt());
                    let light = egui::Color32::from_rgb(232, 232, 230);
                    let dark_sq = egui::Color32::from_rgb(198, 198, 194);
                    painter.rect_filled(vis, 0, light);
                    let c0 = ((vis.left() - target.left()) / cell)
                        .floor()
                        .max(0.0_f32) as i32;
                    let c1 = ((vis.right() - target.left()) / cell)
                        .ceil()
                        .max(0.0_f32) as i32;
                    let r0 = ((vis.top() - target.top()) / cell)
                        .floor()
                        .max(0.0_f32) as i32;
                    let r1 = ((vis.bottom() - target.top()) / cell)
                        .ceil()
                        .max(0.0_f32) as i32;
                    for row in r0..=r1 {
                        for col in c0..=c1 {
                            if (row + col) & 1 != 0 {
                                let tile = egui::Rect::from_min_size(
                                    egui::pos2(
                                        target.left() + (col as f32) * cell,
                                        target.top() + (row as f32) * cell,
                                    ),
                                    egui::Vec2::splat(cell),
                                )
                                .intersect(vis);
                                if tile.width() > 0.0_f32 && tile.height() > 0.0_f32 {
                                    painter.rect_filled(tile, 0, dark_sq);
                                }
                            }
                        }
                    }
                }
            }
            ImageMat::Dark => {}
        }
        orientation.paint(&painter, texture.id(), target);
        painter.rect_stroke(
            target,
            0,
            egui::Stroke::new(
                0.75_f32,
                if light_stage {
                    egui::Color32::from_rgba_unmultiplied(120, 116, 108, 120)
                } else {
                    egui::Color32::from_rgba_unmultiplied(245, 240, 232, 42)
                },
            ),
            egui::StrokeKind::Outside,
        );

        // Delicate specimen corner crop marks when specimen fits cleanly inside stage.
        if target.width() + 18.0_f32 < rect.width() && target.height() + 18.0_f32 < rect.height() {
            let crop_col = if light_stage {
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
            for candidate in [
                8.0_f32, 16.0_f32, 32.0_f32, 64.0_f32, 128.0_f32, 256.0_f32, 512.0_f32,
            ] {
                if candidate * factor >= 26.0_f32 {
                    step_img = candidate;
                    break;
                }
            }
            grid_pitch_px = Some(step_img as u32);
            let step_scr = (step_img * factor).max(16.0_f32);
            let minor = egui::Stroke::new(
                0.65_f32,
                if light_stage {
                    egui::Color32::from_rgba_unmultiplied(40, 56, 78, 40)
                } else {
                    egui::Color32::from_rgba_unmultiplied(196, 214, 232, 30)
                },
            );
            let major = egui::Stroke::new(
                0.95_f32,
                if light_stage {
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
        let bracket_col = if light_stage {
            egui::Color32::from_rgb(138, 72, 48).gamma_multiply(0.75_f32)
        } else {
            p.accent.gamma_multiply(0.72_f32)
        };
        let tick_col = if light_stage {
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
    let hud_fg = if light_stage {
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
                light_stage,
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
                light_stage,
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
    fn drop(&mut self) {
        self.cancel.cancel();
        self.alt_cancel.cancel();
    }
}
fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn category(path: &Path) -> usize {
    let ext = extension(path);
    if ArchiveFormat::for_name(&path.to_string_lossy()).is_some()
        || matches!(ext.as_str(), "zst" | "tzst")
    {
        return 5;
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tiff" | "tif" | "ico" | "dxf" | "qoi" | "tga" | "hdr" | "dds" | "avif" | "heic" | "exr" | "jxl" | "psd" | "jp2" | "pcx" | "ppm" | "pgm" => 1,
        "stl" | "obj" | "glb" | "gltf" | "3mf" | "scad" | "step" | "stp" | "iges" | "igs" | "blend" | "fcstd" => 2,
        "csv" | "tsv" | "json" | "jsonl" | "ndjson" | "yaml" | "yml" | "toml" | "ini" | "xml" | "h5" | "hdf5" | "hdf" | "sqlite" | "sqlite3" | "db" | "xlsx" | "xls" | "xlsm" | "xlsb" | "xlam" | "ods" => 4,
        "vcd" | "kicad_pcb" | "kicad_sch" | "kicad_pro" | "kicad_mod" | "kicad_sym" | "gbrjob" | "net" | "brd" | "sch" | "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" => 7,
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
    if size >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", size as f64 / 1_073_741_824.0_f64)
    } else if size >= 1024 * 1024 {
        format!("{:.1} MiB", size as f64 / 1_048_576.0_f64)
    } else if size >= 1024 {
        format!("{:.1} KiB", size as f64 / 1024.0_f64)
    } else {
        format!("{size} B")
    }
}

fn format_u64(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
