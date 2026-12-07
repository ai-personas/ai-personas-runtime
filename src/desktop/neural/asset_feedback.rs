//! Read and answer shared field reports while keeping the source revision and
//! reporting activity attached to the draft.
use super::{
    activity_title, card, data, design, excerpt, eyebrow, persona_color, s, theme, time_label,
    title, TEAL,
};
use ai_personas::neural::{
    self,
    asset_feedback::{self, Feedback, History},
    cli::Command,
    store,
};
use eframe::egui::{self, RichText, Stroke, Ui};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, sync::mpsc};

const PAGE: usize = 8;
type Response = Result<Value, String>;

#[derive(Default)]
struct Draft {
    work: String,
    text: String,
    evidence: String,
    reply: Option<(String, String)>,
    request: Option<(String, String)>,
}

#[derive(Default)]
pub(super) struct Window {
    visible: bool,
    reference: String,
    drafts: BTreeMap<String, Draft>,
    page: Option<Value>,
    offset: usize,
    pending: Option<mpsc::Receiver<Response>>,
    publishing: bool,
    composing: bool,
    error: Option<String>,
    posted: Option<String>,
}

impl Window {
    pub(super) fn open(&mut self, ctx: &egui::Context, root: &Path, reference: &str, work: &str) {
        self.visible = true;
        if self.publishing {
            return;
        }
        self.composing = false;
        self.reference = reference.to_owned();
        self.drafts
            .entry(self.reference.clone())
            .or_insert_with(|| Draft {
                work: work.to_owned(),
                ..Default::default()
            });
        self.posted = None;
        self.load(ctx, root, 0);
    }

