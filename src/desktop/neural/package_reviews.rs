//! Compare a delivered or proposed file set with the actual scope of a finding.
use super::{
    activity_title, card, data, design, document, excerpt, operator_call, s, theme, title, widgets,
    TEAL,
};
use ai_personas::neural::{
    self,
    cli::Command,
    input_files::CapturedFile,
    package_review::{self, EvidenceFile, Lookup, Review, Subject, Verdict},
};
use eframe::egui::{self, RichText, Ui};
use serde_json::Value;
use std::{borrow::Cow, collections::HashMap, path::Path, sync::mpsc};

const PAGE: usize = 6;

fn lazy_hover_text(resp: egui::Response, text: impl FnOnce() -> String) -> egui::Response {
    resp.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text()));
    })
}

struct Fnv64(u64);
impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn str(&mut self, text: &str) {
        self.bytes(text.as_bytes());
        self.bytes(&[0xff]);
    }
    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }
    fn i64(&mut self, value: i64) {
        self.bytes(&value.to_le_bytes());
    }
}

fn status_content_hash(status: &Value) -> u64 {
    let mut h = Fnv64::new();
    for key in ["deliveries", "work", "human_task_roles"] {
        let slice = status[key].as_array().map(Vec::as_slice).unwrap_or_default();
        h.u64(slice.len() as u64);
        for rec in slice {
            let r = &rec["reference"];
            h.str(s(r, "id"));
            h.i64(r["revision"].as_i64().unwrap_or(0));
        }
    }
    h.0
}

struct CachedDelivery {
    handle: String,
    title_42: String,
    title_66: String,
}

struct CachedWork {
    id: String,
    title: String,
    title_46: String,
    title_52: String,
    title_65: String,
    reporting_banner: String,
}

struct CachedRole {
    operator: String,
    reference: String,
    note: String,
}

#[derive(Default)]
struct StatusIndex {
    populated: bool,
    hash: u64,
    deliveries: Vec<CachedDelivery>,
    delivery_by_handle: HashMap<String, usize>,
    works: Vec<CachedWork>,
    work_by_id: HashMap<String, usize>,
    roles_by_work: HashMap<String, Vec<CachedRole>>,
}

