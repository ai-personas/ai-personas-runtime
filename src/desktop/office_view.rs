//! A reading view for Office containers. Spreadsheet values come from the
//! workbook's stored cells; opening one never recalculates formulas.
use crate::desktop::{data_view, design, document, theme};
use calamine::{open_workbook_auto_from_rs, Reader, Sheets};
#[path = "office_view/formulas.rs"]
mod formulas;
#[path = "office_view/values.rs"]
mod values;
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Stroke, Ui,
};
use std::collections::HashMap;
use std::io::{Cursor, Read};

const CORAL: Color32 = Color32::from_rgb(232, 114, 108);
const DOC_PLATE_MAX_W: f32 = 780.0;
const SLIDE_CARD_MAX_W: f32 = 860.0;

fn is_serif_safe(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii() || matches!(c, '·' | '×' | '—' | '–' | '•' | '…' | '°'))
}

#[derive(Clone, Debug)]
enum DocBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
        list_depth: Option<usize>,
    },
    Table {
        rows: Vec<Vec<String>>,
        has_header: bool,
    },
}

impl DocBlock {
    fn plain_text(&self, out: &mut String) {
        match self {
            Self::Heading { text, .. } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(text);
            }
            Self::Paragraph { text, list_depth } => {
                if !out.is_empty() {
                    out.push_str(if list_depth.is_some() { "\n" } else { "\n\n" });
                }
                if let Some(depth) = list_depth {
                    for _ in 0..*depth {
                        out.push_str("  ");
                    }
                    out.push_str("• ");
                }
                out.push_str(text);
            }
            Self::Table { rows, .. } => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                for (r_idx, row) in rows.iter().enumerate() {
                    if r_idx > 0 {
                        out.push('\n');
                    }
                    for (c_idx, cell) in row.iter().enumerate() {
                        if c_idx > 0 {
                            out.push('\t');
                        }
                        out.push_str(cell);
                    }
                }
            }
        }
    }

    fn count_matches(&self, needle_lower: &str) -> usize {
        if needle_lower.is_empty() {
            return 0;
        }
        match self {
            Self::Heading { text, .. } | Self::Paragraph { text, .. } => {
                count_ci(text, needle_lower)
            }
            Self::Table { rows, .. } => rows
                .iter()
                .flat_map(|r| r.iter())
                .map(|c| count_ci(c, needle_lower))
                .sum(),
        }
    }

    #[allow(dead_code)]
    fn word_count(&self) -> usize {
        match self {
            Self::Heading { text, .. } | Self::Paragraph { text, .. } => {
                text.split_whitespace().count()
            }
            Self::Table { rows, .. } => rows
                .iter()
                .flat_map(|r| r.iter())
                .map(|c| c.split_whitespace().count())
                .sum(),
        }
    }
}

fn count_ci(haystack: &str, needle_lower: &str) -> usize {
    if needle_lower.is_empty() || haystack.is_empty() {
        return 0;
    }
    haystack.to_lowercase().matches(needle_lower).count()
}

pub(super) struct Book {
    pages: Vec<Page>,
    pub kind: &'static str,
    format_badge: &'static str,
    is_deck: bool,
}

pub(super) struct Page {
    name: String,
    subtitle: Option<String>,
    notes: Option<String>,
    body: PageBody,
}

enum PageBody {
    Sheet {
        values: Result<values::Table, String>,
        formulas: Option<Result<Vec<formulas::Cell>, String>>,
    },
    Document(Vec<DocBlock>),
    Unavailable(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FormulaFilter {
    #[default]
    All,
    Errors,
    Special,
}

pub(super) struct View {
    page: usize,
    expressions: bool,
    formula_query: String,
    formula_filter: FormulaFilter,
    sheet_formula_idx: HashMap<usize, usize>,
    sheet_tables: HashMap<usize, data_view::TableView>,
    active_table_page: Option<usize>,
    doc_search: String,
    show_outline: Option<bool>,
    show_notes: bool,
    hosted_chrome: bool,
    jump_to_heading: Option<usize>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            page: 0,
            expressions: false,
            formula_query: String::new(),
            formula_filter: FormulaFilter::All,
            sheet_formula_idx: HashMap::new(),
            sheet_tables: HashMap::new(),
            active_table_page: None,
            doc_search: String::new(),
            show_outline: None,
            show_notes: false,
            hosted_chrome: false,
            jump_to_heading: None,
        }
    }
}

impl View {
    #[allow(dead_code)]
    pub(super) fn set_search(&mut self, query: String) {
        self.doc_search = query.clone();
        self.formula_query = query.clone();
        for tbl in self.sheet_tables.values_mut() {
            tbl.set_filter(query.clone());
        }
    }

    #[allow(dead_code)]
    pub(super) fn set_hosted_chrome(&mut self, hosted: bool) {
        self.hosted_chrome = hosted;
    }
}

impl Book {
    pub fn workbook(bytes: &[u8]) -> Result<Self, String> {
        let mut workbook =
            open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let format_badge = match &workbook {
            Sheets::Xlsx(_) => "XLSX",
            Sheets::Xls(_) => "XLS",
            Sheets::Xlsb(_) => "XLSB",
            Sheets::Ods(_) => "ODS",
        };
        let mut pages = Vec::new();
        if let Sheets::Xlsx(book) = &mut workbook {
            let mut source = formulas::Source::open(bytes);
            let mut budget = values::Budget::default();
            for name in book.sheet_names() {
                let body = match &mut source {
                    Ok(source) => match source.member(&name) {
                        Ok(member) => PageBody::Sheet {
                            values: values::xlsx(book, &name, &mut budget),
                            formulas: Some(source.sheet(member)),
                        },
                        Err(reason) => PageBody::Unavailable(reason),
                    },
                    Err(reason) => PageBody::Unavailable(reason.clone()),
                };
                pages.push(Page {
                    name,
                    subtitle: None,
                    notes: None,
                    body,
                });
            }
        } else {
            for name in workbook.sheet_names() {
                let values = workbook
                    .worksheet_range(&name)
                    .map(|range| {
                        let caption = values::caption(
                            range.height(),
                            range.width(),
                            range.start().unwrap_or((0, 0)),
                        );
                        let rows = range
                            .rows()
                            .map(|row| row.iter().map(ToString::to_string).collect())
                            .collect();
                        (rows, caption)
                    })
                    .map_err(|e| e.to_string());
                pages.push(Page {
                    name,
                    subtitle: None,
                    notes: None,
                    body: PageBody::Sheet {
                        values,
                        formulas: None,
                    },
                });
            }
        }
        Ok(Self {
            pages,
            kind: "Spreadsheet",
            format_badge,
            is_deck: false,
        })
    }

