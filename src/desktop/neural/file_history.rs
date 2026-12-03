//! Read-only history of an exact retained file, with independent drill-downs.
use super::*;
use crate::desktop::renderers::{
    diff::DiffView, ProvenanceBadge, RenderInput, RenderProfile, ViewerShell,
};
use std::path::Path;

mod compare;
mod deliveries;
mod view;

const PAGE: usize = 7;

struct Read<T> {
    pending: Option<mpsc::Receiver<Result<T, String>>>,
    result: Option<Result<Arc<T>, String>>,
}
impl<T> Default for Read<T> {
    fn default() -> Self {
        Self {
            pending: None,
            result: None,
        }
    }
}
impl<T: Send + 'static> Read<T> {
    fn start(
        &mut self,
        ctx: &egui::Context,
        read: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(read());
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("The file history reader stopped.".into()),
        };
        self.pending = None;
        self.result = Some(result.map(Arc::new));
        true
    }
}

#[derive(Clone)]
enum Target {
    File(String),
    Activity(String),
    Delivery(String),
}

#[derive(Clone)]
struct Origin {
    editor: Option<Tool>,
    asset: String,
    person: String,
    work: String,
    profile: people::ProfileView,
    edition: Option<String>,
    package: Option<delivery_desk::ReturnTo>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    #[default]
    Changes,
    Preview,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PreviewSide {
    #[default]
    Selected,
    Previous,
}

#[derive(Default)]
pub(super) struct History {
    visible: bool,
    opened: String,
    opened_path: String,
    selected: String,
    origin: Option<Origin>,
    target: Option<Target>,
    page: Read<Value>,
    generation: u64,
    comparing: Option<(String, String)>,
    comparison: Read<compare::Comparison>,
    diff_view: Option<(String, String, DiffView)>,
    detail_tab: DetailTab,
    preview_side: PreviewSide,
    preview_ref: String,
    preview_read: Read<RenderInput>,
    preview_shell: ViewerShell,
    preview_shell_loaded: String,
    show_list: bool,
    uses: deliveries::Uses,
}

enum Action {
    Select(String),
    Page(usize),
    Open(Target),
    Print { reference: String, path: String },
    Preview(PreviewSide),
    RetryHistory,
    RetryComparison,
    RetryPreview,
}

fn load_revision_input(root: &Path, reference: &str) -> Result<RenderInput, String> {
    let db = data::open(root).map_err(|e| e.to_string())?;
    let record = ai_personas::neural::store::exact(&db, reference).map_err(|e| e.to_string())?;
    if record.reference.kind != "asset" || record.reference.handle() != reference {
        return Err("An exact retained file revision is required.".into());
    }
    let path = record.body["path"].as_str().unwrap_or(reference);
    let digest = record.body["blob"]
        .as_str()
        .ok_or_else(|| "This revision has no retained byte reference.".to_owned())?;
    let (bytes, _projected) = data::preview_bytes(&db, digest).map_err(|e| e.to_string())?;
    let media: String = db
        .query_row("SELECT media FROM objects WHERE digest=?1", [digest], |r| r.get(0))
        .unwrap_or_default();
    let display_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(path)
        .to_owned();
    Ok(RenderInput::from_bytes(
        display_name,
        bytes,
        (!media.is_empty()).then_some(media.as_str()),
    ))
}

impl History {
    fn read_page(&mut self, ctx: &egui::Context, root: &Path, offset: Option<usize>) {
        let focus = if offset.is_some() {
            &self.opened
        } else {
            &self.selected
        }
        .clone();
        let root = root.to_owned();
        self.page.start(ctx, move || {
            data::open(&root)
                .and_then(|db| {
                    use ai_personas::neural::asset_history::history;
                    let mut page = history(&db, &focus, offset.unwrap_or(0), PAGE)?;
                    if offset.is_none() {
                        let start =
                            page["selected_offset"].as_u64().unwrap_or(0) as usize / PAGE * PAGE;
                        if start > 0 {
                            page = history(&db, &focus, start, PAGE)?;
                        }
                    }
                    for row in page["rows"].as_array_mut().into_iter().flatten() {
                        if let Some(t) = row["created"].as_i64() {
                            let (utc, media): (Option<String>, Option<String>) = db.query_row(
                                "SELECT strftime('%Y-%m-%d %H:%M:%S UTC',?1,'unixepoch'),
                                    (SELECT media FROM objects WHERE digest=?2)",
                                rusqlite::params![t, row["sha256"].as_str()],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )?;
                            row["created_utc"] = utc.into();
                            row["media"] = media.into();
                        }
                    }
                    Ok(page)
                })
                .map_err(|e| e.to_string())
        });
    }

