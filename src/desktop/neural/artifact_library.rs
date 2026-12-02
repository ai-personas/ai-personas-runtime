//! Navigate actual retained paths. The UI never moves files or assigns categories.
use super::*;
use ai_personas::library_folders::{self, Entry};

const GERBER_COLOR: Color32 = Color32::from_rgb(94, 214, 178);
const CARD_PADDING: i8 = 7;
const CARD_GAP: f32 = 4.0_f32;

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
            .selected_text(if self.retired_assets {
                "Retired artifacts"
            } else {
                "Current artifacts"
            })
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

    fn scope_format_chips(&self) -> (usize, Vec<(&'static str, usize, Color32)>) {
        let mut total_in_scope = 0usize;
        let mut counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        let mut gerber_count = 0usize;
        for asset in &self.snapshot.assets {
            let b = &asset["body"];
            let in_scope = if self.retired_assets {
                b["retired"] == true
            } else {
                b["retired"] != true && asset["current"] != false
            };
            if !in_scope
                || (!self.asset_owner.is_empty() && b["owner"] != self.asset_owner)
                || (!self.asset_work.is_empty() && b["work"] != self.asset_work)
            {
                continue;
            }
            total_in_scope += 1;
            let path = s(b, "path");
            let (tag, col) = ecosystem::format_pill(path);
            counts.entry(tag).or_insert((0, col)).0 += 1;
            if is_gerber_path(path) {
                gerber_count += 1;
            }
        }
        let mut chips: Vec<(&'static str, usize, Color32)> = counts
            .into_iter()
            .map(|(tag, (count, col))| (tag, count, col))
            .collect();
        let active_tag = parse_format_tag(&self.asset_filter);
        if gerber_count > 0 || active_tag.is_some_and(|t| t.eq_ignore_ascii_case("gerber")) {
            chips.push(("GERBER", gerber_count, GERBER_COLOR));
        }
        if let Some(tag_query) = active_tag {
            let (canonical, col) = format_tag_pill(tag_query);
            if !chips
                .iter()
                .any(|(t, _, _)| t.eq_ignore_ascii_case(canonical))
            {
                chips.push((canonical, 0, col));
            }
        }
        chips.sort_by_key(|&(tag, count, _)| (std::cmp::Reverse(count), format_tag_rank(tag)));
        (total_in_scope, chips)
    }

    fn format_filter_chips(
        &mut self,
        ui: &mut Ui,
        total_in_scope: usize,
        chips: &[(&'static str, usize, Color32)],
    ) -> bool {
        if chips.is_empty() {
            return false;
        }
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let has_filter = !self.asset_filter.trim().is_empty();
        let active_tag = parse_format_tag(&self.asset_filter).map(str::to_owned);
        let mut clicked_all = false;
        let mut toggled_tag: Option<&'static str> = None;

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 4.0_f32);
            ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
            ui.horizontal_wrapped(|ui| {
                let all_active = !has_filter;
                let mut all_job = egui::text::LayoutJob::default();
                all_job.append(
                    "ALL",
                    0.0_f32,
                    egui::TextFormat::simple(
                        FontId::monospace(10.0_f32),
                        if all_active {
                            palette.accent
                        } else {
                            palette.muted
                        },
                    ),
                );
                all_job.append(
                    &format!(" {total_in_scope}"),
                    0.0_f32,
                    egui::TextFormat::simple(
                        FontId::proportional(11.0_f32),
                        if all_active {
                            palette.text
                        } else {
                            palette.muted
                        },
                    ),
                );
                let all_fill = if all_active {
                    palette.panel.lerp_to_gamma(
                        palette.accent,
                        if dark { 0.13_f32 } else { 0.12_f32 },
                    )
                } else {
                    palette.field
                };
                let all_stroke = Stroke::new(
                    if all_active { 1.2_f32 } else { 0.75_f32 },
                    if all_active {
                        palette.accent
                    } else {
                        palette.border
                    },
                );
                let all_chip = egui::Button::new(all_job)
                    .fill(all_fill)
                    .stroke(all_stroke)
                    .corner_radius(5)
                    .small();
                if ui
                    .add(all_chip)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if all_active {
                        format!(
                            "Showing all {} in scope",
                            counted(total_in_scope as u64, "file", "files")
                        )
                    } else {
                        "Clear search and show all files in scope".to_owned()
                    })
                    .clicked()
                {
                    clicked_all = true;
                }

                for &(tag, count, color) in chips {
                    let ink = palette.ink(color);
                    let active = active_tag
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(tag));
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        tag,
                        0.0_f32,
                        egui::TextFormat::simple(FontId::monospace(10.0_f32), ink),
                    );
                    job.append(
                        &format!(" {count}"),
                        0.0_f32,
                        egui::TextFormat::simple(
                            FontId::proportional(11.0_f32),
                            if active { palette.text } else { palette.muted },
                        ),
                    );
                    let fill = if active {
                        palette
                            .panel
                            .lerp_to_gamma(color, if dark { 0.13_f32 } else { 0.12_f32 })
                    } else {
                        palette.field
                    };
                    let stroke = Stroke::new(
                        if active { 1.2_f32 } else { 0.75_f32 },
                        if active {
                            ink
                        } else {
                            ink.gamma_multiply(0.38_f32)
                        },
                    );
                    let chip = egui::Button::new(job)
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(5)
                        .small();
                    if ui
                        .add(chip)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format_tag_hint(tag, count, active))
                        .clicked()
                    {
                        toggled_tag = Some(tag);
                    }
                }
            });
        });

        if clicked_all {
            if has_filter {
                self.asset_filter.clear();
                return true;
            }
            return false;
        }
        if let Some(tag) = toggled_tag {
            let token = format!("type:{tag}");
            if self.asset_filter.trim().eq_ignore_ascii_case(&token) {
                self.asset_filter.clear();
            } else {
                self.artifact_folders.directory.clear();
                self.asset_filter = token;
            }
            return true;
        }
        false
    }

    fn folder_row(
        &self,
        ui: &mut Ui,
        name: &str,
        files: usize,
        card_height: f32,
        three_lines: bool,
    ) -> Option<String> {
        let palette = theme::palette(ui);
        let folder_ink = palette.ink(theme::ACCENT);
        let path = library_folders::child(&self.artifact_folders.directory, name);
        let file_count = counted(files as u64, "file", "files");
        let hint = format!("{path}/ · {file_count}");
        let line_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Body))
            .max(ui.text_style_height(&egui::TextStyle::Small))
            .max(16.0_f32);
        let inner_min_h = (card_height - 2.0_f32 * f32::from(CARD_PADDING)).max(line_height);
        let response = egui::Frame::new()
            .fill(palette.header)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .inner_margin(CARD_PADDING)
            .corner_radius(4)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(inner_min_h);
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    theme::glyph(ui, Icon::Folder, folder_ink);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("›").strong().color(palette.muted));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                        });
                    });
                });
                if three_lines {
                    ui.horizontal(|ui| {
                        ui.set_height(line_height);
                        ui.add(
                            egui::Label::new(RichText::new(format!("{path}/")).small().weak())
                                .truncate(),
                        );
                    });
                }
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    ui.label(
                        RichText::new("FOLDER")
                            .monospace()
                            .size(10.0_f32)
                            .strong()
                            .color(folder_ink),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&file_count).small().color(palette.muted),
                            )
                            .truncate(),
                        );
                    });
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&hint);
        response.clicked().then_some(path)
    }

    pub(super) fn retained_library(&mut self, ui: &mut Ui) {
        let before = (
            self.retired_assets,
            self.asset_owner.clone(),
            self.asset_work.clone(),
        );
        let (initial_total, initial_chips) = self.scope_format_chips();
        let search_tooltip = format_search_tooltip(&initial_chips);
        let field = |ui: &mut Ui, filter: &mut String| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("Search all folders…")
                    .desired_width(f32::INFINITY),
            )
            .on_hover_text(search_tooltip.as_str())
            .changed()
        };
        let short_height = ui.available_height() < 280.0_f32;
        let mut navigated = false;
        let edited = if short_height {
            ui.horizontal(|ui| {
                ui.menu_button("Filters", |ui| {
                    ui.set_min_width(210.0_f32);
                    ui.set_max_width(260.0_f32);
                    self.library_filters(ui);
                    let (total_in_scope, chips) = self.scope_format_chips();
                    if !chips.is_empty() {
                        ui.separator();
                        ui.small("Quick format filters");
                        navigated |= self.format_filter_chips(ui, total_in_scope, &chips);
                    }
                });
                field(ui, &mut self.asset_filter)
            })
            .inner
        } else {
            let edited = field(ui, &mut self.asset_filter);
            self.library_filters(ui);
            edited
        };
        let scope_changed = before
            != (
                self.retired_assets,
                self.asset_owner.clone(),
                self.asset_work.clone(),
            );
        if scope_changed {
            self.artifact_folders.directory.clear();
        }
        if !short_height {
            let (total_in_scope, chips) = if scope_changed || edited {
                self.scope_format_chips()
            } else {
                (initial_total, initial_chips)
            };
            if !chips.is_empty() {
                ui.add_space(2.0_f32);
                navigated |= self.format_filter_chips(ui, total_in_scope, &chips);
            }
        }
        let query = self.asset_filter.trim().to_lowercase();
        let search = !query.is_empty();
        let format_tag = parse_format_tag(&query);
        ui.add_space(2.0_f32);
        ui.separator();
        navigated |= self.artifact_folders.location(ui, "Library folders", search);
        let mut paths = Vec::new();
        for (i, asset) in self.snapshot.assets.iter().enumerate() {
            let b = &asset["body"];
            let scope = if self.retired_assets {
                b["retired"] == true
            } else {
                b["retired"] != true && asset["current"] != false
            };
            let path = s(b, "path");
            let matches_query = if let Some(tag) = format_tag {
                matches_format_tag(path, tag)
            } else {
                !search
                    || path.to_lowercase().contains(&query)
                    || b["cues"].to_string().to_lowercase().contains(&query)
                    || matches_format_tag(path, &query)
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
        let mut clear_filter = false;
        if search {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Clear").clicked() {
                        clear_filter = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if let Some(tag) = format_tag {
                            let (canonical, col) = format_tag_pill(tag);
                            theme::badge(ui, canonical, col);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(counted(
                                    total as u64,
                                    "matching file",
                                    "matching files",
                                ))
                                .small()
                                .color(theme::palette(ui).muted),
                            )
                            .truncate(),
                        );
                    });
                });
            });
        } else {
            ui.small(format!(
                "{} · {} here",
                counted(folders as u64, "folder", "folders"),
                counted((rows.len() - folders) as u64, "file", "files")
            ));
        }
        ui.add_space(2.0_f32);
        let mut open_directory: Option<String> = None;
        if rows.is_empty() {
            let palette = theme::palette(ui);
            egui::Frame::new()
                .fill(palette.field)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .corner_radius(4)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.weak(if search {
                        "No artifacts match these filters."
                    } else {
                        "No files in this folder under these filters."
                    });
                });
        } else {
            let show_work = self.home_index.activities.len() > 1 && self.asset_work.is_empty();
            let three_lines = search || show_work;
            let height = self.compact_artifact_height(ui, three_lines);
            let card_height = (height - CARD_GAP).max(16.0_f32);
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
                                    if let Some(dir) = self.folder_row(
                                        ui,
                                        name,
                                        *files,
                                        card_height,
                                        three_lines,
                                    ) {
                                        open_directory = Some(dir);
                                    }
                                });
                                ui.add_space(CARD_GAP);
                            }
                            Entry::File(index) => {
                                let asset = self.snapshot.assets[*index].clone();
                                ui.push_id(s(&asset, "reference"), |ui| {
                                    self.artifact_row(ui, &asset, true)
                                });
                                ui.add_space(CARD_GAP);
                            }
                        }
                    }
                });
        }
        if let Some(dir) = open_directory {
            self.artifact_folders.directory = dir;
            navigated = true;
        }
        if clear_filter {
            self.asset_filter.clear();
            navigated = true;
        }
        if navigated || edited || scope_changed {
            self.clear_file_preview();
        }
    }
}