impl StatusIndex {
    fn sync(&mut self, status: &Value) {
        let hash = status_content_hash(status);
        if self.populated && self.hash == hash {
            return;
        }
        self.populated = true;
        self.hash = hash;

        let raw_deliveries = status["deliveries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.deliveries.clear();
        self.deliveries.reserve(raw_deliveries.len());
        self.delivery_by_handle.clear();
        self.delivery_by_handle.reserve(raw_deliveries.len());
        for d in raw_deliveries {
            let r = &d["reference"];
            let handle = format!("delivery:{}@{}", s(r, "id"), r["revision"]);
            let title_str = s(&d["body"], "title");
            let idx = self.deliveries.len();
            self.delivery_by_handle.entry(handle.clone()).or_insert(idx);
            self.deliveries.push(CachedDelivery {
                handle,
                title_42: excerpt(title_str, 42),
                title_66: excerpt(title_str, 66),
            });
        }

        let raw_works = status["work"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.works.clear();
        self.works.reserve(raw_works.len());
        self.work_by_id.clear();
        self.work_by_id.reserve(raw_works.len());
        for w in raw_works {
            let b = &w["body"];
            let id = s(b, "id").to_owned();
            let full_title = activity_title(b);
            let idx = self.works.len();
            self.work_by_id.entry(id.clone()).or_insert(idx);
            self.works.push(CachedWork {
                id,
                title: full_title.to_owned(),
                title_46: excerpt(full_title, 46),
                title_52: excerpt(full_title, 52),
                title_65: excerpt(full_title, 65),
                reporting_banner: format!("Reporting activity · {}", excerpt(full_title, 82)),
            });
        }

        let raw_roles = status["human_task_roles"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.roles_by_work.clear();
        for role in raw_roles {
            let b = &role["body"];
            if b["state"] != "active" {
                continue;
            }
            let work = s(b, "work");
            let entry = CachedRole {
                operator: s(b, "operator").to_owned(),
                reference: super::inbox::handle(role),
                note: s(b, "note").to_owned(),
            };
            self.roles_by_work
                .entry(work.to_owned())
                .or_default()
                .push(entry);
        }
    }

    fn delivery_by_handle(&self, handle: &str) -> Option<&CachedDelivery> {
        self.delivery_by_handle
            .get(handle)
            .and_then(|&idx| self.deliveries.get(idx))
    }

    fn work_by_id(&self, id: &str) -> Option<&CachedWork> {
        self.work_by_id
            .get(id)
            .and_then(|&idx| self.works.get(idx))
    }

    fn active_role(&self, operator: &str, work: &str) -> Option<&CachedRole> {
        self.roles_by_work
            .get(work)
            .and_then(|list| list.iter().find(|r| r.operator == operator))
    }
}

#[derive(Clone, Copy)]
enum VerdictTone {
    Supported,
    Concern,
    Muted,
}

struct PreparedAttachment {
    name: String,
    reference: String,
    bytes: u64,
}

struct PreparedFileDiff {
    path: String,
    path_excerpt: String,
    is_same: bool,
    reviewed: Option<(String, String)>,
    selected: Option<(String, String)>,
}

struct PreparedReview {
    reference: String,
    verdict_tone: VerdictTone,
    verdict_title: String,
    criterion: String,
    author_label: String,
    author_hover: String,
    work_id: String,
    reporting_mandate: Option<(String, String)>,
    reporting_label: String,
    same_basis: bool,
    changed_summary: Option<String>,
    brief_unrecorded: bool,
    available_at_delivery_false: bool,
    listed_in_reviews: bool,
    cited_as_evidence: bool,
    finding: String,
    attachments: Vec<PreparedAttachment>,
    default_open_files: bool,
    files: Vec<PreparedFileDiff>,
    same_inputs_false: bool,
    reviewed_inputs: Vec<String>,
    selected_inputs: Vec<String>,
    reviewed_mandate: Option<(String, String)>,
    decision_ref: Option<String>,
    evidence: Vec<String>,
}

enum PreparedEntry {
    Unavailable(String),
    Review(Box<PreparedReview>),
}

struct PreparedHistory {
    raw: Value,
    reference: String,
    reason: String,
    reviewed_brief: Option<(String, String)>,
    brief_at_review: Option<(String, String)>,
}

struct PreparedPage {
    mandate: Option<String>,
    title: String,
    file_count_label: String,
    brief_button: Option<(String, String)>,
    delivery_ref: Option<String>,
    default_open_files: bool,
    members: Vec<(String, String)>,
    inputs: Vec<String>,
    operator_history_heading: String,
    operator_history: Vec<PreparedHistory>,
    total: usize,
    verified_summary: String,
    entries: Vec<PreparedEntry>,
    synced_status_hash: Option<u64>,
}

impl PreparedPage {
    fn from_value(page: Value) -> Self {
        let package = &page["subject"];
        let mandate = package["mandate"].as_str().map(str::to_owned);
        let title_str = package["title"]
            .as_str()
            .unwrap_or("Proposed package")
            .to_owned();
        let member_map = package["members"].as_object();
        let count = member_map.map_or(0, |m| m.len());
        let file_count_label = format!("{count} {}", if count == 1 { "file" } else { "files" });
        let brief_button = mandate
            .as_deref()
            .map(|b| (b.to_owned(), format!("Brief · {}", version(b))));
        let delivery_ref = package["delivery"].as_str().map(str::to_owned);
        let members = member_map
            .into_iter()
            .flatten()
            .map(|(path, m)| {
                let r = s(m, "reference");
                (r.to_owned(), format!("{path} · {}", version(r)))
            })
            .collect();
        let inputs: Vec<String> = package["inputs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let raw_history = page["operator_review_history"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let default_open_files = page["total"] == 0 && raw_history.is_empty();
        let operator_history_heading = if raw_history.is_empty() {
            String::new()
        } else {
            format!("Operator decisions · {}", raw_history.len())
        };
        let operator_history = raw_history
            .iter()
            .rev()
            .map(|review| {
                let reviewed_brief = review["reviewed_brief"]
                    .as_str()
                    .map(|basis| (basis.to_owned(), format!("Reviewed brief · {}", version(basis))));
                let brief_at_review = review["brief_at_review"]
                    .as_str()
                    .filter(|h| review["reviewed_brief"].as_str() != Some(*h))
                    .map(|head| {
                        (
                            head.to_owned(),
                            format!("Current when recorded · {}", version(head)),
                        )
                    });
                PreparedHistory {
                    reference: s(review, "reference").to_owned(),
                    reason: s(review, "reason").to_owned(),
                    reviewed_brief,
                    brief_at_review,
                    raw: review.clone(),
                }
            })
            .collect();
        let total = page["total"].as_u64().unwrap_or(0) as usize;
        let rows = page["items"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let verified = rows.iter().filter(|r| r["review"].is_object()).count();
        let verified_summary = if total == 0 {
            String::new()
        } else {
            format!("Verified on this page: {verified} · Total candidates: {total}")
        };
        let entries = rows
            .iter()
            .map(|entry| {
                if let Some(reason) = entry["unavailable"].as_str() {
                    return PreparedEntry::Unavailable(reason.to_owned());
                }
                let review = &entry["review"];
                let reviewed = &review["subject"];
                let reference = s(review, "reference").to_owned();
                let verdict_str = s(review, "verdict");
                let verdict_tone = match verdict_str {
                    "supported" => VerdictTone::Supported,
                    "concern" => VerdictTone::Concern,
                    _ => VerdictTone::Muted,
                };
                let id = s(review, "author");
                let author_label = entry["author_label_at_review"]
                    .as_str()
                    .unwrap_or(id)
                    .to_owned();
                let author_hover = format!("{} · {id}", s(review, "author_kind"));
                let work_id = s(review, "work").to_owned();
                let reporting_mandate = review["reporting_mandate"]
                    .as_str()
                    .map(|b| (b.to_owned(), version(b)));
                let same_basis = entry["same_basis"] == true;
                let changed_summary = if same_basis {
                    None
                } else {
                    let mut differences = Vec::with_capacity(3);
                    if entry["same_files"] != true {
                        differences.push("files");
                    }
                    if entry["same_inputs"] == false {
                        differences.push("governing inputs");
                    }
                    if entry["same_mandate"] == false {
                        differences.push("brief");
                    }
                    (!differences.is_empty()).then(|| format!("Changed {}", differences.join(" · ")))
                };
                let attachments = review["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| PreparedAttachment {
                        name: s(f, "name").to_owned(),
                        reference: s(f, "reference").to_owned(),
                        bytes: f["bytes"].as_u64().unwrap_or(0),
                    })
                    .collect();
                let files = entry["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|file| {
                        let path = s(file, "path");
                        PreparedFileDiff {
                            path: path.to_owned(),
                            path_excerpt: excerpt(path, 53),
                            is_same: file["change"] == "same",
                            reviewed: file["reviewed"]["reference"]
                                .as_str()
                                .map(|r| (r.to_owned(), version(r))),
                            selected: file["selected"]["reference"]
                                .as_str()
                                .map(|r| (r.to_owned(), version(r))),
                        }
                    })
                    .collect();
                let same_inputs_false = entry["same_inputs"] == false;
                let reviewed_inputs = if same_inputs_false {
                    reviewed["inputs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                } else {
                    Vec::new()
                };
                let selected_inputs = if same_inputs_false {
                    inputs.clone()
                } else {
                    Vec::new()
                };
                let reviewed_mandate = reviewed["mandate"]
                    .as_str()
                    .map(|b| (b.to_owned(), format!("Reviewed brief · {}", version(b))));
                let decision_ref = review["decision"]
                    .as_str()
                    .map(|call| format!("experience:{call}@1"));
                let evidence = review["evidence"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                PreparedEntry::Review(Box::new(PreparedReview {
                    reference,
                    verdict_tone,
                    verdict_title: title(verdict_str),
                    criterion: s(review, "criterion").to_owned(),
                    author_label,
                    author_hover,
                    work_id,
                    reporting_mandate,
                    reporting_label: String::new(),
                    same_basis,
                    changed_summary,
                    brief_unrecorded: !same_basis && entry["same_mandate"].is_null(),
                    available_at_delivery_false: entry["available_at_delivery"] == false,
                    listed_in_reviews: entry["listed_in_reviews"] == true,
                    cited_as_evidence: entry["listed_in_reviews"] != true
                        && entry["cited_as_evidence"] == true,
                    finding: s(review, "finding").to_owned(),
                    attachments,
                    default_open_files: entry["same_files"] == false
                        || entry["same_inputs"] == false,
                    files,
                    same_inputs_false,
                    reviewed_inputs,
                    selected_inputs,
                    reviewed_mandate,
                    decision_ref,
                    evidence,
                }))
            })
            .collect();

        Self {
            mandate,
            title: title_str,
            file_count_label,
            brief_button,
            delivery_ref,
            default_open_files,
            members,
            inputs,
            operator_history_heading,
            operator_history,
            total,
            verified_summary,
            entries,
            synced_status_hash: None,
        }
    }

    fn sync_work_labels(&mut self, status_index: &StatusIndex) {
        if self.synced_status_hash == Some(status_index.hash) {
            return;
        }
        self.synced_status_hash = Some(status_index.hash);
        for entry in &mut self.entries {
            if let PreparedEntry::Review(review) = entry {
                if let Some((_, ver)) = &review.reporting_mandate {
                    let activity = status_index
                        .work_by_id(&review.work_id)
                        .map_or("Reporting activity", |w| w.title_52.as_str());
                    review.reporting_label = format!("{activity} · {ver}");
                }
            }
        }
    }
}

#[derive(Default)]
struct Selection {
    work: String,
    delivery: String,
    proposed: bool,
    files: String,
    inputs: String,
    specific: String,
}
fn handles(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}
impl Selection {
    fn subject(&self) -> Subject {
        if self.proposed {
            Subject {
                artifacts: handles(&self.files),
                inputs: handles(&self.inputs),
                ..Default::default()
            }
        } else {
            Subject {
                delivery: Some(self.delivery.trim().into()),
                ..Default::default()
            }
        }
    }
    fn can_compare(&self) -> bool {
        if self.proposed {
            !self.files.trim().is_empty()
        } else {
            !self.delivery.trim().is_empty()
        }
    }
}
#[derive(Default)]
struct Draft {
    criterion: String,
    finding: String,
    evidence: String,
    files: Vec<CapturedFile>,
    picker: super::input_files::Picker,
    verdict: Option<Verdict>,
    request: Option<(String, String)>,
}
pub(super) enum Action {
    Inspect(String),
    Save(EvidenceFile),
}

enum Reply {
    Page(Box<PreparedPage>),
    Published(String),
}

#[derive(Default)]
pub(super) struct Desk {
    visible: bool,
    selection: Selection,
    chooser_open: bool,
    offset: usize,
    page: Option<Box<PreparedPage>>,
    status_index: StatusIndex,
    pending: Option<mpsc::Receiver<Result<Reply, String>>>,
    draft: Option<Draft>,
    publishing: bool,
    error: Option<String>,
    posted: Option<String>,
}

impl Desk {
    pub(super) fn can_browse(&self) -> bool { self.draft.is_none() && !self.publishing }
    pub(super) fn open(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        work: &str,
        delivery: Option<&str>,
    ) {
        self.visible = true;
        if !self.can_browse() {
            return;
        }
        self.selection = Selection {
            work: work.into(),
            delivery: delivery.unwrap_or_default().into(),
            ..Default::default()
        };
        self.chooser_open = false;
        self.reset();
        if self.selection.can_compare() {
            self.load(ctx, root, 0);
        }
    }
    fn reset(&mut self) {
        self.page = None;
        self.pending = None;
        self.error = None;
        self.posted = None;
        self.offset = 0;
    }
    fn worker(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce() -> Result<Reply, String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }
    fn load(&mut self, ctx: &egui::Context, root: &Path, offset: usize) {
        self.offset = offset;
        self.page = None;
        let root = root.to_path_buf();
        let selected = &self.selection;
        let query = Lookup {
            subject: selected.subject(),
            review: (!selected.specific.trim().is_empty()).then(|| selected.specific.trim().into()),
            offset,
            page_size: PAGE,
        };
        let work = selected.work.clone();
        self.worker(ctx, move || {
            data::open(&root)
                .and_then(|db| {
                    package_review::lookup(&db, (!work.is_empty()).then_some(work.as_str()), &query)
                })
                .map(|page| Reply::Page(Box::new(PreparedPage::from_value(page))))
                .map_err(|e| e.to_string())
        });
    }
    fn publish(&mut self, ctx: &egui::Context, root: &Path, operator: &str) -> neural::Result<()> {
        let draft = self
            .draft
            .as_mut()
            .ok_or_else(|| neural::failure("Open a review draft"))?;
        let command = Command::PackageReview {
            work: self.selection.work.clone(),
            files: draft.files.clone().into(),
            review: Review {
                subject: self.selection.subject(),
                expected_mandate: self.page.as_ref().and_then(|p| p.mandate.clone()),
                criterion: draft.criterion.trim().into(),
                finding: draft.finding.trim().into(),
                verdict: draft
                    .verdict
                    .ok_or_else(|| neural::failure("Choose your finding"))?,
                evidence: handles(&draft.evidence),
            },
        };
        let operator = operator.trim().to_owned();
        let intent = serde_json::to_string(&(&operator, &command))?;
        let id = match &draft.request {
            Some((earlier, key)) if *earlier == intent => key.clone(),
            _ => {
                let key = neural::id("studio-package-review")?;
                draft.request = Some((intent, key.clone()));
                key
            }
        };
        self.publishing = true;
        let root = root.to_path_buf();
        self.worker(ctx, move || {
            operator_call(&root, &operator, command, Some(&id)).and_then(|v| {
                v["reference"]
                    .as_str()
                    .map(|r| Reply::Published(r.to_owned()))
                    .ok_or_else(|| "Missing published review reference".into())
            })
        });
        Ok(())
    }
    fn receive(&mut self, ctx: &egui::Context, root: &Path) {
        let Some(rx) = &self.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(x) => x,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The workspace worker disconnected. Retry the request.".into())
            }
        };
        self.pending = None;
        self.publishing = false;
        match result {
            Ok(Reply::Page(page)) => {
                self.page = Some(page);
                self.chooser_open = false;
            }
            Ok(Reply::Published(reference)) => {
                self.posted = Some(reference);
                self.draft = None;
                self.selection.specific.clear();
                self.load(ctx, root, 0);
            }
            Err(error) => self.error = Some(error),
        }
    }
    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        operator: &str,
        status: &Value,
    ) -> Option<Action> {
        self.receive(ctx, root);
        if !self.visible {
            return None;
        }
        self.status_index.sync(status);
        if let Some(page) = self.page.as_deref_mut() {
            page.sync_work_labels(&self.status_index);
        }
        let mut visible = true;
        let mut inspect = None;
        let mut save = None;
        let mut load = None;
        let mut publish = false;
        let allow_dismiss = self.draft.is_none() && !self.publishing;
        design::modal_sheet(
            ctx,
            &mut visible,
            design::ModalSheetSpec::new("studio-package-reviews", "Package reviews")
                .chrome(design::ModalChrome::None)
                .default_size(egui::vec2(760.0_f32, 590.0_f32))
                .min_size(egui::vec2(260.0_f32, 200.0_f32))
                .close_on_scrim(allow_dismiss)
                .close_on_escape(allow_dismiss),
            |ui| {
                let pal = theme::palette(ui);
                let mut toggle_chooser = false;
                let mut start_draft = false;
                if let Some(page) = self.page.as_deref() {
                    ui.add(
                        egui::Label::new(design::safe_display(&page.title, 19.0_f32, pal.text))
                            .wrap(),
                    );
                    ui.add_space(2.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.small(&page.file_count_label);
                        if let Some((brief, label)) = &page.brief_button {
                            ref_button(ui, brief, label, &mut inspect);
                        }
                        if let Some(delivery) = &page.delivery_ref {
                            ref_button(ui, delivery, "Delivery record", &mut inspect);
                        }
                        if self.draft.is_none() {
                            if ui
                                .add_enabled(
                                    !self.selection.work.is_empty() && !operator.trim().is_empty(),
                                    egui::Button::new("Write review…").small(),
                                )
                                .clicked()
                            {
                                start_draft = true;
                            }
                            let toggle_label = if self.chooser_open {
                                "Change subject ▴"
                            } else {
                                "Change subject ▾"
                            };
                            if theme::ghost_btn(ui, toggle_label).clicked() {
                                toggle_chooser = true;
                            }
                        }
                        if self.pending.is_some() {
                            design::inline_calm_spinner(ui, 14.0_f32, theme::palette(ui).accent);
                        }
                    });
                }
                if toggle_chooser {
                    self.chooser_open = !self.chooser_open;
                }
                if start_draft {
                    self.draft = Some(Draft::default());
                    self.posted = None;
                    self.chooser_open = false;
                }
                if self.draft.is_none() && (self.page.is_none() || self.chooser_open) {
                    let show_in_well = self.page.is_some();
                    let mut run_chooser = |ui: &mut Ui| {
                        let (changed, compare) =
                            choose_subject(ui, &mut self.selection, &self.status_index);
                        if changed {
                            self.reset();
                            self.chooser_open = true;
                        }
                        ui.add_space(4.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if (ui
                                .add_enabled(
                                    self.selection.can_compare() && self.pending.is_none(),
                                    egui::Button::new("Compare reviews"),
                                )
                                .clicked()
                                || compare)
                                && self.selection.can_compare()
                            {
                                load = Some(0);
                            }
                            if self.page.is_none() && self.pending.is_some() {
                                design::inline_calm_spinner(
                                    ui,
                                    14.0_f32,
                                    theme::palette(ui).accent,
                                );
                            }
                        });
                    };
                    if show_in_well {
                        ui.add_space(6.0_f32);
                        egui::Frame::new()
                            .fill(pal.panel)
                            .stroke(egui::Stroke::new(0.75_f32, pal.hairline))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                run_chooser(ui);
                            });
                    } else {
                        run_chooser(ui);
                    }
                }
                if let Some(error) = &self.error {
                    ui.add_space(4.0_f32);
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    if self.draft.is_some() && self.pending.is_none() {
                        ui.horizontal(|ui| {
                            if ui.button("Reload reviewed brief").clicked() {
                                load = Some(0);
                            }
                            if self.page.is_none() && ui.button("Cancel draft").clicked() {
                                self.draft = None;
                            }
                        });
                    }
                }
                if let Some(reference) = &self.posted {
                    ui.add_space(4.0_f32);
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::palette(ui).ink(TEAL), "Review published");
                        if ui.small_button("Open record").clicked() {
                            inspect = Some(reference.clone());
                        }
                    });
                }
                let Some(page) = self.page.as_deref() else {
                    return;
                };
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                if let Some(draft) = &mut self.draft {
                    let mut cancel = false;
                    egui::ScrollArea::vertical()
                        .id_salt("package-review-compose")
                        .show(ui, |ui| {
                            ui.add_enabled_ui(!self.publishing, |ui| {
                                ui.label(
                                    design::semibold(format!("Finding by {operator}"), 14.5_f32)
                                        .color(pal.text),
                                );
                                ui.weak("Publish what you checked. This does not accept the edition or complete an outside step.");
                                if let Some(activity) =
                                    self.status_index.work_by_id(&self.selection.work)
                                {
                                    ui.weak(&activity.reporting_banner);
                                }
                                ui.label("Criterion");
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.criterion)
                                        .desired_width(f32::INFINITY)
                                        .hint_text("Which claim or interface did you assess?"),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    for (value, label) in [
                                        (Verdict::Supported, "Supported"),
                                        (Verdict::Concern, "Concern"),
                                        (Verdict::Inconclusive, "Inconclusive"),
                                    ] {
                                        if ui
                                            .selectable_label(
                                                draft.verdict.as_ref().is_some_and(|v| *v == value),
                                                label,
                                            )
                                            .clicked()
                                        {
                                            draft.verdict = Some(value);
                                        }
                                    }
                                });
                                ui.label("Finding");
                                ui.add(
                                    egui::TextEdit::multiline(&mut draft.finding)
                                        .desired_rows(4)
                                        .desired_width(f32::INFINITY)
                                        .hint_text("What did you observe, under which conditions?"),
                                );
                                ui.label("Supporting references");
                                ui.add(
                                    egui::TextEdit::multiline(&mut draft.evidence)
                                        .desired_rows(1)
                                        .desired_width(f32::INFINITY)
                                        .hint_text(
                                            "Exact resources or receipts, separated by whitespace",
                                        ),
                                );
                                if let Some(role) = self
                                    .status_index
                                    .active_role(operator, &self.selection.work)
                                {
                                    if !draft
                                        .evidence
                                        .split_whitespace()
                                        .any(|r| r == role.reference)
                                        && ui
                                            .small_button("Cite my role declaration")
                                            .on_hover_text(&role.note)
                                            .clicked()
                                    {
                                        if !draft.evidence.is_empty() {
                                            draft.evidence.push('\n');
                                        }
                                        draft.evidence.push_str(&role.reference);
                                    }
                                }
                                ui.add_space(5.0_f32);
                                ui.label(
                                    design::semibold("My evidence files", 14.0_f32).color(pal.text),
                                );
                                ui.small("Optional. These files will be available with your published finding, separately from the issuer’s files.");
                                draft.picker.show(ui, &mut draft.files);
                                ui.horizontal_wrapped(|ui| {
                                    publish = ui
                                        .add_enabled(
                                            !draft.picker.busy()
                                                && draft.verdict.is_some()
                                                && !draft.criterion.trim().is_empty()
                                                && !draft.finding.trim().is_empty(),
                                            theme::primary("Publish review"),
                                        )
                                        .clicked();
                                    cancel = ui.button("Cancel draft").clicked();
                                });
                            });
                        });
                    if cancel {
                        self.draft = None;
                    }
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt(("package-review-results", self.offset))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::CollapsingHeader::new("Selected files and inputs")
                            .id_salt("selected-review-files")
                            .default_open(page.default_open_files)
                            .show(ui, |ui| {
                                for (reference, label) in &page.members {
                                    ref_button(ui, reference, label, &mut inspect);
                                }
                                for r in &page.inputs {
                                    ref_button(ui, r, r, &mut inspect);
                                }
                            });
                        if !page.operator_history.is_empty() {
                            egui::CollapsingHeader::new(&page.operator_history_heading)
                                .id_salt(("package-disposition", &self.selection.delivery))
                                .default_open(page.operator_history.len() > 1)
                                .show(ui, |ui| {
                                    for review in &page.operator_history {
                                        ui.horizontal_wrapped(|ui| {
                                            super::edition_review::summary(ui, &review.raw);
                                            ref_button(
                                                ui,
                                                &review.reference,
                                                "Decision record",
                                                &mut inspect,
                                            );
                                        });
                                        if !review.reason.trim().is_empty() {
                                            ui.add_space(2.0_f32);
                                            document::message_markdown(ui, &review.reason);
                                        }
                                        if let Some((basis, label)) = &review.reviewed_brief {
                                            ref_button(ui, basis, label, &mut inspect);
                                        }
                                        if let Some((head, label)) = &review.brief_at_review {
                                            ref_button(ui, head, label, &mut inspect);
                                        }
                                    }
                                });
                        }
                        let total = page.total;
                        if total == 0 {
                            ui.weak("No published findings for this selection.");
                        } else {
                            ui.small(&page.verified_summary);
                        }
                        for entry in &page.entries {
                            match entry {
                                PreparedEntry::Unavailable(reason) => {
                                    card(ui).show(ui, |ui| {
                                        ui.label(
                                            design::semibold("Finding unavailable", 14.0_f32)
                                                .color(pal.text),
                                        );
                                        ui.label(reason);
                                        if ui.small_button("Check again").clicked() {
                                            load = Some(self.offset);
                                        }
                                    });
                                }
                                PreparedEntry::Review(review) => {
                                    review_card(ui, review, &mut inspect, &mut save);
                                }
                            }
                        }
                        if self.offset > 0 || self.offset + PAGE < total {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(self.offset > 0, egui::Button::new("Newer"))
                                    .clicked()
                                {
                                    load = Some(self.offset.saturating_sub(PAGE));
                                }
                                ui.label(format!(
                                    "{}–{} of {total}",
                                    self.offset + 1,
                                    total.min(self.offset + PAGE)
                                ));
                                if ui
                                    .add_enabled(
                                        self.offset + PAGE < total,
                                        egui::Button::new("Older"),
                                    )
                                    .clicked()
                                {
                                    load = Some(self.offset + PAGE);
                                }
                            });
                        }
                    });
            },
        );
        self.visible = visible;
        if let Some(offset) = load {
            self.load(ctx, root, offset);
        }
        if publish {
            if let Err(e) = self.publish(ctx, root, operator) {
                self.error = Some(e.to_string());
            }
        }
        save.map(Action::Save).or_else(|| inspect.map(Action::Inspect))
    }
}

