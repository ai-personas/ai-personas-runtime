//! Read one review where it was published or returned. Independent of the
//! comparison editor: inspecting a notice never re-addresses a review draft.
use super::*;
use ai_personas::neural::package_review::{EvidenceFile, FindingNotice};
use std::path::Path;

type Report = Result<FindingNotice, String>;
pub(super) struct Reader {
    event: i64,
    digest: String,
    work: String,
    pending: Option<mpsc::Receiver<Report>>,
    report: Option<Report>,
    basis: bool,
    follow: Option<Open>,
    back: Option<Place>,
}

enum Place {
    Choice { reference: String, issued: bool },
    Edition(String),
    Preview(u64),
}
impl Place {
    fn showing(&self, app: &App) -> bool {
        match self {
            Self::Choice { reference, .. } => {
                app.tool == Some(Tool::Activity) && app.live_board.holding_choice(reference)
            }
            Self::Edition(r) => app.tool == Some(Tool::Delivery) && &app.layout.delivery == r,
            Self::Preview(serial) => {
                app.tool == Some(Tool::Artifacts)
                    && app.artifact_mode == ArtifactView::Retained
                    && app.preview_generation == *serial
            }
        }
    }
}

impl Reader {
    fn load(&mut self, ctx: &egui::Context, root: &Path) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let previous = self
            .report
            .take()
            .and_then(Result::ok)
            .filter(|_| self.follow.is_some());
        let (ctx, root, event, work, digest) = (
            ctx.clone(),
            root.to_owned(),
            self.event,
            self.work.clone(),
            self.digest.clone(),
        );
        std::thread::spawn(move || {
            let r = data::open(&root).and_then(|db| FindingNotice::at(&db, &work, event, &digest));
            let r = r.map_err(|e| e.to_string()).and_then(|r| {
                if previous.is_some_and(|p| !p.same_publication(&r)) {
                    return Err(
                        "The published finding changed. Read it again before opening a link."
                            .into(),
                    );
                }
                Ok(r)
            });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            self.report = Some(match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err("The finding reader stopped.".into()),
            });
            self.pending = None;
        }
    }
}

enum Open {
    Edition(String),
    Record(String),
    IssuedFile {
        file: String,
        edition: String,
        path: String,
    },
    File(EvidenceFile),
    Reviews(String),
}

fn link(ui: &mut Ui, reference: &str, label: &str, action: &mut Option<Open>) {
    if ui.link(label).on_hover_text(reference).clicked() {
        *action = Some(Open::Record(reference.into()));
    }
}

fn evidence_label(reference: &str) -> String {
    let Some((kind, address)) = reference.split_once(':') else {
        return reference.into();
    };
    let (id, edition) = address
        .rsplit_once('@')
        .map_or((address, String::new()), |(id, n)| (id, format!(" · v{n}")));
    format!("{} · {}{edition}", title(kind), excerpt(id, 22))
}

fn persona_epoch_for(app: &App, id: &str) -> Option<u64> {
    app.records("personas")
        .iter()
        .find(|p| p["body"]["id"] == id)
        .and_then(|p| p["body"]["epoch"].as_u64())
        .filter(|&e| e > 0)
}

