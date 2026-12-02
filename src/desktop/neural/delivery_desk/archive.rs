//! The ZIP is itself an issued file. Read its directory without unpacking or
//! silently rebuilding the upload a recipient will save.
use super::*;
use ai_personas::neural::issued_zip::directory;
use std::io::{self, Read, Write};

#[derive(Clone)]
pub(in crate::desktop::neural) struct Member {
    pub index: usize,
    pub path: String,
    bytes: u64,
    crc: u32,
    pub(super) kind: Kind,
}

impl Member {
    pub fn key(&self, parent: &str) -> String {
        format!("{parent}#zip-entry-{}", self.index)
    }

    pub fn contents(&self, bytes: &[u8]) -> ai_personas::neural::Result<Vec<u8>> {
        if self.bytes > SOURCE_LIMIT {
            return Err(ai_personas::neural::failure(
                "This member is too large for an inline preview.",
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

pub(super) struct Listing {
    entries: Vec<Member>,
    page: usize,
    query: String,
    folders: crate::desktop::folder_nav::Folders,
}

impl Listing {
    pub(super) fn read(bytes: &[u8]) -> ai_personas::neural::Result<Self> {
        let mut zip = directory(bytes)?;
        let mut entries = Vec::new();
        for index in 0..zip.len() {
            let member = zip.by_index_raw(index)?;
            if !member.is_dir() {
                if !member.is_file() || !matches!(member.unix_mode().unwrap_or(0) & 0o170000, 0 | 0o100000) {
                    return Err(ai_personas::neural::failure(format!("Not a regular ZIP member: {}", member.name())));
                }
                entries.push(Member {
                    index,
                    path: member.name().into(),
                    bytes: member.size(),
                    crc: member.crc32(),
                    kind: Format::identify(member.name(), "").kind,
                });
            }
        }
        Ok(Self {
            entries,
            page: 0,
            query: String::new(),
            folders: Default::default(),
        })
    }

    pub(super) fn show(&mut self, ui: &mut Ui, stage_height: Option<f32>) -> Option<Member> {
        let page_size: usize = if stage_height.is_some_and(|h| h >= 440.0_f32) {
            14
        } else {
            8
        };
        let palette = theme::palette(ui);
        let mut selected = None;
        egui::Frame::new()
            .fill(palette.canvas)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(0.0_f32));
                ui.horizontal(|ui| {
                    eyebrow(ui, "Inside this archive");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(counted(self.entries.len() as u64, "file", "files"))
                                .monospace()
                                .small()
                                .color(palette.muted),
                        );
                    });
                });
                ui.add_space(4.0_f32);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("Find a member…")
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    self.page = 0;
                }
                ui.add_space(4.0_f32);
                let needle = self.query.trim().to_lowercase();
                use ai_personas::library_folders::{self, Entry};
                if self
                    .folders
                    .location(ui, "Package folders", !needle.is_empty())
                {
                    self.page = 0;
                }
                let rows = library_folders::entries(
                    needle.is_empty().then_some(&self.folders.directory),
                    self.entries
                        .iter()
                        .enumerate()
                        .filter(|(_, m)| {
                            needle.is_empty() || m.path.to_lowercase().contains(&needle)
                        })
                        .map(|(i, m)| (i, m.path.as_str())),
                );
                let found = rows.len();
                self.page = self.page.min(found.saturating_sub(1) / page_size);
                let start = self.page * page_size;
                if found > 0 {
                    ui.add_space(3.0_f32);
                }
                let list_max_h = stage_height
                    .map(|h| (h - 118.0_f32).clamp(180.0_f32, 620.0_f32))
                    .unwrap_or(320.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt(("zip-archive-members", self.entries.len(), self.page))
                    .max_height(list_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for row in rows.into_iter().skip(start).take(page_size) {
                            match row {
                                Entry::Folder { name, files } => {
                                    if self.folders.open_button(ui, &name, files) {
                                        self.page = 0;
                                    }
                                    ui.add_space(3.0_f32);
                                }
                                Entry::File(i) => {
                                    let member = &self.entries[i];
                                    let (parent, basename) = library_folders::split(&member.path);
                                    let tag = super::super::classify_artifact(&member.path);
                                    ui.push_id(member.index, |ui| {
                                        egui::Frame::new()
                                            .fill(palette.panel)
                                            .stroke(Stroke::new(0.75_f32, palette.border))
                                            .corner_radius(5)
                                            .inner_margin(egui::Margin::symmetric(8, 4))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width().max(0.0_f32));
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(size(member.bytes))
                                                                        .monospace()
                                                                        .small()
                                                                        .color(palette.muted),
                                                                )
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(format!(
                                                                "{} bytes uncompressed in the issued ZIP",
                                                                member.bytes
                                                            ));
                                                            ui.with_layout(
                                                                egui::Layout::left_to_right(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.spacing_mut().item_spacing.x =
                                                                        6.0_f32;
                                                                    super::super::file_tag_pill(
                                                                        ui,
                                                                        tag.label,
                                                                        tag.color,
                                                                        "",
                                                                    );
                                                                    let link_color =
                                                                        ui.visuals().hyperlink_color;
                                                                    let resp = ui
                                                                        .add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    basename,
                                                                                )
                                                                                .monospace()
                                                                                .small()
                                                                                .color(link_color),
                                                                            )
                                                                            .truncate()
                                                                            .sense(
                                                                                egui::Sense::click(),
                                                                            ),
                                                                        )
                                                                        .on_hover_cursor(
                                                                            egui::CursorIcon::PointingHand,
                                                                        )
                                                                        .on_hover_text(&member.path);
                                                                    if resp.hovered()
                                                                        || resp.has_focus()
                                                                    {
                                                                        let y = resp.rect.bottom()
                                                                            - 1.0_f32;
                                                                        ui.painter().line_segment(
                                                                            [
                                                                                egui::pos2(
                                                                                    resp.rect
                                                                                        .left(),
                                                                                    y,
                                                                                ),
                                                                                egui::pos2(
                                                                                    resp.rect
                                                                                        .right(),
                                                                                    y,
                                                                                ),
                                                                            ],
                                                                            Stroke::new(
                                                                                1.0_f32,
                                                                                link_color,
                                                                            ),
                                                                        );
                                                                    }
                                                                    if resp.clicked() {
                                                                        selected =
                                                                            Some(member.clone());
                                                                    }
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                                if !needle.is_empty() && !parent.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!("{parent}/"))
                                                                .monospace()
                                                                .size(10.5_f32)
                                                                .color(palette.muted),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(&member.path);
                                                }
                                            });
                                    });
                                    ui.add_space(3.0_f32);
                                }
                            }
                        }
                    });
                if found == 0 {
                    ui.add_space(2.0_f32);
                    ui.weak("No matching file entries.");
                }
                if found > page_size {
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        if ui
                            .add_enabled(self.page > 0, egui::Button::new("Previous").small())
                            .clicked()
                        {
                            self.page -= 1;
                        }
                        ui.small(format!(
                            "{}–{} of {found}",
                            start + 1,
                            (start + page_size).min(found)
                        ));
                        if ui
                            .add_enabled(start + page_size < found, egui::Button::new("Next").small())
                            .clicked()
                        {
                            self.page += 1;
                        }
                    });
                }
            });
        selected
    }
}