/// Save one explicitly selected attachment. The worker rechecks publication,
/// filename and bytes; this button does not open or execute a submitted file.
pub(super) fn file_button(
    ui: &mut Ui,
    finding: &str,
    name: &str,
    object: &str,
    bytes: u64,
) -> Option<EvidenceFile> {
    ui.push_id((finding, name, object), |ui| {
        ui.horizontal_wrapped(|ui| {
            let name_label = if name.len() <= 54 || name.chars().nth(54).is_none() {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(excerpt(name, 54))
            };
            ui.label(name_label.as_ref()).on_hover_text(name);
            lazy_hover_text(ui.small(super::size(bytes)), || format!("{bytes} bytes"));
            // Two publications, or even two rows of one report, may use the
            // same filename and length for different observations.
            if let Some(digest) = object.strip_prefix("object:") {
                let short = digest
                    .char_indices()
                    .nth(12)
                    .map_or(digest, |(idx, _)| &digest[..idx]);
                ui.small(short).on_hover_text(object);
            }
            lazy_hover_text(ui.small_button("Save original…"), || {
                format!("Save {name}\n{object}")
            })
            .clicked()
            .then(|| EvidenceFile {
                finding: finding.into(),
                object: object.into(),
                name: name.into(),
            })
        })
        .inner
    })
    .inner
}

