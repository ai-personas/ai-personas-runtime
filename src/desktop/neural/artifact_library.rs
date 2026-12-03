//! Navigate actual retained paths. The UI never moves files or assigns categories.
use super::*;
use ai_personas::library_folders::{self, Entry};

const GERBER_COLOR: Color32 = Color32::from_rgb(94, 214, 178);
const CAM_COLOR: Color32 = Color32::from_rgb(82, 206, 152);
const EDA_COLOR: Color32 = Color32::from_rgb(238, 178, 88);
const MEDIA_COLOR: Color32 = Color32::from_rgb(219, 134, 158);
const ARCHIVE_COLOR: Color32 = Color32::from_rgb(230, 180, 96);
const OTHER_COLOR: Color32 = Color32::from_rgb(160, 166, 172);
const CARD_PADDING_V: i8 = 6;
const CARD_GAP: f32 = 5.0_f32;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Discipline {
    CadPcb,
    Schematics,
    Data,
    Media,
    Docs,
    Code,
    Packages,
    Other,
}

impl Discipline {
    fn from_path(path: &str) -> Self {
        let ext = path_ext_lower(path);
        if is_gerber_ext(&ext) || is_pcb_cam_ext(&ext) || is_3d_cad_ext(&ext) {
            Self::CadPcb
        } else if is_schematic_ext(&ext) {
            Self::Schematics
        } else if is_data_ext(&ext) {
            Self::Data
        } else if is_media_ext(&ext) {
            Self::Media
        } else if is_doc_ext(&ext) {
            Self::Docs
        } else if is_code_ext(&ext) {
            Self::Code
        } else if is_archive_ext(&ext) {
            Self::Packages
        } else {
            Self::Other
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::CadPcb => "cad-pcb",
            Self::Schematics => "schematics",
            Self::Data => "data",
            Self::Media => "media",
            Self::Docs => "docs",
            Self::Code => "code",
            Self::Packages => "archives",
            Self::Other => "other",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "cad-pcb" | "cad" | "pcb" | "cam" => Some(Self::CadPcb),
            "schematics" | "schematic" | "sch" | "eda" => Some(Self::Schematics),
            "data" | "tables" => Some(Self::Data),
            "media" | "plots" | "images" => Some(Self::Media),
            "docs" | "doc" | "documents" => Some(Self::Docs),
            "code" | "scripts" => Some(Self::Code),
            "archives" | "packages" | "zip" => Some(Self::Packages),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    fn label(self, has_3d: bool, has_pcb: bool) -> &'static str {
        match self {
            Self::CadPcb => match (has_3d, has_pcb) {
                (true, true) => "CAD/PCB",
                (false, true) => "PCB/CAM",
                (true, false) => "3D/CAD",
                (false, false) => "CAD/PCB",
            },
            Self::Schematics => "Schematics",
            Self::Data => "Data",
            Self::Media => "Media",
            Self::Docs => "Docs",
            Self::Code => "Code",
            Self::Packages => "Archives",
            Self::Other => "Other",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::CadPcb => CAM_COLOR,
            Self::Schematics => EDA_COLOR,
            Self::Data => PURPLE,
            Self::Media => MEDIA_COLOR,
            Self::Docs => TEAL,
            Self::Code => theme::BLUE,
            Self::Packages => ARCHIVE_COLOR,
            Self::Other => OTHER_COLOR,
        }
    }

    fn rank(self) -> usize {
        match self {
            Self::CadPcb => 0,
            Self::Schematics => 1,
            Self::Data => 2,
            Self::Media => 3,
            Self::Docs => 4,
            Self::Code => 5,
            Self::Packages => 6,
            Self::Other => 7,
        }
    }
}

struct ScopeSummary {
    current_count: usize,
    retired_count: usize,
    total_in_scope: usize,
    has_3d_cad: bool,
    has_pcb_cam: bool,
    disciplines: Vec<(Discipline, usize, &'static str, Color32)>,
    format_tags: Vec<(&'static str, usize, Color32)>,
    discipline_formats: BTreeMap<Discipline, Vec<(&'static str, usize, Color32)>>,
}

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

    fn scope_summary(&self) -> ScopeSummary {
        let mut current_count = 0usize;
        let mut retired_count = 0usize;
        let mut total_in_scope = 0usize;
        let mut has_3d_cad = false;
        let mut has_pcb_cam = false;
        let mut disc_counts: BTreeMap<Discipline, usize> = BTreeMap::new();
        let mut tag_counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        let mut disc_tag_counts: BTreeMap<Discipline, BTreeMap<&'static str, (usize, Color32)>> =
            BTreeMap::new();
        let mut gerber_count = 0usize;

        for asset in &self.snapshot.assets {
            let b = &asset["body"];
            if (!self.asset_owner.is_empty() && b["owner"] != self.asset_owner)
                || (!self.asset_work.is_empty() && b["work"] != self.asset_work)
            {
                continue;
            }
            let is_retired = b["retired"] == true;
            let is_current = !is_retired && asset["current"] != false;
            if is_retired {
                retired_count += 1;
            } else if is_current {
                current_count += 1;
            }
            let in_scope = if self.retired_assets {
                is_retired
            } else {
                is_current
            };
            if !in_scope {
                continue;
            }
            total_in_scope += 1;
            let path = s(b, "path");
            let ext = path_ext_lower(path);
            if is_3d_cad_ext(&ext) {
                has_3d_cad = true;
            }
            if is_gerber_ext(&ext) || is_pcb_cam_ext(&ext) {
                has_pcb_cam = true;
            }
            let disc = Discipline::from_path(path);
            *disc_counts.entry(disc).or_insert(0) += 1;
            let (tag, col) = ecosystem::format_pill(path);
            tag_counts.entry(tag).or_insert((0, col)).0 += 1;
            disc_tag_counts
                .entry(disc)
                .or_default()
                .entry(tag)
                .or_insert((0, col))
                .0 += 1;
            if is_gerber_ext(&ext) {
                gerber_count += 1;
                disc_tag_counts
                    .entry(disc)
                    .or_default()
                    .entry("GERBER")
                    .or_insert((0, GERBER_COLOR))
                    .0 += 1;
            }
        }

        let active_disc = parse_discipline_filter(&self.asset_filter);
        if let Some(d) = active_disc {
            disc_counts.entry(d).or_insert(0);
        }
        let mut disciplines: Vec<(Discipline, usize, &'static str, Color32)> = disc_counts
            .into_iter()
            .map(|(d, count)| (d, count, d.label(has_3d_cad, has_pcb_cam), d.color()))
            .collect();
        disciplines.sort_by_key(|&(d, count, _, _)| (std::cmp::Reverse(count), d.rank()));

        let mut format_tags: Vec<(&'static str, usize, Color32)> = tag_counts
            .into_iter()
            .map(|(tag, (count, col))| (tag, count, col))
            .collect();
        let active_tag = parse_format_tag(&self.asset_filter);
        if gerber_count > 0 || active_tag.is_some_and(|t| t.eq_ignore_ascii_case("gerber")) {
            format_tags.push(("GERBER", gerber_count, GERBER_COLOR));
        }
        if let Some(tag_query) = active_tag {
            let (canonical, col) = format_tag_pill(tag_query);
            if !format_tags
                .iter()
                .any(|(t, _, _)| t.eq_ignore_ascii_case(canonical))
            {
                format_tags.push((canonical, 0, col));
            }
        }
        format_tags.sort_by_key(|&(tag, count, _)| (std::cmp::Reverse(count), format_tag_rank(tag)));

        let mut discipline_formats: BTreeMap<Discipline, Vec<(&'static str, usize, Color32)>> =
            BTreeMap::new();
        for (disc, map) in disc_tag_counts {
            let mut list: Vec<(&'static str, usize, Color32)> = map
                .into_iter()
                .map(|(tag, (count, col))| (tag, count, col))
                .collect();
            list.sort_by_key(|&(tag, count, _)| (std::cmp::Reverse(count), format_tag_rank(tag)));
            discipline_formats.insert(disc, list);
        }

        ScopeSummary {
            current_count,
            retired_count,
            total_in_scope,
            has_3d_cad,
            has_pcb_cam,
            disciplines,
            format_tags,
            discipline_formats,
        }
    }

    fn library_filters(&mut self, ui: &mut Ui, current_count: usize, retired_count: usize) {
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let width = ui.available_width();

        // Compact Blender-style Current / Retired segmented toggle
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            let half = ((width - 4.0_f32) * 0.5_f32).max(60.0_f32);
            for (is_retired, label, count) in [
                (false, "Current", current_count),
                (true, "Retired", retired_count),
            ] {
                let active = self.retired_assets == is_retired;
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    label,
                    0.0_f32,
                    egui::TextFormat::simple(
                        FontId::proportional(11.5_f32),
                        if active { palette.text } else { palette.muted },
                    ),
                );
                job.append(
                    &format!(" {count}"),
                    0.0_f32,
                    egui::TextFormat::simple(
                        FontId::monospace(10.0_f32),
                        if active {
                            palette.accent
                        } else {
                            palette.muted
                        },
                    ),
                );
                let fill = if active {
                    palette.panel.lerp_to_gamma(
                        palette.accent,
                        if dark { 0.14_f32 } else { 0.11_f32 },
                    )
                } else {
                    palette.field
                };
                let stroke = Stroke::new(
                    if active { 1.1_f32 } else { 0.75_f32 },
                    if active {
                        palette.accent.gamma_multiply(0.8_f32)
                    } else {
                        palette.hairline
                    },
                );
                let btn = egui::Button::new(job)
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(5)
                    .min_size(egui::vec2(half, 24.0_f32));
                if ui
                    .add(btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if is_retired {
                        format!("Show retired artifacts ({retired_count})")
                    } else {
                        format!("Show active current artifacts ({current_count})")
                    })
                    .clicked()
                {
                    self.retired_assets = is_retired;
                }
            }
        });

        let has_multi_work = self.home_index.activities.len() > 1;
        let owner_label = if self.asset_owner.is_empty() {
            "All personas".to_owned()
        } else {
            self.label(&self.asset_owner).to_owned()
        };
        let personas: Vec<(String, String)> = self
            .records("personas")
            .iter()
            .map(|p| (s(&p["body"], "id").to_owned(), s(&p["body"], "label").to_owned()))
            .collect();

        if has_multi_work && width >= 210.0_f32 {
            let work_label = if self.asset_work.is_empty() {
                "All activities".to_owned()
            } else {
                home::short_text(&self.work_name(&self.asset_work), 16)
            };
            let works: Vec<(String, String)> = self
                .home_index
                .activities
                .iter()
                .map(|a| (a.id.clone(), a.title.clone()))
                .collect();
            let col_w = ((width - 4.0_f32) * 0.5_f32).max(80.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                egui::ComboBox::from_id_salt("artifact-work")
                    .selected_text(work_label)
                    .width(col_w)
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
                egui::ComboBox::from_id_salt("artifact-owner")
                    .selected_text(home::short_text(&owner_label, 16))
                    .width(col_w)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.asset_owner, String::new(), "All personas");
                        for (id, label) in personas {
                            ui.selectable_value(&mut self.asset_owner, id, label);
                        }
                    });
            });
        } else {
            if has_multi_work {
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
                    .width(width)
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
            egui::ComboBox::from_id_salt("artifact-owner")
                .selected_text(owner_label)
                .width(width)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.asset_owner, String::new(), "All personas");
                    for (id, label) in personas {
                        ui.selectable_value(&mut self.asset_owner, id, label);
                    }
                });
        }
    }

    fn spectrum_bar(
        &mut self,
        ui: &mut Ui,
        summary: &ScopeSummary,
        active_disc: Option<Discipline>,
    ) -> bool {
        if summary.total_in_scope == 0 || summary.disciplines.is_empty() {
            return false;
        }
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let width = ui.available_width().max(24.0_f32);
        let height = 7.0_f32;
        let (bar_rect, bar_resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        let painter = ui.painter();

        painter.rect_filled(bar_rect, 4, palette.plinth);
        painter.rect_stroke(
            bar_rect,
            4,
            Stroke::new(0.75_f32, palette.hairline),
            egui::StrokeKind::Inside,
        );

        let nonzero: Vec<(Discipline, usize, &'static str, Color32)> = summary
            .disciplines
            .iter()
            .copied()
            .filter(|(_, count, _, _)| *count > 0)
            .collect();
        if nonzero.is_empty() {
            return false;
        }

        let inner = bar_rect.shrink2(egui::vec2(1.0_f32, 1.0_f32));
        let gap = if nonzero.len() > 1 { 1.5_f32 } else { 0.0_f32 };
        let usable_w = (inner.width() - gap * (nonzero.len().saturating_sub(1) as f32)).max(4.0_f32);
        let total_f = summary.total_in_scope.max(1) as f32;
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mut hovered_seg: Option<(Discipline, usize, &'static str)> = None;
        let mut x = inner.left();

        for (idx, &(disc, count, label, color)) in nonzero.iter().enumerate() {
            let remaining = (inner.right() - x).max(0.0_f32);
            let raw_w = usable_w * ((count as f32) / total_f);
            let seg_w = if idx + 1 == nonzero.len() {
                remaining
            } else {
                raw_w.max(4.0_f32).min(remaining)
            };
            if seg_w <= 0.5_f32 {
                continue;
            }
            let seg_rect = egui::Rect::from_min_size(
                egui::pos2(x, inner.top()),
                egui::vec2(seg_w, inner.height()),
            );
            let is_active = active_disc.is_none_or(|d| d == disc);
            let ink = palette.ink(color);
            let fill = if is_active {
                if dark {
                    color.gamma_multiply(0.92_f32)
                } else {
                    ink.gamma_multiply(0.84_f32)
                }
            } else {
                ink.gamma_multiply(0.24_f32)
            };
            let corner = egui::CornerRadius {
                nw: if idx == 0 { 3 } else { 1 },
                sw: if idx == 0 { 3 } else { 1 },
                ne: if idx + 1 == nonzero.len() { 3 } else { 1 },
                se: if idx + 1 == nonzero.len() { 3 } else { 1 },
            };
            painter.rect_filled(seg_rect, corner, fill);
            if pointer.is_some_and(|pt| seg_rect.expand2(egui::vec2(0.0_f32, 3.0_f32)).contains(pt)) {
                hovered_seg = Some((disc, count, label));
            }
            x += seg_w + gap;
        }

        let resp = bar_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some((disc, count, label)) = hovered_seg {
            let pct = ((count as f32) * 100.0_f32 / total_f).round() as u64;
            let verb = if active_disc == Some(disc) {
                "Click to show all"
            } else {
                "Click to filter"
            };
            let tip = format!(
                "{label} · {} ({pct}%) · {verb}",
                counted(count as u64, "file", "files")
            );
            let clicked = resp.on_hover_text(tip).clicked();
            if clicked {
                let token = format!("disc:{}", disc.key());
                if self.asset_filter.trim().eq_ignore_ascii_case(&token) {
                    self.asset_filter.clear();
                } else {
                    self.artifact_folders.directory.clear();
                    self.asset_filter = token;
                }
                return true;
            }
        }
        false
    }

    fn discipline_filter_ribbon(&mut self, ui: &mut Ui, summary: &ScopeSummary) -> bool {
        if summary.disciplines.is_empty() && summary.format_tags.is_empty() {
            return false;
        }
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let has_filter = !self.asset_filter.trim().is_empty();
        let active_disc = parse_discipline_filter(&self.asset_filter);
        let active_tag = parse_format_tag(&self.asset_filter).map(str::to_owned);

        let mut changed = self.spectrum_bar(ui, summary, active_disc);
        ui.add_space(3.0_f32);

        let mut clicked_all = false;
        let mut toggled_disc: Option<Discipline> = None;
        let mut toggled_tag: Option<&'static str> = None;

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 4.0_f32);
            ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
            ui.horizontal_wrapped(|ui| {
                // ALL chip
                let all_active = !has_filter;
                let mut all_job = egui::text::LayoutJob::default();
                all_job.append(
                    "All",
                    0.0_f32,
                    egui::TextFormat::simple(
                        FontId::proportional(11.0_f32),
                        if all_active { palette.text } else { palette.muted },
                    ),
                );
                all_job.append(
                    &format!(" {}", summary.total_in_scope),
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
                let all_fill = if all_active {
                    palette.panel.lerp_to_gamma(
                        palette.accent,
                        if dark { 0.16_f32 } else { 0.12_f32 },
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
                            counted(summary.total_in_scope as u64, "file", "files")
                        )
                    } else {
                        "Clear search and show all files in scope".to_owned()
                    })
                    .clicked()
                {
                    clicked_all = true;
                }

                // Dynamic discipline chips (strictly computed from real extensions present)
                for &(disc, count, label, color) in &summary.disciplines {
                    let ink = palette.ink(color);
                    let active = active_disc == Some(disc);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        label,
                        0.0_f32,
                        egui::TextFormat::simple(
                            FontId::proportional(11.0_f32),
                            if active { palette.text } else { ink },
                        ),
                    );
                    job.append(
                        &format!(" {count}"),
                        0.0_f32,
                        egui::TextFormat::simple(
                            FontId::monospace(10.0_f32),
                            if active { ink } else { palette.muted },
                        ),
                    );
                    let fill = if active {
                        palette
                            .panel
                            .lerp_to_gamma(color, if dark { 0.18_f32 } else { 0.13_f32 })
                    } else {
                        palette.field
                    };
                    let stroke = Stroke::new(
                        if active { 1.2_f32 } else { 0.75_f32 },
                        if active {
                            ink
                        } else {
                            ink.gamma_multiply(0.36_f32)
                        },
                    );
                    let chip = egui::Button::new(job)
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(5)
                        .small();
                    let hint = if active {
                        format!("Click to clear {label} filter")
                    } else {
                        format!(
                            "Show {} in {label}",
                            counted(count as u64, "file", "files")
                        )
                    };
                    if ui
                        .add(chip)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        toggled_disc = Some(disc);
                    }
                }
            });

            // Secondary fine-grained file-type spectrum chips when drilling into a multi-format
            // discipline or when an explicit `type:<TAG>` filter is active.
            let sub_tags: Option<&[(&'static str, usize, Color32)]> = if let Some(d) = active_disc {
                summary
                    .discipline_formats
                    .get(&d)
                    .filter(|list| list.len() > 1)
                    .map(Vec::as_slice)
            } else if active_tag.is_some() && !summary.format_tags.is_empty() {
                Some(&summary.format_tags)
            } else {
                None
            };
            if let Some(tags) = sub_tags {
                ui.add_space(3.0_f32);
                ui.horizontal_wrapped(|ui| {
                    for &(tag, count, color) in tags {
                        let ink = palette.ink(color);
                        let active = active_tag
                            .as_deref()
                            .is_some_and(|t| t.eq_ignore_ascii_case(tag));
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            tag,
                            0.0_f32,
                            egui::TextFormat::simple(FontId::monospace(9.5_f32), ink),
                        );
                        job.append(
                            &format!(" {count}"),
                            0.0_f32,
                            egui::TextFormat::simple(
                                FontId::monospace(9.5_f32),
                                if active { palette.text } else { palette.muted },
                            ),
                        );
                        let fill = if active {
                            palette
                                .panel
                                .lerp_to_gamma(color, if dark { 0.16_f32 } else { 0.12_f32 })
                        } else {
                            palette.plinth
                        };
                        let stroke = Stroke::new(
                            if active { 1.1_f32 } else { 0.7_f32 },
                            if active {
                                ink
                            } else {
                                ink.gamma_multiply(0.32_f32)
                            },
                        );
                        let chip = egui::Button::new(job)
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(4)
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
            }
        });

        if clicked_all {
            if has_filter {
                self.asset_filter.clear();
                return true;
            }
            return changed;
        }
        if let Some(disc) = toggled_disc {
            let token = format!("disc:{}", disc.key());
            if self.asset_filter.trim().eq_ignore_ascii_case(&token) {
                self.asset_filter.clear();
            } else {
                self.artifact_folders.directory.clear();
                self.asset_filter = token;
            }
            return true;
        }
        if let Some(tag) = toggled_tag {
            let token = format!("type:{tag}");
            if self.asset_filter.trim().eq_ignore_ascii_case(&token) {
                self.asset_filter.clear();
            } else {
                self.artifact_folders.directory.clear();
                self.asset_filter = token;
            }
            changed = true;
        }
        changed
    }

    fn folder_row(
        &self,
        ui: &mut Ui,
        name: &str,
        files: usize,
        disciplines: &[Discipline],
        card_height: f32,
        three_lines: bool,
    ) -> Option<String> {
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let folder_ink = palette.ink(theme::ACCENT);
        let path = library_folders::child(&self.artifact_folders.directory, name);
        let file_count = counted(files as u64, "file", "files");
        let hint = format!("{path}/ · {file_count}");
        let width = ui.available_width().max(40.0_f32);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, card_height), egui::Sense::click());
        let hovered = response.hovered() || response.has_focus();

        let fill = if hovered {
            palette.hover
        } else {
            palette.header
        };
        let border = if response.has_focus() {
            palette.accent
        } else if hovered {
            palette.border.lerp_to_gamma(palette.muted, 0.35_f32)
        } else {
            palette.border
        };
        ui.painter().rect_filled(rect, 6, fill);
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        design::specimen_card_chrome(
            ui.painter(),
            rect,
            6.0_f32,
            hovered.then_some(theme::ACCENT),
            palette,
            dark,
        );

        let inner = rect.shrink2(egui::vec2(9.0_f32, f32::from(CARD_PADDING_V)));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);

                let title_h = ui
                    .text_style_height(&egui::TextStyle::Body)
                    .max(18.0_f32);
                let small_h = ui
                    .text_style_height(&egui::TextStyle::Small)
                    .max(15.0_f32);

                // Top row: recessed folder well + folder name + chevron
                ui.horizontal(|ui| {
                    ui.set_height(title_h);
                    let (well, _) =
                        ui.allocate_exact_size(egui::vec2(20.0_f32, 18.0_f32), egui::Sense::hover());
                    ui.painter().rect_filled(well, 4, palette.plinth);
                    ui.painter().rect_stroke(
                        well,
                        4,
                        Stroke::new(0.75_f32, folder_ink.gamma_multiply(0.35_f32)),
                        egui::StrokeKind::Inside,
                    );
                    theme::paint_icon(
                        ui.painter(),
                        well.shrink2(egui::vec2(3.5_f32, 2.5_f32)),
                        Icon::Folder,
                        folder_ink,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new("›")
                                    .strong()
                                    .size(14.0_f32)
                                    .color(if hovered { palette.text } else { palette.muted }),
                            )
                            .selectable(false)
                            .sense(egui::Sense::hover()),
                        );
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name)
                                        .strong()
                                        .size(13.0_f32)
                                        .color(palette.text),
                                )
                                .truncate()
                                .selectable(false)
                                .sense(egui::Sense::hover()),
                            );
                        });
                    });
                });

                if three_lines {
                    ui.horizontal(|ui| {
                        ui.set_height(small_h);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{path}/"))
                                    .size(11.0_f32)
                                    .color(palette.muted),
                            )
                            .truncate()
                            .selectable(false)
                            .sense(egui::Sense::hover()),
                        );
                    });
                }

                // Footer row: FOLDER badge + real contained discipline dots + file count pill
                ui.horizontal(|ui| {
                    ui.set_height(18.0_f32.max(small_h));
                    paint_micro_pill(
                        ui,
                        "FOLDER",
                        folder_ink,
                        palette.plinth,
                        folder_ink.gamma_multiply(0.35_f32),
                    );
                    if !disciplines.is_empty() {
                        ui.add_space(1.0_f32);
                        for &d in disciplines.iter().take(4) {
                            let (dot_r, _) = ui.allocate_exact_size(
                                egui::vec2(6.0_f32, 14.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .circle_filled(dot_r.center(), 2.6_f32, palette.ink(d.color()));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&file_count)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(palette.muted),
                            )
                            .truncate()
                            .selectable(false)
                            .sense(egui::Sense::hover()),
                        );
                    });
                });
            },
        );

        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&hint);
        response.clicked().then_some(path)
    }

    fn specimen_file_row(
        &mut self,
        ui: &mut Ui,
        asset: &Value,
        card_height: f32,
        three_lines: bool,
        show_work: bool,
    ) {
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let b = &asset["body"];
        let path = s(b, "path");
        let reference = s(asset, "reference");
        let (folder, filename) = ai_personas::library_folders::split(path);
        let (ext_badge, pill_color, ext_desc) = specimen_ext_badge(path);
        let pill_ink = palette.ink(pill_color);
        let selected = reference == self.selected_reference;

        let owner = s(b, "owner");
        let author = b["last_content_author"]
            .as_str()
            .filter(|a| !a.is_empty())
            .unwrap_or(owner);
        let author_name = if author.is_empty() {
            "Unattributed".to_owned()
        } else {
            self.label(author).to_owned()
        };
        let author_is_persona = self.is_persona(author);
        let author_name_color = if author_is_persona {
            palette.ink(self.color(author))
        } else {
            palette.muted
        };
        let work_id = s(b, "work");
        let work_filter_owned: Option<String> = (!work_id.is_empty())
            .then(|| work_id.to_owned())
            .or_else(|| (!self.work.is_empty()).then(|| self.work.clone()));
        let sub_line: Option<String> = three_lines.then(|| {
            if !self.asset_filter.trim().is_empty() {
                if folder.is_empty() {
                    "Library root".to_owned()
                } else {
                    folder.to_owned()
                }
            } else if show_work {
                if work_id.is_empty() {
                    "Workspace".to_owned()
                } else {
                    home::short_text(&self.work_name(work_id), 28)
                }
            } else if folder.is_empty() {
                "Library root".to_owned()
            } else {
                folder.to_owned()
            }
        });
        let version = asset["revision"].as_u64().or_else(|| {
            reference
                .rsplit_once('@')
                .and_then(|(_, n)| n.parse::<u64>().ok())
        });
        let size_str = asset_size(asset);
        let credit_hover = if author.is_empty() {
            format!("{path}\n{ext_desc}\n{reference}")
        } else if owner.is_empty() || author == owner {
            format!("{path}\n{ext_desc} · By {author_name}\n{reference}")
        } else {
            format!(
                "{path}\n{ext_desc} · By {author_name} (owner {})\n{reference}",
                self.label(owner)
            )
        };

        let width = ui.available_width().max(40.0_f32);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, card_height), egui::Sense::click());
        let hovered = response.hovered() || response.has_focus();

        // Tactile specimen plate background + border + specular top sheen
        let fill = if selected {
            palette.panel.lerp_to_gamma(
                palette.accent,
                if dark { 0.16_f32 } else { 0.12_f32 },
            )
        } else if hovered {
            palette.hover
        } else {
            palette.panel
        };
        let border = if selected {
            palette.accent.gamma_multiply(0.85_f32)
        } else if response.has_focus() {
            palette.accent
        } else if hovered {
            palette.border.lerp_to_gamma(palette.muted, 0.38_f32)
        } else {
            palette.hairline
        };
        ui.painter().rect_filled(rect, 6, fill);
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(if selected { 1.1_f32 } else { 0.85_f32 }, border),
            egui::StrokeKind::Inside,
        );
        design::specimen_card_chrome(
            ui.painter(),
            rect,
            6.0_f32,
            selected.then_some(pill_color),
            palette,
            dark,
        );

        // Clean active selection left accent bar (subtle format tick on hover)
        if selected {
            let bar = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 1.5_f32, rect.top() + 5.0_f32),
                egui::pos2(rect.left() + 4.5_f32, rect.bottom() - 5.0_f32),
            );
            ui.painter().rect_filled(bar, 2, pill_ink);
        } else if hovered {
            let tick = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 1.5_f32, rect.top() + 9.0_f32),
                egui::pos2(rect.left() + 3.5_f32, rect.bottom() - 9.0_f32),
            );
            ui.painter()
                .rect_filled(tick, 1, pill_ink.gamma_multiply(0.45_f32));
        }

        let inner = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 10.0_f32, rect.top() + f32::from(CARD_PADDING_V)),
            egui::pos2(rect.right() - 8.0_f32, rect.bottom() - f32::from(CARD_PADDING_V)),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);

                let title_h = ui
                    .text_style_height(&egui::TextStyle::Body)
                    .max(18.0_f32);
                let small_h = ui
                    .text_style_height(&egui::TextStyle::Small)
                    .max(15.0_f32);

                // Line 1: Crisp color-coded extension micro-badge + truncated filename
                ui.horizontal(|ui| {
                    ui.set_height(title_h);
                    paint_micro_pill(
                        ui,
                        &ext_badge,
                        pill_ink,
                        pill_ink.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                        pill_ink.gamma_multiply(0.42_f32),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(filename)
                                .strong()
                                .size(13.0_f32)
                                .color(palette.text),
                        )
                        .truncate()
                        .selectable(false)
                        .sense(egui::Sense::hover()),
                    );
                });

                // Optional Line 2: Folder path (when searching/filtering) or activity title
                if let Some(sub) = &sub_line {
                    ui.horizontal(|ui| {
                        ui.set_height(small_h);
                        ui.add(
                            egui::Label::new(
                                RichText::new(sub)
                                    .size(11.0_f32)
                                    .color(palette.muted),
                            )
                            .truncate()
                            .selectable(false)
                            .sense(egui::Sense::hover()),
                        );
                    });
                }

                // Line 3: Author 18px Optical Astrolabe sigil + author label | right: vN pill + file size
                ui.horizontal(|ui| {
                    let row_h = 19.0_f32.max(small_h);
                    ui.set_height(row_h);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&size_str)
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(palette.muted),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false)
                            .sense(egui::Sense::hover()),
                        );
                        if let Some(rev) = version {
                            let (v_fg, v_bg, v_stroke) = if rev > 1 {
                                let amb = palette.ink(palette.amber);
                                (
                                    amb,
                                    amb.gamma_multiply(if dark { 0.16_f32 } else { 0.11_f32 }),
                                    amb.gamma_multiply(0.45_f32),
                                )
                            } else {
                                (palette.muted, palette.field, palette.hairline)
                            };
                            paint_micro_pill(ui, &format!("v{rev}"), v_fg, v_bg, v_stroke);
                        }

                        let left_w = ui.available_width().max(1.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, row_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(left_w);
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                if author_is_persona {
                                    let (sigil_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(18.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(
                                        ui,
                                        sigil_rect,
                                        author,
                                        work_filter_owned.as_deref(),
                                    );
                                } else if !author.is_empty() {
                                    paint_human_crest(ui, 18.0_f32, palette);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&author_name)
                                            .size(11.5_f32)
                                            .color(author_name_color),
                                    )
                                    .truncate()
                                    .selectable(false)
                                    .sense(egui::Sense::hover()),
                                );
                            },
                        );
                    });
                });
            },
        );

        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                ui.is_enabled(),
                selected,
                format!("{filename} · {size_str}"),
            )
        });
        let path_owned = path.to_owned();
        let ref_owned = reference.to_owned();
        response.context_menu(|ui| {
            ui.small(&path_owned);
            if ui.button("Copy path").clicked() {
                ui.ctx().copy_text(path_owned.clone());
                ui.close();
            }
            if ui.button("Copy reference").clicked() {
                ui.ctx().copy_text(ref_owned.clone());
                ui.close();
            }
        });
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(credit_hover);
        if response.clicked() {
            self.open_resource(ui.ctx(), ref_owned);
        }
    }

    pub(super) fn retained_library(&mut self, ui: &mut Ui) {
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let before = (
            self.retired_assets,
            self.asset_owner.clone(),
            self.asset_work.clone(),
        );
        let initial_summary = self.scope_summary();
        let search_tooltip = format_search_tooltip(&initial_summary);
        let short_height = ui.available_height() < 280.0_f32;
        let mut navigated = false;
        let mut clear_filter = false;

        let search_box = |ui: &mut Ui, filter: &mut String, clear: &mut bool| -> bool {
            let has_text = !filter.is_empty();
            let mut changed = false;
            egui::Frame::new()
                .fill(palette.field)
                .stroke(Stroke::new(0.85_f32, palette.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(7, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        let (icon_rect, _) = ui.allocate_exact_size(
                            egui::vec2(13.0_f32, 13.0_f32),
                            egui::Sense::hover(),
                        );
                        theme::paint_icon(ui.painter(), icon_rect, Icon::Search, palette.muted);
                        let clear_reserve = if has_text { 22.0_f32 } else { 0.0_f32 };
                        let edit_w = (ui.available_width() - clear_reserve).max(40.0_f32);
                        let resp = ui
                            .add(
                                egui::TextEdit::singleline(filter)
                                    .frame(false)
                                    .hint_text("Search artifacts or disc:/type:…")
                                    .desired_width(edit_w),
                            )
                            .on_hover_text(search_tooltip.as_str());
                        changed = resp.changed();
                        if has_text {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×")
                                            .monospace()
                                            .size(12.0_f32)
                                            .color(palette.muted),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Clear search filter")
                                .clicked()
                            {
                                *clear = true;
                            }
                        }
                    });
                });
            changed
        };

        let edited = if short_height {
            ui.horizontal(|ui| {
                ui.menu_button("Filters", |ui| {
                    ui.set_min_width(220.0_f32);
                    ui.set_max_width(270.0_f32);
                    self.library_filters(
                        ui,
                        initial_summary.current_count,
                        initial_summary.retired_count,
                    );
                    let menu_summary = self.scope_summary();
                    if !menu_summary.disciplines.is_empty() || !menu_summary.format_tags.is_empty() {
                        ui.separator();
                        ui.small("Discipline & format filters");
                        navigated |= self.discipline_filter_ribbon(ui, &menu_summary);
                    }
                });
                search_box(ui, &mut self.asset_filter, &mut clear_filter)
            })
            .inner
        } else {
            let edited = search_box(ui, &mut self.asset_filter, &mut clear_filter);
            ui.add_space(3.0_f32);
            self.library_filters(
                ui,
                initial_summary.current_count,
                initial_summary.retired_count,
            );
            edited
        };

        if clear_filter {
            self.asset_filter.clear();
            navigated = true;
            clear_filter = false;
        }
        let scope_changed = before
            != (
                self.retired_assets,
                self.asset_owner.clone(),
                self.asset_work.clone(),
            );
        if scope_changed {
            self.artifact_folders.directory.clear();
        }
        let summary = if scope_changed || edited || navigated {
            self.scope_summary()
        } else {
            initial_summary
        };
        if !short_height && (!summary.disciplines.is_empty() || !summary.format_tags.is_empty()) {
            ui.add_space(3.0_f32);
            navigated |= self.discipline_filter_ribbon(ui, &summary);
        }

        let query = self.asset_filter.trim().to_lowercase();
        let search = !query.is_empty();
        let active_disc = parse_discipline_filter(&query);
        let format_tag = parse_format_tag(&query);

        ui.add_space(3.0_f32);
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(0.85_f32, palette.hairline),
        );
        ui.add_space(4.0_f32);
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
            let matches_query = if let Some(disc) = active_disc {
                Discipline::from_path(path) == disc
            } else if let Some(tag) = format_tag {
                matches_format_tag(path, tag)
            } else {
                !search
                    || path.to_lowercase().contains(&query)
                    || b["cues"].to_string().to_lowercase().contains(&query)
                    || matches_format_tag(path, &query)
                    || Discipline::from_path(path)
                        .label(summary.has_3d_cad, summary.has_pcb_cam)
                        .to_ascii_lowercase()
                        .contains(&query)
            };
            if scope
                && (self.asset_owner.is_empty() || b["owner"] == self.asset_owner)
                && (self.asset_work.is_empty() || b["work"] == self.asset_work)
                && matches_query
            {
                paths.push((i, path));
            }
        }

        // Collect real per-folder discipline dots and top extension tallies in one O(N) pass
        let mut folder_discs: BTreeMap<String, BTreeSet<Discipline>> = BTreeMap::new();
        let mut ext_counts: BTreeMap<String, (usize, Color32)> = BTreeMap::new();
        let mut total_bytes: u64 = 0;
        let prefix = if self.artifact_folders.directory.is_empty() {
            String::new()
        } else {
            format!("{}/", self.artifact_folders.directory)
        };
        for &(idx, p) in &paths {
            let in_dir = search || prefix.is_empty() || p.starts_with(&prefix);
            if in_dir {
                let (code, col, _) = specimen_ext_badge(p);
                ext_counts.entry(code).or_insert((0, col)).0 += 1;
                total_bytes = total_bytes
                    .saturating_add(self.snapshot.assets[idx]["size"].as_u64().unwrap_or(0));
            }
            if !search {
                let rel = if prefix.is_empty() {
                    Some(p)
                } else {
                    p.strip_prefix(&prefix)
                };
                if let Some(rest) = rel {
                    if let Some((first_folder, _)) = rest.split_once('/') {
                        folder_discs
                            .entry(first_folder.to_owned())
                            .or_default()
                            .insert(Discipline::from_path(p));
                    }
                }
            }
        }
        let mut ext_summary: Vec<(String, usize, Color32)> = ext_counts
            .into_iter()
            .map(|(code, (n, col))| (code, n, col))
            .collect();
        ext_summary.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let total = paths.len();
        let rows = library_folders::entries(
            (!search).then_some(&self.artifact_folders.directory[..]),
            paths,
        );
        let folders = rows
            .iter()
            .filter(|r| matches!(r, Entry::Folder { .. }))
            .count();

        // Compact status & borderless file-kind / extension summary strip (0px extra chrome)
        let ext_hover = if ext_summary.is_empty() {
            String::new()
        } else {
            let scope_heading = if search {
                "Matching file kinds"
            } else if !self.artifact_folders.directory.is_empty() {
                "File kinds in this folder"
            } else {
                "Retained file kinds"
            };
            let breakdown = ext_summary
                .iter()
                .map(|(code, n, _)| format!("{code} × {n}"))
                .collect::<Vec<_>>()
                .join(" · ");
            if total_bytes > 0 {
                format!(
                    "{scope_heading}:\n{breakdown}\nTotal retained size: {}",
                    size(total_bytes)
                )
            } else {
                format!("{scope_heading}:\n{breakdown}")
            }
        };
        if search {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Clear")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        clear_filter = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        if let Some(disc) = active_disc {
                            let label = disc.label(summary.has_3d_cad, summary.has_pcb_cam);
                            let ink = palette.ink(disc.color());
                            paint_micro_pill(
                                ui,
                                label,
                                ink,
                                ink.gamma_multiply(if dark { 0.16_f32 } else { 0.11_f32 }),
                                ink.gamma_multiply(0.45_f32),
                            );
                        } else if let Some(tag) = format_tag {
                            let (canonical, col) = format_tag_pill(tag);
                            theme::badge(ui, canonical, col);
                        }
                        let count_resp = ui.add(
                            egui::Label::new(
                                RichText::new(counted(
                                    total as u64,
                                    "matching file",
                                    "matching files",
                                ))
                                .monospace()
                                .size(10.5_f32)
                                .color(palette.muted),
                            )
                            .truncate(),
                        );
                        if !ext_hover.is_empty() {
                            count_resp.on_hover_text(&ext_hover);
                        }
                        let redundant_single_tag = format_tag.is_some() && ext_summary.len() <= 1;
                        if !redundant_single_tag
                            && !ext_summary.is_empty()
                            && ui.available_width() >= 76.0_f32
                        {
                            let shown_n = if ui.available_width() >= 148.0_f32 { 3 } else { 2 };
                            let ext_job = build_ext_summary_job(&ext_summary, shown_n, palette);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add(egui::Label::new(ext_job).truncate())
                                        .on_hover_text(&ext_hover);
                                },
                            );
                        }
                    });
                });
            });
        } else {
            let files_here = rows.len() - folders;
            let count_text = match (folders, files_here) {
                (0, f) => counted(f as u64, "file", "files"),
                (d, 0) => counted(d as u64, "folder", "folders"),
                (d, f) => format!(
                    "{} · {}",
                    counted(d as u64, "folder", "folders"),
                    counted(f as u64, "file", "files")
                ),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let left_resp = ui.label(
                    RichText::new(count_text)
                        .monospace()
                        .size(10.5_f32)
                        .color(palette.muted),
                );
                if !ext_hover.is_empty() {
                    left_resp.on_hover_text(&ext_hover);
                }
                if !ext_summary.is_empty() && ui.available_width() >= 76.0_f32 {
                    let shown_n = if ui.available_width() >= 150.0_f32 { 3 } else { 2 };
                    let ext_job = build_ext_summary_job(&ext_summary, shown_n, palette);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(ext_job).truncate())
                            .on_hover_text(&ext_hover);
                    });
                }
            });
        }

        ui.add_space(3.0_f32);
        let mut open_directory: Option<String> = None;
        let mut reset_scope = false;
        let mut show_current = false;
        let mut go_root = false;

        if self.snapshot.status.is_null() || (self.polling && self.snapshot.assets.is_empty()) {
            // Refined specimen loading state
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(0.85_f32, palette.hairline))
                .inner_margin(egui::Margin::symmetric(12, 14))
                .corner_radius(7)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.label(
                                RichText::new("Indexing retained artifacts…")
                                    .strong()
                                    .size(12.5_f32)
                                    .color(palette.text),
                            );
                            ui.label(
                                RichText::new("Reading versions, paths, and authorship.")
                                    .size(11.0_f32)
                                    .color(palette.muted),
                            );
                        });
                    });
                });
        } else if rows.is_empty() {
            // Zero-clutter empty-state guidance with contextual 1-click recovery
            let has_scope_filter =
                !self.asset_owner.is_empty() || !self.asset_work.is_empty();
            let in_subfolder = !search && !self.artifact_folders.directory.is_empty();
            let (empty_title, empty_detail) = if search {
                (
                    "No matching artifacts",
                    if summary.total_in_scope > 0 {
                        format!(
                            "Clear search or switch discipline to browse {} in scope.",
                            counted(summary.total_in_scope as u64, "file", "files")
                        )
                    } else {
                        "No files match under the selected persona or activity scope.".to_owned()
                    },
                )
            } else if self.retired_assets {
                (
                    "No retired artifacts",
                    "No files have been retired under the current scope.".to_owned(),
                )
            } else if has_scope_filter {
                (
                    "No files in this scope",
                    "Widen the persona or activity filter above to inspect other artifacts."
                        .to_owned(),
                )
            } else if in_subfolder {
                (
                    "Empty folder",
                    "No retained files remain in this folder.".to_owned(),
                )
            } else {
                (
                    "No retained artifacts yet",
                    "Files created, imported, or delivered by personas appear here automatically."
                        .to_owned(),
                )
            };
            let frame_resp = egui::Frame::new()
                .fill(palette.field)
                .stroke(Stroke::new(0.75_f32, palette.hairline))
                .inner_margin(egui::Margin::symmetric(12, 12))
                .corner_radius(7)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        let (badge_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(24.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(badge_rect, 6, palette.plinth);
                        ui.painter().rect_stroke(
                            badge_rect,
                            6,
                            Stroke::new(0.75_f32, palette.hairline),
                            egui::StrokeKind::Inside,
                        );
                        theme::paint_icon(
                            ui.painter(),
                            badge_rect.shrink(5.5_f32),
                            if search {
                                Icon::Search
                            } else if in_subfolder {
                                Icon::Folder
                            } else {
                                Icon::Files
                            },
                            palette.muted,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.label(
                                RichText::new(empty_title)
                                    .strong()
                                    .size(12.5_f32)
                                    .color(palette.text),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(empty_detail)
                                        .size(11.0_f32)
                                        .color(palette.muted),
                                )
                                .wrap(),
                            );
                        });
                    });
                    if search || has_scope_filter || self.retired_assets || in_subfolder {
                        ui.add_space(7.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if search
                                && ui
                                    .small_button("Clear search")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                clear_filter = true;
                            }
                            if has_scope_filter
                                && ui
                                    .small_button("Reset scope")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                reset_scope = true;
                            }
                            if in_subfolder
                                && ui
                                    .small_button("Library root")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                go_root = true;
                            }
                            if self.retired_assets
                                && summary.current_count > 0
                                && ui
                                    .small_button(format!(
                                        "Show current ({})",
                                        summary.current_count
                                    ))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                show_current = true;
                            }
                        });
                    }
                })
                .response;
            design::specimen_card_chrome(
                ui.painter(),
                frame_resp.rect,
                7.0_f32,
                None,
                palette,
                dark,
            );
        } else {
            let show_work = self.home_index.activities.len() > 1 && self.asset_work.is_empty();
            let three_lines = search || show_work;
            let body_h = ui.text_style_height(&egui::TextStyle::Body).max(18.0_f32);
            let small_h = ui.text_style_height(&egui::TextStyle::Small).max(15.0_f32);
            let sub_h = if three_lines { small_h + 3.0_f32 } else { 0.0_f32 };
            let desired_card_h =
                2.0_f32 * f32::from(CARD_PADDING_V) + body_h + 3.0_f32 + sub_h + 19.0_f32.max(small_h);
            // Honor shared compact row cadence floor while staying crisp and dense
            let shared_floor = self.compact_artifact_height(ui, three_lines) * 0.72_f32;
            let row_stride = (desired_card_h + CARD_GAP).max(shared_floor);
            let card_height = (row_stride - CARD_GAP).max(46.0_f32);

            let scroll = egui::Id::new((
                "library-folder-rows",
                &self.artifact_folders.directory,
                &query,
                self.retired_assets,
                &self.asset_owner,
                &self.asset_work,
            ));
            let scroll_max_h = (ui.available_height() - 6.0_f32).max(40.0_f32);
            egui::ScrollArea::vertical()
                .id_salt(scroll)
                .max_height(scroll_max_h)
                .auto_shrink([false, false])
                .show_rows(ui, row_stride, rows.len(), |ui, range| {
                    ui.spacing_mut().item_spacing.y = 0.0_f32;
                    for i in range {
                        match &rows[i] {
                            Entry::Folder { name, files } => {
                                let mut discs: Vec<Discipline> = folder_discs
                                    .get(name.as_str())
                                    .map(|set| set.iter().copied().collect())
                                    .unwrap_or_default();
                                discs.sort_by_key(|d| d.rank());
                                ui.push_id(("folder", name), |ui| {
                                    if let Some(dir) = self.folder_row(
                                        ui,
                                        name,
                                        *files,
                                        &discs,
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
                                    self.specimen_file_row(
                                        ui,
                                        &asset,
                                        card_height,
                                        three_lines,
                                        show_work,
                                    );
                                });
                                ui.add_space(CARD_GAP);
                            }
                        }
                    }
                    ui.add_space(10.0_f32);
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
        if reset_scope {
            self.asset_filter.clear();
            self.asset_owner.clear();
            self.asset_work.clear();
            self.artifact_folders.directory.clear();
            navigated = true;
        }
        if go_root {
            self.artifact_folders.directory.clear();
            navigated = true;
        }
        if show_current {
            self.retired_assets = false;
            self.artifact_folders.directory.clear();
            navigated = true;
        }
        if navigated || edited || scope_changed {
            self.clear_file_preview();
        }
    }
}

fn paint_micro_pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
    border: Color32,
) {
    let galley = egui::WidgetText::from(
        RichText::new(text)
            .monospace()
            .strong()
            .size(9.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(4.5_f32, 1.5_f32);
    let size = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect(rect, 4, bg, Stroke::new(0.75_f32, border), egui::StrokeKind::Inside);
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
}

fn build_ext_summary_job(
    ext_summary: &[(String, usize, Color32)],
    max_items: usize,
    palette: theme::Palette,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for (idx, (code, n, col)) in ext_summary.iter().take(max_items).enumerate() {
        if idx > 0 {
            job.append(
                " · ",
                0.0_f32,
                egui::TextFormat::simple(FontId::monospace(9.5_f32), palette.muted),
            );
        }
        job.append(
            code,
            0.0_f32,
            egui::TextFormat::simple(FontId::monospace(9.5_f32), palette.ink(*col)),
        );
        job.append(
            &format!(" {n}"),
            0.0_f32,
            egui::TextFormat::simple(FontId::monospace(9.5_f32), palette.muted),
        );
    }
    if ext_summary.len() > max_items {
        job.append(
            &format!(" +{}", ext_summary.len() - max_items),
            0.0_f32,
            egui::TextFormat::simple(FontId::monospace(9.5_f32), palette.muted),
        );
    }
    job
}

fn paint_human_crest(ui: &mut Ui, size: f32, palette: theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 5, palette.plinth);
    ui.painter().rect_stroke(
        rect,
        5,
        Stroke::new(0.75_f32, palette.border),
        egui::StrokeKind::Inside,
    );
    theme::paint_icon(
        ui.painter(),
        rect.shrink(3.5_f32),
        Icon::People,
        palette.muted,
    );
}

fn path_ext_lower(path: &str) -> String {
    let filename = path.rsplit('/').next().unwrap_or(path);
    filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_gerber_ext(ext: &str) -> bool {
    matches!(
        ext,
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
    ) || ecosystem::is_numbered_gerber_ext(ext)
}

fn is_pcb_cam_ext(ext: &str) -> bool {
    matches!(
        ext,
        "kicad_pcb"
            | "kicad_mod"
            | "kicad_pro"
            | "kicad_prl"
            | "pcb"
            | "brd"
            | "dsn"
            | "ses"
            | "drl"
            | "xln"
            | "pos"
            | "cpl"
            | "ipc"
            | "gcode"
            | "nc"
            | "tap"
    )
}

fn is_3d_cad_ext(ext: &str) -> bool {
    matches!(
        ext,
        "stl" | "scad" | "obj" | "step" | "stp" | "dxf" | "iges" | "igs" | "glb" | "gltf"
            | "blend" | "fcstd"
    )
}

fn is_schematic_ext(ext: &str) -> bool {
    matches!(
        ext,
        "kicad_sch" | "kicad_sym" | "kicad_wks" | "sch" | "cir" | "spice" | "sp" | "net" | "asc"
            | "vcd"
    )
}

fn is_data_ext(ext: &str) -> bool {
    matches!(
        ext,
        "csv"
            | "tsv"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "xlsx"
            | "xls"
            | "xlsm"
            | "xlsb"
            | "ods"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "h5"
            | "hdf5"
            | "hdf"
            | "parquet"
    )
}

fn is_media_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "svg"
            | "webp"
            | "gif"
            | "bmp"
            | "tiff"
            | "tif"
            | "ico"
            | "qoi"
            | "tga"
            | "hdr"
            | "avif"
            | "exr"
            | "psd"
            | "wav"
            | "mp3"
            | "ogg"
            | "flac"
            | "m4a"
            | "aac"
            | "mp4"
            | "mov"
            | "webm"
            | "avi"
            | "mkv"
            | "mid"
            | "midi"
    )
}

fn is_doc_ext(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "markdown" | "txt" | "rst" | "pdf" | "html" | "htm" | "rtf" | "doc" | "docx"
            | "odt" | "epub" | "tex" | "log"
    )
}