fn epoch_pill(ui: &mut Ui, epoch: u64, color: Color32) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let tone = if epoch > 1 { p.amber } else { color };
    let ink = p.ink(tone);
    let galley = ui.painter().layout_no_wrap(
        format!("E{epoch}"),
        FontId::monospace(10.0_f32),
        ink,
    );
    let w = galley.size().x + 10.0_f32;
    let h = (galley.size().y + 3.0_f32).max(16.0_f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        5,
        ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
    );
    ui.painter().rect_stroke(
        rect,
        5,
        Stroke::new(0.75_f32, ink.gamma_multiply(0.42_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    resp.on_hover_text(format!("Active character epoch {epoch}"));
}

fn report(
    app: &App,
    ui: &mut Ui,
    work: &str,
    notice: &FindingNotice,
    basis: &mut bool,
    can_compare: bool,
) -> Option<Open> {
    let r = &notice.record.body;
    let subject = &r["subject"];
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let mut open = None;
    let summary = notice.subject();
    let delivery = subject["delivery"].as_str();
    let author_id = s(r, "author");
    let label = notice.author_label.as_deref().unwrap_or(author_id);
    let is_persona = r["author_kind"] == "persona";
    let verdict_tone = match s(r, "verdict") {
        "supported" => TEAL,
        "concern" => widgets::PEER_CONCERN_COLOR,
        _ => theme::ACCENT,
    };
    let work_filter = (!work.is_empty()).then_some(work);

    // Subject & author header specimen plate.
    let header_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            ui.horizontal_wrapped(|ui| {
                if is_persona {
                    let (sig_rect, sig_resp) = ui.allocate_exact_size(
                        egui::Vec2::splat(28.0_f32),
                        egui::Sense::hover(),
                    );
                    app.paint_persona_sigil(ui, sig_rect, author_id, work_filter);
                    sig_resp.on_hover_text(author_id);
                    ui.label(
                        RichText::new(label)
                            .strong()
                            .color(p.ink(persona_color(author_id))),
                    )
                    .on_hover_text(author_id);
                    if let Some(ep) = persona_epoch_for(app, author_id) {
                        epoch_pill(ui, ep, persona_color(author_id));
                    }
                } else {
                    let (crest, _) = ui.allocate_exact_size(
                        egui::Vec2::splat(26.0_f32),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(crest, 6, p.field);
                    ui.painter().rect_stroke(
                        crest,
                        6,
                        Stroke::new(0.8_f32, p.border),
                        egui::StrokeKind::Inside,
                    );
                    theme::paint_icon(ui.painter(), crest.shrink(5.5_f32), Icon::People, p.text);
                    ui.strong(label);
                }
                theme::badge(
                    ui,
                    if r["author_kind"] == "operator" {
                        "Operator finding"
                    } else {
                        "Persona finding"
                    },
                    if is_persona {
                        persona_color(author_id)
                    } else {
                        p.muted
                    },
                );
                let source = if notice.event == notice.publication_event {
                    format!("Published · #{}", notice.event)
                } else {
                    format!(
                        "Published · #{}  /  Returned to {} · #{}",
                        notice.publication_event,
                        notice.issuer_label().unwrap_or("issuer"),
                        notice.event
                    )
                };
                ui.label(RichText::new(source).monospace().size(10.5_f32).color(p.muted));
            });
            ui.add_space(6.0_f32);
            ui.label(design::caption(
                if delivery.is_some() {
                    "Reviewed edition"
                } else {
                    "Proposed files"
                },
                p.muted,
            ));
            ui.add(
                egui::Label::new(inbox::safe_display(
                    subject["title"].as_str().unwrap_or("File set at review"),
                    21.0_f32,
                    p.text,
                ))
                .wrap(),
            );
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.small(counted(
                    summary["file_count"].as_u64().unwrap_or_default(),
                    "file",
                    "files",
                ));
                if let Some(n) = summary["input_count"].as_u64().filter(|n| *n > 0) {
                    ui.small(counted(n, "governing input", "governing inputs"));
                }
                if let (Some(edition), Some(seq)) = (delivery, summary["issue_event"].as_i64()) {
                    ui.small(format!(
                        "{} · Issue #{seq}",
                        notice.issuer_label().unwrap_or("Issuer")
                    ));
                    if ui.link("Open package ↗").on_hover_text(edition).clicked() {
                        open = Some(Open::Edition(edition.into()));
                    }
                    if let Some(choice) = notice.issuing_decision() {
                        if ui
                            .link("Issuing choice ↗")
                            .on_hover_text(
                                "Read the decision that issued these files, not a response to the later finding.",
                            )
                            .clicked()
                        {
                            open = Some(Open::Record(choice));
                        }
                    }
                } else {
                    ui.weak("Not a finding on an issued delivery");
                }
            });
        });
    design::specimen_card_chrome(
        ui.painter(),
        header_card.response.rect,
        8.0_f32,
        Some(verdict_tone),
        p,
        dark,
    );

    ui.add_space(8.0_f32);
    let basis_count = subject["members"]
        .as_object()
        .map_or(0, serde_json::Map::len)
        + subject["inputs"].as_array().map_or(0, Vec::len)
        + r["evidence"].as_array().map_or(0, Vec::len)
        + r["attachments"].as_array().map_or(0, Vec::len);
    design::segmented_tabs(
        ui,
        ("finding-notice-tabs", notice.event),
        basis,
        &[
            (false, "Finding", None),
            (true, "Review basis", (basis_count > 0).then_some(basis_count)),
        ],
        Some(verdict_tone),
    );
    ui.add_space(6.0_f32);

    if *basis {
        let basis_card = card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                if let Some(brief) = subject["mandate"].as_str() {
                    link(
                        ui,
                        brief,
                        &format!(
                            "Reviewed brief · {}",
                            brief.rsplit('@').next().unwrap_or(brief)
                        ),
                        &mut open,
                    );
                }
                if let Some(reporting) = r["reporting_mandate"]
                    .as_str()
                    .filter(|b| Some(*b) != subject["mandate"].as_str())
                {
                    link(
                        ui,
                        reporting,
                        &format!(
                            "Reporting brief · {}",
                            reporting.rsplit('@').next().unwrap_or(reporting)
                        ),
                        &mut open,
                    );
                }
                ui.add_space(4.0_f32);
                ui.label(design::caption("File revisions at review", p.muted));
                for (path, file) in subject["members"].as_object().into_iter().flatten() {
                    let reference = s(file, "reference");
                    let pres = crate::desktop::renderers::probe_path(path, None);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                        design::pill_tag(ui, pres.tag, pres.color, true, false)
                            .on_hover_text(format!("{} · {}", pres.display_name, pres.discipline));
                        if ui
                            .link(format!(
                                "{path} · v{}",
                                reference.rsplit('@').next().unwrap_or(reference)
                            ))
                            .on_hover_text(reference)
                            .clicked()
                        {
                            open = Some(match delivery {
                                Some(edition) => Open::IssuedFile {
                                    file: reference.into(),
                                    edition: edition.into(),
                                    path: path.clone(),
                                },
                                None => Open::Record(reference.into()),
                            });
                        }
                    });
                }
                for (label, list) in [
                    ("Governing inputs", &subject["inputs"]),
                    ("Cited evidence", &r["evidence"]),
                ] {
                    if let Some(items) = list.as_array().filter(|v| !v.is_empty()) {
                        ui.add_space(4.0_f32);
                        ui.label(design::caption(label, p.muted));
                        for item in items.iter().filter_map(Value::as_str) {
                            if let Some(asset_path) = app
                                .snapshot
                                .assets
                                .iter()
                                .find(|a| a["reference"] == item)
                                .and_then(|a| a["body"]["path"].as_str())
                                .filter(|p| !p.is_empty())
                            {
                                let pres = crate::desktop::renderers::probe_path(asset_path, None);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                                    design::pill_tag(ui, pres.tag, pres.color, true, false)
                                        .on_hover_text(format!(
                                            "{} · {}",
                                            pres.display_name, pres.discipline
                                        ));
                                    let ver = item.rsplit('@').next().unwrap_or(item);
                                    link(ui, item, &format!("{asset_path} · v{ver}"), &mut open);
                                });
                            } else {
                                link(ui, item, &evidence_label(item), &mut open);
                            }
                        }
                    }
                }
                if let Some(files) = r["attachments"].as_array().filter(|a| !a.is_empty()) {
                    ui.add_space(5.0_f32);
                    ui.strong("Reviewer’s files · not part of the package");
                    for f in files {
                        if let Some(file) = package_reviews::file_button(
                            ui,
                            s(r, "reference"),
                            s(f, "name"),
                            s(f, "reference"),
                            f["bytes"].as_u64().unwrap_or_default(),
                        ) {
                            open = Some(Open::File(file));
                        }
                    }
                }
            });
        design::specimen_card_chrome(
            ui.painter(),
            basis_card.response.rect,
            8.0_f32,
            None,
            p,
            dark,
        );
    } else {
        let verdict_ink = p.ink(verdict_tone);
        let body_card = card(ui)
            .fill(p.field)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin {
                left: 14,
                right: 12,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                ui.horizontal_wrapped(|ui| {
                    theme::badge(ui, &title(s(r, "verdict")), verdict_tone);
                    ui.weak("On this criterion · not acceptance");
                });
                ui.add_space(4.0_f32);
                ui.add(
                    egui::Label::new(RichText::new(s(r, "criterion")).strong().color(p.text))
                        .wrap()
                        .selectable(true),
                );
                ui.add_space(6.0_f32);
                ui.add(egui::Label::new(s(r, "finding")).wrap().selectable(true));
                ui.add_space(6.0_f32);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if let Some(call) = r["decision"].as_str() {
                        link(
                            ui,
                            &format!("experience:{call}@1"),
                            "Reviewer's choice ↗",
                            &mut open,
                        );
                    }
                    link(ui, s(r, "reference"), "Review record ↗", &mut open);
                    if let Some(edition) = delivery {
                        if ui
                            .add_enabled(can_compare, egui::Link::new("Compare reviews…"))
                            .on_disabled_hover_text(
                                "Finish or cancel the open review draft before changing its subject.",
                            )
                            .clicked()
                        {
                            open = Some(Open::Reviews(edition.into()));
                        }
                    }
                });
            });
        let cr = body_card.response.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(cr.left() + 1.0_f32, cr.top() + 6.0_f32),
                egui::pos2(cr.left() + 4.0_f32, cr.bottom() - 6.0_f32),
            ),
            2,
            verdict_ink.gamma_multiply(0.85_f32),
        );
    }
    open
}