fn choose_subject(
    ui: &mut Ui,
    selection: &mut Selection,
    status_index: &StatusIndex,
) -> (bool, bool) {
    let mut changed = false;
    let mut compare = false;
    let prev_proposed = selection.proposed;
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut selection.proposed, false, "Issued delivery");
        ui.selectable_value(&mut selection.proposed, true, "Proposed files");
    });
    if selection.proposed != prev_proposed {
        changed = true;
    }
    if selection.proposed {
        if ui
            .add(
                egui::TextEdit::multiline(&mut selection.files)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2)
                    .hint_text("Exact asset references forming the proposed package"),
            )
            .changed()
        {
            changed = true;
        }
        if ui
            .add(
                egui::TextEdit::singleline(&mut selection.inputs)
                    .desired_width(f32::INFINITY)
                    .hint_text("Additional governing input references, if any"),
            )
            .changed()
        {
            changed = true;
        }
    } else {
        let selected_delivery_label = status_index
            .delivery_by_handle(&selection.delivery)
            .map_or("Choose a delivery…", |d| d.title_42.as_str());
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("review-delivery-list")
                .width(210.0_f32)
                .truncate()
                .selected_text(selected_delivery_label)
                .show_ui(ui, |ui| {
                    for d in &status_index.deliveries {
                        if ui
                            .selectable_label(selection.delivery == d.handle, &d.title_66)
                            .on_hover_text(&d.handle)
                            .clicked()
                        {
                            if selection.delivery != d.handle {
                                selection.delivery.clone_from(&d.handle);
                                changed = true;
                            }
                            compare = true;
                        }
                    }
                });
            if ui
                .add(
                    egui::TextEdit::singleline(&mut selection.delivery)
                        .desired_width(280.0_f32)
                        .hint_text("Exact delivery reference"),
                )
                .changed()
            {
                changed = true;
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Reporting activity");
        let selected_label = status_index
            .work_by_id(&selection.work)
            .map_or("Choose an activity", |w| w.title_46.as_str());
        egui::ComboBox::from_id_salt("package-review-work")
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                for w in &status_index.works {
                    if ui
                        .selectable_label(selection.work == w.id, &w.title_65)
                        .on_hover_text(&w.title)
                        .clicked()
                        && selection.work != w.id
                    {
                        selection.work.clone_from(&w.id);
                        changed = true;
                    }
                }
            });
    });
    ui.collapsing("Compare a specific review", |ui| {
        if ui
            .add(
                egui::TextEdit::singleline(&mut selection.specific)
                    .desired_width(f32::INFINITY)
                    .hint_text("Exact package_review reference"),
            )
            .changed()
        {
            changed = true;
        }
    });
    (changed, compare)
}