    pub fn document(bytes: &[u8], ext: &str) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let ext_lower = ext.to_ascii_lowercase();
        let format_badge = match ext_lower.as_str() {
            "docx" => "DOCX",
            "pptx" => "PPTX",
            "odt" => "ODT",
            "odp" => "ODP",
            _ => "OFFICE",
        };
        let is_deck = matches!(ext_lower.as_str(), "pptx" | "odp");
        let mut pages = Vec::new();
        let mut xml_budget = MAX_OFFICE_ARCHIVE_XML_BYTES;
        let files = match ext_lower.as_str() {
            "docx" => vec![("Document".to_owned(), "word/document.xml".to_owned())],
            "pptx" => {
                // Relationship order in the presentation is the visible slide order.
                let xml = xml_member(&mut zip, "ppt/presentation.xml", &mut xml_budget)?;
                let rels =
                    xml_member(&mut zip, "ppt/_rels/presentation.xml.rels", &mut xml_budget)?;
                let doc = parse_office_xml(&xml)?;
                let links = parse_office_xml(&rels)?;
                let mut slides = Vec::new();
                for node in doc.descendants().filter(|n| n.tag_name().name() == "sldId") {
                    let rid = node
                        .attributes()
                        .find(|a| a.name() == "id" && a.namespace().is_some())
                        .map(|a| a.value());
                    let target = links
                        .descendants()
                        .find(|n| n.has_tag_name("Relationship") && n.attribute("Id") == rid)
                        .and_then(|n| n.attribute("Target"))
                        .ok_or("Slide relationship is missing.")?;
                    let name = if let Some(path) = target.strip_prefix('/') {
                        path.to_owned()
                    } else {
                        format!("ppt/{target}")
                    };
                    slides.push((format!("Slide {}", slides.len() + 1), name));
                }
                slides
            }
            _ => vec![("Document".into(), "content.xml".into())],
        };
        for (name, path) in files {
            let xml = xml_member(&mut zip, &path, &mut xml_budget)?;
            let doc = parse_office_xml(&xml)?;
            match ext_lower.as_str() {
                "odp" => {
                    for (i, slide) in doc
                        .descendants()
                        .filter(|n| n.tag_name().name() == "page")
                        .enumerate()
                    {
                        let blocks = odf_blocks(slide);
                        let notes = odp_slide_notes(slide);
                        let subtitle = first_slide_title(&blocks).or_else(|| {
                            slide
                                .attributes()
                                .find(|a| a.name() == "name")
                                .map(|a| a.value().trim().to_owned())
                                .filter(|s| !s.is_empty())
                        });
                        pages.push(Page {
                            name: format!("Slide {}", i + 1),
                            subtitle,
                            notes,
                            body: PageBody::Document(blocks),
                        });
                    }
                }
                "pptx" => {
                    let blocks = pptx_blocks(doc.root());
                    let subtitle = first_slide_title(&blocks);
                    let notes = pptx_slide_notes(&mut zip, &path, &mut xml_budget);
                    pages.push(Page {
                        name,
                        subtitle,
                        notes,
                        body: PageBody::Document(blocks),
                    });
                }
                "docx" => {
                    let blocks = docx_blocks(doc.root());
                    pages.push(Page {
                        name,
                        subtitle: None,
                        notes: None,
                        body: PageBody::Document(blocks),
                    });
                }
                _ => {
                    let blocks = odf_blocks(doc.root());
                    pages.push(Page {
                        name,
                        subtitle: None,
                        notes: None,
                        body: PageBody::Document(blocks),
                    });
                }
            }
        }
        Ok(Self {
            pages,
            kind: if is_deck { "Slide deck" } else { "Document" },
            format_badge,
            is_deck,
        })
    }

    #[allow(dead_code)]
    pub(super) fn format_badge(&self) -> &'static str {
        self.format_badge
    }

    #[allow(dead_code)]
    pub(super) fn page_count(&self) -> usize {
        self.pages.len()
    }

    #[allow(dead_code)]
    pub(super) fn active_plain_text(&self, view: &View) -> Option<String> {
        let page = self.pages.get(view.page.min(self.pages.len().saturating_sub(1)))?;
        match &page.body {
            PageBody::Document(blocks) => Some(blocks_plain_text(blocks)),
            PageBody::Sheet { values, .. } => {
                let (rows, _) = values.as_ref().ok()?;
                let mut out = String::new();
                for (r_idx, row) in rows.iter().enumerate() {
                    if r_idx > 0 {
                        out.push('\n');
                    }
                    for (c_idx, cell) in row.iter().enumerate() {
                        if c_idx > 0 {
                            out.push('\t');
                        }
                        out.push_str(cell);
                    }
                }
                Some(out)
            }
            PageBody::Unavailable(_) => None,
        }
    }

    #[allow(dead_code)]
    pub(super) fn active_caption(&self, view: &View) -> Option<String> {
        let page = self
            .pages
            .get(view.page.min(self.pages.len().saturating_sub(1)))?;
        match &page.body {
            PageBody::Sheet { values, .. } => values.as_ref().ok().map(|(_, cap)| cap.clone()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub(super) fn document_stats(&self, view: &View) -> Option<(usize, usize)> {
        if self.kind == "Spreadsheet" || self.is_deck {
            return None;
        }
        let page = self
            .pages
            .get(view.page.min(self.pages.len().saturating_sub(1)))?;
        let PageBody::Document(blocks) = &page.body else {
            return None;
        };
        let words: usize = blocks.iter().map(DocBlock::word_count).sum();
        let tables = blocks
            .iter()
            .filter(|b| matches!(b, DocBlock::Table { .. }))
            .count();
        Some((words, tables))
    }

    #[allow(dead_code)]
    pub(super) fn find_match_count(&self, view: &View) -> Option<usize> {
        let needle = view.doc_search.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        if self.is_deck {
            let matching = self
                .pages
                .iter()
                .filter(|pg| page_matches_query(pg, &needle))
                .count();
            return Some(matching);
        }
        let page = self
            .pages
            .get(view.page.min(self.pages.len().saturating_sub(1)))?;
        match &page.body {
            PageBody::Document(blocks) => {
                Some(blocks.iter().map(|b| b.count_matches(&needle)).sum())
            }
            PageBody::Sheet { values, formulas } => {
                if view.expressions {
                    let count = formulas
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .map(|cells| {
                            cells
                                .iter()
                                .filter(|c| {
                                    c.address.to_lowercase().contains(&needle)
                                        || c.expression.to_lowercase().contains(&needle)
                                        || c.cached
                                            .as_deref()
                                            .is_some_and(|v| v.to_lowercase().contains(&needle))
                                        || c.metadata.to_lowercase().contains(&needle)
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    Some(count)
                } else {
                    let count = values
                        .as_ref()
                        .ok()
                        .map(|(rows, _)| {
                            rows.iter()
                                .filter(|row| {
                                    row.iter().any(|cell| cell.to_lowercase().contains(&needle))
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    Some(count)
                }
            }
            PageBody::Unavailable(_) => Some(0),
        }
    }

    pub fn ui(&self, ui: &mut Ui, view: &mut View, table: &mut data_view::TableView) {
        if self.pages.is_empty() {
            render_status_plate(
                ui,
                self.format_badge,
                theme::palette(ui).muted,
                "Empty Office file",
                "This file contains no visible worksheets, pages, or slides.",
            );
            return;
        }
        view.page = view.page.min(self.pages.len().saturating_sub(1));

        let is_spreadsheet = self.kind == "Spreadsheet";
        if is_spreadsheet {
            self.ui_spreadsheet(ui, view, table);
        } else if self.is_deck {
            self.ui_presentation(ui, view);
        } else {
            self.ui_document(ui, view);
        }
    }

    fn ui_spreadsheet(&self, ui: &mut Ui, view: &mut View, table: &mut data_view::TableView) {
        let p = theme::palette(ui);

        // Preserve TableView state per sheet instead of wiping `*table` on sheet switches.
        if view.active_table_page != Some(view.page) {
            if let Some(prev) = view.active_table_page {
                let saved = std::mem::take(table);
                view.sheet_tables.insert(prev, saved);
            }
            *table = view.sheet_tables.remove(&view.page).unwrap_or_else(|| {
                let mut t = data_view::TableView::default();
                if view.hosted_chrome && !view.doc_search.is_empty() {
                    t.set_filter(view.doc_search.clone());
                }
                t
            });
            view.active_table_page = Some(view.page);
        }

        let before = view.page;
        let current_page = &self.pages[view.page];
        let (has_formulas, formula_count, values_caption) = match &current_page.body {
            PageBody::Sheet { values, formulas } => {
                let f_count = formulas
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map(Vec::len);
                let cap = values.as_ref().ok().map(|(_, c)| c.as_str());
                (formulas.is_some(), f_count, cap)
            }
            _ => (false, None, None),
        };
        if !has_formulas {
            view.expressions = false;
        }

        // ONE crisp 28px frameless hairline strip: sheet selector tabs + [Values | Formulas].
        let avail_w = ui.available_width().max(1.0_f32);
        let use_tabs =
            self.pages.len() <= 8 && (self.pages.len() <= 4 || avail_w >= 520.0_f32);
        slim_hairline_strip(
            ui,
            |ui| {
                if use_tabs {
                    for (index, page) in self.pages.iter().enumerate() {
                        let active = view.page == index;
                        let short = document::truncate_words(&page.name, 22);
                        let resp = compact_seg_button(ui, &short, active, p);
                        if resp.clicked() {
                            view.page = index;
                        }
                        if short != page.name {
                            resp.on_hover_text(&page.name);
                        }
                    }
                } else {
                    egui::ComboBox::from_id_salt("office-page")
                        .width(190.0_f32.min(ui.available_width().max(110.0_f32)))
                        .truncate()
                        .selected_text(&self.pages[view.page].name)
                        .show_ui(ui, |ui| {
                            for (index, page) in self.pages.iter().enumerate() {
                                ui.selectable_value(&mut view.page, index, &page.name);
                            }
                        });
                    ui.label(
                        RichText::new(format!("{} / {}", view.page + 1, self.pages.len()))
                            .monospace()
                            .size(11.0_f32)
                            .color(p.muted),
                    );
                }
            },
            |ui| {
                if has_formulas {
                    let f_label = match formula_count {
                        Some(n) => format!("Formulas ({n})"),
                        None => "Formulas".to_owned(),
                    };
                    if compact_seg_button(ui, &f_label, view.expressions, p)
                        .on_hover_text(
                            "Inspect stored worksheet formula records without recalculation",
                        )
                        .clicked()
                    {
                        view.expressions = true;
                    }
                    if compact_seg_button(ui, "Values", !view.expressions, p)
                        .on_hover_text("Browse stored cell values")
                        .clicked()
                    {
                        view.expressions = false;
                    }
                } else if !view.hosted_chrome {
                    if let Some(cap) = values_caption {
                        ui.label(
                            RichText::new(cap)
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .on_hover_text(
                            "Stored cell values · no display formatting or formula recalculation",
                        );
                    }
                }
            },
        );

        // Swap TableView immediately if user switched sheet in the strip above.
        if view.page != before {
            let saved = std::mem::take(table);
            view.sheet_tables.insert(before, saved);
            *table = view.sheet_tables.remove(&view.page).unwrap_or_else(|| {
                let mut t = data_view::TableView::default();
                if view.hosted_chrome && !view.doc_search.is_empty() {
                    t.set_filter(view.doc_search.clone());
                }
                t
            });
            view.active_table_page = Some(view.page);
        }

        let page = &self.pages[view.page];
        match &page.body {
            PageBody::Sheet { values, formulas } => {
                if let Some(formulas) = formulas.as_ref().filter(|_| view.expressions) {
                    match formulas {
                        Ok(cells) => formula_explorer_ui(ui, &page.name, view.page, cells, view),
                        Err(error) => render_status_plate(
                            ui,
                            "FORMULAS",
                            CORAL,
                            "Formula inspection unavailable",
                            error,
                        ),
                    }
                } else {
                    match values {
                        Ok((rows, _)) => {
                            if rows.is_empty() {
                                render_status_plate(
                                    ui,
                                    "EMPTY SHEET",
                                    p.muted,
                                    &format!("{} has no stored values", page.name),
                                    "No populated cells were found in this worksheet.",
                                );
                            } else {
                                ui.push_id(("office-sheet-table", view.page), |ui| {
                                    table.ui(ui, rows);
                                });
                            }
                        }
                        Err(error) => render_status_plate(
                            ui,
                            "VALUES",
                            CORAL,
                            "Stored values unavailable",
                            error,
                        ),
                    }
                }
            }
            PageBody::Unavailable(reason) => render_status_plate(
                ui,
                "UNAVAILABLE",
                CORAL,
                "Worksheet unavailable",
                reason,
            ),
            PageBody::Document(_) => {}
        }
    }

    fn ui_document(&self, ui: &mut Ui, view: &mut View) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let total = self.pages.len();
        let page = &self.pages[view.page];
        let PageBody::Document(blocks) = &page.body else {
            return;
        };

        let needle_lower = view.doc_search.trim().to_lowercase();
        let match_count: usize = if needle_lower.is_empty() {
            0
        } else {
            blocks.iter().map(|b| b.count_matches(&needle_lower)).sum()
        };

        let headings: Vec<(usize, u8, &str)> = blocks
            .iter()
            .enumerate()
            .filter_map(|(idx, b)| match b {
                DocBlock::Heading { level, text } if !text.trim().is_empty() => {
                    Some((idx, *level, text.as_str()))
                }
                _ => None,
            })
            .collect();
        let has_sections = total > 1;
        let has_outline = headings.len() >= 2;
        let doc_outline_open = has_outline && view.show_outline.unwrap_or(false);
        let show_bar = !view.hosted_chrome || has_sections || has_outline || !needle_lower.is_empty();

        // 0px top bar for plain hosted documents; crisp 28px hairline bar when outline/sections/search apply.
        if show_bar {
            let cur_page = view.page;
            slim_hairline_strip(
                ui,
                |ui| {
                    if has_sections {
                        if ui
                            .add_enabled(
                                view.page > 0,
                                egui::Button::new(RichText::new("‹").size(13.0_f32))
                                    .small()
                                    .frame_when_inactive(false),
                            )
                            .on_hover_text("Previous section")
                            .clicked()
                        {
                            view.page = view.page.saturating_sub(1);
                            view.jump_to_heading = None;
                        }
                        ui.label(
                            RichText::new(format!("Section {} / {total}", view.page + 1))
                                .monospace()
                                .size(11.5_f32)
                                .color(p.text),
                        );
                        if ui
                            .add_enabled(
                                view.page + 1 < total,
                                egui::Button::new(RichText::new("›").size(13.0_f32))
                                    .small()
                                    .frame_when_inactive(false),
                            )
                            .on_hover_text("Next section")
                            .clicked()
                        {
                            view.page += 1;
                            view.jump_to_heading = None;
                        }
                    }
                    if has_outline {
                        let outline_lbl = format!("Outline ({})", headings.len());
                        if compact_seg_button(ui, &outline_lbl, doc_outline_open, p)
                            .on_hover_text("Toggle document heading outline")
                            .clicked()
                        {
                            view.show_outline = Some(!doc_outline_open);
                        }
                    }
                    if !view.hosted_chrome {
                        ui.add(
                            egui::TextEdit::singleline(&mut view.doc_search)
                                .desired_width(160.0_f32)
                                .hint_text("Find in document…"),
                        );
                    }
                    if !needle_lower.is_empty() {
                        let color = if match_count > 0 { p.amber } else { p.muted };
                        neutral_pill(
                            ui,
                            &format!(
                                "{match_count} {}",
                                if match_count == 1 { "match" } else { "matches" }
                            ),
                            p.ink(color),
                            p,
                        );
                        if !view.hosted_chrome
                            && ui.small_button("×").on_hover_text("Clear search").clicked()
                        {
                            view.doc_search.clear();
                        }
                    }
                },
                |ui| {
                    if !view.hosted_chrome {
                        let copy_id = ui.id().with(("office-doc-copy", cur_page));
                        copy_button_with_feedback(
                            ui,
                            copy_id,
                            "Copy document",
                            "Copy extracted document text",
                            || blocks_plain_text(blocks),
                        );
                    }
                },
            );
        }

        if blocks.is_empty() {
            render_status_plate(
                ui,
                self.format_badge,
                p.muted,
                "No readable text",
                "This document contains no extractable paragraphs, headings, or tables.",
            );
            return;
        }

        let visible: Vec<(usize, &DocBlock)> = if needle_lower.is_empty() {
            blocks.iter().enumerate().collect()
        } else {
            blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| b.count_matches(&needle_lower) > 0)
                .collect()
        };

        if visible.is_empty() {
            render_status_plate(
                ui,
                "FIND",
                p.muted,
                "No matching passages",
                "No heading, paragraph, list item, or table cell matches the current filter.",
            );
            return;
        }

        let render_paper = |ui: &mut Ui, jump_to: &mut Option<usize>| {
            egui::ScrollArea::vertical()
                .id_salt(("office-paper", view.page, &needle_lower))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail = ui.available_width().max(1.0_f32);
                    let plate_w = avail.min(DOC_PLATE_MAX_W);
                    let pad_x = ((avail - plate_w) * 0.5_f32).max(0.0_f32);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0_f32;
                        if pad_x > 1.0_f32 {
                            ui.add_space(pad_x);
                        }
                        let frame = egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(8)
                            .shadow(card_shadow(dark))
                            .inner_margin(egui::Margin::symmetric(26, 22))
                            .show(ui, |ui| {
                                ui.set_width((plate_w - 52.0_f32).max(140.0_f32));
                                render_doc_blocks(
                                    ui,
                                    &visible,
                                    &needle_lower,
                                    false,
                                    view.page,
                                    jump_to,
                                );
                            });
                        design::specimen_card_chrome(
                            ui.painter(),
                            frame.response.rect,
                            8.0_f32,
                            None,
                            p,
                            dark,
                        );
                    });
                    ui.add_space(12.0_f32);
                });
        };

        if doc_outline_open {
            let avail_w = ui.available_width().max(1.0_f32);
            let stage_h = ui.available_height().max(220.0_f32);
            let outline_w = (avail_w * 0.24_f32).clamp(170.0_f32, 236.0_f32);
            let mut jump_to = view.jump_to_heading.take();
            ui.horizontal_top(|ui| {
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width((outline_w - 14.0_f32).max(120.0_f32));
                        ui.set_min_height((stage_h - 14.0_f32).max(160.0_f32));
                        ui.label(design::caption("OUTLINE", p.muted));
                        ui.add_space(4.0_f32);
                        egui::ScrollArea::vertical()
                            .id_salt(("office-doc-outline", view.page))
                            .auto_shrink([false, false])
                            .max_height((stage_h - 40.0_f32).max(140.0_f32))
                            .show(ui, |ui| {
                                for &(block_idx, level, text) in &headings {
                                    let indent = (level.saturating_sub(1) as f32) * 10.0_f32;
                                    let short = document::truncate_words(text, 34);
                                    ui.horizontal(|ui| {
                                        if indent > 0.0_f32 {
                                            ui.add_space(indent);
                                        }
                                        let resp = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(&short)
                                                        .size(if level == 1 {
                                                            theme::SMALL_TEXT
                                                        } else {
                                                            11.5_f32
                                                        })
                                                        .color(if level <= 2 {
                                                            p.text
                                                        } else {
                                                            p.muted
                                                        }),
                                                )
                                                .small()
                                                .frame_when_inactive(false),
                                            )
                                            .on_hover_text(text);
                                        if resp.clicked() {
                                            jump_to = Some(block_idx);
                                        }
                                    });
                                }
                            });
                    });
                ui.add_space(6.0_f32);
                ui.vertical(|ui| {
                    render_paper(ui, &mut jump_to);
                });
            });
            view.jump_to_heading = jump_to;
        } else {
            let mut jump_to = view.jump_to_heading.take();
            render_paper(ui, &mut jump_to);
            view.jump_to_heading = jump_to;
        }
    }

    fn ui_presentation(&self, ui: &mut Ui, view: &mut View) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let total = self.pages.len();

        // Keyboard Left / Right navigation when no text box owns keyboard focus.
        if !ui.ctx().wants_keyboard_input() && total > 1 {
            let prev_key = ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp)
            });
            let next_key = ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown)
            });
            let home_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Home));
            let end_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::End));
            if prev_key && view.page > 0 {
                view.page = view.page.saturating_sub(1);
            } else if next_key && view.page + 1 < total {
                view.page += 1;
            } else if home_key {
                view.page = 0;
            } else if end_key {
                view.page = total.saturating_sub(1);
            }
        }

        let avail_w = ui.available_width().max(1.0_f32);
        let outline_open = view
            .show_outline
            .unwrap_or(total > 1 && avail_w >= 760.0_f32);
        let needle_lower = view.doc_search.trim().to_lowercase();

        let matching_slides: Vec<usize> = if needle_lower.is_empty() {
            Vec::new()
        } else {
            self.pages
                .iter()
                .enumerate()
                .filter_map(|(i, pg)| page_matches_query(pg, &needle_lower).then_some(i))
                .collect()
        };

        let has_slide_notes = self.pages[view.page]
            .notes
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());

        // ONE crisp 28px frameless hairline strip: ‹ Slide N / M › + Outline + speaker notes toggle.
        let cur_page = view.page;
        slim_hairline_strip(
            ui,
            |ui| {
                if ui
                    .add_enabled(
                        view.page > 0,
                        egui::Button::new(RichText::new("‹").size(13.0_f32))
                            .small()
                            .frame_when_inactive(false),
                    )
                    .on_hover_text("Previous slide (Left arrow)")
                    .clicked()
                {
                    view.page = view.page.saturating_sub(1);
                }
                ui.label(
                    RichText::new(format!("Slide {} / {total}", view.page + 1))
                        .monospace()
                        .size(11.5_f32)
                        .color(p.text),
                );
                if ui
                    .add_enabled(
                        view.page + 1 < total,
                        egui::Button::new(RichText::new("›").size(13.0_f32))
                            .small()
                            .frame_when_inactive(false),
                    )
                    .on_hover_text("Next slide (Right arrow)")
                    .clicked()
                {
                    view.page += 1;
                }
                if total > 1 {
                    if compact_seg_button(ui, "Outline", outline_open, p)
                        .on_hover_text("Toggle slide outline switcher")
                        .clicked()
                    {
                        view.show_outline = Some(!outline_open);
                    }
                }
                if !view.hosted_chrome {
                    ui.add(
                        egui::TextEdit::singleline(&mut view.doc_search)
                            .desired_width(150.0_f32)
                            .hint_text("Find in slides…"),
                    );
                }
                if !needle_lower.is_empty() {
                    let color = if !matching_slides.is_empty() {
                        p.amber
                    } else {
                        p.muted
                    };
                    neutral_pill(
                        ui,
                        &format!(
                            "{} {}",
                            matching_slides.len(),
                            if matching_slides.len() == 1 {
                                "slide"
                            } else {
                                "slides"
                            }
                        ),
                        p.ink(color),
                        p,
                    );
                    if !matching_slides.is_empty() && !matching_slides.contains(&view.page) {
                        if ui
                            .small_button("Jump")
                            .on_hover_text("Jump to first matching slide")
                            .clicked()
                        {
                            view.page = matching_slides[0];
                        }
                    }
                    if !view.hosted_chrome
                        && ui.small_button("×").on_hover_text("Clear search").clicked()
                    {
                        view.doc_search.clear();
                    }
                }
            },
            |ui| {
                if !view.hosted_chrome {
                    let copy_id = ui.id().with(("office-slide-copy", cur_page));
                    let slide_blocks = match &self.pages[cur_page].body {
                        PageBody::Document(b) => b.as_slice(),
                        _ => &[],
                    };
                    copy_button_with_feedback(
                        ui,
                        copy_id,
                        "Copy slide",
                        "Copy current slide text",
                        || blocks_plain_text(slide_blocks),
                    );
                }
                let notes_label = if has_slide_notes { "Notes •" } else { "Notes" };
                let notes_hover = if has_slide_notes {
                    "Toggle speaker notes for this slide"
                } else {
                    "Toggle speaker notes (no notes on this slide)"
                };
                if compact_seg_button(ui, notes_label, view.show_notes, p)
                    .on_hover_text(notes_hover)
                    .clicked()
                {
                    view.show_notes = !view.show_notes;
                }
            },
        );

        let stage_h = ui.available_height().max(260.0_f32);
        ui.horizontal_top(|ui| {
            // Left collapsible Slide Outline Switcher
            if outline_open && total > 1 {
                let outline_w = (avail_w * 0.24_f32).clamp(185.0_f32, 236.0_f32);
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(outline_w - 14.0_f32);
                        ui.set_min_height((stage_h - 14.0_f32).max(180.0_f32));
                        ui.label(design::caption("SLIDES", p.muted));
                        ui.add_space(4.0_f32);
                        egui::ScrollArea::vertical()
                            .id_salt("office-slide-outline")
                            .auto_shrink([false, false])
                            .max_height((stage_h - 40.0_f32).max(160.0_f32))
                            .show(ui, |ui| {
                                for (i, slide) in self.pages.iter().enumerate() {
                                    let selected = view.page == i;
                                    let is_match = !needle_lower.is_empty()
                                        && matching_slides.contains(&i);
                                    let bg = if selected {
                                        p.selection
                                    } else if is_match {
                                        p.amber.gamma_multiply(if dark { 0.14 } else { 0.12 })
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let stroke = if selected {
                                        Stroke::new(1.0_f32, p.accent)
                                    } else if is_match {
                                        Stroke::new(0.75_f32, p.amber.gamma_multiply(0.55))
                                    } else {
                                        Stroke::new(0.75_f32, p.hairline)
                                    };
                                    let title = slide
                                        .subtitle
                                        .as_deref()
                                        .map(|s| document::truncate_words(s, 36))
                                        .unwrap_or_else(|| slide.name.clone());
                                    let item = egui::Frame::new()
                                        .fill(bg)
                                        .stroke(stroke)
                                        .corner_radius(5)
                                        .inner_margin(egui::Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width().max(1.0_f32));
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("{:02}", i + 1))
                                                        .monospace()
                                                        .size(11.0_f32)
                                                        .color(if selected {
                                                            p.ink_on(p.accent, bg)
                                                        } else {
                                                            p.muted
                                                        }),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&title)
                                                            .size(theme::SMALL_TEXT)
                                                            .color(if selected {
                                                                p.ink_on(p.text, bg)
                                                            } else {
                                                                p.text
                                                            }),
                                                    )
                                                    .truncate()
                                                    .selectable(false),
                                                );
                                            });
                                        });
                                    let resp = ui.interact(
                                        item.response.rect,
                                        ui.id().with(("slide-outline-btn", i)),
                                        egui::Sense::click(),
                                    );
                                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        view.page = i;
                                    }
                                    ui.add_space(3.0_f32);
                                }
                            });
                    });
                ui.add_space(6.0_f32);
            }

            // Main aspect-framed 16:9 Slide Stage
            ui.vertical(|ui| {
                let rem_w = ui.available_width().max(220.0_f32);
                let card_w = rem_w.min(SLIDE_CARD_MAX_W);
                let pad_x = ((rem_w - card_w) * 0.5_f32).max(0.0_f32);
                let aspect_h = (card_w * 9.0_f32 / 16.0_f32).clamp(260.0_f32, 540.0_f32);

                egui::ScrollArea::vertical()
                    .id_salt(("office-slide-stage", view.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            if pad_x > 1.0_f32 {
                                ui.add_space(pad_x);
                            }
                            let slide = &self.pages[view.page];
                            let card = egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(10)
                                .shadow(card_shadow(dark))
                                .inner_margin(egui::Margin::symmetric(30, 24))
                                .show(ui, |ui| {
                                    ui.set_width((card_w - 60.0_f32).max(160.0_f32));
                                    ui.set_min_height((aspect_h - 48.0_f32).max(200.0_f32));

                                    match &slide.body {
                                        PageBody::Document(blocks) if !blocks.is_empty() => {
                                            let refs: Vec<(usize, &DocBlock)> =
                                                blocks.iter().enumerate().collect();
                                            let mut no_jump = None;
                                            render_doc_blocks(
                                                ui,
                                                &refs,
                                                &needle_lower,
                                                true,
                                                view.page + 500,
                                                &mut no_jump,
                                            );
                                        }
                                        _ => {
                                            ui.add_space(40.0_f32);
                                            ui.vertical_centered(|ui| {
                                                neutral_pill(
                                                    ui,
                                                    &format!("SLIDE {}", view.page + 1),
                                                    p.muted,
                                                    p,
                                                );
                                                ui.add_space(6.0_f32);
                                                ui.label(
                                                    RichText::new("No extractable text on this slide")
                                                        .size(15.0_f32)
                                                        .color(p.muted),
                                                );
                                                ui.label(
                                                    RichText::new("This slide may contain only images, shapes, or vector artwork.")
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.muted),
                                                );
                                            });
                                        }
                                    }

                                    ui.add_space(10.0_f32);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Max),
                                        |ui| {
                                            neutral_pill(
                                                ui,
                                                &format!("{} / {total}", view.page + 1),
                                                p.muted,
                                                p,
                                            );
                                        },
                                    );
                                });
                            design::specimen_card_chrome(
                                ui.painter(),
                                card.response.rect,
                                10.0_f32,
                                Some(theme::ACCENT),
                                p,
                                dark,
                            );
                        });
                        if view.show_notes {
                            ui.add_space(8.0_f32);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0_f32;
                                if pad_x > 1.0_f32 {
                                    ui.add_space(pad_x);
                                }
                                let notes_text = self.pages[view.page]
                                    .notes
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty());
                                egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(1.0_f32, p.hairline))
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(20, 12))
                                    .show(ui, |ui| {
                                        ui.set_width((card_w - 40.0_f32).max(160.0_f32));
                                        ui.label(design::caption("SPEAKER NOTES", p.muted));
                                        ui.add_space(4.0_f32);
                                        if let Some(notes) = notes_text {
                                            let fmt = egui::TextFormat {
                                                font_id: FontId::proportional(theme::SMALL_TEXT),
                                                line_height: Some(theme::SMALL_TEXT * 1.45_f32),
                                                color: p.text,
                                                ..Default::default()
                                            };
                                            let mut job = egui::text::LayoutJob::default();
                                            append_highlighted(
                                                &mut job,
                                                notes,
                                                &fmt,
                                                &needle_lower,
                                                p,
                                                dark,
                                            );
                                            ui.add(egui::Label::new(job).wrap().selectable(true));
                                        } else {
                                            ui.label(
                                                RichText::new("No speaker notes on this slide.")
                                                    .size(theme::SMALL_TEXT)
                                                    .italics()
                                                    .color(p.muted),
                                            );
                                        }
                                    });
                            });
                        }
                        ui.add_space(12.0_f32);
                    });
            });
        });
    }
}