    fn worker(&mut self, ctx: &egui::Context, action: impl FnOnce() -> Response + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(action());
            ctx.request_repaint();
        });
    }

    fn load(&mut self, ctx: &egui::Context, root: &Path, offset: usize) {
        self.offset = offset;
        self.page = None;
        let query = History {
            reference: self.reference.clone(),
            offset,
            page_size: PAGE,
        };
        let root = root.to_path_buf();
        self.worker(ctx, move || {
            data::open(&root)
                .and_then(|db| feedback_page(&db, &query))
                .map_err(|e| e.to_string())
        });
    }

    fn publish(&mut self, ctx: &egui::Context, root: &Path, operator: &str) -> neural::Result<()> {
        let draft = self
            .drafts
            .get_mut(&self.reference)
            .ok_or_else(|| neural::failure("Choose a revision"))?;
        let command = Command::AssetFeedback {
            work: draft.work.clone(),
            feedback: Feedback {
                reference: self.reference.clone(),
                text: draft.text.trim().into(),
                evidence: draft
                    .evidence
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                reply_to: draft.reply.as_ref().map(|(handle, _)| handle.clone()),
            },
        };
        let operator = operator.trim().to_owned();
        let intent = serde_json::to_string(&(&operator, &command))?;
        let request = match &draft.request {
            Some((previous, key)) if *previous == intent => key.clone(),
            _ => {
                let key = neural::id("studio-feedback")?;
                draft.request = Some((intent, key.clone()));
                key
            }
        };
        let root = root.to_path_buf();
        self.publishing = true;
        self.posted = None;
        self.worker(ctx, move || {
            super::operator_call(&root,&operator,command,Some(&request))
        });
        Ok(())
    }

    fn receive(&mut self, ctx: &egui::Context, root: &Path) {
        let Some(rx) = &self.pending else { return };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The workspace worker disconnected. Retry the same request.".into())
            }
        };
        self.pending = None;
        let publishing = std::mem::take(&mut self.publishing);
        match answer {
            Err(error) => self.error = Some(error),
            Ok(answer) if publishing => {
                self.composing = false;
                self.posted = answer["reference"].as_str().map(str::to_owned);
                if let Some(draft) = self.drafts.get_mut(&self.reference) {
                    *draft = Draft {
                        work: std::mem::take(&mut draft.work),
                        ..Default::default()
                    };
                }
                self.load(ctx, root, 0);
            }
            Ok(page) => self.page = Some(page),
        }
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        operator: &str,
        status: &Value,
    ) -> Option<String> {
        self.receive(ctx, root);
        if !self.visible {
            return None;
        }
        let busy = self.pending.is_some();
        let mut visible = true;
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let mut inspect = None;
        let mut next_page = None;
        let mut send = false;

        let scrim_id = egui::Id::new("studio-resource-feedback-scrim");
        let win_id = egui::Id::new("studio-resource-feedback");
        let scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        if scrim.clicked() && !self.composing && !popup_open_before && !egui::Popup::is_any_open(ctx)
        {
            visible = false;
        }
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );

        let pal = theme::Palette::new(ctx.style().visuals.dark_mode);
        let viewport = ctx.content_rect().shrink(12.0_f32);
        let room = (viewport.size() - theme::titled_window_chrome(ctx))
            .max(egui::vec2(260.0_f32, 200.0_f32));
        let win_frame = egui::Frame::window(&ctx.style())
            .fill(pal.canvas)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(egui::CornerRadius::same(9))
            .inner_margin(egui::Margin::same(14))
            .shadow(pal.elevated_shadow());

        egui::Window::new("Resource feedback")
            .open(&mut visible)
            .id(win_id)
            .order(egui::Order::Foreground)
            .frame(win_frame)
            .collapsible(false)
            .constrain_to(viewport)
            .default_size(egui::vec2(580.0_f32, 548.0_f32).min(room))
            .min_size(egui::vec2(260.0_f32, 200.0_f32).min(room))
            .max_size(room)
            .vscroll(true)
            .show(ctx, |ui| {
                let p = theme::palette(ui);
                let page = self.page.as_ref().unwrap_or(&Value::Null);
                if let Some(path) = page["path"].as_str() {
                    let path_obj = Path::new(path);
                    let file_name = path_obj
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or(path);
                    let parent_dir = path_obj
                        .parent()
                        .and_then(|d| d.to_str())
                        .filter(|d| !d.is_empty());
                    eyebrow(ui, parent_dir.unwrap_or("Resource revision"));
                    ui.add(
                        egui::Label::new(
                            RichText::new(file_name)
                                .size(18.0_f32)
                                .strong()
                                .color(p.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(path);
                }
                ui.add_space(2.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&self.reference)
                            .monospace()
                            .size(11.5_f32)
                            .color(p.muted),
                    );
                    if ui
                        .small_button("Copy")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Copy exact asset revision")
                        .clicked()
                    {
                        ctx.copy_text(self.reference.clone());
                    }
                });
                ui.add_space(6.0_f32);
                let total = page["total"].as_u64().unwrap_or(0) as usize;
                let mode_tabs = [
                    (false, "Reports", self.page.as_ref().map(|_| total)),
                    (true, "Write feedback", None),
                ];
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let refresh_resp = ui.add_enabled(
                            !busy,
                            egui::Button::new(RichText::new("Refresh").size(theme::SMALL_TEXT))
                                .small()
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        let refresh_resp = if !busy {
                            refresh_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        } else {
                            refresh_resp
                        };
                        if refresh_resp.clicked() {
                            next_page = Some(0);
                        }
                        if busy {
                            design::inline_calm_spinner(ui, 14.0_f32, theme::palette(ui).accent);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            design::segmented_tabs(
                                ui,
                                "asset-feedback-mode",
                                &mut self.composing,
                                &mode_tabs,
                                None,
                            );
                        });
                    });
                });
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                if let Some(error) = &self.error {
                    ui.add(
                        egui::Label::new(
                            RichText::new(error).color(ui.visuals().error_fg_color),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0_f32);
                }
                if let Some(posted) = &self.posted {
                    let wash = p.wash(TEAL);
                    let ink = p.ink_on(TEAL, wash);
                    egui::Frame::new()
                        .fill(wash)
                        .stroke(Stroke::new(0.9_f32, p.border_for(TEAL)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Report published").strong().color(ink));
                                if ui
                                    .small_button("Open record")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    inspect = Some(posted.clone());
                                }
                            });
                        });
                    ui.add_space(6.0_f32);
                }
                let works = status["work"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let work_title = |id: &str| {
                    works
                        .iter()
                        .find(|w| w["body"]["id"] == id)
                        .map(|w| activity_title(&w["body"]))
                        .unwrap_or("")
                        .to_owned()
                };
                let Some(draft) = self.drafts.get_mut(&self.reference) else {
                    return;
                };
                ui.add_enabled_ui(!self.publishing, |ui| {
                    if !self.composing {
                        if total == 0 && self.page.is_some() {
                            ui.weak("No reports on this revision yet.");
                        }
                        for entry in page["reports"].as_array().into_iter().flatten() {
                            let report = &entry["report"];
                            match report_card(
                                ui,
                                report,
                                entry,
                                &work_title(s(report, "work")),
                                status,
                                &page["evidence_labels"],
                            ) {
                                Some(ReportAction::Inspect(reference)) => inspect = Some(reference),
                                Some(ReportAction::Reply) => {
                                    draft.reply = Some((
                                        s(report, "reference").into(),
                                        person_name(
                                            status,
                                            s(report, "author"),
                                            s(report, "author_kind"),
                                        )
                                        .into(),
                                    ));
                                    self.composing = true;
                                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                                }
                                None => {}
                            }
                        }
                        if self.offset > 0 || self.offset.saturating_add(PAGE) < total {
                            ui.add_space(4.0_f32);
                            let shown_start = self.offset + 1;
                            let shown_end = self.offset.saturating_add(PAGE).min(total);
                            let range = format!("{shown_start}–{shown_end} of {total}");
                            let (prev, next) = design::editorial_pager(
                                ui,
                                &range,
                                !busy && self.offset > 0,
                                !busy && self.offset.saturating_add(PAGE) < total,
                            );
                            if prev {
                                next_page = Some(self.offset.saturating_sub(PAGE));
                            } else if next {
                                next_page = Some(self.offset.saturating_add(PAGE));
                            }
                        }
                        return;
                    }
                    if let Some((handle, who)) = draft.reply.clone() {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(format!("Reply to {who}")).on_hover_text(handle);
                            if ui
                                .small_button("Cancel reply")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                draft.reply = None;
                            }
                        });
                    } else {
                        let owner = page["content_author"]
                            .as_str()
                            .unwrap_or("the content author");
                        ui.strong(format!(
                            "Report to {}",
                            person_name(status, owner, "persona")
                        ));
                    }
                    ui.weak(format!(
                        "Published as {operator} · Visible to this workspace"
                    ));
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Reporting activity");
                        let current_work = work_title(&draft.work);
                        egui::ComboBox::from_id_salt("reporting-activity")
                            .width(272.)
                            .selected_text(if current_work.is_empty() {
                                "Choose an activity".into()
                            } else {
                                excerpt(&current_work, 36)
                            })
                            .show_ui(ui, |ui| {
                                for w in works {
                                    let body = &w["body"];
                                    let act_title = activity_title(body);
                                    ui.selectable_value(
                                        &mut draft.work,
                                        s(body, "id").to_owned(),
                                        excerpt(act_title, 52),
                                    )
                                    .on_hover_text(format!("{act_title}\n{}", s(body, "id")));
                                }
                            });
                    });
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.text)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("What happened when you used this revision?"),
                    );
                    ui.add_space(4.0_f32);
                    ui.label("Evidence");
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.evidence)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                "Exact receipt or resource references, separated by whitespace",
                            ),
                    );
                    ui.add_space(8.0_f32);
                    let disabled_reason = if busy {
                        Some("Waiting for the current request to finish.")
                    } else if self.page.is_none() {
                        Some("Waiting for revision details to finish loading.")
                    } else if operator.trim().is_empty() {
                        Some("Set an operator name before publishing feedback.")
                    } else if draft.work.is_empty() {
                        Some("Choose a reporting activity before publishing.")
                    } else if draft.text.trim().is_empty() {
                        Some("Write a feedback note before publishing.")
                    } else {
                        None
                    };
                    let can_publish = disabled_reason.is_none();
                    let pub_resp = ui
                        .add_enabled_ui(can_publish, |ui| theme::primary_btn(ui, "Publish feedback"))
                        .inner;
                    let pub_resp = if let Some(reason) = disabled_reason {
                        pub_resp.on_disabled_hover_text(reason)
                    } else {
                        pub_resp.on_hover_text("Publish this field report to the workspace")
                    };
                    send = can_publish && pub_resp.clicked();
                });
            });
        if visible
            && !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            visible = false;
        }
        self.visible = visible;
        if let Some(offset) = next_page {
            self.load(ctx, root, offset);
        }
        if send {
            if let Err(error) = self.publish(ctx, root, operator) {
                self.error = Some(error.to_string());
            }
        }
        inspect
    }
}

