//! Reading a portable report only changes this request's unsent response draft.
use super::*;
use ai_personas::neural::{human_requests::FieldReport, input_files::CapturedFile};
use std::path::Path;

#[derive(Default)]
pub(super) struct Reader {
    pub report: Option<Arc<FieldReport>>,
    choosing: bool,
    path: String,
    pending: Option<mpsc::Receiver<Result<Option<FieldReport>, String>>>,
    error: Option<String>,
}

impl Reader {
    pub fn busy(&self) -> bool {
        self.choosing || self.pending.is_some()
    }

    fn open(&mut self, ctx: &egui::Context, root: &Path, reference: &str, path: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.choosing = false;
        self.error = None;
        let (ctx, root, reference) = (ctx.clone(), root.to_owned(), reference.to_owned());
        std::thread::spawn(move || {
            let path = path.or_else(|| {
                rfd::FileDialog::new()
                    .set_title("Import field report")
                    .add_filter("Field report", &["json"])
                    .pick_file()
            });
            let result = path
                .map(|path| {
                    let report = FieldReport::read(&path)?;
                    report.check_request(&data::open(&root)?, &reference)?;
                    Ok(report)
                })
                .transpose()
                .map_err(|e: ai_personas::neural::Error| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) -> Option<String> {
        let rx = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("The field report reader stopped.".into()),
        };
        self.pending = None;
        match result {
            Ok(Some(report)) => {
                self.path.clear();
                let reference = report.request().to_owned();
                self.report = Some(Arc::new(report));
                Some(reference)
            }
            Ok(None) => None,
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, root: &Path, reference: &str, files: &[CapturedFile]) {
        let p = theme::palette(ui);
        if let Some(report) = self.report.clone() {
            let mut remove = false;
            let preview_resp = egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0_f32, p.border_for(TEAL)))
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 11,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| {
                    let inner_w = ui.available_width().max(120.0_f32);
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.horizontal_wrapped(|ui| {
                        design::pill_tag(ui, "Field report", TEAL, false, true);
                        ui.strong(report.observer())
                            .on_hover_text("Name entered by the observer on the returned form");
                        ui.small(
                            RichText::new(format!(
                                "Edition {}",
                                report.request().rsplit_once('@').map_or("?", |v| v.1)
                            ))
                            .color(p.muted),
                        )
                        .on_hover_text(report.request());
                    });
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(excerpt(report.observations(), 480))
                            .wrap()
                            .selectable(true),
                    );
                    if report.observations().chars().nth(480).is_some() {
                        ui.collapsing("Read full field report", |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(("field-observations", reference))
                                .max_height(180.0_f32)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(report.observations())
                                            .wrap()
                                            .selectable(true),
                                    );
                                });
                        });
                    }
                    let missing = report.missing_evidence(files);
                    ui.add_space(5.0_f32);
                    if !missing.is_empty() {
                        egui::Frame::new()
                            .fill(p.wash(theme::ACCENT))
                            .stroke(Stroke::new(1.0_f32, p.border_for(theme::ACCENT)))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                let box_w = ui.available_width().max(120.0_f32);
                                ui.set_width(box_w);
                                ui.set_max_width(box_w);
                                ui.label(
                                    RichText::new(format!(
                                        "Attach {} before sending",
                                        counted(
                                            missing.len() as u64,
                                            "original evidence file",
                                            "original evidence files",
                                        )
                                    ))
                                    .size(theme::SMALL_TEXT)
                                    .strong()
                                    .color(p.ink(theme::ACCENT)),
                                );
                                ui.add_space(3.0_f32);
                                let row_height = ui
                                    .text_style_height(&egui::TextStyle::Small)
                                    .max(20.0_f32);
                                egui::ScrollArea::vertical()
                                    .id_salt(("field-evidence", reference))
                                    .auto_shrink([false, true])
                                    .max_height(132.0_f32)
                                    .show_rows(ui, row_height, missing.len(), |ui, rows| {
                                        ui.set_width(ui.available_width());
                                        for index in rows {
                                            let file = missing[index];
                                            let pres = crate::desktop::renderers::probe_path(
                                                &file.name,
                                                None,
                                            );
                                            ui.horizontal(|ui| {
                                                design::pill_tag(
                                                    ui,
                                                    pres.tag,
                                                    pres.color,
                                                    true,
                                                    false,
                                                )
                                                .on_hover_text(format!(
                                                    "{} · {}",
                                                    pres.display_name, pres.discipline
                                                ));
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "{} · {}",
                                                            file.name,
                                                            size(file.bytes)
                                                        ))
                                                        .small(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(format!(
                                                    "{}\nSHA-256 {}",
                                                    file.name, file.sha256
                                                ));
                                            });
                                        }
                                    });
                            });
                    } else {
                        ui.small(
                            RichText::new("The original field report will accompany your response.")
                                .color(p.muted),
                        )
                        .on_hover_text(report.source().sha256());
                    }
                    ui.add_space(4.0_f32);
                    if theme::ghost_btn(ui, "Remove field report").clicked() {
                        remove = true;
                    }
                })
                .response;
            let pr = preview_resp.rect;
            if pr.height() > 14.0_f32 {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(pr.left() + 2.0_f32, pr.top() + 6.0_f32),
                        egui::pos2(pr.left() + 5.0_f32, pr.bottom() - 6.0_f32),
                    ),
                    1.5_f32,
                    p.ink(TEAL),
                );
            }
            if remove {
                self.report = None;
            }
        } else if self.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading field report…");
            });
        } else if self.choosing {
            ui.label("Enter the path to the saved field report file (.json)");
            ui.horizontal_wrapped(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.path)
                        .desired_width((ui.available_width() - 140.0_f32).max(120.0_f32))
                        .hint_text("Local field report path (.json)"),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !self.path.trim().is_empty()
                    && (ui.small_button("Read report").clicked() || enter)
                {
                    self.open(ui.ctx(), root, reference, Some(PathBuf::from(&self.path)));
                }
                if ui.small_button("Cancel").clicked() {
                    self.choosing = false;
                }
            });
        } else {
            ui.menu_button("Import field report…", |ui| {
                if ui.button("Choose report…").clicked() {
                    ui.close();
                    self.open(ui.ctx(), root, reference, None);
                }
                if ui.button("Enter file path…").clicked() {
                    ui.close();
                    self.choosing = true;
                }
            });
        }
        if let Some(reason) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, reason);
        }
    }
}
