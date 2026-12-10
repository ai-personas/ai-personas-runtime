//! The ZIP is itself an issued file. Read its directory without unpacking or
//! silently rebuilding the upload a recipient will save.
use super::*;
use ai_personas::neural::issued_zip::directory;
use crate::desktop::renderers::probe_path;
use std::io::{self, Read, Write};

const MAX_ARCHIVE_LIST_ENTRIES: usize = 100_000;

#[derive(Clone)]
pub(in crate::desktop::neural) struct Member {
    pub index: usize,
    pub path: String,
    bytes: u64,
    pub(super) crc: u32,
    pub(super) kind: Kind,
}

impl Member {
    pub fn key(&self, parent: &str) -> String {
        format!("{parent}#zip-entry-{}", self.index)
    }

    pub fn contents(&self, bytes: &[u8]) -> ai_personas::neural::Result<Vec<u8>> {
        if self.bytes > HEX_READ_LIMIT {
            return Err(ai_personas::neural::failure(
                "This member exceeds the inline preview size limit.",
            ));
        }
        let mut result = Vec::new();
        self.copy_to(bytes, &mut result)?;
        Ok(result)
    }

    /// Export streams to an unpublished file, independent of preview limits.
    pub fn copy_to(
        &self,
        bytes: &[u8],
        output: &mut impl Write,
    ) -> ai_personas::neural::Result<()> {
        let mut zip = directory(bytes)?;
        let mut entry = zip.by_index(self.index)?;
        if entry.name() != self.path
            || entry.size() != self.bytes
            || entry.crc32() != self.crc
            || !entry.is_file()
            || !matches!(entry.unix_mode().unwrap_or(0) & 0o170000, 0 | 0o100000)
        {
            return Err(ai_personas::neural::failure(
                "The ZIP entry differs from the selected member.",
            ));
        }
        let copied = io::copy(&mut (&mut entry).take(self.bytes), output)?;
        // Reading once past the expected end also runs the ZIP CRC check.
        if copied != self.bytes || entry.read(&mut [0])? != 0 {
            return Err(ai_personas::neural::failure(
                "The ZIP member size does not match its directory entry.",
            ));
        }
        Ok(())
    }
}

enum ListingItem {
    Regular(Member),
    NonRegular {
        index: usize,
        path: String,
        bytes: u64,
        kind_label: &'static str,
    },
}

impl ListingItem {
    fn path(&self) -> &str {
        match self {
            Self::Regular(m) => &m.path,
            Self::NonRegular { path, .. } => path,
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            Self::Regular(m) => m.bytes,
            Self::NonRegular { bytes, .. } => *bytes,
        }
    }
}

#[derive(Clone, Copy)]
struct RegularMeta {
    pill_label: &'static str,
    pill_color: Color32,
    format_desc: &'static str,
}

pub(super) struct Listing {
    entries: Vec<ListingItem>,
    lower_paths: Vec<String>,
    regular_meta: Vec<Option<RegularMeta>>,
    has_cam: bool,
    total_bytes: u64,
    max_bytes: u64,
    summary_label: String,
    query: String,
    folders: crate::desktop::folder_nav::Folders,
    cached_raw_query: String,
    cached_needle: String,
    cached_dir: String,
    cached_rows: Vec<ai_personas::library_folders::Entry>,
    cache_valid: bool,
}