enum ReportAction {
    Inspect(String),
    Reply,
}

fn person_name<'a>(status: &'a Value, name: &'a str, kind: &str) -> &'a str {
    if kind == "persona" {
        if let Some(label) = status["personas"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["body"]["id"] == name)
            .and_then(|p| p["body"]["label"].as_str())
        {
            return label;
        }
    }
    name
}

fn feedback_page(db: &rusqlite::Connection, query: &History) -> neural::Result<Value> {
    let mut page = asset_feedback::history(db, query)?;
    let mut labels = BTreeMap::new();
    for entry in page["reports"].as_array().into_iter().flatten() {
        for reference in entry["report"]["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            labels
                .entry(reference)
                .or_insert_with(|| evidence_label(db, reference));
        }
    }
    page["evidence_labels"] = serde_json::to_value(labels)?;
    Ok(page)
}

fn evidence_label(db: &rusqlite::Connection, reference: &str) -> String {
    let (kind, identity) = reference.split_once(':').unwrap_or(("resource", reference));
    match kind {
        "asset" => {
            if let Ok(asset) = store::exact(db, reference) {
                let bytes = db
                    .query_row(
                        "SELECT length(bytes) FROM objects WHERE digest=?1",
                        [s(&asset.body, "blob")],
                        |row| row.get::<_, i64>(0),
                    )
                    .ok();
                let size = bytes
                    .map(|b| format!(" · {}", super::size(b as u64)))
                    .unwrap_or_default();
                return format!(
                    "{} · v{}{size}",
                    s(&asset.body, "path"),
                    asset.reference.revision
                );
            }
        }
        "command_run" => {
            if let Ok(run) = store::exact(db, reference) {
                let exit = run.body["exit_code"]
                    .as_i64()
                    .map(|v| format!("exit {v}"))
                    .unwrap_or_else(|| "no exit code".into());
                let input = run.body["stdin"]["reference"]
                    .as_str()
                    .filter(|r| r.starts_with("asset:"))
                    .and_then(|r| store::exact(db, r).ok())
                    .and_then(|a| {
                        Path::new(s(&a.body, "path"))
                            .file_name()
                            .map(|f| f.to_string_lossy().into_owned())
                    });
                let name = input.as_deref().unwrap_or_else(|| s(&run.body, "argv0"));
                return format!("Command receipt · {name} · {exit}");
            }
        }
        _ => {}
    }
    let n = identity.chars().count();
    let display = if n > 24 {
        format!("…{}", identity.chars().skip(n - 12).collect::<String>())
    } else {
        identity.to_owned()
    };
    format!("{} · {display}", super::title(kind))
}

