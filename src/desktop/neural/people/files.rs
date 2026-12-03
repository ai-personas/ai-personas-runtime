use super::*;
use ai_personas::neural::asset_history::{author_catalog, AuthoredCatalog};
use std::path::Path;

const PAGE_SIZE: usize = 8;
const CAM_COLOR: Color32 = Color32::from_rgb(82, 206, 152);
const GERBER_COLOR: Color32 = Color32::from_rgb(94, 214, 178);
const EDA_COLOR: Color32 = Color32::from_rgb(238, 178, 88);

fn is_numbered_gerber_ext(ext: &str) -> bool {
    let rest = ext
        .strip_prefix("gp")
        .or_else(|| ext.strip_prefix("gl"))
        .or_else(|| ext.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn authored_format_pill(path: &str) -> (&'static str, Color32, &'static str) {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "gtl" => ("GERBER", GERBER_COLOR, "Top copper Gerber layer (CAM)"),
        "gbl" => ("GERBER", GERBER_COLOR, "Bottom copper Gerber layer (CAM)"),
        "gts" => ("GERBER", GERBER_COLOR, "Top solder mask Gerber layer (CAM)"),
        "gbs" => ("GERBER", GERBER_COLOR, "Bottom solder mask Gerber layer (CAM)"),
        "gto" => ("GERBER", GERBER_COLOR, "Top silkscreen Gerber layer (CAM)"),
        "gbo" => ("GERBER", GERBER_COLOR, "Bottom silkscreen Gerber layer (CAM)"),
        "gtp" => ("GERBER", GERBER_COLOR, "Top solder paste Gerber layer (CAM)"),
        "gbp" => ("GERBER", GERBER_COLOR, "Bottom solder paste Gerber layer (CAM)"),
        "gko" | "gml" | "gm1" => (
            "GERBER",
            GERBER_COLOR,
            "Board outline / mechanical Gerber layer (CAM)",
        ),
        "gbrjob" => ("GERBER", GERBER_COLOR, "Gerber fabrication job file (CAM)"),
        "gbr" | "ger" | "gerber" => ("GERBER", GERBER_COLOR, "Gerber PCB artwork layer (CAM)"),
        _ if is_numbered_gerber_ext(&ext) => (
            "GERBER",
            GERBER_COLOR,
            "Inner copper / plane Gerber layer (CAM)",
        ),
        "drl" | "xln" | "exc" => ("CAM", CAM_COLOR, "Excellon NC drill file (CAM)"),
        "pos" | "cpl" => (
            "CAM",
            CAM_COLOR,
            "Component placement / pick-and-place file (CAM)",
        ),
        "ipc" => ("CAM", CAM_COLOR, "IPC-D-356 fabrication netlist (CAM)"),
        "gcode" | "nc" | "tap" => ("CAM", CAM_COLOR, "CNC / toolpath fabrication file (CAM)"),
        "kicad_pcb" => ("EDA", EDA_COLOR, "KiCad PCB board layout (EDA)"),
        "kicad_sch" => ("EDA", EDA_COLOR, "KiCad schematic sheet (EDA)"),
        "kicad_pro" | "kicad_prl" => ("EDA", EDA_COLOR, "KiCad project configuration (EDA)"),
        "kicad_mod" => ("EDA", EDA_COLOR, "KiCad PCB footprint (EDA)"),
        "kicad_sym" => ("EDA", EDA_COLOR, "KiCad schematic symbol library (EDA)"),
        "kicad_wks" => ("EDA", EDA_COLOR, "KiCad drawing sheet template (EDA)"),
        "cir" | "spice" | "sp" => ("EDA", EDA_COLOR, "SPICE circuit simulation netlist (EDA)"),
        "net" => ("EDA", EDA_COLOR, "EDA circuit netlist"),
        "sch" => ("EDA", EDA_COLOR, "Schematic capture file (EDA)"),
        "pcb" | "brd" => ("EDA", EDA_COLOR, "PCB board layout file (EDA)"),
        "dsn" | "ses" => ("EDA", EDA_COLOR, "Specctra PCB autorouter file (EDA)"),
        "iges" | "igs" | "3mf" => ("CAD", theme::GREEN, "3D CAD geometry file"),
        _ => {
            let (tag, color) = widgets::format_pill(path);
            let desc = match tag {
                "MD" => "Markdown / plain text document",
                "CODE" => "Source code / script",
                "DATA" => "Structured data file",
                "DOC" => "Rendered document",
                "CAD" => "CAD / 3D geometry file",
                "CAM" => "CAM manufacturing file",
                "EDA" => "EDA electronics design file",
                "IMG" => "Image / vector graphic",
                "ZIP" => "Compressed archive",
                _ => "Workspace file",
            };
            (tag, color, desc)
        }
    }
}

fn format_pill_badge(ui: &mut Ui, tag: &str, color: Color32, hover: &str) {
    let ink = theme::palette(ui).ink(color);
    let galley = egui::WidgetText::from(
        RichText::new(tag)
            .monospace()
            .strong()
            .size(10.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.0_f32, 2.5_f32);
    let size = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        ink.gamma_multiply(0.13_f32),
        Stroke::new(0.8_f32, ink.gamma_multiply(0.38_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn status_pill_badge(ui: &mut Ui, text: &str, color: Color32, hover: &str) {
    let ink = theme::palette(ui).ink(color);
    let max_text_w = (ui.max_rect().width() - 16.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(RichText::new(text).size(12.0_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(7.0_f32, 2.5_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(40.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        6,
        ink.gamma_multiply(0.10_f32),
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

#[derive(Clone, Copy, Default, Eq, Hash, PartialEq)]
enum Filter {
    #[default]
    All,
    Current,
    Superseded,
    Retired,
    Unknown,
}

impl Filter {
    const OPTIONS: [(Self, &'static str, &'static str); 5] = [
        (Self::All, "All", "All verified file contributions"),
        (
            Self::Current,
            "Current",
            "The current file still uses this person's content",
        ),
        (
            Self::Superseded,
            "Superseded",
            "A later write supplies the current file",
        ),
        (
            Self::Retired,
            "Retired",
            "The current library record is retired",
        ),
        (
            Self::Unknown,
            "Status unknown",
            "The current file or its content origin could not be verified",
        ),
    ];

    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Current => "current",
            Self::Superseded => "superseded",
            Self::Retired => "retired",
            Self::Unknown => "unknown",
        }
    }
}

type CatalogueResult = Result<AuthoredCatalog, String>;

#[derive(Default)]
pub(in super::super) struct AuthoredFiles {
    root: PathBuf,
    person: String,
    generation: Option<u64>,
    // Head revision totals include retired files. A later import receipt can
    // establish authorship after the version itself has become visible.
    stamp: (u64, i64),
    requested: Option<(u64, i64)>,
    reader: Option<mpsc::Receiver<CatalogueResult>>,
    catalog: Option<AuthoredCatalog>,
    query: String,
    filter: Filter,
    offset: usize,
    page: Option<Arc<Value>>,
    error: Option<String>,
}

impl AuthoredFiles {
    pub(super) fn total(&self) -> Option<usize> {
        self.catalog.as_ref().map(AuthoredCatalog::total)
    }

    pub(super) fn observe(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        person: &str,
        index: &home_index::Index,
        assets: &[Value],
    ) {
        if self.person != person || self.root != root {
            *self = Self {
                root: root.into(),
                person: person.into(),
                ..Default::default()
            };
        }
        if self.generation != Some(index.generation) {
            let versions = assets
                .iter()
                .filter(|a| a["current"] == true)
                .filter_map(|a| a["revision"].as_u64())
                .fold(0u64, u64::saturating_add);
            self.stamp = (versions, index.latest_asset_receipt);
            self.generation = Some(index.generation);
        }
        if let Some(reader) = &self.reader {
            let result = match reader.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("The file catalogue reader stopped.".into())
                }
            };
            self.reader = None;
            match result {
                Ok(catalog) => {
                    self.catalog = Some(catalog);
                    self.repage();
                }
                Err(error) => {
                    self.catalog = None;
                    self.page = None;
                    self.error = Some(error);
                }
            }
        }
        if self.requested == Some(self.stamp) {
            return;
        }
        self.requested = Some(self.stamp);
        self.error = None;
        let (tx, rx) = mpsc::channel();
        let (ctx, root, person) = (ctx.clone(), self.root.clone(), self.person.clone());
        self.reader = Some(rx);
        std::thread::spawn(move || {
            let result = data::open(&root)
                .and_then(|db| author_catalog(&db, &person))
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn repage(&mut self) {
        let Some(catalog) = &self.catalog else { return };
        let fetch = |offset| catalog.page(&self.query, self.filter.key(), offset, PAGE_SIZE);
        let result = fetch(self.offset).and_then(|page| {
            let total = page["total"].as_u64().unwrap_or_default() as usize;
            let last = total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
            if self.offset > last {
                self.offset = last;
                fetch(last)
            } else {
                Ok(page)
            }
        });
        match result {
            Ok(page) => {
                self.page = Some(Arc::new(page));
                self.error = None;
            }
            Err(error) => {
                self.page = None;
                self.error = Some(error.to_string());
            }
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        if self.total().unwrap_or(0) == 0 {
            return;
        }
        ui.add_space(4.0_f32);
        let mut changed = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 80.0_f32).clamp(48.0_f32, 580.0_f32);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id_salt(("profile-file-search", &self.person))
                    .desired_width(width)
                    .hint_text("Search file names or paths…"),
            );
            edit.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::TextEdit,
                    ui.is_enabled(),
                    "Search authored file names or paths",
                )
            });
            changed |= edit.changed();
            if !self.query.is_empty()
                && ui
                    .button("Clear")
                    .on_hover_text("Clear file search")
                    .clicked()
            {
                self.query.clear();
                changed = true;
                edit.request_focus();
            }
        });
        if changed {
            self.offset = 0;
            self.repage();
        }
        let Some(page) = self.page.clone() else {
            return;
        };
        let before = self.filter;
        ui.horizontal_wrapped(|ui| {
            for (filter, title, detail) in Filter::OPTIONS {
                let count = page["counts"][filter.key()].as_u64().unwrap_or_default();
                if filter != Filter::Unknown || count > 0 || self.filter == filter {
                    ui.selectable_value(&mut self.filter, filter, format!("{title}  {count}"))
                        .on_hover_text(detail);
                }
            }
        });
        if self.filter != before {
            self.offset = 0;
            self.repage();
        }
        let Some(page) = &self.page else { return };
        let total = page["total"].as_u64().unwrap_or_default() as usize;
        let mut position = self.offset / PAGE_SIZE;
        widgets::pager(ui, &mut position, total, PAGE_SIZE, "authored files");
        if position != self.offset / PAGE_SIZE {
            self.offset = position * PAGE_SIZE;
            self.repage();
        }
        ui.separator();
    }
}

enum Action {
    Open(String),
    History(String),
    Activity(String),
}

impl App {
    pub(super) fn profile_authored_files(&mut self, ui: &mut Ui, person: &str, page_scrolls: bool) {
        self.profile_files.controls(ui);
        if let Some(error) = &self.profile_files.error {
            ui.strong("Couldn’t load the file catalogue");
            ui.label(error);
            if ui.button("Retry").clicked() {
                self.profile_files.requested = None;
            }
            return;
        }
        if self.profile_files.reader.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(if self.profile_files.catalog.is_some() {
                    "Checking newer file changes…"
                } else {
                    "Checking file contributions…"
                });
            });
        }
        let Some(page) = self.profile_files.page.clone() else {
            return;
        };
        let key = (
            "profile-authored-files",
            person,
            self.profile_files.filter,
            self.profile_files.query.as_str(),
            self.profile_files.offset,
        );
        let mut action = None;
        scroll_section(ui, key, page_scrolls, |ui| {
            ui.add_space(4.0_f32);
            if let Some(unverified) = page["unverified_editions"].as_u64().filter(|n| *n > 0) {
                ui.weak(format!(
                    "{} in {}’s catalogue could not be verified.",
                    counted(unverified, "edition", "editions"),
                    self.label(person)
                ));
            }
            let rows = page["rows"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if rows.is_empty() {
                ui.weak(if self.profile_files.total() == Some(0) {
                    format!("No verified file contributions by {}.", self.label(person))
                } else if !self.profile_files.query.trim().is_empty() {
                    "No files match this search and filter.".into()
                } else {
                    "No files match this filter.".into()
                });
            }
            let p = theme::palette(ui);
            for row in rows {
                ui.push_id(s(row, "id"), |ui| {
                    let path = s(&row["authored"], "path");
                    let (_, fmt_color, _) = authored_format_pill(path);
                    let stripe_ink = p.ink(fmt_color);
                    let resp = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 12,
                            top: 11,
                            bottom: 11,
                        })
                        .show(ui, |ui| {
                            let w = ui.available_width();
                            ui.set_width(w);
                            ui.set_max_width(w);
                            self.profile_file_row(ui, person, row, &mut action);
                        })
                        .response;
                    let r = resp.rect;
                    if r.height() > 16.0_f32 {
                        let bar = egui::Rect::from_min_max(
                            egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                            egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                        );
                        ui.painter().rect_filled(bar, 2, stripe_ink);
                    }
                    ui.add_space(6.0_f32);
                });
            }
        });
        match action {
            Some(Action::Open(reference)) => self.open_resource(ui.ctx(), reference),
            Some(Action::History(reference)) => self.open_file_history(ui.ctx(), &reference),
            Some(Action::Activity(work)) => {
                self.open_home_activity(&work);
                self.live_board.show_person_timeline(&work, person);
            }
            None => {}
        }
    }

    fn profile_file_row(
        &self,
        ui: &mut Ui,
        person: &str,
        row: &Value,
        action: &mut Option<Action>,
    ) {
        let authored = &row["authored"];
        let current = &row["current"];
        let path = s(authored, "path");
        let reference = s(authored, "reference");
        let head = current["reference"].as_str();
        let revision = authored["revision"].as_u64().unwrap_or_default();
        let p = theme::palette(ui);
        let (fmt_tag, fmt_color, fmt_desc) = authored_format_pill(path);
        let fmt_ink = p.ink(fmt_color);
        let (state, tint, state_hover) = match s(row, "state") {
            "current" => (
                "Current content",
                TEAL,
                "The current library file still uses this persona’s authored content",
            ),
            "superseded" => (
                "Superseded",
                theme::ACCENT,
                "A later write supplies the current library file",
            ),
            "retired" => ("Retired", p.muted, "The current library record is retired"),
            _ => (
                "Current status unknown",
                p.muted,
                "The current file or its content origin could not be verified",
            ),
        };
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let pill_hover = if ext.is_empty() {
            fmt_desc.to_owned()
        } else {
            format!(".{ext} · {fmt_desc}")
        };
        let row_h = ui.spacing().interact_size.y.max(24.0_f32);
        if ui.available_width() >= 380.0_f32 {
            ui.horizontal(|ui| {
                ui.set_min_height(row_h);
                theme::glyph(ui, Icon::Files, fmt_ink);
                format_pill_badge(ui, fmt_tag, fmt_color, &pill_hover);
                let remaining = ui.available_width().max(1.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(remaining, row_h),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        status_pill_badge(ui, state, tint, state_hover);
                        let path_w = ui.available_width().max(1.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(path_w, row_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(path_w);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(path).size(15.5_f32).strong().color(p.text),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(path);
                            },
                        );
                    },
                );
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                theme::glyph(ui, Icon::Files, fmt_ink);
                format_pill_badge(ui, fmt_tag, fmt_color, &pill_hover);
                status_pill_badge(ui, state, tint, state_hover);
            });
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(RichText::new(path).size(15.5_f32).strong().color(p.text))
                    .truncate(),
            )
            .on_hover_text(path);
        }
        ui.add_space(2.0_f32);
        let writes = row["contribution_count"].as_u64().unwrap_or(1);
        let bytes = authored["bytes"].as_u64();
        let mut details = format!(
            "Latest verified write by {} · revision {revision}",
            self.label(person)
        );
        if let Some(bytes) = bytes {
            details.push_str(&format!(" · {}", size(bytes)));
        }
        if writes > 1 {
            details.push_str(&format!(" · {writes} authored revisions"));
        }
        ui.label(RichText::new(details).small().color(p.muted))
            .on_hover_text(reference);

        if let Some(head) = head.filter(|h| *h != reference) {
            let head_revision = current["revision"].as_u64().unwrap_or_default();
            let origin = &current["content_origin"];
            let detail = if row["state"] == "retired" {
                match origin["person"].as_str() {
                    Some(writer) => format!(
                        "Revision {head_revision} is retired · last content by {}",
                        self.label(writer)
                    ),
                    None => format!(
                        "Revision {head_revision} is retired · last content author unverified"
                    ),
                }
            } else if row["current_uses_authored"] == true {
                match current["editor"]["person"]
                    .as_str()
                    .filter(|_| current["tool"] == "asset.organize")
                {
                    Some(organizer) => format!(
                        "{} organized revision {head_revision} · content from revision {revision}",
                        self.label(organizer)
                    ),
                    None => format!(
                        "Revision {head_revision} retains the content from revision {revision}."
                    ),
                }
            } else if let Some(writer) = origin["person"].as_str() {
                format!(
                    "Current content by {} · library revision {head_revision}",
                    self.label(writer)
                )
            } else {
                format!("Library revision {head_revision} · current content author unverified")
            };
            ui.label(detail).on_hover_text(head);
            if let Some(now) = current["path"].as_str().filter(|now| *now != path) {
                let label = if row["state"] == "unknown" {
                    "Recorded path"
                } else {
                    "Latest path"
                };
                ui.add(egui::Label::new(format!("{label}  {now}")).wrap())
                    .on_hover_text(now);
            }
        }
        let matched = &row["match"];
        if let Some(earlier) = matched["reference"].as_str().filter(|r| *r != reference) {
            let version = earlier.rsplit('@').next().unwrap_or(earlier);
            let label = format!("Matching revision {version} · {}", s(matched, "path"));
            if ui.link(label).on_hover_text(earlier).clicked() {
                *action = Some(Action::Open(earlier.into()));
            }
        }
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("Open revision {revision}"))
                .on_hover_text(reference)
                .clicked()
            {
                *action = Some(Action::Open(reference.into()));
            }
            if let Some(head) = head.filter(|h| *h != reference) {
                let label = match row["state"].as_str() {
                    Some("retired") => "Retired file",
                    Some("current" | "superseded") => "Current file",
                    _ => "Library record",
                };
                if ui.button(label).on_hover_text(head).clicked() {
                    *action = Some(Action::Open(head.into()));
                }
            }
            if ui
                .button("History")
                .on_hover_text("View the retained revisions of this file")
                .clicked()
            {
                *action = Some(Action::History(reference.into()));
            }
        });
        if let Some(work) = authored["editor"]["work"].as_str() {
            if let Some(activity) = self.home_index.activity(work) {
                ui.horizontal(|ui| {
                    ui.weak("Activity");
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    let link = ui.link(&activity.title);
                    if link
                        .on_hover_text(format!("Author’s activity\n{}\n{work}", activity.title))
                        .clicked()
                    {
                        *action = Some(Action::Activity(work.into()));
                    }
                });
            }
        }
    }
}
