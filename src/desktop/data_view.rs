//! Structure and numeric plots without assumptions about a task's domain or units.
mod row_order;
use row_order::RowOrder;
use super::theme;
use eframe::egui::{self, RichText, Ui};
use std::collections::BTreeSet;

pub struct Dataset {
    /// Exact JSON Pointer; an empty pointer denotes the document root.
    pub pointer: String,
    pub rows: Vec<Vec<String>>,
    pub header: Option<bool>,
}

/// Shared by the full file viewer and immutable package previews.
pub(super) fn delimited_rows(text: &str, tsv: bool) -> Result<Vec<Vec<String>>, csv::Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Some instruments write fixed-width numeric columns under a .tsv filename.
    if tsv && !text.contains(['\t', '"']) {
        let rows: Vec<Vec<String>> = text.lines().filter(|line| !line.trim().is_empty())
            .map(|line| line.split_ascii_whitespace().map(str::to_owned).collect()).collect();
        if rows.len() > 1 && rows[0].len() > 1 && rows[1..].iter().all(|r|
            r.len() == rows[0].len() && r.iter().all(|v| v.parse::<f64>().is_ok())) {
            return Ok(rows);
        }
    }
    csv::ReaderBuilder::new().has_headers(false).flexible(true)
        .delimiter(if tsv { b'\t' } else { b',' }).from_reader(text.as_bytes())
        .records().map(|r| r.map(|r| r.iter().map(str::to_owned).collect())).collect()
}

/// Discover tabular representations by structure, without guessing which data
/// constitute simulation results or assigning meaning or units to columns.
pub fn json_datasets(value: &serde_json::Value) -> Vec<Dataset> {
    let mut datasets = Vec::new();
    let mut pending = vec![(String::new(), value)];
    while let Some((pointer, value)) = pending.pop() {
        if let Some(rows) = json_rows(value) {
            let header = if value.as_array().is_some_and(|items| {
                !items.is_empty() && items.iter().all(serde_json::Value::is_array)
            }) {
                None
            } else {
                Some(true)
            };
            datasets.push(Dataset { pointer: pointer.clone(), rows, header });
            // A column-array object already represents one table. Its scalar
            // columns are not additional datasets. Likewise, scalar matrix rows
            // are rows of the selected table, not hundreds of new choices.
            if value.is_object() || value.as_array().is_some_and(|items| {
                items.iter().all(|row| row.as_array().is_some_and(|cells| {
                    cells.iter().all(|cell| !cell.is_array() && !cell.is_object())
                }))
            }) {
                continue;
            }
        }
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map.iter().rev() {
                    let key = key.replace('~', "~0").replace('/', "~1");
                    pending.push((format!("{pointer}/{key}"), child));
                }
            }
            serde_json::Value::Array(items) => {
                for (index, child) in items.iter().enumerate().rev() {
                    if child.is_object() || child.is_array() {
                        pending.push((format!("{pointer}/{index}"), child));
                    }
                }
            }
            _ => {}
        }
    }
    datasets
}

/// Project JSON records or column arrays without guessing a domain schema.
pub fn json_rows(value: &serde_json::Value) -> Option<Vec<Vec<String>>> {
    let cell = |v: &serde_json::Value| {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    };
    if let Some(items) = value.as_array() {
        if items.is_empty() {
            return None;
        }
        if items.iter().all(serde_json::Value::is_object) {
            let keys: BTreeSet<_> = items
                .iter()
                .flat_map(|v| v.as_object().unwrap().keys().cloned())
                .collect();
            let keys: Vec<_> = keys.into_iter().collect();
            let mut rows = vec![keys.clone()];
            rows.extend(items.iter().map(|v| {
                keys.iter()
                    .map(|k| v.get(k).map(cell).unwrap_or_default())
                    .collect()
            }));
            return Some(rows);
        }
        if items.iter().all(serde_json::Value::is_array) {
            return Some(
                items
                    .iter()
                    .map(|v| v.as_array().unwrap().iter().map(cell).collect())
                    .collect(),
            );
        }
        if items.iter().all(|v| !v.is_object() && !v.is_array()) {
            let mut rows = vec![vec!["Value".to_owned()]];
            rows.extend(items.iter().map(|v| vec![cell(v)]));
            return Some(rows);
        }
    }
    if let Some(map) = value.as_object() {
        if map.is_empty() || !map.values().all(|column| {
            column.as_array().is_some_and(|items| {
                items.iter().all(|v| !v.is_object() && !v.is_array())
            })
        }) {
            return None;
        }
        let mut rows = vec![map.keys().cloned().collect()];
        let len = map
            .values()
            .map(|v| v.as_array().unwrap().len())
            .max()
            .unwrap_or(0);
        for i in 0..len {
            rows.push(
                map.values()
                    .map(|v| v.get(i).map(cell).unwrap_or_default())
                    .collect(),
            );
        }
        return Some(rows);
    }
    None
}