fn is_code_ext(ext: &str) -> bool {
    matches!(
        ext,
        "py" | "rs"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "c"
            | "cc"
            | "cpp"
            | "cxx"
            | "h"
            | "hh"
            | "hpp"
            | "go"
            | "java"
            | "kt"
            | "rb"
            | "lua"
            | "pl"
            | "awk"
            | "sql"
            | "cmake"
            | "mk"
            | "s"
            | "asm"
            | "ld"
            | "wasm"
            | "wat"
            | "v"
            | "sv"
            | "vhd"
            | "vhdl"
            | "css"
            | "scss"
            | "ini"
            | "cfg"
            | "conf"
    )
}

fn is_archive_ext(ext: &str) -> bool {
    matches!(
        ext,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst"
    )
}

fn specimen_ext_badge(path: &str) -> (String, Color32, &'static str) {
    let ext = path_ext_lower(path);
    if is_gerber_ext(&ext) {
        let code = if ext.len() <= 4 && !ext.is_empty() {
            ext.to_ascii_uppercase()
        } else {
            "GBR".to_owned()
        };
        return (code, GERBER_COLOR, "Gerber PCB layer");
    }
    match ext.as_str() {
        "kicad_pcb" => ("PCB".to_owned(), EDA_COLOR, "KiCad PCB layout"),
        "kicad_sch" => ("SCH".to_owned(), EDA_COLOR, "KiCad schematic"),
        "kicad_pro" | "kicad_prl" => ("KPRO".to_owned(), EDA_COLOR, "KiCad project"),
        "kicad_sym" => ("SYM".to_owned(), EDA_COLOR, "KiCad symbol library"),
        "kicad_mod" => ("MOD".to_owned(), EDA_COLOR, "KiCad footprint"),
        "kicad_wks" => ("WKS".to_owned(), EDA_COLOR, "KiCad worksheet"),
        "spice" | "cir" | "sp" => ("SPIC".to_owned(), EDA_COLOR, "SPICE netlist"),
        "drl" | "xln" | "pos" | "cpl" | "ipc" => (ext.to_ascii_uppercase(), CAM_COLOR, "CAM output"),
        "markdown" => ("MD".to_owned(), TEAL, "Markdown document"),
        "sqlite3" | "sqlite" => ("SQL".to_owned(), PURPLE, "SQLite database"),
        "parquet" => ("PARQ".to_owned(), PURPLE, "Parquet dataset"),
        "gcode" => ("GCOD".to_owned(), CAM_COLOR, "CNC toolpath"),
        "blend" => ("BLND".to_owned(), theme::GREEN, "Blender scene"),
        "fcstd" => ("FCAD".to_owned(), theme::GREEN, "FreeCAD model"),
        _ => {
            let (tag, col) = ecosystem::format_pill(path);
            let disc = Discipline::from_path(path);
            let badge = if !ext.is_empty() && ext.len() <= 4 {
                ext.to_ascii_uppercase()
            } else {
                tag.to_owned()
            };
            let color = if col == OTHER_COLOR { disc.color() } else { col };
            let desc = match disc {
                Discipline::CadPcb => "CAD / PCB artifact",
                Discipline::Schematics => "Schematic / netlist",
                Discipline::Data => "Structured data",
                Discipline::Media => "Image / media",
                Discipline::Docs => "Document",
                Discipline::Code => "Source code / script",
                Discipline::Packages => "Archive package",
                Discipline::Other => "Retained file",
            };
            (badge, color, desc)
        }
    }
}

fn format_search_tooltip(summary: &ScopeSummary) -> String {
    let examples: Vec<String> = summary
        .disciplines
        .iter()
        .filter(|(_, count, _, _)| *count > 0)
        .take(3)
        .map(|(d, _, _, _)| format!("disc:{}", d.key()))
        .collect();
    let sample = if examples.is_empty() {
        "disc:docs, disc:data, type:CODE".to_owned()
    } else {
        examples.join(", ")
    };
    format!(
        "Search across folders by path, filename, discipline/format ({sample}) or discovery cue"
    )
}

fn parse_discipline_filter(filter: &str) -> Option<Discipline> {
    let trimmed = filter.trim();
    let prefix = trimmed.get(..5)?;
    if !prefix.eq_ignore_ascii_case("disc:") {
        return None;
    }
    Discipline::from_key(&trimmed[5..])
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
    is_gerber_ext(&path_ext_lower(path))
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
        "CAM" => format!("Show {files} · CAM manufacturing (Gerber & drill)"),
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