impl Listing {
    pub(super) fn read(bytes: &[u8]) -> ai_personas::neural::Result<Self> {
        let mut zip = directory(bytes)?;
        let entry_count = zip.len();
        if entry_count > MAX_ARCHIVE_LIST_ENTRIES {
            return Err(ai_personas::neural::failure(format!(
                "Archive has {entry_count} entries, exceeding the {MAX_ARCHIVE_LIST_ENTRIES} entry safety cap."
            )));
        }
        let mut entries = Vec::new();
        for index in 0..entry_count {
            let member = zip.by_index_raw(index)?;
            if member.is_dir() {
                continue;
            }
            let mode = member.unix_mode().unwrap_or(0) & 0o170000;
            if !member.is_file() || !matches!(mode, 0 | 0o100000) {
                let kind_label = match mode {
                    0o120000 => "SYMLINK",
                    0o010000 => "FIFO",
                    0o020000 => "CHAR DEV",
                    0o060000 => "BLOCK DEV",
                    0o140000 => "SOCKET",
                    _ => "SPECIAL",
                };
                entries.push(ListingItem::NonRegular {
                    index,
                    path: member.name().into(),
                    bytes: member.size(),
                    kind_label,
                });
            } else {
                entries.push(ListingItem::Regular(Member {
                    index,
                    path: member.name().into(),
                    bytes: member.size(),
                    crc: member.crc32(),
                    kind: Format::identify(member.name(), "").kind,
                }));
            }
        }
        let has_cam = entries.iter().any(|e| {
            matches!(e, ListingItem::Regular(m) if matches!(m.kind, Kind::Cam(_)))
        });
        let lower_paths: Vec<String> = entries.iter().map(|e| e.path().to_lowercase()).collect();
        let regular_meta: Vec<Option<RegularMeta>> = entries
            .iter()
            .map(|e| match e {
                ListingItem::Regular(member) => {
                    let probed = probe_path(&member.path, None);
                    let fallback = super::super::classify_artifact(&member.path);
                    let (pill_label, pill_color, format_desc) = if probed.tag != "FILE" {
                        (probed.tag, probed.color, probed.display_name)
                    } else {
                        (fallback.label, fallback.color, fallback.label)
                    };
                    Some(RegularMeta {
                        pill_label,
                        pill_color,
                        format_desc,
                    })
                }
                ListingItem::NonRegular { .. } => None,
            })
            .collect();
        let regular_count = entries
            .iter()
            .filter(|e| matches!(e, ListingItem::Regular(_)))
            .count();
        let non_regular_count = entries.len().saturating_sub(regular_count);
        let total_bytes: u64 = entries.iter().map(ListingItem::bytes).sum();
        let max_bytes: u64 = entries
            .iter()
            .map(ListingItem::bytes)
            .max()
            .unwrap_or(1)
            .max(1);
        let mut summary_label = if total_bytes > 0 {
            format!(
                "{} · {}",
                counted(entries.len() as u64, "entry", "entries"),
                size(total_bytes)
            )
        } else {
            counted(entries.len() as u64, "entry", "entries")
        };
        if non_regular_count > 0 {
            summary_label.push_str(&format!(" · {non_regular_count} non-regular"));
        }
        Ok(Self {
            entries,
            lower_paths,
            regular_meta,
            has_cam,
            total_bytes,
            max_bytes,
            summary_label,
            query: String::new(),
            folders: Default::default(),
            cached_raw_query: String::new(),
            cached_needle: String::new(),
            cached_dir: String::new(),
            cached_rows: Vec::new(),
            cache_valid: false,
        })
    }

    pub(super) fn has_cam(&self) -> bool {
        self.has_cam
    }