pub fn parameters(ui: &mut Ui, value: &serde_json::Value) {
    fn entry(ui: &mut Ui, key: &str, value: &serde_json::Value, depth: usize) {
        let p = theme::palette(ui);
        match value {
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(key).size(theme::SMALL_TEXT).color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.label(
                            RichText::new("{}")
                                .monospace()
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        );
                    });
                } else {
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "{key}  ·  {}",
                            counted(map.len(), "field", "fields")
                        ))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                    )
                    .default_open(depth < 2)
                    .show(ui, |ui| {
                        for (k, v) in map {
                            ui.push_id(k, |ui| entry(ui, k, v, depth + 1));
                        }
                    });
                }
            }
            serde_json::Value::Array(items) => {
                if items.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(key).size(theme::SMALL_TEXT).color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.label(
                            RichText::new("[]")
                                .monospace()
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        );
                    });
                } else {
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "{key}  ·  {}",
                            counted(items.len(), "item", "items")
                        ))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                    )
                    .show(ui, |ui| {
                        for (i, v) in items.iter().enumerate() {
                            ui.push_id(i, |ui| entry(ui, &format!("[{i}]"), v, depth + 1));
                        }
                    });
                }
            }
            _ => {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(key).size(theme::SMALL_TEXT).color(p.muted),
                        )
                        .wrap(),
                    );
                    let styled = match value {
                        serde_json::Value::Null => RichText::new("null")
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        serde_json::Value::Bool(b) => {
                            RichText::new(if *b { "true" } else { "false" })
                                .monospace()
                                .size(theme::SMALL_TEXT)
                                .color(p.ink(theme::BLUE))
                        }
                        serde_json::Value::Number(n) => RichText::new(n.to_string())
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.text),
                        serde_json::Value::String(s) => RichText::new(s.as_str())
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.text),
                        _ => RichText::new(value.to_string())
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.text),
                    };
                    ui.add(egui::Label::new(styled).selectable(true).wrap());
                });
            }
        }
    }
    entry(ui, "Parameters", value, 0);
}

type Series = Vec<(String, Vec<Option<[f64; 2]>>)>;
#[derive(Clone, Copy, PartialEq)]
enum Layout { Table, Record, Plot }

pub struct TableView {
    series: Series,
    selection: Option<(bool, Option<usize>, BTreeSet<usize>)>,
    layout: Layout,
    record: usize, // position in the current (possibly filtered) data rows
    header: bool,
    page: usize,
    x: Option<usize>,
    y: BTreeSet<usize>,
    initialized: bool,
    header_hint: Option<bool>,
    filter: String,
    filter_header: Option<bool>,
    order: RowOrder,
    unranked: usize,
    matches: Vec<usize>,
}
impl Default for TableView {
    fn default() -> Self {
        Self {
            series: Vec::new(),
            selection: None,
            layout: Layout::Table,
            record: 0,
            header: true,
            page: 0,
            x: None,
            y: BTreeSet::new(),
            initialized: false,
            header_hint: None,
            filter: String::new(),
            filter_header: None,
            order: RowOrder::default(),
            unranked: 0,
            matches: Vec::new(),
        }
    }
}
fn number(cell: &str) -> Option<f64> {
    cell.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}
impl TableView {
    pub fn with_header(header: Option<bool>) -> Self {
        Self { header_hint: header, ..Self::default() }
    }