    fn sync_diff_view(&mut self) {
        let Some(Ok(comp)) = &self.comparison.result else {
            return;
        };
        let key_matches = self
            .diff_view
            .as_ref()
            .is_some_and(|(a, b, _)| *a == comp.before.reference && *b == comp.after.reference);
        if key_matches {
            return;
        }
        if let compare::Content::Lines {
            rows, shortened, ..
        } = &comp.content
        {
            let diff = DiffView::from_aligned_lines(
                comp.after.path.clone(),
                rows.iter().map(|l| (l.old, l.new, l.text.clone(), l.gap)),
            )
            .with_toolbar(true)
            .with_truncated(*shortened)
            .with_id_salt(format!(
                "file-history-diff-{}-{}",
                comp.before.reference, comp.after.reference
            ));
            self.diff_view = Some((
                comp.before.reference.clone(),
                comp.after.reference.clone(),
                diff,
            ));
        } else {
            self.diff_view = None;
        }
    }

    fn sync_inline_preview(&mut self, ctx: &egui::Context, root: &Path) {
        if self.detail_tab != DetailTab::Preview {
            return;
        }
        let prev_ref: Option<String> = self
            .page
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|p| rows(p).iter().find(|r| r["reference"] == self.selected))
            .and_then(|r| r["previous"].as_str().map(str::to_owned));
        let target_ref = match self.preview_side {
            PreviewSide::Previous => prev_ref.unwrap_or_else(|| self.selected.clone()),
            PreviewSide::Selected => self.selected.clone(),
        };
        if !target_ref.is_empty()
            && self.preview_ref != target_ref
            && self.preview_read.pending.is_none()
        {
            self.preview_ref = target_ref.clone();
            self.preview_read.result = None;
            self.preview_shell.clear();
            self.preview_shell_loaded.clear();
            let root_owned = root.to_owned();
            self.preview_read
                .start(ctx, move || load_revision_input(&root_owned, &target_ref));
        }
        self.preview_read.poll();
        if !self.preview_ref.is_empty() && self.preview_shell_loaded != self.preview_ref {
            if let Some(Ok(input_arc)) = &self.preview_read.result {
                let input = (**input_arc).clone();
                self.preview_shell
                    .open_input(input, None, RenderProfile::FullDesk);
                let prov = self
                    .page
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|p| rows(p).iter().find(|r| r["reference"] == self.preview_ref))
                    .and_then(|r| {
                        let sha = r["sha256"].as_str()?;
                        let verified = r["bytes_verified"] == true;
                        Some(if verified {
                            ProvenanceBadge::verified(sha)
                        } else {
                            ProvenanceBadge::unverified(sha)
                        })
                    });
                self.preview_shell.set_provenance(prov);
                self.preview_shell_loaded = self.preview_ref.clone();
            }
        }
    }

    fn observe(&mut self, ctx: &egui::Context, root: &Path, assets: &[Value], generation: u64) {
        if self.page.poll() {
            if let Some(Ok(page)) = &self.page.result {
                let rows = page["rows"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if let Some(path) = rows
                    .iter()
                    .find(|r| r["reference"] == self.opened)
                    .and_then(|r| r["path"].as_str())
                {
                    self.opened_path = path.into();
                }
                if !rows.iter().any(|r| r["reference"] == self.selected) {
                    if let Some(first) = rows.first() {
                        self.selected = s(first, "reference").into();
                    }
                }
            }
        }
        if self.generation != generation && self.page.pending.is_none() {
            self.generation = generation;
            if let Some(Ok(page)) = &self.page.result {
                let current = s(page, "current_reference");
                // An unrelated activity update must not interrupt reading a difference.
                let logical = self.opened.rsplit_once('@').map(|(id, _)| id);
                if assets.iter().any(|a| {
                    a["current"] == true
                        && a["reference"] != current
                        && s(a, "reference").rsplit_once('@').map(|(id, _)| id) == logical
                }) {
                    self.read_page(ctx, root, None);
                }
            }
        }
        if self.comparison.poll() {
            self.sync_diff_view();
        }
        let row = self
            .page
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|p| rows(p).iter().find(|r| r["reference"] == self.selected));
        let pair = row.and_then(|r| {
            Some((
                s(r, "reference").to_owned(),
                r["previous"].as_str()?.to_owned(),
            ))
        });
        if self.comparing != pair && self.comparison.pending.is_none() {
            self.comparing = pair.clone();
            self.comparison.result = None;
            self.diff_view = None;
            if let Some((selected, previous)) = pair {
                let change = s(&row.unwrap()["changes"], "content").to_owned();
                let root = root.to_owned();
                self.comparison.start(ctx, move || {
                    data::open(&root)
                        .and_then(|db| compare::read(&db, &previous, &selected, &change))
                        .map_err(|e| e.to_string())
                });
            }
        }
        self.sync_diff_view();
        self.sync_inline_preview(ctx, root);
    }
}