fn version(reference: &str) -> String {
    reference
        .rsplit_once('@')
        .map(|(_, v)| format!("v{v}"))
        .unwrap_or_else(|| reference.to_owned())
}
fn ref_button(
    ui: &mut Ui,
    reference: &str,
    label: impl Into<egui::WidgetText>,
    open: &mut Option<String>,
) {
    if ui.link(label).on_hover_text(reference).clicked() {
        *open = Some(reference.to_owned());
    }
}
fn review_card(
    ui: &mut Ui,
    review: &PreparedReview,
    open: &mut Option<String>,
    save: &mut Option<EvidenceFile>,
) {
    let reference = review.reference.as_str();
    let p = theme::palette(ui);
    card(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let color = match review.verdict_tone {
                VerdictTone::Supported => theme::GREEN,
                VerdictTone::Concern => widgets::PEER_CONCERN_COLOR,
                VerdictTone::Muted => p.muted,
            };
            theme::badge(ui, &review.verdict_title, color);
            let criterion = document::excerpt(&review.criterion, 320);
            if !criterion.is_empty() {
                ui.label(design::semibold(criterion, 14.5_f32).color(p.text));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(design::semibold(&review.author_label, 14.0_f32).color(p.text))
                .on_hover_text(&review.author_hover);
            if let Some((brief, _)) = &review.reporting_mandate {
                ui.weak("published in");
                ref_button(ui, brief, &review.reporting_label, open);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if review.same_basis {
                ui.colored_label(
                    p.ink(TEAL),
                    "Exact files, inputs and brief",
                );
            } else {
                if let Some(summary) = &review.changed_summary {
                    ui.label(design::semibold(summary, 13.5_f32).color(p.text));
                }
                if review.brief_unrecorded {
                    ui.weak("Brief unrecorded");
                }
            }
            if review.available_at_delivery_false {
                ui.weak("Reviewed after delivery");
            }
            if review.listed_in_reviews {
                ui.weak("Named in the delivery");
            } else if review.cited_as_evidence {
                ui.weak("Cited as evidence");
            }
        });
        if !review.finding.trim().is_empty() {
            ui.add_space(4.0_f32);
            document::message_markdown(ui, &review.finding);
        }
        if !review.attachments.is_empty() {
            ui.label(
                design::semibold(
                    "Reviewer’s files · not part of the issued package",
                    14.0_f32,
                )
                .color(p.text),
            );
            for f in &review.attachments {
                if let Some(file) = file_button(ui, reference, &f.name, &f.reference, f.bytes) {
                    *save = Some(file);
                }
            }
        }
        egui::CollapsingHeader::new("Compare constituent versions")
            .id_salt(("review-files", reference))
            .default_open(review.default_open_files)
            .show(ui, |ui| {
                egui::Grid::new(("review-file-grid", reference))
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(design::semibold("File", theme::SMALL_TEXT).color(p.text));
                        ui.label(design::semibold("Reviewed", theme::SMALL_TEXT).color(p.text));
                        ui.label(design::semibold("Selected", theme::SMALL_TEXT).color(p.text));
                        ui.end_row();
                        for file in &review.files {
                            ui.label(RichText::new(&file.path_excerpt).color(if file.is_same {
                                p.text
                            } else {
                                p.ink(theme::ACCENT)
                            }))
                            .on_hover_text(&file.path);
                            if let Some((r, ver)) = &file.reviewed {
                                ref_button(ui, r, ver, open);
                            } else {
                                ui.weak("—");
                            }
                            if let Some((r, ver)) = &file.selected {
                                ref_button(ui, r, ver, open);
                            } else {
                                ui.weak("—");
                            }
                            ui.end_row();
                        }
                    });
                if review.same_inputs_false {
                    for (label, inputs) in [
                        ("Reviewed inputs", review.reviewed_inputs.as_slice()),
                        ("Selected inputs", review.selected_inputs.as_slice()),
                    ] {
                        ui.label(design::semibold(label, 13.5_f32).color(p.text));
                        if inputs.is_empty() {
                            ui.weak("None declared");
                        }
                        for r in inputs {
                            ref_button(ui, r, r, open);
                        }
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            ref_button(ui, reference, "Review record", open);
            if let Some((b, label)) = &review.reviewed_mandate {
                ref_button(ui, b, label, open);
            }
            if let Some(decision_ref) = &review.decision_ref {
                ref_button(ui, decision_ref, "Reviewer’s decision", open);
            }
        });
        if !review.evidence.is_empty() {
            egui::CollapsingHeader::new("Supporting evidence")
                .id_salt(("review-evidence", reference))
                .show(ui, |ui| {
                    for r in &review.evidence {
                        ref_button(ui, r, r, open);
                    }
                });
        }
    });
    ui.add_space(6.0_f32);
}