    pub fn ui(&mut self, ui: &mut Ui, rows: &[Vec<String>]) {
        let p = theme::palette(ui);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if !self.initialized {
            self.header = self.header_hint.unwrap_or_else(|| rows
                .first()
                .is_some_and(|r| r.iter().any(|v| number(v).is_none())));
            let numeric: Vec<_> = (0..columns)
                .filter(|&c| {
                    rows.iter()
                        .skip(usize::from(self.header))
                        .any(|r| r.get(c).and_then(|v| number(v)).is_some())
                })
                .collect();
            self.x = numeric.first().copied();
            self.y.extend(numeric.iter().skip(1).copied());
            if self.y.is_empty() {
                self.y.extend(numeric);
                self.x = None;
            }
            self.initialized = true;
        }
        egui::Frame::new()
            .fill(p.header)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.layout, Layout::Table, "Table");
                    ui.selectable_value(&mut self.layout, Layout::Record, "Record")
                        .on_hover_text("Read one row with its column names and copy individual fields");
                    ui.selectable_value(&mut self.layout, Layout::Plot, "Plot");
                    ui.separator();
                    ui.checkbox(&mut self.header, "First row is column names");
                    ui.separator();
                    let data_rows = rows.len().saturating_sub(usize::from(self.header));
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            counted(data_rows, "row", "rows"),
                            counted(columns, "column", "columns")
                        ))
                        .monospace()
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    );
                });
            });
        ui.add_space(6.0_f32);
        let has_header = self.header;
        let label = |c: usize| {
            if has_header {
                rows.first()
                    .and_then(|r| r.get(c))
                    .filter(|name| !name.is_empty()).cloned()
                    .unwrap_or_else(|| format!("Column {}", c + 1))
            } else {
                format!("Column {}", c + 1)
            }
        };
        let data = &rows[usize::from(has_header).min(rows.len())..];
        if self.layout == Layout::Plot {
            if self.order.column.is_some() || !self.filter.trim().is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new("Plot uses all loaded rows in file order.")
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(2.0_f32);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Horizontal axis")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
                let combo_w = 210.0_f32.min(ui.max_rect().width().max(90.0_f32));
                egui::ComboBox::from_id_salt("plot-x")
                    .width(combo_w)
                    .truncate()
                    .selected_text(self.x.map(label).unwrap_or_else(|| "Row number".into()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.x, None, "Row number");
                        for c in 0..columns {
                            let full = label(c);
                            let short = truncate_inline(&full, 34);
                            let resp = ui.selectable_value(&mut self.x, Some(c), &short);
                            if short != full {
                                resp.on_hover_text(full);
                            }
                        }
                    });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Series")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
                for c in 0..columns {
                    let full = label(c);
                    let short = truncate_inline(&full, 30);
                    let mut enabled = self.y.contains(&c);
                    let resp = ui.checkbox(&mut enabled, &short);
                    if resp.changed() {
                        if enabled {
                            self.y.insert(c);
                        } else {
                            self.y.remove(&c);
                        }
                    }
                    if short != full {
                        resp.on_hover_text(full);
                    }
                }
            });
            ui.add_space(4.0_f32);
            let selection = (has_header, self.x, self.y.clone());
            if self.selection.as_ref() != Some(&selection) {
                self.series = self
                    .y
                    .iter()
                    .map(|&c| {
                        let points: Vec<_> = data
                            .iter()
                            .enumerate()
                            .map(|(i, r)| {
                                let x = match self.x {
                                    Some(x) => r.get(x).and_then(|v| number(v)),
                                    None => Some((i + 1) as f64),
                                }?;
                                let y = r.get(c).and_then(|v| number(v))?;
                                Some([x, y])
                            })
                            .collect();
                        (label(c), points)
                    })
                    .collect();
                self.selection = Some(selection);
            }
            let height = (ui.available_height() - 2.0_f32 * ui.spacing().interact_size.y)
                .clamp(180.0_f32, 480.0_f32);
            egui::ScrollArea::vertical()
                .id_salt("plot-viewport")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    plot(ui, &self.series, &self.x.map(label).unwrap_or_else(|| "Row number".into()), height);
                });
        } else {
            const PAGE: usize = 200;
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                let avail = ui.available_width().max(60.0_f32);
                let reserve = if self.filter.is_empty() { 0.0_f32 } else { 64.0_f32 };
                let filter_w = (avail - reserve).min(320.0_f32).max(100.0_f32).min(avail);
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Find a value in any column…")
                            .desired_width(filter_w),
                    )
                    .changed();
                if !self.filter.is_empty() && ui.small_button("Clear").clicked() {
                    self.filter.clear();
                    changed = true;
                }
            });
            let reordered = self.order.controls(ui, columns, &label);
            let filtered = !self.filter.trim().is_empty();
            let indexed = filtered || self.order.column.is_some();
            if changed || reordered || self.filter_header != Some(has_header) {
                self.page = 0;
                self.record = 0;
                self.matches.clear();
                if filtered {
                    let needle = self.filter.trim().to_lowercase();
                    self.matches.extend(data.iter().enumerate().filter_map(|(i, row)|
                        row.iter().any(|cell| cell.to_lowercase().contains(&needle)).then_some(i)));
                } else if indexed {
                    self.matches.extend(0..data.len());
                }
                self.unranked = self.order.apply(&mut self.matches, data);
                self.filter_header = Some(has_header);
            }
            let count = if indexed { self.matches.len() } else { data.len() };
            if filtered || self.unranked > 0 {
                ui.horizontal_wrapped(|ui| {
                    if filtered {
                        ui.label(
                            RichText::new(format!(
                                "Matching rows: {} of {}",
                                format_count(count),
                                format_count(data.len())
                            ))
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.accent),
                        );
                    }
                    if filtered && self.unranked > 0 {
                        ui.label(RichText::new("·").size(theme::SMALL_TEXT).color(p.muted));
                    }
                    if self.unranked > 0 {
                        ui.label(
                            RichText::new(format!(
                                "Unranked: {} · kept at the end in file order",
                                format_count(self.unranked)
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        )
                        .on_hover_text("Missing or empty cells, or cells that are not decimal numbers in a numeric sort.");
                    }
                });
            }
            if count == 0 {
                ui.add_space(6.0_f32);
                if filtered {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("No rows match the current filter.")
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        );
                        if ui.small_button("Clear filter").clicked() {
                            self.filter.clear();
                            self.filter_header = None;
                        }
                    });
                } else {
                    ui.label(
                        RichText::new("No data rows.")
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    );
                }
                return;
            }
            if self.layout == Layout::Record {
                self.record = self.record.min(count - 1);
                ui.add_space(2.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            self.record > 0,
                            egui::Button::new(RichText::new("Previous").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .clicked()
                    {
                        self.record -= 1;
                    }
                    let mut position = self.record + 1;
                    ui.add(egui::DragValue::new(&mut position).range(1..=count))
                        .on_hover_text("Go to a record in the current results");
                    self.record = position - 1;
                    ui.label(
                        RichText::new(format!("of {}", format_count(count)))
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    );
                    if ui
                        .add_enabled(
                            position < count,
                            egui::Button::new(RichText::new("Next").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .clicked()
                    {
                        self.record += 1;
                    }
                });
                ui.add_space(4.0_f32);
                self.page = self.record / PAGE;
                let index = if indexed { self.matches[self.record] } else { self.record };
                record_sheet(ui, index, &data[index], columns, &label, self.order.column);
                return;
            }
            let pages = count.div_ceil(PAGE).max(1);
            self.page = self.page.min(pages - 1);
            let page_start = self.page * PAGE;
            let page_end = ((self.page + 1) * PAGE).min(count);
            if pages > 1 {
                ui.add_space(2.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            self.page > 0,
                            egui::Button::new(
                                RichText::new("Previous rows").size(theme::SMALL_TEXT),
                            )
                            .small(),
                        )
                        .clicked()
                    {
                        self.page -= 1;
                        self.record = self.page * PAGE;
                    }
                    ui.label(
                        RichText::new(format!(
                            "Page {} / {}",
                            format_count(self.page + 1),
                            format_count(pages)
                        ))
                        .monospace()
                        .size(theme::SMALL_TEXT),
                    );
                    if ui
                        .add_enabled(
                            self.page + 1 < pages,
                            egui::Button::new(RichText::new("Next rows").size(theme::SMALL_TEXT))
                                .small(),
                        )
                        .clicked()
                    {
                        self.page += 1;
                        self.record = self.page * PAGE;
                    }
                    ui.label(
                        RichText::new(format!(
                            "·  Rows {}–{} of {}",
                            format_count(page_start + 1),
                            format_count(page_end),
                            format_count(count)
                        ))
                        .monospace()
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    );
                });
            }
            ui.add_space(4.0_f32);
            let sorted_col = self.order.column;
            egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .id_salt("data-table-scroll")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            egui::Grid::new("data-table")
                                .striped(true)
                                .min_col_width(40.0_f32)
                                .spacing([16.0_f32, 6.0_f32])
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("#")
                                            .monospace()
                                            .size(theme::SMALL_TEXT)
                                            .strong()
                                            .color(p.muted),
                                    )
                                    .on_hover_text(
                                        "Original data row number, not its rank. Click a row number to inspect its full record.",
                                    );
                                    // Put the chosen field next to its original row number, including
                                    // on narrow screens. This is a view; keep all the other columns.
                                    let fields = || {
                                        sorted_col.into_iter().chain(
                                            (0..columns).filter(|&c| Some(c) != sorted_col),
                                        )
                                    };
                                    for c in fields() {
                                        let full = label(c);
                                        let short = truncate_inline(&full, 36);
                                        let color = if Some(c) == sorted_col {
                                            p.accent
                                        } else {
                                            p.text
                                        };
                                        let resp = ui.add(
                                            egui::Label::new(
                                                RichText::new(&short)
                                                    .size(theme::SMALL_TEXT)
                                                    .strong()
                                                    .color(color),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                        );
                                        if short != full || Some(c) == sorted_col {
                                            resp.on_hover_text(full);
                                        }
                                    }
                                    ui.end_row();
                                    for position in page_start..page_end {
                                        let i = if indexed { self.matches[position] } else { position };
                                        let row = &data[i];
                                        if ui
                                            .link(
                                                RichText::new(format_count(i + 1))
                                                    .monospace()
                                                    .size(theme::SMALL_TEXT),
                                            )
                                            .on_hover_text("Read this record")
                                            .clicked()
                                        {
                                            self.record = position;
                                            self.layout = Layout::Record;
                                        }
                                        for c in fields() {
                                            let raw =
                                                row.get(c).map(String::as_str).unwrap_or("");
                                            if raw.is_empty() {
                                                ui.label(
                                                    RichText::new("—")
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.muted.gamma_multiply(0.45_f32)),
                                                );
                                            } else if number(raw).is_some() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(raw)
                                                            .monospace()
                                                            .size(theme::SMALL_TEXT),
                                                    )
                                                    .selectable(true)
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                                );
                                            } else if !raw.contains(['\n', '\r'])
                                                && raw.chars().count() <= 64
                                            {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(raw)
                                                            .size(theme::SMALL_TEXT),
                                                    )
                                                    .selectable(true)
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                                );
                                            } else {
                                                let excerpt = cell_excerpt(raw, 64);
                                                let resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(excerpt)
                                                                .size(theme::SMALL_TEXT),
                                                        )
                                                        .selectable(true)
                                                        .wrap_mode(egui::TextWrapMode::Extend),
                                                    )
                                                    .on_hover_text(hover_excerpt(raw, 1200));
                                                resp.context_menu(|ui| {
                                                    if ui.button("Copy full cell value").clicked() {
                                                        ui.ctx().copy_text(raw.to_owned());
                                                        ui.close();
                                                    }
                                                });
                                            }
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                });
        }
    }
}

