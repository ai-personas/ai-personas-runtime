use super::*;

pub(super) struct RenderDialog {
    path: String,
    reference: String,
    parameters: String,
    parameters_error: Option<String>,
    companions: String,
    chosen_companions: BTreeSet<String>,
    filter: String,
    filter_lower: String,
    compiler_source: String,
}

impl RenderDialog {
    pub fn new(path: &str, reference: &str) -> Self {
        Self {
            path: path.into(),
            reference: reference.into(),
            parameters: "{}".into(),
            parameters_error: None,
            companions: String::new(),
            chosen_companions: BTreeSet::new(),
            filter: String::new(),
            filter_lower: String::new(),
            compiler_source: String::new(),
        }
    }

    fn parse_companion_set(text: &str) -> BTreeSet<String> {
        text.lines()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn show(&mut self, ui: &mut Ui, app: &App) -> Option<Command> {
        let p = theme::palette(ui);
        design::quiet_section_label(ui, "Source file");
        ui.add_space(2.0_f32);
        ui.add(
            egui::Label::new(design::semibold(self.path.as_str(), 14.5_f32).color(p.text)).wrap(),
        )
        .on_hover_text(&self.reference);
        let installed = app
            .records("installations")
            .iter()
            .find(|r| r["body"]["package"] == "openscad-wasm" && r["body"]["release"] == "0.0.4");
        let Some(installed) = installed else {
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(6.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new("This workspace needs the OpenSCAD compiler to render this project.")
                        .size(13.5_f32)
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add_space(4.0_f32);
            egui::CollapsingHeader::new(
                design::medium("Install from retained bytes", 13.0_f32).color(p.text),
            )
            .id_salt("render-install-retained")
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.compiler_source)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .hint_text("Exact asset or object reference"),
                );
            });
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "The default installation downloads openscad-wasm 0.0.4 and verifies its digest and version.",
                    )
                    .size(theme::SMALL_TEXT)
                    .color(p.muted_subtle()),
                )
                .wrap(),
            );
            ui.add_space(8.0_f32);
            return theme::primary_btn(ui, "Install workspace compiler")
                .clicked()
                .then(|| Command::InstallOpenscad {
                    source: (!self.compiler_source.trim().is_empty())
                        .then(|| self.compiler_source.trim().into()),
                });
        };
        let compiler_version = s(&installed["body"], "compiler_version");
        if !compiler_version.is_empty() {
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(compiler_version)
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted_subtle()),
                )
                .wrap(),
            );
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(8.0_f32);
        design::quiet_section_label(ui, "Parameter overrides");
        ui.add_space(3.0_f32);
        let params_resp = ui.add(
            egui::TextEdit::multiline(&mut self.parameters)
                .font(egui::TextStyle::Monospace)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        if params_resp.changed() {
            self.parameters_error =
                serde_json::from_str::<BTreeMap<String, Value>>(&self.parameters)
                    .err()
                    .map(|e| e.to_string());
        }
        if let Some(error) = &self.parameters_error {
            ui.add_space(3.0_f32);
            ui.add(
                egui::Label::new(
                    design::medium(error.as_str(), theme::SMALL_TEXT).color(p.ink(theme::CORAL)),
                )
                .wrap(),
            );
        }
        ui.add_space(8.0_f32);
        egui::CollapsingHeader::new(
            design::medium(
                format!("Companion files · {}", self.chosen_companions.len()),
                13.5_f32,
            )
            .color(p.text),
        )
        .id_salt("render-companions")
        .show(ui, |ui| {
            ui.add_space(3.0_f32);
            if design::search_field(
                ui,
                &mut self.filter,
                "Filter library paths",
                "render-companions-filter",
            ) {
                self.filter_lower = self.filter.to_lowercase();
            }
            ui.add_space(4.0_f32);
            egui::ScrollArea::vertical()
                .max_height(145.0_f32)
                .show(ui, |ui| {
                    let mut shown = 0usize;
                    for asset in &app.snapshot.assets {
                        let reference = s(asset, "reference");
                        let path = s(&asset["body"], "path");
                        if reference == self.reference
                            || (!self.filter_lower.is_empty()
                                && !path.to_lowercase().contains(&self.filter_lower))
                        {
                            continue;
                        }
                        shown += 1;
                        let mut checked = self.chosen_companions.contains(reference);
                        if ui
                            .checkbox(&mut checked, format!("{} · v{}", path, asset["revision"]))
                            .on_hover_text(reference)
                            .changed()
                        {
                            if checked {
                                self.chosen_companions.insert(reference.to_owned());
                            } else {
                                self.chosen_companions.remove(reference);
                            }
                            self.companions = self
                                .chosen_companions
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join("\n");
                        }
                    }
                    if shown == 0 {
                        ui.label(
                            RichText::new("No matching library files.")
                                .size(theme::SMALL_TEXT)
                                .color(p.muted_subtle()),
                        );
                    }
                });
            ui.add_space(6.0_f32);
            design::quiet_section_label(ui, "Exact companion revisions");
            ui.add_space(3.0_f32);
            let comp_resp = ui.add(
                egui::TextEdit::multiline(&mut self.companions)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("One exact asset reference per line")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            if comp_resp.changed() {
                self.chosen_companions = Self::parse_companion_set(&self.companions);
            }
        });
        ui.add_space(8.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "This render will be recorded under operator {}.",
                    app.operator
                ))
                .size(theme::SMALL_TEXT)
                .color(p.muted_subtle()),
            )
            .wrap(),
        );
        ui.add_space(6.0_f32);
        ui.add_enabled_ui(self.parameters_error.is_none(), |ui| {
            theme::primary_btn(ui, "Render STL")
        })
        .inner
        .clicked()
        .then(|| Command::RenderScad {
            reference: self.reference.clone(),
            parameters: self.parameters.clone(),
            companions: self
                .companions
                .lines()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}