// ---------------------------------------------------------------------------
// Split-pane Formula Explorer
// ---------------------------------------------------------------------------

fn formula_explorer_ui(
    ui: &mut Ui,
    sheet: &str,
    sheet_idx: usize,
    cells: &[formulas::Cell],
    view: &mut View,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;

    if cells.is_empty() {
        render_status_plate(
            ui,
            "FORMULAS",
            p.muted,
            &format!("No formula cells on {sheet}"),
            "This worksheet stores only literal values. Switch to Values to browse its grid.",
        );
        return;
    }

    let error_count = cells.iter().filter(|c| c.is_error).count();
    let special_count = cells.iter().filter(|c| c.kind_label != "Normal").count();
    if view.formula_filter == FormulaFilter::Errors && error_count == 0 {
        view.formula_filter = FormulaFilter::All;
    }
    if view.formula_filter == FormulaFilter::Special && special_count == 0 {
        view.formula_filter = FormulaFilter::All;
    }

    // Filter bar (omit duplicate search input when hosted_chrome drives formula_query via ViewCommand::Find)
    let show_formula_bar = !view.hosted_chrome || error_count > 0 || special_count > 0;
    if show_formula_bar {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.horizontal_wrapped(|ui| {
                if !view.hosted_chrome {
                    ui.add(
                        egui::TextEdit::singleline(&mut view.formula_query)
                            .desired_width(210.0_f32)
                            .hint_text("Filter cell, formula, or value…"),
                    );
                    if !view.formula_query.is_empty()
                        && ui.small_button("×").on_hover_text("Clear filter").clicked()
                    {
                        view.formula_query.clear();
                    }
                    ui.separator();
                }
                let mut filters: Vec<(FormulaFilter, String, Option<Color32>)> =
                    vec![(FormulaFilter::All, format!("All ({})", cells.len()), None)];
                if error_count > 0 {
                    filters.push((
                        FormulaFilter::Errors,
                        format!("Errors ({error_count})"),
                        Some(CORAL),
                    ));
                }
                if special_count > 0 {
                    filters.push((
                        FormulaFilter::Special,
                        format!("Shared/Array ({special_count})"),
                        Some(p.amber),
                    ));
                }
                for (kind, label, tone) in filters {
                    let active = view.formula_filter == kind;
                    let fill = if active { p.selection } else { Color32::TRANSPARENT };
                    let color = if active {
                        p.ink_on(tone.unwrap_or(p.accent), fill)
                    } else if let Some(t) = tone {
                        p.ink(t)
                    } else {
                        p.muted
                    };
                    let mut btn = egui::Button::new(
                        RichText::new(label).size(11.5_f32).color(color),
                    )
                    .small()
                    .corner_radius(4);
                    if active {
                        btn = btn
                            .fill(fill)
                            .stroke(Stroke::new(
                                0.75_f32,
                                tone.unwrap_or(p.accent).gamma_multiply(0.45_f32),
                            ));
                    } else {
                        btn = btn.frame_when_inactive(false);
                    }
                    if ui.add(btn).clicked() {
                        view.formula_filter = kind;
                    }
                }
            });
        });

        ui.add_space(4.0_f32);
    }

    let q_lower = view.formula_query.trim().to_lowercase();
    let exact_addr = formulas::position(view.formula_query.trim());
    let mut filtered: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            let kind_ok = match view.formula_filter {
                FormulaFilter::All => true,
                FormulaFilter::Errors => c.is_error,
                FormulaFilter::Special => c.kind_label != "Normal",
            };
            if !kind_ok {
                return false;
            }
            if q_lower.is_empty() {
                return true;
            }
            c.address.to_lowercase().contains(&q_lower)
                || c.expression.to_lowercase().contains(&q_lower)
                || c.cached
                    .as_deref()
                    .is_some_and(|v| v.to_lowercase().contains(&q_lower))
                || c.metadata.to_lowercase().contains(&q_lower)
        })
        .map(|(i, _)| i)
        .collect();

    // Prioritize an exact cell-address match at the top of the filtered list.
    if let Some(pos) = exact_addr {
        if let Some(match_pos) = filtered.iter().position(|&idx| cells[idx].pos == pos) {
            if match_pos > 0 {
                let exact_idx = filtered.remove(match_pos);
                filtered.insert(0, exact_idx);
            }
        }
    }

    if filtered.is_empty() {
        render_status_plate(
            ui,
            "NO MATCHES",
            p.muted,
            "No matching formula cells",
            "Clear or broaden the formula filter to inspect stored expressions on this sheet.",
        );
        return;
    }

    // Resolve persisted selection for this sheet.
    let current_cell_idx = *view.sheet_formula_idx.entry(sheet_idx).or_insert(filtered[0]);
    let mut selected_in_filtered = filtered
        .iter()
        .position(|&idx| idx == current_cell_idx)
        .unwrap_or(0);

    // Keyboard Up / Down navigation when not editing text.
    if !ui.ctx().wants_keyboard_input() && filtered.len() > 1 {
        let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
        let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
        if up && selected_in_filtered > 0 {
            selected_in_filtered = selected_in_filtered.saturating_sub(1);
        } else if down && selected_in_filtered + 1 < filtered.len() {
            selected_in_filtered += 1;
        }
    }
    let mut active_idx = filtered[selected_in_filtered];

    let total_w = ui.available_width().max(320.0_f32);
    let total_h = ui.available_height().max(240.0_f32);
    let list_w = (total_w * 0.37_f32).clamp(215.0_f32, 360.0_f32);
    let mut jump_to_idx: Option<usize> = None;

    ui.horizontal_top(|ui| {
        // Left Pane: Virtualized searchable formula list
        let left_frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(list_w - 14.0_f32);
                ui.set_min_height((total_h - 14.0_f32).max(200.0_f32));
                ui.horizontal(|ui| {
                    ui.label(design::caption("FORMULA CELLS", p.muted));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} / {}", filtered.len(), cells.len()))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                        );
                    });
                });
                ui.add_space(4.0_f32);

                let row_h = 46.0_f32;
                let scroll_h = (total_h - 46.0_f32).max(160.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt(("formula-explorer-list", sheet_idx, &q_lower, view.formula_filter as u8))
                    .auto_shrink([false, false])
                    .max_height(scroll_h)
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        let inner_w = ui.available_width().max(120.0_f32);
                        for vis_pos in range {
                            let cell_idx = filtered[vis_pos];
                            let cell = &cells[cell_idx];
                            let is_sel = cell_idx == active_idx;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(inner_w, row_h - 2.0_f32),
                                egui::Sense::click(),
                            );
                            let bg = if is_sel {
                                p.selection
                            } else if resp.hovered() {
                                p.hover
                            } else if vis_pos % 2 == 1 {
                                p.panel.lerp_to_gamma(p.field, 0.45_f32)
                            } else {
                                Color32::TRANSPARENT
                            };
                            if bg != Color32::TRANSPARENT {
                                ui.painter().rect_filled(rect, 5, bg);
                            }
                            if is_sel {
                                let bar = Rect::from_min_max(
                                    rect.min,
                                    egui::pos2(rect.left() + 3.0_f32, rect.bottom()),
                                );
                                ui.painter().rect_filled(
                                    bar,
                                    CornerRadius::same(2),
                                    if cell.is_error { CORAL } else { p.accent },
                                );
                            }
                            ui.painter().line_segment(
                                [
                                    egui::pos2(rect.left() + 4.0_f32, rect.bottom()),
                                    egui::pos2(rect.right() - 4.0_f32, rect.bottom()),
                                ],
                                Stroke::new(0.5_f32, p.hairline.gamma_multiply(0.75_f32)),
                            );

                            let text_bg = if bg == Color32::TRANSPARENT { p.panel } else { bg };
                            let addr_color = if cell.is_error {
                                p.ink_on(CORAL, text_bg)
                            } else if is_sel {
                                p.ink_on(p.accent, text_bg)
                            } else {
                                p.ink_on(theme::BLUE, text_bg)
                            };
                            // Row top: Cell ref left + cached value right
                            ui.painter().text(
                                egui::pos2(rect.left() + 9.0_f32, rect.top() + 5.0_f32),
                                egui::Align2::LEFT_TOP,
                                &cell.address,
                                FontId::monospace(12.5_f32),
                                addr_color,
                            );
                            let val_preview = match cell.cached.as_deref() {
                                Some("") => "(empty)".to_owned(),
                                Some(v) => document::truncate_words(v, 18),
                                None => "no cache".to_owned(),
                            };
                            let val_color = if cell.is_error {
                                p.ink_on(CORAL, text_bg)
                            } else if cell.cached.is_some() {
                                p.ink_on(p.text, text_bg)
                            } else {
                                p.muted
                            };
                            ui.painter().text(
                                egui::pos2(rect.right() - 8.0_f32, rect.top() + 6.0_f32),
                                egui::Align2::RIGHT_TOP,
                                val_preview,
                                FontId::monospace(11.5_f32),
                                val_color,
                            );
                            // Row bottom: truncated formula expression
                            let expr_preview = if cell.expression.is_empty() {
                                "(no stored expression)".to_owned()
                            } else {
                                let one_line: String = cell
                                    .expression
                                    .chars()
                                    .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
                                    .collect();
                                let prefixed = if one_line.starts_with('=') {
                                    one_line
                                } else {
                                    format!("={one_line}")
                                };
                                document::truncate_words(&prefixed, 38)
                            };
                            let expr_clip = ui.painter().clip_rect().intersect(Rect::from_min_max(
                                egui::pos2(rect.left() + 9.0_f32, rect.top() + 22.0_f32),
                                egui::pos2(rect.right() - 8.0_f32, rect.bottom() - 2.0_f32),
                            ));
                            ui.painter().with_clip_rect(expr_clip).text(
                                egui::pos2(rect.left() + 9.0_f32, rect.top() + 24.0_f32),
                                egui::Align2::LEFT_TOP,
                                expr_preview,
                                FontId::monospace(11.5_f32),
                                p.muted,
                            );

                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                active_idx = cell_idx;
                            }
                            ui.add_space(2.0_f32);
                        }
                    });
            });
        design::specimen_card_chrome(
            ui.painter(),
            left_frame.response.rect,
            6.0_f32,
            None,
            p,
            dark,
        );

        ui.add_space(6.0_f32);

        // Right Pane: Crisp Formula Detail Card
        let c = &cells[active_idx];
        let detail_w = ui.available_width().max(220.0_f32);
        egui::ScrollArea::vertical()
            .id_salt(("formula-detail-pane", sheet_idx, active_idx))
            .auto_shrink([false, false])
            .max_height(total_h)
            .show(ui, |ui| {
                let accent = if c.is_error { Some(CORAL) } else { Some(theme::BLUE) };
                let card = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        ui.set_width((detail_w - 34.0_f32).max(160.0_f32));
                        // Detail Header
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("{sheet} · {}", c.address))
                                    .monospace()
                                    .strong()
                                    .size(18.0_f32)
                                    .color(p.text),
                            );
                            if c.is_error {
                                tinted_pill(ui, "ERROR", CORAL, p);
                            } else if c.cached.is_some() {
                                tinted_pill(ui, "CACHED", theme::GREEN, p);
                            } else {
                                tinted_pill(ui, "NO CACHE", p.amber, p);
                            }
                            if c.kind_label != "Normal" {
                                tinted_pill(ui, c.kind_label, p.amber, p);
                            }
                            if !c.metadata.is_empty() {
                                neutral_pill(ui, &c.metadata, p.muted, p);
                            }
                        });

                        ui.add_space(10.0_f32);

                        // Section 1: Syntax-tinted Stored Formula Expression
                        ui.horizontal_wrapped(|ui| {
                            ui.label(design::caption("STORED EXPRESSION", p.muted));
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if !c.expression.is_empty() {
                                    let copy_id =
                                        ui.id().with(("copy-formula-expr", sheet_idx, active_idx));
                                    copy_button_with_feedback(
                                        ui,
                                        copy_id,
                                        "Copy formula",
                                        "Copy literal formula expression",
                                        || {
                                            if c.expression.starts_with('=') {
                                                c.expression.clone()
                                            } else {
                                                format!("={}", c.expression)
                                            }
                                        },
                                    );
                                }
                            });
                        });
                        ui.add_space(4.0_f32);
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(1.0_f32, p.hairline))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(1.0_f32));
                                if c.expression.is_empty() {
                                    ui.label(
                                        RichText::new("No literal expression text stored on this cell record (may inherit from a shared formula group).")
                                            .size(theme::SMALL_TEXT)
                                            .italics()
                                            .color(p.muted),
                                    );
                                } else {
                                    let max_w = ui.available_width().max(120.0_f32);
                                    let job = highlight_formula_job(&c.expression, p, dark, max_w);
                                    ui.add(egui::Label::new(job).selectable(true));
                                }
                            });

                        ui.add_space(12.0_f32);

                        // Section 2: Cached Stored Value
                        ui.horizontal_wrapped(|ui| {
                            ui.label(design::caption("CACHED STORED VALUE", p.muted));
                            neutral_pill(ui, c.value_kind, p.muted, p);
                            neutral_pill(ui, "Not recalculated", p.muted, p);
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if let Some(val) = c.cached.as_deref().filter(|v| !v.is_empty()) {
                                    let copy_id =
                                        ui.id().with(("copy-formula-val", sheet_idx, active_idx));
                                    copy_button_with_feedback(
                                        ui,
                                        copy_id,
                                        "Copy value",
                                        "Copy cached stored value",
                                        || val.to_owned(),
                                    );
                                }
                            });
                        });
                        ui.add_space(4.0_f32);
                        let val_fill = if c.is_error {
                            p.field.lerp_to_gamma(CORAL, if dark { 0.14 } else { 0.08 })
                        } else {
                            p.plinth
                        };
                        let val_stroke = if c.is_error {
                            CORAL.gamma_multiply(0.55)
                        } else {
                            p.hairline
                        };
                        egui::Frame::new()
                            .fill(val_fill)
                            .stroke(Stroke::new(1.0_f32, val_stroke))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(1.0_f32));
                                match c.cached.as_deref() {
                                    None => {
                                        ui.label(
                                            RichText::new("No cached <v> element stored in this cell (absent values are never treated as zero).")
                                                .size(theme::SMALL_TEXT)
                                                .italics()
                                                .color(p.muted),
                                        );
                                    }
                                    Some("") => {
                                        ui.label(
                                            RichText::new(format!("{} · empty value element", c.value_kind))
                                                .size(theme::SMALL_TEXT)
                                                .italics()
                                                .color(p.muted),
                                        );
                                    }
                                    Some(value) => {
                                        let fg = if c.is_error {
                                            p.ink_on(CORAL, val_fill)
                                        } else {
                                            p.ink_on(p.text, val_fill)
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(value)
                                                    .monospace()
                                                    .size(15.0_f32)
                                                    .strong()
                                                    .color(fg),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                }
                            });

                        // Section 3: Dependencies, Functions & Dependents
                        let dependents: Vec<usize> = if cells.len() <= 2500 {
                            cells
                                .iter()
                                .enumerate()
                                .filter(|&(idx, other)| {
                                    idx != active_idx
                                        && other.references.iter().any(|r| {
                                            formulas::local_cell_pos(r) == Some(c.pos)
                                        })
                                })
                                .map(|(idx, _)| idx)
                                .collect()
                        } else {
                            Vec::new()
                        };

                        if !c.references.is_empty()
                            || !c.functions.is_empty()
                            || !dependents.is_empty()
                        {
                            ui.add_space(12.0_f32);
                            ui.separator();
                            ui.add_space(6.0_f32);
                        }

                        if !c.references.is_empty() {
                            ui.label(design::caption(
                                &format!("REFERENCES ({})", c.references.len()),
                                p.muted,
                            ));
                            ui.add_space(4.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                                for reference in &c.references {
                                    let target = formulas::local_cell_pos(reference).and_then(|pos| {
                                        cells.binary_search_by_key(&pos, |cell| cell.pos).ok()
                                    });
                                    if let Some(target_idx) = target {
                                        let btn = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(format!("{reference} →"))
                                                        .monospace()
                                                        .size(11.5_f32)
                                                        .color(p.ink(theme::BLUE)),
                                                )
                                                .small(),
                                            )
                                            .on_hover_text(format!(
                                                "Jump to formula cell {} on {sheet}",
                                                cells[target_idx].address
                                            ));
                                        if btn.clicked() {
                                            jump_to_idx = Some(target_idx);
                                        }
                                    } else {
                                        let resp = neutral_pill_resp(
                                            ui,
                                            reference,
                                            p.ink(theme::BLUE),
                                            p,
                                        );
                                        resp.on_hover_text(if reference.contains('!') {
                                            "Cross-sheet cell or range reference"
                                        } else if reference.contains(':') {
                                            "Worksheet range reference"
                                        } else {
                                            "Data cell reference (switch to Values to inspect)"
                                        });
                                    }
                                }
                            });
                            ui.add_space(8.0_f32);
                        }

                        if !c.functions.is_empty() {
                            ui.label(design::caption(
                                &format!("FUNCTIONS ({})", c.functions.len()),
                                p.muted,
                            ));
                            ui.add_space(4.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                                for func in &c.functions {
                                    tinted_pill(ui, func, p.accent, p);
                                }
                            });
                            ui.add_space(8.0_f32);
                        }

                        if !dependents.is_empty() {
                            ui.label(design::caption(
                                &format!("REFERENCED BY ({})", dependents.len()),
                                p.muted,
                            ));
                            ui.add_space(4.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                                for &dep_idx in dependents.iter().take(16) {
                                    let dep = &cells[dep_idx];
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!("← {}", dep.address))
                                                    .monospace()
                                                    .size(11.5_f32)
                                                    .color(p.ink(theme::GREEN)),
                                            )
                                            .small(),
                                        )
                                        .on_hover_text(if dep.expression.starts_with('=') {
                                            dep.expression.clone()
                                        } else {
                                            format!("={}", dep.expression)
                                        })
                                        .clicked()
                                    {
                                        jump_to_idx = Some(dep_idx);
                                    }
                                }
                                if dependents.len() > 16 {
                                    neutral_pill(
                                        ui,
                                        &format!("+{} more", dependents.len().saturating_sub(16)),
                                        p.muted,
                                        p,
                                    );
                                }
                            });
                        }
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    card.response.rect,
                    8.0_f32,
                    accent,
                    p,
                    dark,
                );
            });
    });

    if let Some(target_idx) = jump_to_idx {
        view.formula_query.clear();
        view.formula_filter = FormulaFilter::All;
        view.sheet_formula_idx.insert(sheet_idx, target_idx);
    } else {
        view.sheet_formula_idx.insert(sheet_idx, active_idx);
    }
}