/// A vertical reading surface for wide registers, including long filenames and
/// hashes. Labels are presentation; copying always takes the parsed cell verbatim.
fn record_sheet(ui: &mut Ui, index: usize, row: &[String], columns: usize, label: &impl Fn(usize) -> String, first: Option<usize>) {
    let palette = theme::palette(ui);
    let populated = (0..columns)
        .filter(|&c| row.get(c).is_some_and(|v| !v.is_empty()))
        .count();
    egui::ScrollArea::vertical()
        .id_salt(("record-sheet", index))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(egui::Stroke::new(1.0_f32, palette.border))
                .inner_margin(12)
                .corner_radius(6)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Row {}", format_count(index + 1)))
                                .size(theme::BODY_TEXT)
                                .strong(),
                        );
                        ui.label(
                            RichText::new(format!(
                                "·  {} of {} populated",
                                format_count(populated),
                                counted(columns, "field", "fields")
                            ))
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(palette.muted),
                        );
                    });
                    for c in first.into_iter().chain((0..columns).filter(|&c| first != Some(c))) {
                        ui.separator();
                        let name = label(c);
                        let cell = row.get(c);
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&name)
                                        .size(theme::SMALL_TEXT)
                                        .strong()
                                        .color(if first == Some(c) {
                                            palette.accent
                                        } else {
                                            palette.muted
                                        }),
                                )
                                .wrap(),
                            );
                            if let Some(value) = cell {
                                if ui
                                    .small_button("Copy")
                                    .on_hover_text(format!("Copy {name}"))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(value.clone());
                                }
                            }
                        });
                        match cell {
                            None => {
                                ui.label(
                                    RichText::new("No cell in this row")
                                        .size(theme::SMALL_TEXT)
                                        .color(palette.muted),
                                );
                            }
                            Some(v) if v.is_empty() => {
                                ui.label(
                                    RichText::new("Empty value")
                                        .size(theme::SMALL_TEXT)
                                        .color(palette.muted),
                                );
                            }
                            Some(v) => {
                                let text = if number(v).is_some() {
                                    RichText::new(v.as_str())
                                        .monospace()
                                        .size(theme::MONO_TEXT)
                                } else {
                                    RichText::new(v.as_str()).size(theme::BODY_TEXT)
                                };
                                ui.add(egui::Label::new(text).selectable(true).wrap());
                            }
                        }
                    }
                });
        });
}