impl App {
    pub(super) fn open_finding_notice(&mut self, ctx: &egui::Context, event: i64, digest: &str) {
        let mut reader = Reader {
            event,
            digest: digest.into(),
            work: self.work.clone(),
            pending: None,
            report: None,
            basis: false,
            follow: None,
            back: None,
        };
        reader.load(ctx, &self.root);
        self.finding_notice = Some(reader);
    }
    pub(super) fn finding_return_link(&mut self, ui: &mut Ui) {
        let Some(r) = self
            .finding_notice
            .as_ref()
            .filter(|r| r.back.as_ref().is_some_and(|b| b.showing(self)))
        else {
            return;
        };
        let back = ui.link(format!("← Finding at #{}", r.event)).clicked();
        if matches!(r.back, Some(Place::Choice { issued: true, .. })) {
            ui.small("This choice issued the files. It does not show that the issuer read the finding.");
        }
        if back {
            let (work, event, digest, basis) = (r.work.clone(), r.event, r.digest.clone(), r.basis);
            // Returning to a read is not a request to address its author.
            self.open_home_activity(&work);
            self.live_board.show_event(&work, event, self.cursor);
            self.open_finding_notice(ui.ctx(), event, &digest);
            if let Some(r) = self.finding_notice.as_mut() {
                r.basis = basis;
            }
        }
    }
    pub(super) fn finding_notice_window(&mut self, ctx: &egui::Context) {
        let Some(mut reader) = self.finding_notice.take() else {
            return;
        };
        if let Some(back) = &reader.back {
            if back.showing(self) {
                self.finding_notice = Some(reader);
            }
            return;
        }
        reader.poll();
        // The report can remain on screen while the workspace changes. Recheck
        // the exact notice before following any of its addresses.
        if reader.report.is_some() {
            if let Some(open) = reader
                .follow
                .take()
                .filter(|_| matches!(&reader.report, Some(Ok(_))))
            {
                match open {
                    Open::Edition(r) => {
                        self.open_issued_package(ctx, &r);
                        reader.back = Some(Place::Edition(r));
                    }
                    Open::IssuedFile {
                        file,
                        edition,
                        path,
                    } => {
                        self.open_named_resource(ctx, file, Some((edition, path)));
                        reader.back = Some(Place::Preview(self.preview_generation));
                    }
                    Open::Record(r) => {
                        let prior = self.preview_generation;
                        self.open_choice_or_record(ctx, r.clone());
                        if self.preview_generation != prior {
                            reader.back = Some(Place::Preview(self.preview_generation));
                        } else if self.tool == Some(Tool::Activity) && self.live_board.holding_choice(&r) {
                            let issued = reader.report.as_ref().and_then(|f| f.as_ref().ok())
                                .and_then(FindingNotice::issuing_decision).as_ref() == Some(&r);
                            reader.back = Some(Place::Choice { reference: r, issued });
                        }
                    }
                    Open::File(file) => {
                        self.save_review_file(file);
                        self.finding_notice = Some(reader);
                        return;
                    }
                    Open::Reviews(r) => {
                        self.package_reviews
                            .open(ctx, &self.root, &reader.work, Some(&r))
                    }
                }
                if reader.back.is_some() {
                    self.finding_notice = Some(reader);
                }
                return;
            }
        }
        let p = theme::Palette::new(ctx.style().visuals.dark_mode);
        let dark = ctx.style().visuals.dark_mode;
        let viewport = ctx.content_rect().shrink(10.0_f32);
        let bounds = viewport.size().max(egui::vec2(240.0_f32, 180.0_f32));
        let size = egui::vec2(660.0_f32, 560.0_f32).min(bounds);
        let mut visible = true;
        let mut again = false;
        let mut open = None;
        let accent = reader
            .report
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|n| match s(&n.record.body, "verdict") {
                "supported" => TEAL,
                "concern" => widgets::PEER_CONCERN_COLOR,
                _ => theme::ACCENT,
            })
            .unwrap_or(TEAL);
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let win = egui::Window::new("Published finding")
            .id(egui::Id::new(("finding-notice", &self.root, reader.event)))
            .title_bar(false)
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(10)
                    .shadow(egui::Shadow {
                        offset: [0, 10],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(if dark { 145 } else { 52 }),
                    })
                    .inner_margin(egui::Margin::ZERO),
            )
            .default_size(size)
            .default_pos(viewport.center() - size * 0.5_f32)
            .min_size(egui::vec2(280.0_f32, 180.0_f32).min(bounds))
            .max_size(bounds)
            .constrain_to(viewport)
            .resizable(true)
            .show(ctx, |ui| {
                // Precision Studio modal header strip.
                let header = egui::Frame::new()
                    .fill(p.header)
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .corner_radius(egui::CornerRadius {
                        nw: 10,
                        ne: 10,
                        sw: 0,
                        se: 0,
                    })
                    .show(ui, |ui| {
                        ui.set_min_height(28.0_f32);
                        egui::Sides::new()
                            .height(28.0_f32)
                            .shrink_left()
                            .spacing(8.0_f32)
                            .show(
                                ui,
                                |ui| {
                                    theme::glyph(ui, Icon::Files, p.ink(accent));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new("Published finding")
                                                .size(14.5_f32)
                                                .strong()
                                                .color(p.text),
                                        )
                                        .truncate(),
                                    );
                                    ui.label(
                                        RichText::new(format!("FINDING  ·  #{}", reader.event))
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                    );
                                },
                                |ui| {
                                    let close_btn = egui::Button::new(
                                        RichText::new("×").size(14.0_f32).strong().color(p.text),
                                    )
                                    .fill(p.field)
                                    .stroke(Stroke::new(0.8_f32, p.border))
                                    .corner_radius(5)
                                    .min_size(egui::vec2(24.0_f32, 22.0_f32));
                                    if ui
                                        .add(close_btn)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Close (Esc)")
                                        .clicked()
                                    {
                                        visible = false;
                                    }
                                },
                            );
                    });
                let sep_y = header.response.rect.bottom();
                ui.painter().line_segment(
                    [
                        egui::pos2(ui.max_rect().left(), sep_y),
                        egui::pos2(ui.max_rect().right(), sep_y),
                    ],
                    Stroke::new(1.0_f32, p.border),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(("finding-notice-scroll", reader.event))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                match &reader.report {
                                    Some(Ok(f)) => {
                                        open = report(
                                            self,
                                            ui,
                                            &reader.work,
                                            f,
                                            &mut reader.basis,
                                            self.package_reviews.can_browse(),
                                        );
                                    }
                                    Some(Err(e)) => {
                                        ui.strong(format!(
                                            "Finding unavailable · #{}",
                                            reader.event
                                        ));
                                        ui.label(
                                            "Studio could not verify this notice and its reviewed subject.",
                                        );
                                        again = ui.button("Check again").clicked();
                                        ui.collapsing("Verification details", |ui| {
                                            ui.add(egui::Label::new(e).wrap().selectable(true));
                                        });
                                    }
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.weak(
                                                "Checking the notice and reviewed subject…",
                                            );
                                        });
                                    }
                                }
                                ui.add_space(6.0_f32);
                            });
                    });
            });
        if let Some(resp) = &win {
            let layer_painter = ctx.layer_painter(resp.response.layer_id);
            design::specimen_card_chrome(
                &layer_painter,
                resp.response.rect,
                10.0_f32,
                Some(accent),
                p,
                dark,
            );
        }
        if visible
            && !self.workspace_find.open
            && !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && !ctx.wants_keyboard_input()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            visible = false;
        }
        if !visible {
            return;
        }
        if open.is_some() || again {
            reader.follow = open;
            reader.load(ctx, &self.root);
        }
        self.finding_notice = Some(reader);
    }
}