fn highlight_formula_job(
    expr: &str,
    p: theme::Palette,
    dark: bool,
    max_width: f32,
) -> egui::text::LayoutJob {
    let font = FontId::monospace(theme::MONO_TEXT);
    let make = |color: Color32| egui::TextFormat {
        font_id: font.clone(),
        color,
        line_height: Some(theme::MONO_TEXT * 1.42_f32),
        ..Default::default()
    };
    let fmt_plain = make(p.text);
    let fmt_func = make(if dark {
        Color32::from_rgb(240, 152, 114)
    } else {
        Color32::from_rgb(154, 58, 32)
    });
    let fmt_ref = make(if dark {
        Color32::from_rgb(136, 186, 238)
    } else {
        Color32::from_rgb(32, 82, 148)
    });
    let fmt_str = make(if dark {
        Color32::from_rgb(144, 206, 158)
    } else {
        Color32::from_rgb(28, 108, 66)
    });
    let fmt_num = make(if dark {
        Color32::from_rgb(236, 192, 108)
    } else {
        Color32::from_rgb(138, 84, 12)
    });
    let fmt_err = make(p.ink_on(CORAL, p.field));
    let fmt_op = make(p.muted.lerp_to_gamma(p.text, 0.30_f32));

    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width;
    if !expr.starts_with('=') {
        job.append("=", 0.0_f32, fmt_op.clone());
    }

    let bytes = expr.as_bytes();
    let len = bytes.len();
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        if b >= 128 {
            let start = i;
            while i < len && bytes[i] >= 128 {
                i += expr[i..].chars().next().map_or(1, char::len_utf8);
            }
            job.append(&expr[start..i], 0.0_f32, fmt_plain.clone());
            continue;
        }
        // String literal
        if b == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'"' {
                    i += 1;
                    if bytes.get(i) == Some(&b'"') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += if bytes[i] < 128 {
                    1
                } else {
                    expr[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            job.append(&expr[start..i], 0.0_f32, fmt_str.clone());
            continue;
        }
        // Quoted sheet ref `'Sheet'!A1:B2`
        if b == b'\'' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    i += 1;
                    if bytes.get(i) == Some(&b'\'') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += if bytes[i] < 128 {
                    1
                } else {
                    expr[i..].chars().next().map_or(1, char::len_utf8)
                };
            }
            if bytes.get(i) == Some(&b'!') {
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'$' | b':'))
                {
                    i += 1;
                }
            }
            job.append(&expr[start..i], 0.0_f32, fmt_ref.clone());
            continue;
        }
        // Error literal `#REF!`, `#DIV/0!`, `#N/A`
        if b == b'#' {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'/' | b'!' | b'?' | b'_'))
            {
                i += 1;
            }
            job.append(&expr[start..i], 0.0_f32, fmt_err.clone());
            continue;
        }
        // Number literal
        if b.is_ascii_digit()
            || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                let mut e = i + 1;
                if matches!(bytes.get(e), Some(b'+' | b'-')) {
                    e += 1;
                }
                let d0 = e;
                while e < len && bytes[e].is_ascii_digit() {
                    e += 1;
                }
                if e > d0 {
                    i = e;
                }
            }
            if bytes.get(i) == Some(&b'%') {
                i += 1;
            }
            job.append(&expr[start..i], 0.0_f32, fmt_num.clone());
            continue;
        }
        // Identifier / Function / Cell reference
        if b.is_ascii_alphabetic() || b == b'$' || b == b'_' {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'_' | b'.' | b'$'))
            {
                i += 1;
            }
            if bytes.get(i) == Some(&b'(') {
                job.append(&expr[start..i], 0.0_f32, fmt_func.clone());
            } else if bytes.get(i) == Some(&b'!') {
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'$' | b':'))
                {
                    i += 1;
                }
                job.append(&expr[start..i], 0.0_f32, fmt_ref.clone());
            } else {
                let token = &expr[start..i];
                let mut end = i;
                let is_ref = looks_like_cell_ref(token);
                if is_ref && bytes.get(end) == Some(&b':') {
                    let mut k = end + 1;
                    while k < len && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'$') {
                        k += 1;
                    }
                    if looks_like_cell_ref(&expr[end + 1..k]) {
                        end = k;
                        i = end;
                    }
                }
                let fmt = if is_ref {
                    fmt_ref.clone()
                } else if token.eq_ignore_ascii_case("TRUE") || token.eq_ignore_ascii_case("FALSE")
                {
                    fmt_num.clone()
                } else {
                    fmt_plain.clone()
                };
                job.append(&expr[start..end], 0.0_f32, fmt);
            }
            continue;
        }
        // Whitespace
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            job.append(&expr[start..i], 0.0_f32, fmt_plain.clone());
            continue;
        }
        // Operators & punctuation
        let start = i;
        i += 1;
        job.append(&expr[start..i], 0.0_f32, fmt_op.clone());
    }
    job
}