fn report_card(
    ui: &mut Ui,
    report: &Value,
    entry: &Value,
    activity: &str,
    status: &Value,
    evidence_labels: &Value,
) -> Option<ReportAction> {
    let mut inspect = None;
    let p = theme::palette(ui);
    let author_id = s(report, "author");
    let author_kind = s(report, "author_kind");
    let author_name = person_name(status, author_id, author_kind);
    let is_persona = author_kind == "persona";
    let author_color = if is_persona {
        p.ink(persona_color(author_id))
    } else {
        p.ink(theme::BLUE)
    };
    card(ui)
        .corner_radius(7)
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let (sig_rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0_f32, 24.0_f32), egui::Sense::hover());
                if is_persona {
                    let mut spec = design::PersonaSigilSpec::seeded(author_id);
                    spec.epoch = status["personas"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|item| item["body"]["id"] == author_id)
                        .and_then(|item| item["body"]["epoch"].as_u64())
                        .unwrap_or(0);
                    design::persona_sigil(
                        ui,
                        sig_rect,
                        author_name,
                        persona_color(author_id),
                        &spec,
                    );
                } else {
                    let c = sig_rect.center();
                    let r = 12.0_f32;
                    let blue = p.ink(theme::BLUE);
                    ui.painter().circle_filled(c, r, p.plinth);
                    ui.painter().circle_stroke(
                        c,
                        r - 0.75_f32,
                        Stroke::new(1.2_f32, blue.gamma_multiply(0.70_f32)),
                    );
                    theme::paint_icon(
                        ui.painter(),
                        egui::Rect::from_center_size(c, egui::Vec2::splat(13.5_f32)),
                        theme::Icon::People,
                        blue,
                    );
                }
                ui.label(RichText::new(author_name).strong().color(author_color))
                    .on_hover_text(author_id);
                let role_label = title(author_kind);
                let role_tone = if is_persona { TEAL } else { theme::BLUE };
                design::pill_tag(ui, &role_label, role_tone, false, false);
                ui.label(
                    RichText::new(
                        entry["time_utc"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| time_label(entry["time"].as_i64().unwrap_or(0))),
                    )
                    .monospace()
                    .size(11.0_f32)
                    .color(p.muted),
                );
            });
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(excerpt(activity, 72))
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                )
                .truncate(),
            )
            .on_hover_text(format!("{activity}\n{}", s(report, "work")));
            if let Some(parent) = report["reply_to"].as_str() {
                ui.add_space(3.0_f32);
                if ui
                    .small_button(format!(
                        "In reply to {}",
                        person_name(status, s(report, "recipient"), s(report, "recipient_kind"))
                    ))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(parent)
                    .clicked()
                {
                    inspect = Some(ReportAction::Inspect(parent.to_owned()));
                }
            }
            ui.add_space(4.0_f32);
            let text = s(report, "text");
            if text.chars().count() > 320 {
                let id = ui.id().with(("full-report", s(report, "reference")));
                let expanded = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
                if expanded {
                    theme::message_body(ui, text);
                } else {
                    ui.add(egui::Label::new(excerpt(text, 320)).wrap());
                }
                if ui
                    .small_button(if expanded {
                        "Show less"
                    } else {
                        "Read full report"
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(id, !expanded));
                }
            } else {
                theme::message_body(ui, text);
            }
            let evidence: Vec<&str> = report["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !evidence.is_empty() {
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    for reference in evidence {
                        let label = evidence_labels[reference].as_str().unwrap_or(reference);
                        if ui
                            .link(label)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(reference)
                            .clicked()
                        {
                            inspect = Some(ReportAction::Inspect(reference.into()));
                        }
                    }
                });
            }
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                if ui
                    .small_button("Reply")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    inspect = Some(ReportAction::Reply);
                }
                if ui
                    .small_button("Record")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    inspect = Some(ReportAction::Inspect(s(report, "reference").into()));
                }
            });
        });
    ui.add_space(6.0_f32);
    inspect
}
