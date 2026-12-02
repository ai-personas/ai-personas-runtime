//! Navigate actual retained paths. The UI never moves files or assigns categories.
use super::*;
use ai_personas::library_folders::{self, Entry};

impl App {
    pub(super) fn clear_file_preview(&mut self) {
        self.preview_generation += 1;
        self.preview_pending = false;
        self.preview_package = None;
        self.preview_member = None;
        self.selected_reference.clear();
        self.preview_metadata = Value::Null;
        self.viewer.clear_selection();
    }

    pub(super) fn reset_library_view(&mut self) {
        self.artifact_folders.directory.clear();
        self.asset_filter.clear();
        self.asset_owner.clear();
        self.asset_work.clear();
        self.clear_file_preview();
    }

    fn library_filters(&mut self, ui: &mut Ui) {
        egui::ComboBox::from_id_salt("artifact-scope")
            .selected_text(if self.retired_assets { "Retired artifacts" } else { "Current artifacts" })
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.retired_assets, false, "Current artifacts");
                ui.selectable_value(&mut self.retired_assets, true, "Retired artifacts");
            });
        if self.home_index.activities.len() > 1 {
            let work_label = if self.asset_work.is_empty() {
                "All activities".to_owned()
            } else {
                home::short_text(&self.work_name(&self.asset_work), 28)
            };
            let works: Vec<(String, String)> = self
                .home_index
                .activities
                .iter()
                .map(|a| (a.id.clone(), a.title.clone()))
                .collect();
            egui::ComboBox::from_id_salt("artifact-work")
                .selected_text(work_label)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.asset_work, String::new(), "All activities");
                    for (id, title) in works {
                        ui.selectable_value(
                            &mut self.asset_work,
                            id,
                            home::short_text(&title, 40),
                        )
                        .on_hover_text(title);
                    }
                });
        }
        let owner = if self.asset_owner.is_empty() {
            "All personas"
        } else {
            self.label(&self.asset_owner)
        }
        .to_owned();
        egui::ComboBox::from_id_salt("artifact-owner")
            .selected_text(owner)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.asset_owner, String::new(), "All personas");
                for p in self.records("personas").to_vec() {
                    ui.selectable_value(
                        &mut self.asset_owner,
                        s(&p["body"], "id").into(),
                        s(&p["body"], "label"),
                    );
                }
            });
    }

    pub(super) fn retained_library(&mut self, ui: &mut Ui) {
        let before = (self.retired_assets, self.asset_owner.clone(), self.asset_work.clone());
        let field = |ui: &mut Ui, filter: &mut String| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("Search all folders…")
                    .desired_width(f32::INFINITY),
            )
            .on_hover_text("Search across folders by path, filename, format tag (e.g. type:CODE) or discovery cue")
            .changed()
        };
        let edited = if ui.available_height() < 280. {
            ui.horizontal(|ui| {
                ui.menu_button("Filters", |ui| self.library_filters(ui));
                field(ui, &mut self.asset_filter)
            })
            .inner
        } else {
            let edited = field(ui, &mut self.asset_filter);
            self.library_filters(ui);
            edited
        };
        let scope_changed = before != (self.retired_assets, self.asset_owner.clone(), self.asset_work.clone());
        if scope_changed {
            self.artifact_folders.directory.clear();
        }
        let query = self.asset_filter.trim().to_lowercase();
        let search = !query.is_empty();
        let format_tag = query
            .strip_prefix("type:")
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let mut navigated = self
            .artifact_folders
            .location(ui, "Library folders", search);
        let mut paths = Vec::new();
        for (i, asset) in self.snapshot.assets.iter().enumerate() {
            let b = &asset["body"];
            let scope = if self.retired_assets { b["retired"] == true } else {
                b["retired"] != true && asset["current"] != false
            };
            let path = s(b, "path");
            let matches_query = if let Some(tag) = format_tag {
                ecosystem::format_pill(path).0.eq_ignore_ascii_case(tag)
            } else {
                !search
                    || path.to_lowercase().contains(&query)
                    || b["cues"].to_string().to_lowercase().contains(&query)
                    || ecosystem::format_pill(path).0.eq_ignore_ascii_case(&query)
            };
            if scope
                && (self.asset_owner.is_empty() || b["owner"] == self.asset_owner)
                && (self.asset_work.is_empty() || b["work"] == self.asset_work)
                && matches_query
            {
                paths.push((i, path));
            }
        }
        let total = paths.len();
        let rows = library_folders::entries(
            (!search).then_some(&self.artifact_folders.directory[..]),
            paths,
        );
        let folders = rows
            .iter()
            .filter(|r| matches!(r, Entry::Folder { .. }))
            .count();
        if search {
            let mut clear_filter = false;
            ui.horizontal_wrapped(|ui| {
                if let Some(tag) = format_tag {
                    let (canonical, col) = format_tag_pill(tag);
                    theme::badge(ui, canonical, col);
                }
                ui.small(counted(total as u64, "matching file", "matching files"));
                if ui.small_button("Clear").clicked() {
                    clear_filter = true;
                }
            });
            if clear_filter {
                self.asset_filter.clear();
                navigated = true;
            }
        } else {
            ui.small(format!(
                "{} · {} here",
                counted(folders as u64, "folder", "folders"),
                counted((rows.len() - folders) as u64, "file", "files")
            ));
        }
        if rows.is_empty() {
            ui.weak(if search {
                "No artifacts match these filters."
            } else {
                "No files in this folder under these filters."
            });
        }
        let show_work = self.home_index.activities.len() > 1 && self.asset_work.is_empty();
        let height = self.compact_artifact_height(ui, search || show_work);
        let scroll = egui::Id::new((
            "library-folder-rows",
            &self.artifact_folders.directory,
            &query,
            self.retired_assets,
            &self.asset_owner,
            &self.asset_work,
        ));
        egui::ScrollArea::vertical()
            .id_salt(scroll)
            .auto_shrink([false, false])
            .show_rows(ui, height, rows.len(), |ui, range| {
                for i in range {
                    match &rows[i] {
                        Entry::Folder { name, files } => {
                            ui.push_id(("folder", name), |ui| {
                                ui.vertical(|ui| {
                                    ui.set_min_height(height);
                                    navigated |=
                                        self.artifact_folders.open_button(ui, name, *files);
                                    ui.small(counted(
                                        *files as u64,
                                        "file in folder",
                                        "files in folder",
                                    ));
                                });
                            });
                        }
                        Entry::File(index) => {
                            let asset = self.snapshot.assets[*index].clone();
                            ui.push_id(s(&asset, "reference"), |ui| {
                                self.artifact_row(ui, &asset, true)
                            });
                            ui.add_space(4.);
                        }
                    }
                }
            });
        if navigated || edited || scope_changed {
            self.clear_file_preview();
        }
    }
}

fn format_tag_pill(tag: &str) -> (&'static str, Color32) {
    let sample = match tag.to_ascii_uppercase().as_str() {
        "MD" => "a.md",
        "CODE" => "a.rs",
        "DATA" => "a.json",
        "DOC" => "a.pdf",
        "CAD" => "a.stl",
        "CAM" => "a.gbr",
        "EDA" => "a.kicad_pcb",
        "IMG" => "a.png",
        "ZIP" => "a.zip",
        _ => "a.bin",
    };
    ecosystem::format_pill(sample)
}