fn looks_like_cell_ref(token: &str) -> bool {
    let clean: String = token.chars().filter(|&c| c != '$').collect();
    formulas::position(&clean).is_some()
}

// ---------------------------------------------------------------------------
// Document & Presentation Block Rendering
// ---------------------------------------------------------------------------

fn render_doc_blocks(
    ui: &mut Ui,
    blocks: &[(usize, &DocBlock)],
    needle_lower: &str,
    slide_mode: bool,
    salt: usize,
    jump_to: &mut Option<usize>,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let body_size = if slide_mode { 16.5_f32 } else { theme::BODY_TEXT };

    for (idx, &(orig_idx, block)) in blocks.iter().enumerate() {
        match block {
            DocBlock::Heading { level, text } => {
                if idx > 0 {
                    ui.add_space(match *level {
                        1 => 12.0_f32,
                        2 => 10.0_f32,
                        _ => 7.0_f32,
                    });
                }
                let (font_id, color) = match *level {
                    1 => (
                        if is_serif_safe(text) {
                            FontId::new(
                                if slide_mode { 30.0_f32 } else { 28.0_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(if slide_mode { 23.0_f32 } else { 22.0_f32 })
                        },
                        p.text,
                    ),
                    2 => (
                        if is_serif_safe(text) {
                            FontId::new(
                                if slide_mode { 23.0_f32 } else { 22.0_f32 },
                                FontFamily::Name("Studio display".into()),
                            )
                        } else {
                            FontId::proportional(19.0_f32)
                        },
                        p.text,
                    ),
                    3 => (FontId::proportional(17.5_f32), p.text),
                    _ => (FontId::proportional(15.5_f32), p.muted),
                };
                let fmt = egui::TextFormat {
                    font_id,
                    color,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                append_highlighted(&mut job, text, &fmt, needle_lower, p, dark);
                let resp = ui.add(egui::Label::new(job).wrap().selectable(true));
                if *jump_to == Some(orig_idx) {
                    resp.scroll_to_me(Some(Align::TOP));
                    *jump_to = None;
                }
                if *level == 1 {
                    paint_heading_underline(ui, p);
                }
                ui.add_space(if *level == 1 { 8.0_f32 } else { 4.0_f32 });
            }
            DocBlock::Paragraph { text, list_depth } => {
                let fmt = egui::TextFormat {
                    font_id: FontId::proportional(body_size),
                    line_height: Some(body_size * 1.44_f32),
                    color: p.text,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                append_highlighted(&mut job, text, &fmt, needle_lower, p, dark);
                if let Some(depth) = list_depth {
                    let indent = ((*depth).min(6) as f32) * 18.0_f32 + 6.0_f32;
                    let glyph = match depth % 3 {
                        0 => "•",
                        1 => "◦",
                        _ => "▪",
                    };
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.add_space(indent);
                        ui.label(
                            RichText::new(glyph)
                                .size(body_size)
                                .color(p.accent.gamma_multiply(0.90_f32)),
                        );
                        ui.add(egui::Label::new(job).wrap().selectable(true));
                    });
                    ui.add_space(4.0_f32);
                } else {
                    ui.add(egui::Label::new(job).wrap().selectable(true));
                    ui.add_space(7.0_f32);
                }
            }
            DocBlock::Table { rows, has_header } => {
                render_office_table(
                    ui,
                    rows,
                    *has_header,
                    salt.wrapping_mul(997) ^ idx,
                    needle_lower,
                    p,
                    dark,
                );
                ui.add_space(9.0_f32);
            }
        }
    }
}

fn render_office_table(
    ui: &mut Ui,
    rows: &[Vec<String>],
    has_header: bool,
    table_id: usize,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let avail = ui.available_width().max(160.0_f32);
    let mut weights = vec![10.0_f32; columns];
    for row in rows.iter().take(60) {
        for (c, cell) in row.iter().enumerate() {
            let chars = cell.chars().count().clamp(4, 40) as f32;
            weights[c] = weights[c].max(chars);
        }
    }
    let w_sum: f32 = weights.iter().sum::<f32>().max(1.0_f32);
    let target = avail.max((columns as f32) * 84.0_f32);
    let mut col_widths: Vec<f32> = weights
        .iter()
        .map(|w| ((w / w_sum) * target).clamp(72.0_f32, 290.0_f32))
        .collect();
    let sum_w: f32 = col_widths.iter().sum();
    if sum_w < avail - 2.0_f32 && sum_w > 0.0_f32 {
        let scale = (avail - 2.0_f32) / sum_w;
        for w in &mut col_widths {
            *w *= scale;
        }
    }
    let total_w: f32 = col_widths.iter().sum();
    let zebra = if dark {
        p.panel.lerp_to_gamma(p.field, 0.50_f32)
    } else {
        p.panel.lerp_to_gamma(p.header, 0.36_f32)
    };
    let row_count = rows.len();

    let plate = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            egui::ScrollArea::horizontal()
                .id_salt(("office-doc-table", table_id, columns, row_count))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_min_width(total_w);
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    for (r_idx, row) in rows.iter().enumerate() {
                        let is_hdr = has_header && r_idx == 0;
                        let bg_slot = ui.painter().add(egui::Shape::Noop);
                        let row_resp = ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            for (c_idx, &col_w) in col_widths.iter().enumerate() {
                                let text = row.get(c_idx).map(String::as_str).unwrap_or("");
                                let inner_w = (col_w - 16.0_f32).max(24.0_f32);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(col_w, 0.0_f32),
                                    egui::Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(col_w);
                                        egui::Frame::NONE
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_max_width(inner_w);
                                                let fmt = egui::TextFormat {
                                                    font_id: FontId::proportional(
                                                        theme::SMALL_TEXT
                                                            + if is_hdr { 0.4_f32 } else { 0.0_f32 },
                                                    ),
                                                    color: p.text,
                                                    ..Default::default()
                                                };
                                                let mut job = egui::text::LayoutJob::default();
                                                job.wrap.max_width = inner_w;
                                                append_highlighted(
                                                    &mut job,
                                                    text,
                                                    &fmt,
                                                    needle_lower,
                                                    p,
                                                    dark,
                                                );
                                                ui.add(egui::Label::new(job).selectable(true));
                                            });
                                    },
                                );
                            }
                        });
                        let row_rect = Rect::from_min_max(
                            row_resp.response.rect.min,
                            egui::pos2(
                                row_resp.response.rect.left() + total_w,
                                row_resp.response.rect.bottom(),
                            ),
                        );
                        let fill = if is_hdr {
                            Some(p.header)
                        } else if r_idx % 2 == 1 {
                            Some(zebra)
                        } else {
                            None
                        };
                        if let Some(bg) = fill {
                            ui.painter().set(
                                bg_slot,
                                egui::epaint::RectShape::filled(row_rect, CornerRadius::ZERO, bg),
                            );
                        }
                        let mut vx = row_rect.left();
                        for &w in col_widths.iter().take(columns.saturating_sub(1)) {
                            vx += w;
                            ui.painter().line_segment(
                                [
                                    egui::pos2(vx, row_rect.top()),
                                    egui::pos2(vx, row_rect.bottom()),
                                ],
                                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.85_f32)),
                            );
                        }
                        if r_idx + 1 < row_count {
                            let stroke = if is_hdr {
                                Stroke::new(1.0_f32, p.border)
                            } else {
                                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.85_f32))
                            };
                            ui.painter().line_segment(
                                [
                                    egui::pos2(row_rect.left(), row_rect.bottom()),
                                    egui::pos2(row_rect.right(), row_rect.bottom()),
                                ],
                                stroke,
                            );
                        }
                    }
                });
        });
    design::specimen_card_chrome(ui.painter(), plate.response.rect, 6.0_f32, None, p, dark);
}