fn format_search_tooltip(chips: &[(&'static str, usize, Color32)]) -> String {
    let examples: Vec<String> = chips
        .iter()
        .filter(|(_, count, _)| *count > 0)
        .take(4)
        .map(|(tag, _, _)| format!("type:{tag}"))
        .collect();
    let sample = if examples.is_empty() {
        "type:DOC, type:DATA, type:CODE, type:IMG".to_owned()
    } else {
        examples.join(", ")
    };
    format!(
        "Search across folders by path, filename, format tag (e.g. {sample}) or discovery cue"
    )
}

fn parse_format_tag(filter: &str) -> Option<&str> {
    let trimmed = filter.trim();
    let prefix = trimmed.get(..5)?;
    if !prefix.eq_ignore_ascii_case("type:") {
        return None;
    }
    let tag = trimmed[5..].trim();
    (!tag.is_empty()).then_some(tag)
}

fn is_gerber_path(path: &str) -> bool {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "gbr"
            | "ger"
            | "gerber"
            | "gbrjob"
            | "gtl"
            | "gbl"
            | "gts"
            | "gbs"
            | "gto"
            | "gbo"
            | "gtp"
            | "gbp"
            | "gko"
            | "gml"
            | "gm1"
            | "exc"
    ) || ecosystem::is_numbered_gerber_ext(&ext)
}

fn matches_format_tag(path: &str, tag: &str) -> bool {
    if tag.eq_ignore_ascii_case("gerber") {
        is_gerber_path(path)
    } else {
        ecosystem::format_pill(path).0.eq_ignore_ascii_case(tag)
    }
}

fn format_tag_rank(tag: &str) -> usize {
    match tag {
        "CAM" => 0,
        "GERBER" => 1,
        "EDA" => 2,
        "CAD" => 3,
        "CODE" => 4,
        "MD" => 5,
        "DATA" => 6,
        "DOC" => 7,
        "IMG" => 8,
        "ZIP" => 9,
        _ => 10,
    }
}

fn format_tag_hint(tag: &str, count: usize, active: bool) -> String {
    if active {
        return format!("Click to clear {tag} filter");
    }
    let files = counted(count as u64, "file", "files");
    match tag {
        "CAM" => format!("Show {files} · CAM manufacturing (Gerber & Excellon drill)"),
        "GERBER" => format!("Show {files} · Gerber PCB artwork layers (.gbr, .gtl, .gbl, .gko…)"),
        "EDA" => format!("Show {files} · EDA schematics, PCB layouts & netlists"),
        "CAD" => format!("Show {files} · CAD / 3D geometry (.stl, .scad, .step, .dxf…)"),
        _ => format!("Show {files} tagged {tag}"),
    }
}

fn format_tag_pill(tag: &str) -> (&'static str, Color32) {
    if tag.eq_ignore_ascii_case("gerber") {
        return ("GERBER", GERBER_COLOR);
    }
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