    pub(super) fn show(&mut self, ui: &mut Ui, stage_height: Option<f32>) -> Option<Member> {
        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let mut selected = None;
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(0.0_f32));
                ui.horizontal(|ui| {
                    design::quiet_section_label(ui, "Inside this archive");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(&self.summary_label)
                                .monospace()
                                .size(11.5_f32)
                                .color(palette.muted_subtle()),
                        );
                    });
                });
                ui.add_space(4.0_f32);
                design::search_field(ui, &mut self.query, "Find a member…", "zip-archive-search");
                ui.add_space(4.0_f32);
                use ai_personas::library_folders::{self, Entry};
                let query_changed = !self.cache_valid || self.query != self.cached_raw_query;
                if query_changed {
                    self.cached_raw_query.clone_from(&self.query);
                    self.cached_needle = self.query.trim().to_lowercase();
                }
                self.folders
                    .location(ui, "Package folders", !self.cached_needle.is_empty());
                if query_changed || self.folders.directory != self.cached_dir {
                    self.cached_dir.clone_from(&self.folders.directory);
                    let needle = self.cached_needle.as_str();
                    self.cached_rows = library_folders::entries(
                        needle.is_empty().then_some(&self.folders.directory),
                        self.entries
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| {
                                needle.is_empty() || self.lower_paths[*i].contains(needle)
                            })
                            .map(|(i, m)| (i, m.path())),
                    );
                    self.cache_valid = true;
                }
                let found = self.cached_rows.len();
                if found > 0 {
                    ui.add_space(3.0_f32);
                }
                let list_max_h = stage_height
                    .map(|h| (h - 92.0_f32).clamp(200.0_f32, 920.0_f32))
                    .unwrap_or(380.0_f32);
                let Self {
                    entries,
                    regular_meta,
                    folders,
                    cached_needle,
                    cached_rows,
                    total_bytes,
                    max_bytes,
                    ..
                } = self;
                let total_bytes = *total_bytes;
                let max_bytes = *max_bytes;
                let searching = !cached_needle.is_empty();
                let row_h = if searching { 48.0_f32 } else { 34.0_f32 };
                egui::ScrollArea::vertical()
                    .id_salt(("zip-archive-members", entries.len()))
                    .max_height(list_max_h)
                    .auto_shrink([false, true])
                    .show_rows(ui, row_h, cached_rows.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        let end = row_range.end.min(cached_rows.len());
                        let start = row_range.start.min(end);
                        let row_w_full = ui.available_width().max(1.0_f32);
                        for (offset, row) in cached_rows[start..end].iter().enumerate() {
                            let row_idx = start + offset;
                            let slot_resp = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(row_w_full, row_h),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(row_w_full);
                                        ui.set_min_height(row_h);
                                        ui.set_max_height(row_h);
                                        match row {
                                            Entry::Folder { name, files } => {
                                                let pad_top = ((row_h - 30.0_f32) * 0.5_f32).max(0.0_f32);
                                                if pad_top > 0.0_f32 {
                                                    ui.add_space(pad_top);
                                                }
                                                folders.open_button(ui, name, *files);
                                            }
                                            Entry::File(i) => match &entries[*i] {
                                                ListingItem::Regular(member) => {
                                                    let (parent, basename) =
                                                        library_folders::split(&member.path);
                                                    let meta = regular_meta[*i].unwrap_or(RegularMeta {
                                                        pill_label: "FILE",
                                                        pill_color: Color32::from_rgb(160, 166, 172),
                                                        format_desc: "FILE",
                                                    });
                                                    let (pill_label, pill_color, format_desc) = (
                                                        meta.pill_label,
                                                        meta.pill_color,
                                                        meta.format_desc,
                                                    );
                                                    let tag_ink = palette.ink(pill_color);
                                                    let pct_of_archive = if total_bytes > 0 {
                                                        ((member.bytes as f64 / total_bytes as f64)
                                                            * 100.0_f64)
                                                            .round()
                                                            as u64
                                                    } else {
                                                        0
                                                    };
                                                    let rel_frac = (member.bytes as f32
                                                        / max_bytes as f32)
                                                        .clamp(0.0_f32, 1.0_f32);
                                                    ui.push_id(("zip-row", member.index), |ui| {
                                                        let bg_slot =
                                                            ui.painter().add(egui::Shape::Noop);
                                                        let inner_resp = egui::Frame::NONE
                                                            .inner_margin(egui::Margin {
                                                                left: 8,
                                                                right: 8,
                                                                top: 5,
                                                                bottom: 5,
                                                            })
                                                            .show(ui, |ui| {
                                                                let row_w = ui
                                                                    .available_width()
                                                                    .max(0.0_f32);
                                                                ui.set_width(row_w);
                                                                let show_bar = row_w >= 260.0_f32;
                                                                ui.horizontal(|ui| {
                                                                    ui.set_height(22.0_f32);
                                                                    ui.spacing_mut().item_spacing.x =
                                                                        7.0_f32;
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(
                                                                            egui::Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.add(
                                                                                egui::Label::new(
                                                                                    RichText::new(size(
                                                                                        member.bytes,
                                                                                    ))
                                                                                    .monospace()
                                                                                    .size(11.5_f32)
                                                                                    .color(
                                                                                        palette
                                                                                            .muted_subtle(),
                                                                                    ),
                                                                                )
                                                                                .truncate()
                                                                                .selectable(false),
                                                                            );
                                                                            if show_bar {
                                                                                if pct_of_archive >= 5 {
                                                                                    ui.add(
                                                                                        egui::Label::new(
                                                                                            RichText::new(
                                                                                                format!(
                                                                                                    "{pct_of_archive}%"
                                                                                                ),
                                                                                            )
                                                                                            .monospace()
                                                                                            .size(10.5_f32)
                                                                                            .color(
                                                                                                palette
                                                                                                    .muted_subtle(),
                                                                                            ),
                                                                                        )
                                                                                        .selectable(false),
                                                                                    );
                                                                                }
                                                                                let bar_w = 54.0_f32;
                                                                                let bar_h = 6.0_f32;
                                                                                let (bar_r, _) = ui
                                                                                    .allocate_exact_size(
                                                                                        egui::vec2(
                                                                                            bar_w,
                                                                                            bar_h,
                                                                                        ),
                                                                                        egui::Sense::hover(),
                                                                                    );
                                                                                let bp = ui.painter();
                                                                                bp.rect_filled(
                                                                                    bar_r,
                                                                                    egui::CornerRadius::same(3),
                                                                                    palette
                                                                                        .border
                                                                                        .gamma_multiply(
                                                                                            0.35_f32,
                                                                                        ),
                                                                                );
                                                                                let fill_w =
                                                                                    if member.bytes > 0
                                                                                    {
                                                                                        (bar_w
                                                                                            * rel_frac)
                                                                                            .max(4.0_f32)
                                                                                    } else {
                                                                                        0.0_f32
                                                                                    };
                                                                                if fill_w > 0.0_f32 {
                                                                                    let fill_r = egui::Rect::from_min_size(
                                                                                        bar_r.min,
                                                                                        egui::vec2(
                                                                                            fill_w,
                                                                                            bar_h,
                                                                                        ),
                                                                                    );
                                                                                    bp.rect_filled(
                                                                                        fill_r,
                                                                                        egui::CornerRadius::same(3),
                                                                                        tag_ink.gamma_multiply(
                                                                                            if dark {
                                                                                                0.88_f32
                                                                                            } else {
                                                                                                0.80_f32
                                                                                            },
                                                                                        ),
                                                                                    );
                                                                                }
                                                                                bp.rect_stroke(
                                                                                    bar_r,
                                                                                    egui::CornerRadius::same(3),
                                                                                    Stroke::new(
                                                                                        0.7_f32,
                                                                                        palette
                                                                                            .border
                                                                                            .gamma_multiply(
                                                                                                0.55_f32,
                                                                                            ),
                                                                                    ),
                                                                                    egui::StrokeKind::Inside,
                                                                                );
                                                                            }
                                                                            ui.with_layout(
                                                                                egui::Layout::left_to_right(
                                                                                    egui::Align::Center,
                                                                                ),
                                                                                |ui| {
                                                                                    ui.spacing_mut()
                                                                                        .item_spacing
                                                                                        .x = 6.0_f32;
                                                                                    super::super::file_tag_pill(
                                                                                        ui,
                                                                                        pill_label,
                                                                                        pill_color,
                                                                                        "",
                                                                                    );
                                                                                    ui.add(
                                                                                        egui::Label::new(
                                                                                            design::mono_bold(
                                                                                                basename,
                                                                                                12.5_f32,
                                                                                            )
                                                                                            .color(
                                                                                                palette
                                                                                                    .text,
                                                                                            ),
                                                                                        )
                                                                                        .truncate()
                                                                                        .selectable(false),
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    );
                                                                });
                                                                if searching && !parent.is_empty() {
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(format!(
                                                                                "{parent}/"
                                                                            ))
                                                                            .monospace()
                                                                            .size(10.5_f32)
                                                                            .color(
                                                                                palette
                                                                                    .muted_subtle(),
                                                                            ),
                                                                        )
                                                                        .truncate()
                                                                        .selectable(false),
                                                                    );
                                                                }
                                                            })
                                                            .response;
                                                        let row_rect = inner_resp.rect;
                                                        let row_resp = ui
                                                            .interact(
                                                                row_rect,
                                                                ui.id().with("hit"),
                                                                egui::Sense::click(),
                                                            )
                                                            .on_hover_cursor(
                                                                egui::CursorIcon::PointingHand,
                                                            )
                                                            .on_hover_ui(|ui| {
                                                                ui.label(format!(
                                                                    "{}\n{} · {} ({} bytes, {pct_of_archive}% of archive)\nClick anywhere on this row to preview",
                                                                    member.path,
                                                                    format_desc,
                                                                    size(member.bytes),
                                                                    member.bytes
                                                                ));
                                                            });
                                                        row_resp.widget_info(|| {
                                                            egui::WidgetInfo::labeled(
                                                                egui::WidgetType::Button,
                                                                true,
                                                                &member.path,
                                                            )
                                                        });
                                                        let hovered = row_resp.hovered()
                                                            || row_resp.has_focus();
                                                        let fill = if hovered {
                                                            palette.hover
                                                        } else {
                                                            Color32::TRANSPARENT
                                                        };
                                                        let stroke = if row_resp.has_focus() {
                                                            Stroke::new(1.2_f32, palette.accent)
                                                        } else {
                                                            Stroke::NONE
                                                        };
                                                        if fill != Color32::TRANSPARENT
                                                            || stroke != Stroke::NONE
                                                        {
                                                            let corners =
                                                                egui::CornerRadius::same(5);
                                                            let mut shapes = Vec::with_capacity(2);
                                                            if fill != Color32::TRANSPARENT {
                                                                shapes.push(
                                                                    egui::epaint::RectShape::filled(
                                                                        row_rect, corners, fill,
                                                                    )
                                                                    .into(),
                                                                );
                                                            }
                                                            if stroke != Stroke::NONE {
                                                                shapes.push(
                                                                    egui::epaint::RectShape::stroke(
                                                                        row_rect,
                                                                        corners,
                                                                        stroke,
                                                                        egui::StrokeKind::Inside,
                                                                    )
                                                                    .into(),
                                                                );
                                                            }
                                                            ui.painter().set(
                                                                bg_slot,
                                                                egui::Shape::Vec(shapes),
                                                            );
                                                        }
                                                        if row_resp.clicked() {
                                                            selected = Some(member.clone());
                                                        }
                                                    });
                                                }
                                                ListingItem::NonRegular {
                                                    index,
                                                    path,
                                                    bytes,
                                                    kind_label,
                                                } => {
                                                    let (parent, basename) =
                                                        library_folders::split(path);
                                                    ui.push_id(("zip-nonreg", *index), |ui| {
                                                        let resp = egui::Frame::NONE
                                                            .inner_margin(egui::Margin {
                                                                left: 8,
                                                                right: 8,
                                                                top: 5,
                                                                bottom: 5,
                                                            })
                                                            .show(ui, |ui| {
                                                                ui.set_width(
                                                                    ui.available_width()
                                                                        .max(0.0_f32),
                                                                );
                                                                ui.horizontal(|ui| {
                                                                    ui.set_height(22.0_f32);
                                                                    ui.spacing_mut().item_spacing.x =
                                                                        6.0_f32;
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(
                                                                            egui::Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.label(
                                                                                design::italic(
                                                                                    "not previewable",
                                                                                    11.5_f32,
                                                                                )
                                                                                .color(
                                                                                    palette
                                                                                        .muted_subtle(),
                                                                                ),
                                                                            );
                                                                            ui.with_layout(
                                                                                egui::Layout::left_to_right(
                                                                                    egui::Align::Center,
                                                                                ),
                                                                                |ui| {
                                                                                    ui.spacing_mut()
                                                                                        .item_spacing
                                                                                        .x = 6.0_f32;
                                                                                    super::super::file_tag_pill(
                                                                                        ui,
                                                                                        kind_label,
                                                                                        theme::ACCENT,
                                                                                        "",
                                                                                    );
                                                                                    ui.add(
                                                                                        egui::Label::new(
                                                                                            RichText::new(
                                                                                                basename,
                                                                                            )
                                                                                            .monospace()
                                                                                            .size(12.5_f32)
                                                                                            .color(
                                                                                                palette
                                                                                                    .muted,
                                                                                            ),
                                                                                        )
                                                                                        .truncate()
                                                                                        .selectable(false),
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    );
                                                                });
                                                                if searching && !parent.is_empty() {
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(format!(
                                                                                "{parent}/"
                                                                            ))
                                                                            .monospace()
                                                                            .size(10.5_f32)
                                                                            .color(
                                                                                palette
                                                                                    .muted_subtle(),
                                                                            ),
                                                                        )
                                                                        .truncate()
                                                                        .selectable(false),
                                                                    );
                                                                }
                                                            })
                                                            .response;
                                                        resp.on_hover_ui(|ui| {
                                                            ui.label(format!(
                                                                "{path}\n{kind_label} entry ({} bytes)\nNon-regular archive entries cannot be previewed or exported inline for safety.",
                                                                bytes
                                                            ));
                                                        });
                                                    });
                                                }
                                            },
                                        }
                                    },
                                )
                                .response;
                            if row_idx > 0 {
                                let y = slot_resp.rect.top();
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(slot_resp.rect.left(), y),
                                        egui::pos2(slot_resp.rect.right(), y),
                                    ],
                                    Stroke::new(0.75_f32, palette.hairline),
                                );
                            }
                        }
                    });
                if found == 0 {
                    ui.add_space(4.0_f32);
                    ui.label(
                        RichText::new("No matching file entries.")
                            .size(theme::SMALL_TEXT)
                            .color(palette.muted_subtle()),
                    );
                }
            });
        selected
    }
}