fn plot(ui: &mut Ui, series: &[(String, Vec<Option<[f64; 2]>>)], x_label: &str, height: f32) {
    let p = theme::palette(ui);
    let colors = [
        theme::BLUE,
        theme::ACCENT,
        theme::GREEN,
        egui::Color32::from_rgb(186, 148, 220),
        egui::Color32::from_rgb(235, 198, 112),
    ];
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for point in series
        .iter()
        .flat_map(|(_, points)| points.iter().flatten())
    {
        for axis in 0..2 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }
    if !min[0].is_finite() {
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Choose columns containing finite numbers to plot. Units come from your column names.",
                )
                .size(theme::SMALL_TEXT)
                .color(p.muted),
            )
            .wrap(),
        );
        return;
    }
    // Normalize before subtracting so finite extreme values cannot overflow.
    let scale = std::array::from_fn::<_, 2, _>(|i| min[i].abs().max(max[i].abs()).max(1.0_f64));
    for axis in 0..2 {
        min[axis] /= scale[axis];
        max[axis] /= scale[axis];
    }
    for axis in 0..2 {
        if min[axis] == max[axis] {
            min[axis] -= 0.5_f64;
            max[axis] += 0.5_f64;
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0_f32;
        for (i, (label, _)) in series.iter().enumerate() {
            let raw_color = colors[i % colors.len()];
            let ink_color = p.ink(raw_color);
            let short = truncate_inline(label, 32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let (dot, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(8.0_f32), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5_f32, raw_color);
                let resp = ui.label(
                    RichText::new(&short)
                        .size(theme::SMALL_TEXT)
                        .color(ink_color),
                );
                if short != *label {
                    resp.on_hover_text(label);
                }
            });
        }
    });
    ui.add_space(4.0_f32);
    let outer_w = ui.available_width().max(1.0_f32);
    let (outer, response) =
        ui.allocate_exact_size(egui::vec2(outer_w, height), egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(outer);
    painter.rect_filled(outer, 6, p.panel);
    painter.rect_stroke(
        outer,
        6,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let left_pad = 72.0_f32.min(outer.width() * 0.35_f32);
    let right_pad = 18.0_f32;
    let top_pad = 14.0_f32;
    let bottom_pad = 44.0_f32;
    if outer.width() <= left_pad + right_pad + 32.0_f32
        || outer.height() <= top_pad + bottom_pad + 24.0_f32
    {
        painter.text(
            outer.center(),
            egui::Align2::CENTER_CENTER,
            "Widen pane to view plot",
            egui::FontId::proportional(theme::SMALL_TEXT),
            p.muted,
        );
        return;
    }
    let rect = egui::Rect::from_min_max(
        outer.min + egui::vec2(left_pad, top_pad),
        outer.max - egui::vec2(right_pad, bottom_pad),
    );
    painter.rect_filled(rect, 2, p.field);
    let tick_font = egui::FontId::monospace(11.0_f32);
    let grid_stroke = egui::Stroke::new(1.0_f32, p.border.gamma_multiply(0.55_f32));
    for i in 0..=4_usize {
        let t = i as f32 / 4.0_f32;
        let y = rect.bottom() - rect.height() * t;
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            grid_stroke,
        );
        let value = (min[1] + (max[1] - min[1]) * t as f64) * scale[1];
        painter.text(
            egui::pos2(rect.left() - 6.0_f32, y),
            egui::Align2::RIGHT_CENTER,
            format_tick(value),
            tick_font.clone(),
            p.muted,
        );
    }
    let x_steps: usize = if rect.width() < 260.0_f32 { 2 } else { 4 };
    for i in 0..=x_steps {
        let t = i as f32 / x_steps as f32;
        let x = rect.left() + rect.width() * t;
        if i > 0 && i < x_steps {
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                grid_stroke,
            );
        }
        let align = if i == 0 {
            egui::Align2::LEFT_TOP
        } else if i == x_steps {
            egui::Align2::RIGHT_TOP
        } else {
            egui::Align2::CENTER_TOP
        };
        let value = (min[0] + (max[0] - min[0]) * t as f64) * scale[0];
        painter.text(
            egui::pos2(x, rect.bottom() + 6.0_f32),
            align,
            format_tick(value),
            tick_font.clone(),
            p.muted,
        );
    }
    painter.rect_stroke(
        rect,
        2,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let x_galley = egui::WidgetText::from(
        RichText::new(x_label)
            .size(theme::SMALL_TEXT)
            .color(p.muted),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width().max(1.0_f32),
        egui::TextStyle::Small,
    );
    let x_pos = egui::pos2(
        rect.center().x - x_galley.size().x * 0.5_f32,
        outer.bottom() - x_galley.size().y - 5.0_f32,
    );
    painter.galley(x_pos, x_galley, p.muted);
    let position = |point: [f64; 2]| {
        egui::pos2(
            rect.left()
                + ((point[0] / scale[0] - min[0]) / (max[0] - min[0])) as f32 * rect.width(),
            rect.bottom()
                - ((point[1] / scale[1] - min[1]) / (max[1] - min[1])) as f32 * rect.height(),
        )
    };
    let mut nearest: Option<(f32, &str, egui::Color32, [f64; 2], egui::Pos2)> = None;
    let hover = response.hover_pos().filter(|cursor| rect.contains(*cursor));
    let pixels = ui.ctx().pixels_per_point();
    let plot_painter = ui.painter().with_clip_rect(rect);
    for (n, (label, values)) in series.iter().enumerate() {
        let color = colors[n % colors.len()];
        for segment in values
            .split(Option::is_none)
            .filter(|segment| !segment.is_empty())
        {
            let dense = segment.len() as f32 > rect.width() * pixels;
            let mut line = Vec::new();
            let mut bin = PixelColumn::default();
            for (i, value) in segment.iter().flatten().enumerate() {
                let point = position(*value);
                if dense {
                    bin.push(i, point, (point.x * pixels).floor() as i64, &mut line);
                } else {
                    plot_painter.circle_filled(point, 2.0_f32, color);
                    line.push(point);
                }
                if let Some(cursor) = hover {
                    let distance = cursor.distance_sq(point);
                    if nearest.as_ref().is_none_or(|item| distance < item.0) {
                        nearest = Some((distance, label, color, *value, point));
                    }
                }
            }
            bin.flush(&mut line);
            if line.len() > 1 {
                plot_painter.add(egui::Shape::line(line, egui::Stroke::new(1.5_f32, color)));
            }
        }
    }
    if let Some((_, label, color, value, point)) = nearest {
        painter.circle_filled(point, 3.5_f32, color);
        painter.circle_stroke(point, 5.5_f32, egui::Stroke::new(1.2_f32, p.text));
        response.on_hover_text(format!(
            "{label}\n{x_label}: {}\nValue: {}",
            value[0], value[1]
        ));
    }
    let missing: usize = series
        .iter()
        .map(|(_, v)| v.iter().filter(|p| p.is_none()).count())
        .sum();
    if missing > 0 {
        ui.add_space(4.0_f32);
        let note = if missing == 1 {
            "1 missing or nonnumeric value is shown as a gap. Points follow file order.".to_owned()
        } else {
            format!(
                "{} missing or nonnumeric values are shown as gaps. Points follow file order.",
                format_count(missing)
            )
        };
        ui.add(
            egui::Label::new(
                RichText::new(note)
                    .size(theme::SMALL_TEXT)
                    .color(p.muted),
            )
            .wrap(),
        );
    }
}

fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn counted(n: usize, singular: &str, plural: &str) -> String {
    format!(
        "{} {}",
        format_count(n),
        if n == 1 { singular } else { plural }
    )
}

fn truncate_inline(text: &str, max_chars: usize) -> String {
    super::document::truncate_words(text, max_chars)
}

fn cell_excerpt(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(max_chars.min(text.len()) + 3);
    let mut count = 0_usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if count >= max_chars {
            let next = if ch == '\r' || ch == '\n' { ' ' } else { ch };
            return super::document::truncate_head(out, Some(next), max_chars);
        }
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
            count += 1;
        } else if ch == '\n' {
            out.push(' ');
            count += 1;
        } else {
            out.push(ch);
            count += 1;
        }
    }
    out
}

fn hover_excerpt(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    let Some(next) = chars.next() else {
        return head;
    };
    let mut out = super::document::truncate_head(head, Some(next), max_chars);
    out.push_str("\n\nOpen the row record or right-click to copy the full value.");
    out
}

fn format_tick(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let abs = v.abs();
    if abs < 1e-12_f64 {
        "0".to_owned()
    } else if !(1e-2_f64..1e5_f64).contains(&abs) {
        format!("{v:.2e}")
    } else if (v - v.round()).abs() < 1e-6_f64 {
        format!("{:.0}", v)
    } else if abs >= 100.0_f64 {
        format!("{v:.1}")
    } else if abs >= 1.0_f64 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    }
}

// Draw the first, last and both extrema in each contiguous screen-pixel
// column, in source order. Hover and the table still use every input sample.
#[derive(Default)]
struct PixelColumn {
    x: Option<i64>,
    first: (usize, egui::Pos2),
    last: (usize, egui::Pos2),
    low: (usize, egui::Pos2),
    high: (usize, egui::Pos2),
}
impl PixelColumn {
    fn push(&mut self, index: usize, point: egui::Pos2, x: i64, line: &mut Vec<egui::Pos2>) {
        let sample = (index, point);
        if self.x != Some(x) {
            self.flush(line);
            self.x = Some(x);
            self.first = sample;
            self.low = sample;
            self.high = sample;
        }
        self.last = sample;
        if point.y < self.low.1.y {
            self.low = sample;
        }
        if point.y > self.high.1.y {
            self.high = sample;
        }
    }
    fn flush(&mut self, line: &mut Vec<egui::Pos2>) {
        if self.x.take().is_none() {
            return;
        }
        let mut samples = [self.first, self.low, self.high, self.last];
        samples.sort_unstable_by_key(|sample| sample.0);
        let mut previous = None;
        for (index, point) in samples {
            if previous != Some(index) {
                line.push(point);
            }
            previous = Some(index);
        }
    }
}