// ---------------------------------------------------------------------------
// Shared UI Chrome Helpers
// ---------------------------------------------------------------------------

fn card_shadow(dark: bool) -> egui::Shadow {
    if dark {
        egui::Shadow::NONE
    } else {
        egui::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_black_alpha(12),
        }
    }
}

/// Sleek 28px frameless hairline strip (`2px` top + `24px` height-bounded `Sides` + `1px` bottom + `1px` hairline).
fn slim_hairline_strip(
    ui: &mut Ui,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0_f32;
        ui.add_space(2.0_f32);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            egui::Sides::new()
                .shrink_left()
                .height(24.0_f32)
                .spacing(8.0_f32)
                .show(ui, add_left, add_right);
        });
        ui.add_space(1.0_f32);
        design::divider_h(ui);
    });
}

fn compact_seg_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    p: theme::Palette,
) -> egui::Response {
    let fill = if active { p.selection } else { Color32::TRANSPARENT };
    let fg = if active {
        p.ink_on(p.accent, fill)
    } else {
        p.muted
    };
    let mut rt = RichText::new(label).size(11.5_f32).color(fg);
    if active {
        rt = rt.strong();
    }
    let mut btn = egui::Button::new(rt)
        .small()
        .corner_radius(4)
        .wrap_mode(egui::TextWrapMode::Extend);
    if active {
        btn = btn
            .fill(fill)
            .stroke(Stroke::new(0.75_f32, p.accent.gamma_multiply(0.45_f32)));
    } else {
        btn = btn.frame_when_inactive(false);
    }
    ui.add(btn)
}