fn rows(page: &Value) -> &[Value] {
    page["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

impl App {
    pub(super) fn open_file_history(&mut self, ctx: &egui::Context, reference: &str) {
        self.print_preview = None;
        let package = match self.tool {
            Some(Tool::Delivery) => Some(delivery_desk::ReturnTo {
                package: self.layout.delivery.clone(),
                work: self.work.clone(),
                file: reference.into(),
            }),
            Some(Tool::Artifacts) => self.delivery_desk.return_for(&self.selected_reference),
            _ => None,
        };
        let origin = Origin {
            editor: self.tool,
            asset: self.selected_reference.clone(),
            person: self.persona.clone(),
            work: self.work.clone(),
            profile: self.profile_view,
            edition: match self.tool {
                Some(Tool::Delivery) => Some(self.layout.delivery.clone()),
                Some(Tool::Artifacts) if self.selected_reference == reference => {
                    self.preview_package.clone()
                }
                _ => None,
            },
            package,
        };
        self.file_history = History {
            visible: true,
            opened: reference.into(),
            selected: reference.into(),
            origin: Some(origin),
            generation: self.home_index.generation,
            preview_shell: ViewerShell::new().with_id_salt("file-history-inline-preview"),
            ..Default::default()
        };
        self.file_history.read_page(ctx, &self.root, None);
    }

    pub(super) fn file_history_return(&mut self, ui: &mut Ui) {
        if self.file_history.visible {
            return;
        }
        let matches = match &self.file_history.target {
            Some(Target::File(r)) => {
                self.tool == Some(Tool::Artifacts) && self.selected_reference == *r
            }
            Some(Target::Activity(w)) => self.tool == Some(Tool::Activity) && self.work == *w,
            Some(Target::Delivery(r)) => {
                (self.tool == Some(Tool::Delivery) && self.layout.delivery == *r)
                    || (self.tool == Some(Tool::Artifacts) && self.selected_reference == *r)
            }
            None => return,
        };
        if !matches {
            self.file_history.target = None;
            return;
        }
        if !ui.link("← Back to file history").clicked() {
            return;
        }
        self.print_preview = None;
        let Some(origin) = self.file_history.origin.clone() else {
            return;
        };
        self.persona = origin.person;
        self.work = origin.work;
        self.tool = origin.editor;
        match origin.editor {
            Some(Tool::Delivery) => {
                if let Some(package) = &origin.package {
                    self.return_to_issued_file(package);
                }
            }
            Some(Tool::Artifacts) => {
                if self.selected_reference != origin.asset || self.preview_package != origin.edition
                {
                    let selected = origin
                        .edition
                        .map(|edition| self.issued_selection(edition, &origin.asset));
                    self.open_named_resource(ui.ctx(), origin.asset.clone(), selected);
                }
                self.delivery_desk.set_return(&origin.asset, origin.package);
            }
            Some(Tool::Profile) => self.profile_view = origin.profile,
            _ => {}
        }
        self.file_history.visible = true;
        self.file_history.target = None;
    }

    pub(super) fn file_history_window(&mut self, ctx: &egui::Context) {
        if !self.file_history.visible {
            return;
        }
        self.file_history.observe(
            ctx,
            &self.root,
            &self.snapshot.assets,
            self.home_index.generation,
        );
        let mut action = None;
        let id = egui::Id::new("retained-file-history");
        let viewport = ctx.content_rect();
        let tight = viewport.width() < 420.0_f32 || viewport.height() < 360.0_f32;
        let margin: i8 = if tight { 8 } else { 16 };
        let outer_pad = if tight { 12.0_f32 } else { 44.0_f32 };
        let sheet_w = (viewport.width() - outer_pad).clamp(220.0_f32, 1220.0_f32);
        let sheet_h = (viewport.height() * 0.82_f32)
            .clamp(240.0_f32, (viewport.height() - 24.0_f32).max(240.0_f32));
        let inner_w = (sheet_w - 2.0_f32 * f32::from(margin)).max(180.0_f32);
        let inner_h = (sheet_h - 2.0_f32 * f32::from(margin)).max(180.0_f32);

        let scrim = design::backdrop_scrim(ctx, id.with("scrim"), egui::Order::Middle);
        let p = theme::Palette::new(self.layout.dark);
        let dark = self.layout.dark;
        let mut closed = false;

        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .movable(false)
            .constrain_to(viewport.shrink(4.0_f32))
            .show(ctx, |ui| {
                let frame_resp = egui::Frame::new()
                    .fill(p.canvas)
                    .inner_margin(margin)
                    .corner_radius(10)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .shadow(p.elevated_shadow())
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_min_height(inner_h);
                        ui.set_max_height(inner_h);
                        if self.file_history_contents(ui, inner_w, inner_h, &mut action) {
                            closed = true;
                        }
                    })
                    .response;
                design::specimen_card_chrome(
                    ui.painter(),
                    frame_resp.rect,
                    10.0_f32,
                    None,
                    p,
                    dark,
                );
            });

        // Escape check runs after ViewerShell so its Find bar consumes Escape first.
        if !closed
            && !egui::Popup::is_any_open(ctx)
            && (scrim.clicked()
                || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
        {
            closed = true;
        }
        if closed {
            self.file_history = Default::default();
            return;
        }

        match action {
            Some(Action::Select(r)) => {
                let here = self
                    .file_history
                    .page
                    .result
                    .as_ref()
                    .and_then(|p| p.as_ref().ok())
                    .is_some_and(|page| rows(page).iter().any(|row| row["reference"] == r));
                self.file_history.selected = r;
                self.file_history.preview_side = PreviewSide::Selected;
                self.file_history.show_list = false;
                if !here {
                    self.file_history.read_page(ctx, &self.root, None);
                }
            }
            Some(Action::Page(offset)) => {
                self.file_history.read_page(ctx, &self.root, Some(offset))
            }
            Some(Action::Preview(side)) => {
                self.file_history.detail_tab = DetailTab::Preview;
                self.file_history.preview_side = side;
                self.file_history.sync_inline_preview(ctx, &self.root);
            }
            Some(Action::RetryHistory) => self.file_history.read_page(ctx, &self.root, None),
            Some(Action::RetryComparison) => self.file_history.comparing = None,
            Some(Action::RetryPreview) => {
                self.file_history.preview_ref.clear();
                self.file_history.preview_read = Default::default();
                self.file_history.preview_shell.clear();
                self.file_history.preview_shell_loaded.clear();
                self.file_history.sync_inline_preview(ctx, &self.root);
            }
            Some(Action::Print { reference, path }) => {
                self.file_history.visible = false;
                self.open_history_file(ctx, &reference);
                let package = self.preview_package.clone();
                self.open_print_preview(ctx, &reference, &path, package, None);
                self.file_history.target = Some(Target::File(reference));
            }
            Some(Action::Open(target)) => {
                self.file_history.visible = false;
                match &target {
                    Target::File(r) => self.open_history_file(ctx, r),
                    Target::Activity(work) => self.open_home_activity(work),
                    Target::Delivery(reference) => self.open_issued_package(ctx, reference),
                }
                self.file_history.target = Some(target);
            }
            None => {}
        }
    }

    fn open_history_file(&mut self, ctx: &egui::Context, reference: &str) {
        let target = self
            .file_history
            .origin
            .as_ref()
            .and_then(|o| o.package.clone());
        let selected = self
            .file_history
            .origin
            .as_ref()
            .filter(|_| self.file_history.opened == reference)
            .and_then(|o| o.edition.clone())
            .map(|edition| self.issued_selection(edition, reference));
        self.open_named_resource(ctx, reference.into(), selected);
        self.delivery_desk.set_return(reference, target);
    }
}
