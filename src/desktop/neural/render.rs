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
        ui.label(RichText::new(&self.path).strong())
            .on_hover_text(&self.reference);
        let installed = app
            .records("installations")
            .iter()
            .find(|r| r["body"]["package"] == "openscad-wasm" && r["body"]["release"] == "0.0.4");
        let Some(installed) = installed else {
            ui.label("This workspace needs the OpenSCAD compiler to render this project.");
            ui.collapsing("Install from retained bytes", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.compiler_source)
                        .hint_text("Exact asset or object reference"),
                );
            });
            ui.small("The default installation downloads openscad-wasm 0.0.4 and verifies its digest and version.");
            return ui.button("Install workspace compiler").clicked().then(|| {
                Command::InstallOpenscad {
                    source: (!self.compiler_source.trim().is_empty())
                        .then(|| self.compiler_source.trim().into()),
                }
            });
        };
        ui.small(s(&installed["body"], "compiler_version"));
        ui.separator();
        ui.label("Parameter overrides");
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
            ui.colored_label(theme::palette(ui).ink(theme::ACCENT), error);
        }
        egui::CollapsingHeader::new(format!(
            "Companion files · {}",
            self.chosen_companions.len()
        ))
        .id_salt("render-companions")
        .show(ui, |ui| {
                let filter_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter library paths"),
                );
                if filter_resp.changed() {
                    self.filter_lower = self.filter.to_lowercase();
                }
                egui::ScrollArea::vertical()
                    .max_height(145.0_f32)
                    .show(ui, |ui| {
                        for asset in &app.snapshot.assets {
                            let reference = s(asset, "reference");
                            let path = s(&asset["body"], "path");
                            if reference == self.reference
                                || (!self.filter_lower.is_empty()
                                    && !path.to_lowercase().contains(&self.filter_lower))
                            {
                                continue;
                            }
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
                    });
                ui.label("Exact companion revisions");
                let comp_resp = ui.add(
                    egui::TextEdit::multiline(&mut self.companions)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                if comp_resp.changed() {
                    self.chosen_companions = Self::parse_companion_set(&self.companions);
                }
            },
        );
        ui.separator();
        ui.small(format!(
            "This render will be recorded under operator {}.",
            app.operator
        ));
        ui.add_enabled(
            self.parameters_error.is_none(),
            egui::Button::new("Render STL"),
        )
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