fn page_matches_query(pg: &Page, needle_lower: &str) -> bool {
    let body_hit = match &pg.body {
        PageBody::Document(blocks) => blocks.iter().any(|b| b.count_matches(needle_lower) > 0),
        _ => false,
    };
    body_hit
        || pg
            .notes
            .as_deref()
            .is_some_and(|notes| count_ci(notes, needle_lower) > 0)
}

fn tinted_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.11_f32);
    let fg = p.ink_on(color, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.30_f32)))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0_f32).color(fg))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            );
        });
}

fn neutral_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let _ = neutral_pill_resp(ui, text, color, p);
}

fn neutral_pill_resp(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) -> egui::Response {
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0_f32).color(color))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            )
        })
        .response
}

fn copy_button_with_feedback(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    hover: &str,
    on_copy: impl FnOnce() -> String,
) {
    let now = ui.input(|i| i.time);
    let until = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(0.0);
    let copied = now < until;
    if copied {
        let remaining_ms = ((until - now) * 1000.0).clamp(50.0, 1500.0) as u64;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(remaining_ms));
    }
    let p = theme::palette(ui);
    let text = if copied {
        RichText::new("Copied ✓")
            .size(theme::SMALL_TEXT)
            .color(p.ink(theme::GREEN))
    } else {
        RichText::new(label).size(theme::SMALL_TEXT)
    };
    if ui
        .add(egui::Button::new(text).small())
        .on_hover_text(hover)
        .clicked()
    {
        ui.ctx().copy_text(on_copy());
        ui.data_mut(|d| d.insert_temp(id, now + 1.4_f64));
    }
}

fn render_status_plate(
    ui: &mut Ui,
    badge: &str,
    color: Color32,
    headline: &str,
    detail: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let plate = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(DOC_PLATE_MAX_W).max(1.0_f32));
            ui.horizontal_wrapped(|ui| {
                tinted_pill(ui, badge, color, p);
                ui.label(RichText::new(headline).size(15.5_f32).strong().color(p.text));
            });
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(detail)
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                )
                .wrap(),
            );
        });
    design::specimen_card_chrome(
        ui.painter(),
        plate.response.rect,
        8.0_f32,
        Some(color),
        p,
        dark,
    );
}

fn paint_heading_underline(ui: &mut Ui, p: theme::Palette) {
    let avail = ui.available_width().max(16.0_f32);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 4.0_f32), egui::Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0_f32, p.hairline),
    );
    let cap_end = (rect.left() + 44.0_f32).min(rect.right());
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(cap_end, y)],
        Stroke::new(1.75_f32, p.accent.gamma_multiply(0.75_f32)),
    );
}

fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    text: &str,
    base_fmt: &egui::TextFormat,
    needle_lower: &str,
    p: theme::Palette,
    dark: bool,
) {
    if needle_lower.is_empty() || text.is_empty() {
        job.append(text, 0.0_f32, base_fmt.clone());
        return;
    }
    let hl_bg = p.amber.gamma_multiply(if dark { 0.36_f32 } else { 0.30_f32 });
    let mut hl_fmt = base_fmt.clone();
    hl_fmt.background = hl_bg;
    hl_fmt.color = p.ink_on(p.text, hl_bg);
    hl_fmt.expand_bg = 1.5_f32;

    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        if lower.contains(needle_lower) {
            job.append(text, 0.0_f32, hl_fmt);
        } else {
            job.append(text, 0.0_f32, base_fmt.clone());
        }
        return;
    }
    let mut cursor = 0_usize;
    let mut lower_cursor = 0_usize;
    while let Some(rel) = lower[lower_cursor..].find(needle_lower) {
        let start = lower_cursor + rel;
        let end = start + needle_lower.len();
        if text.is_char_boundary(start) && text.is_char_boundary(end) {
            if start > cursor {
                job.append(&text[cursor..start], 0.0_f32, base_fmt.clone());
            }
            job.append(&text[start..end], 0.0_f32, hl_fmt.clone());
            cursor = end;
        }
        lower_cursor = end;
        if lower_cursor >= lower.len() {
            break;
        }
    }
    if cursor < text.len() {
        job.append(&text[cursor..], 0.0_f32, base_fmt.clone());
    }
}

// ---------------------------------------------------------------------------
// XML Extraction: DOCX, PPTX, ODT, ODP
// ---------------------------------------------------------------------------

const MAX_OFFICE_XML_MEMBER_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OFFICE_ARCHIVE_XML_BYTES: u64 = 64 * 1024 * 1024;

fn parse_office_xml(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 500_000,
        },
    )
    .map_err(|e| e.to_string())
}

fn xml_member(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
    remaining_budget: &mut u64,
) -> Result<String, String> {
    let mut entry = zip.by_name(name).map_err(|e| e.to_string())?;
    let cap = MAX_OFFICE_XML_MEMBER_BYTES.min(*remaining_budget);
    let mut raw = Vec::new();
    entry
        .by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    let read_len = raw.len() as u64;
    if read_len > MAX_OFFICE_XML_MEMBER_BYTES {
        return Err("This XML part is too large for the reading view.".into());
    }
    if read_len > *remaining_budget {
        return Err("Archive XML content exceeds the 64 MiB reading-view budget.".into());
    }
    *remaining_budget = remaining_budget.saturating_sub(read_len);
    String::from_utf8(raw).map_err(|e| format!("Invalid UTF-8 in XML part: {e}"))
}

fn blocks_plain_text(blocks: &[DocBlock]) -> String {
    let mut out = String::new();
    for b in blocks {
        b.plain_text(&mut out);
    }
    out
}

fn first_slide_title(blocks: &[DocBlock]) -> Option<String> {
    for b in blocks {
        if let DocBlock::Heading { text, .. } = b {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    for b in blocks {
        if let DocBlock::Paragraph { text, .. } = b {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn ooxml_paragraph_text(p: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for node in p.descendants() {
        if node.is_text() {
            if node.parent_element().map(|n| n.tag_name().name()) == Some("t") {
                text.push_str(node.text().unwrap_or_default());
            }
        } else {
            match node.tag_name().name() {
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                _ => {}
            }
        }
    }
    text
}

fn docx_heading_level(p: roxmltree::Node<'_, '_>) -> Option<u8> {
    let ppr = p.children().find(|n| n.tag_name().name() == "pPr")?;
    for child in ppr.children().filter(|n| n.is_element()) {
        if child.tag_name().name() == "pStyle" {
            if let Some(val) = child.attributes().find(|a| a.name() == "val").map(|a| a.value()) {
                let lower = val.to_ascii_lowercase();
                if lower == "title" || lower == "heading1" || lower == "heading 1" {
                    return Some(1);
                }
                if lower == "subtitle" || lower == "heading2" || lower == "heading 2" {
                    return Some(2);
                }
                if lower == "heading3" || lower == "heading 3" {
                    return Some(3);
                }
                if lower.starts_with("heading") {
                    let digits: String = lower.chars().filter(char::is_ascii_digit).collect();
                    let lvl = digits.parse::<u8>().unwrap_or(4).clamp(1, 4);
                    return Some(lvl);
                }
            }
        }
        if child.tag_name().name() == "outlineLvl" {
            if let Some(val) = child
                .attributes()
                .find(|a| a.name() == "val")
                .and_then(|a| a.value().parse::<u8>().ok())
            {
                if val <= 5 {
                    return Some((val + 1).clamp(1, 4));
                }
            }
        }
    }
    None
}

fn docx_list_depth(p: roxmltree::Node<'_, '_>) -> Option<usize> {
    let ppr = p.children().find(|n| n.tag_name().name() == "pPr")?;
    if let Some(num_pr) = ppr.children().find(|n| n.tag_name().name() == "numPr") {
        let ilvl = num_pr
            .children()
            .find(|n| n.tag_name().name() == "ilvl")
            .and_then(|n| n.attributes().find(|a| a.name() == "val"))
            .and_then(|a| a.value().parse::<usize>().ok())
            .unwrap_or(0);
        return Some(ilvl.min(6));
    }
    if let Some(style) = ppr
        .children()
        .find(|n| n.tag_name().name() == "pStyle")
        .and_then(|n| n.attributes().find(|a| a.name() == "val"))
        .map(|a| a.value().to_ascii_lowercase())
    {
        if style.contains("listbullet") || style.contains("listparagraph") || style.contains("listnumber") {
            return Some(0);
        }
    }
    None
}

fn docx_table(tbl: roxmltree::Node<'_, '_>) -> Option<DocBlock> {
    let mut rows = Vec::new();
    let mut explicit_header = false;
    for tr in tbl.children().filter(|n| n.tag_name().name() == "tr") {
        if rows.is_empty()
            && tr
                .children()
                .find(|n| n.tag_name().name() == "trPr")
                .is_some_and(|pr| pr.children().any(|n| n.tag_name().name() == "tblHeader"))
        {
            explicit_header = true;
        }
        let mut cells = Vec::new();
        for tc in tr.children().filter(|n| n.tag_name().name() == "tc") {
            let mut parts = Vec::new();
            for p in tc.children().filter(|n| n.tag_name().name() == "p") {
                let text = ooxml_paragraph_text(p);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_owned());
                }
            }
            cells.push(parts.join("\n"));
        }
        if cells.iter().any(|c| !c.is_empty()) {
            rows.push(cells);
        }
    }
    if rows.is_empty() {
        return None;
    }
    let has_header = explicit_header || rows.len() > 1;
    Some(DocBlock::Table { rows, has_header })
}

fn collect_docx_container(container: roxmltree::Node<'_, '_>, out: &mut Vec<DocBlock>) {
    for child in container.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "p" => {
                let text = ooxml_paragraph_text(child);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(level) = docx_heading_level(child) {
                    out.push(DocBlock::Heading {
                        level,
                        text: trimmed.to_owned(),
                    });
                } else {
                    out.push(DocBlock::Paragraph {
                        text: trimmed.to_owned(),
                        list_depth: docx_list_depth(child),
                    });
                }
            }
            "tbl" => {
                if let Some(tbl) = docx_table(child) {
                    out.push(tbl);
                }
            }
            "sdt" => {
                if let Some(content) = child.children().find(|n| n.tag_name().name() == "sdtContent") {
                    collect_docx_container(content, out);
                }
            }
            _ => {}
        }
    }
}

fn docx_blocks(root: roxmltree::Node<'_, '_>) -> Vec<DocBlock> {
    let mut out = Vec::new();
    if let Some(body) = root.descendants().find(|n| n.tag_name().name() == "body") {
        collect_docx_container(body, &mut out);
    } else {
        collect_docx_container(root, &mut out);
    }
    out
}

fn pptx_table(tbl: roxmltree::Node<'_, '_>) -> Option<DocBlock> {
    let mut rows = Vec::new();
    for tr in tbl.children().filter(|n| n.tag_name().name() == "tr") {
        let mut cells = Vec::new();
        for tc in tr.children().filter(|n| n.tag_name().name() == "tc") {
            let mut parts = Vec::new();
            for p in tc.descendants().filter(|n| n.tag_name().name() == "p") {
                let text = ooxml_paragraph_text(p);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_owned());
                }
            }
            cells.push(parts.join("\n"));
        }
        if cells.iter().any(|c| !c.is_empty()) {
            rows.push(cells);
        }
    }
    if rows.is_empty() {
        return None;
    }
    let has_header = rows.len() > 1;
    Some(DocBlock::Table { rows, has_header })
}

fn collect_pptx_tree(container: roxmltree::Node<'_, '_>, out: &mut Vec<DocBlock>) {
    for child in container.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "sp" => {
                let ph_type = child
                    .descendants()
                    .find(|n| n.tag_name().name() == "ph")
                    .and_then(|n| n.attribute("type"))
                    .unwrap_or("");
                let is_title = matches!(ph_type, "title" | "ctrTitle");
                let is_subtitle = ph_type == "subTitle";
                let is_footer = matches!(ph_type, "ftr" | "dt" | "sldNum");
                if is_footer {
                    continue;
                }
                let Some(tx_body) = child.children().find(|n| n.tag_name().name() == "txBody")
                else {
                    continue;
                };
                for p in tx_body.children().filter(|n| n.tag_name().name() == "p") {
                    let text = ooxml_paragraph_text(p);
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if is_title {
                        out.push(DocBlock::Heading {
                            level: 1,
                            text: trimmed.to_owned(),
                        });
                    } else if is_subtitle {
                        out.push(DocBlock::Heading {
                            level: 2,
                            text: trimmed.to_owned(),
                        });
                    } else {
                        let ppr = p.children().find(|n| n.tag_name().name() == "pPr");
                        let lvl = ppr
                            .and_then(|n| n.attribute("lvl"))
                            .and_then(|v| v.parse::<usize>().ok());
                        let has_bu_none = ppr
                            .is_some_and(|n| n.children().any(|c| c.tag_name().name() == "buNone"));
                        let has_explicit_bullet = ppr.is_some_and(|n| {
                            n.children().any(|c| {
                                matches!(c.tag_name().name(), "buChar" | "buAutoNum" | "buBlip")
                            })
                        });
                        // Check if body shape paragraph is visually styled as a large heading (>= 24pt)
                        let max_sz = p
                            .descendants()
                            .filter(|n| n.tag_name().name() == "rPr")
                            .filter_map(|n| n.attribute("sz").and_then(|s| s.parse::<u32>().ok()))
                            .max()
                            .unwrap_or(0);
                        if max_sz >= 2600 && trimmed.len() <= 140 && lvl.is_none() {
                            out.push(DocBlock::Heading {
                                level: if out.is_empty() { 1 } else { 2 },
                                text: trimmed.to_owned(),
                            });
                        } else {
                            let list_depth = if has_bu_none {
                                None
                            } else if let Some(l) = lvl {
                                Some(l.min(6))
                            } else if has_explicit_bullet || ph_type == "body" {
                                Some(0)
                            } else {
                                None
                            };
                            out.push(DocBlock::Paragraph {
                                text: trimmed.to_owned(),
                                list_depth,
                            });
                        }
                    }
                }
            }
            "graphicFrame" => {
                for tbl in child.descendants().filter(|n| n.tag_name().name() == "tbl") {
                    if let Some(block) = pptx_table(tbl) {
                        out.push(block);
                    }
                }
            }
            "grpSp" => collect_pptx_tree(child, out),
            _ => {}
        }
    }
}

fn pptx_blocks(root: roxmltree::Node<'_, '_>) -> Vec<DocBlock> {
    let mut out = Vec::new();
    if let Some(sp_tree) = root.descendants().find(|n| n.tag_name().name() == "spTree") {
        collect_pptx_tree(sp_tree, &mut out);
    } else {
        collect_pptx_tree(root, &mut out);
    }
    out
}

fn resolve_zip_path(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = base_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn pptx_slide_notes(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    slide_path: &str,
    remaining_budget: &mut u64,
) -> Option<String> {
    let (dir, file) = match slide_path.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", slide_path),
    };
    let rels_path = if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    };
    let rels_xml = xml_member(zip, &rels_path, remaining_budget).ok()?;
    let rels_doc = parse_office_xml(&rels_xml).ok()?;
    let target = rels_doc
        .descendants()
        .find(|n| {
            n.has_tag_name("Relationship")
                && n.attribute("Type")
                    .is_some_and(|t| t.to_ascii_lowercase().ends_with("/notesslide"))
        })
        .and_then(|n| n.attribute("Target"))?;
    let notes_path = resolve_zip_path(dir, target);
    let notes_xml = xml_member(zip, &notes_path, remaining_budget).ok()?;
    let notes_doc = parse_office_xml(&notes_xml).ok()?;

    let mut paragraphs = Vec::new();
    for sp in notes_doc
        .descendants()
        .filter(|n| n.tag_name().name() == "sp")
    {
        let ph_type = sp
            .descendants()
            .find(|n| n.tag_name().name() == "ph")
            .and_then(|n| n.attribute("type"))
            .unwrap_or("");
        if matches!(ph_type, "sldImg" | "sldNum" | "hdr" | "ftr" | "dt") {
            continue;
        }
        let Some(tx_body) = sp.children().find(|n| n.tag_name().name() == "txBody") else {
            continue;
        };
        for p in tx_body.children().filter(|n| n.tag_name().name() == "p") {
            let text = ooxml_paragraph_text(p);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                paragraphs.push(trimmed.to_owned());
            }
        }
    }
    if paragraphs.is_empty() {
        None
    } else {
        Some(paragraphs.join("\n\n"))
    }
}

fn odp_slide_notes(slide: roxmltree::Node<'_, '_>) -> Option<String> {
    let notes_node = slide
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "notes")?;
    let mut paragraphs = Vec::new();
    for frame in notes_node
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "frame")
    {
        let class = frame
            .attributes()
            .find(|a| a.name() == "class")
            .map(|a| a.value());
        if matches!(
            class,
            Some("page" | "page-thumbnail" | "header" | "footer" | "date-time" | "page-number")
        ) {
            continue;
        }
        for p in frame
            .descendants()
            .filter(|n| n.is_element() && matches!(n.tag_name().name(), "p" | "h"))
        {
            let text = odf_text_content(p);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                paragraphs.push(trimmed.to_owned());
            }
        }
    }
    if paragraphs.is_empty() {
        None
    } else {
        Some(paragraphs.join("\n\n"))
    }
}

fn odf_text_content(node: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for n in node.descendants() {
        if n.is_text() {
            text.push_str(n.text().unwrap_or_default());
        } else {
            match n.tag_name().name() {
                "tab" => text.push('\t'),
                "line-break" => text.push('\n'),
                "s" => {
                    let count = n
                        .attributes()
                        .find(|a| a.name() == "c")
                        .and_then(|a| a.value().parse::<usize>().ok())
                        .unwrap_or(1)
                        .min(32);
                    for _ in 0..count {
                        text.push(' ');
                    }
                }
                _ => {}
            }
        }
    }
    text
}

fn odf_table(tbl: roxmltree::Node<'_, '_>) -> Option<DocBlock> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut explicit_header = false;
    let mut collect_row = |tr: roxmltree::Node<'_, '_>| {
        let mut cells: Vec<String> = Vec::new();
        for cell in tr
            .children()
            .filter(|n| matches!(n.tag_name().name(), "table-cell" | "covered-table-cell"))
        {
            let repeated = cell
                .attributes()
                .find(|a| a.name() == "number-columns-repeated")
                .and_then(|a| a.value().parse::<usize>().ok())
                .unwrap_or(1);
            let mut parts = Vec::new();
            for p in cell
                .children()
                .filter(|n| matches!(n.tag_name().name(), "p" | "h"))
            {
                let t = odf_text_content(p);
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_owned());
                }
            }
            let joined = parts.join("\n");
            // Cap trailing/blank repeated columns to avoid bloating sparse ODF tables.
            let repeat_cap = if joined.is_empty() {
                repeated.min(4)
            } else {
                repeated.min(32)
            };
            for _ in 0..repeat_cap {
                if cells.len() >= 64 {
                    break;
                }
                cells.push(joined.clone());
            }
        }
        while cells.last().is_some_and(String::is_empty) {
            cells.pop();
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
    };

    for child in tbl.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "table-header-rows" => {
                explicit_header = true;
                for tr in child.children().filter(|n| n.tag_name().name() == "table-row") {
                    collect_row(tr);
                }
            }
            "table-row" => collect_row(child),
            _ => {}
        }
    }
    if rows.is_empty() {
        return None;
    }
    let has_header = explicit_header || rows.len() > 1;
    Some(DocBlock::Table { rows, has_header })
}

fn collect_odf_nodes(
    container: roxmltree::Node<'_, '_>,
    list_depth: Option<usize>,
    pres_class: Option<&str>,
    out: &mut Vec<DocBlock>,
) {
    for child in container.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "h" => {
                let text = odf_text_content(child);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let level = child
                        .attributes()
                        .find(|a| a.name() == "outline-level")
                        .and_then(|a| a.value().parse::<u8>().ok())
                        .unwrap_or(1)
                        .clamp(1, 4);
                    out.push(DocBlock::Heading {
                        level,
                        text: trimmed.to_owned(),
                    });
                }
            }
            "p" => {
                let text = odf_text_content(child);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    if pres_class == Some("title") {
                        out.push(DocBlock::Heading {
                            level: 1,
                            text: trimmed.to_owned(),
                        });
                    } else if pres_class == Some("subtitle") {
                        out.push(DocBlock::Heading {
                            level: 2,
                            text: trimmed.to_owned(),
                        });
                    } else {
                        out.push(DocBlock::Paragraph {
                            text: trimmed.to_owned(),
                            list_depth,
                        });
                    }
                }
            }
            "list" => {
                let next_depth = Some(list_depth.map_or(0, |d| (d + 1).min(6)));
                for item in child
                    .children()
                    .filter(|n| matches!(n.tag_name().name(), "list-item" | "list-header"))
                {
                    collect_odf_nodes(item, next_depth, pres_class, out);
                }
            }
            "table" => {
                if let Some(tbl) = odf_table(child) {
                    out.push(tbl);
                }
            }
            "frame" => {
                let frame_class = child
                    .attributes()
                    .find(|a| a.name() == "class")
                    .map(|a| a.value());
                if matches!(frame_class, Some("footer" | "date-time" | "page-number")) {
                    continue;
                }
                collect_odf_nodes(child, list_depth, frame_class.or(pres_class), out);
            }
            "text-box" | "section" | "g" | "body" | "text" | "presentation" | "custom-shape" => {
                collect_odf_nodes(child, list_depth, pres_class, out);
            }
            _ => {}
        }
    }
}

fn odf_blocks(root: roxmltree::Node<'_, '_>) -> Vec<DocBlock> {
    let mut out = Vec::new();
    if root.tag_name().name() == "page" {
        collect_odf_nodes(root, None, None, &mut out);
    } else if let Some(text_root) = root.descendants().find(|n| {
        n.tag_name().name() == "text"
            && n.parent_element()
                .is_some_and(|p| p.tag_name().name() == "body")
    }) {
        collect_odf_nodes(text_root, None, None, &mut out);
    } else if let Some(text_root) = root.descendants().find(|n| n.tag_name().name() == "text") {
        collect_odf_nodes(text_root, None, None, &mut out);
    } else {
        collect_odf_nodes(root, None, None, &mut out);
    }
    out
}

fn cell_name((row, column): (u32, u32)) -> String {
    let mut n = column + 1;
    let mut chars = Vec::new();
    while n > 0 {
        n -= 1;
        chars.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    format!("{}{}", chars.into_iter().rev().collect::<String>(), row + 1)
}
