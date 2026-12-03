//! Structure and numeric plots without assumptions about a task's domain or units.
mod row_order;
use super::{design, theme};
use eframe::egui::{self, Align, Color32, FontId, RichText, Stroke, Ui};
use row_order::RowOrder;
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
                            .color(p.ink(p.amber)),
                        serde_json::Value::String(s) => RichText::new(s.as_str())
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.ink(theme::GREEN)),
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
    selected_row: Option<usize>, // original index in `rows` (invariant across sort/filter/header)
    selected_col: Option<usize>, // focused column index (0..columns) for `record_sheet`
    scroll_to_selected: bool,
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
            selected_row: None,
            selected_col: None,
            scroll_to_selected: false,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColKind {
    Numeric,
    Designator,
    CodeToken,
    Text,
}

fn is_numeric_cell(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    if number(s).is_some() {
        return true;
    }
    let mut rest = s;
    for prefix in ["<=", ">=", "±", "$", "€", "£", "¥", "~", "<", ">", "+", "-"] {
        if let Some(after) = rest.strip_prefix(prefix) {
            rest = after.trim_start();
            break;
        }
    }
    if let Some(after) = rest.strip_prefix(['+', '-']) {
        rest = after;
    }
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let starts_num = bytes[0].is_ascii_digit()
        || (bytes[0] == b'.' && bytes.get(1).is_some_and(u8::is_ascii_digit));
    if !starts_num {
        return false;
    }
    let mut i = 0_usize;
    let mut saw_digit = false;
    let mut saw_dot = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => {
                saw_digit = true;
                i += 1;
            }
            b'.' if !saw_dot => {
                saw_dot = true;
                i += 1;
            }
            b',' if saw_digit
                && !saw_dot
                && bytes.get(i + 1..i + 4).is_some_and(|g| {
                    g.len() == 3 && g.iter().all(u8::is_ascii_digit)
                }) =>
            {
                i += 1;
            }
            _ => break,
        }
    }
    if !saw_digit {
        return false;
    }
    if matches!(bytes.get(i).copied(), Some(b'e' | b'E')) {
        let mut exp_i = i + 1;
        if matches!(bytes.get(exp_i).copied(), Some(b'+' | b'-')) {
            exp_i += 1;
        }
        let exp_start = exp_i;
        while bytes.get(exp_i).is_some_and(u8::is_ascii_digit) {
            exp_i += 1;
        }
        if exp_i > exp_start {
            i = exp_i;
        }
    }
    let tail = rest[i..].trim();
    if tail.is_empty() {
        return true;
    }
    let tail_chars = tail.chars().count();
    tail_chars <= 6
        && !tail.chars().any(char::is_whitespace)
        && !tail.chars().any(|c| c.is_ascii_digit())
}

fn is_designator_token(token: &str) -> bool {
    let t = token.trim();
    let bytes = t.as_bytes();
    if bytes.len() < 2 || bytes.len() > 10 {
        return false;
    }
    let mut i = 0_usize;
    while i < bytes.len() && bytes[i].is_ascii_uppercase() {
        i += 1;
    }
    if !(1..=4).contains(&i) {
        return false;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let digits = i - digit_start;
    if !(1..=5).contains(&digits) {
        return false;
    }
    if i == bytes.len() {
        return true;
    }
    i + 1 == bytes.len() && bytes[i].is_ascii_uppercase()
}

fn is_designator_cell(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.contains(['\n', '\r']) {
        return false;
    }
    let mut count = 0_usize;
    for part in s.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let ok = if let Some((a, b)) = p.split_once('-') {
            is_designator_token(a) && is_designator_token(b)
        } else {
            is_designator_token(p)
        };
        if !ok {
            return false;
        }
        count += 1;
    }
    count > 0
}

fn is_code_token_cell(raw: &str) -> bool {
    let s = raw.trim();
    let len = s.len();
    if !(2..=34).contains(&len) || s.chars().any(char::is_whitespace) {
        return false;
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b'+'))
    {
        return false;
    }
    let has_digit = s.bytes().any(|b| b.is_ascii_digit());
    let has_sep = s.bytes().any(|b| matches!(b, b'-' | b'_'));
    let has_upper = s.bytes().any(|b| b.is_ascii_uppercase());
    (has_digit && (has_upper || has_sep))
        || (has_upper && has_sep)
        || (len <= 12 && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
}

fn classify_column(
    data: &[Vec<String>],
    indexed: bool,
    matches: &[usize],
    page_start: usize,
    page_end: usize,
    col: usize,
) -> ColKind {
    let mut non_empty = 0_usize;
    let mut numeric_hits = 0_usize;
    let mut designator_hits = 0_usize;
    let mut code_hits = 0_usize;
    for pos in page_start..page_end {
        if non_empty >= 64 {
            break;
        }
        let i = if indexed { matches[pos] } else { pos };
        let raw = data[i].get(col).map(String::as_str).unwrap_or("").trim();
        if raw.is_empty() {
            continue;
        }
        non_empty += 1;
        if is_numeric_cell(raw) {
            numeric_hits += 1;
        }
        if is_designator_cell(raw) {
            designator_hits += 1;
        }
        if is_code_token_cell(raw) {
            code_hits += 1;
        }
    }
    if non_empty == 0 {
        ColKind::Text
    } else if designator_hits * 3 >= non_empty * 2 {
        ColKind::Designator
    } else if numeric_hits * 4 >= non_empty * 3 {
        ColKind::Numeric
    } else if code_hits * 3 >= non_empty * 2 {
        ColKind::CodeToken
    } else {
        ColKind::Text
    }
}

fn paint_inline_pill(
    ui: &mut Ui,
    text: &str,
    fill: Color32,
    stroke: Color32,
    fg: Color32,
    max_w: f32,
) {
    let font = FontId::monospace(11.5_f32);
    let inner_max = (max_w - 12.0_f32).max(18.0_f32);
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, fg);
    job.wrap.max_width = inner_max;
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let size = egui::vec2(
        (galley.size().x + 11.0_f32).min(max_w.max(24.0_f32)),
        (galley.size().y + 4.0_f32).clamp(17.0_f32, 20.0_f32),
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 4, fill);
    ui.painter()
        .rect_stroke(rect, 4, Stroke::new(0.75_f32, stroke), egui::StrokeKind::Inside);
    let text_pos = egui::pos2(
        rect.left() + 5.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(text_pos, galley, fg);
}

fn telemetry_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.5_f32)
                        .color(color),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

const TABLE_PAGE: usize = 200;

impl TableView {
    pub fn with_header(header: Option<bool>) -> Self {
        Self {
            header_hint: header,
            ..Self::default()
        }
    }

    fn result_position(&self, data_idx: usize, indexed: bool, data_len: usize) -> Option<usize> {
        if data_idx >= data_len {
            return None;
        }
        if indexed {
            self.matches.iter().position(|&idx| idx == data_idx)
        } else {
            Some(data_idx)
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, rows: &[Vec<String>]) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if !self.initialized {
            self.header = self.header_hint.unwrap_or_else(|| {
                rows.first()
                    .is_some_and(|r| r.iter().any(|v| number(v).is_none()))
            });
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
        if self.selected_row.is_some_and(|raw| raw >= rows.len()) {
            self.selected_row = None;
            self.selected_col = None;
        }
        if self.selected_col.is_some_and(|c| c >= columns) {
            self.selected_col = None;
        }
        let filtered_preview = !self.filter.trim().is_empty();
        let top_bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    let prev_layout = self.layout;
                    ui.selectable_value(&mut self.layout, Layout::Table, "Table");
                    ui.selectable_value(&mut self.layout, Layout::Record, "Record")
                        .on_hover_text(
                            "Read one row with its column names and copy individual fields",
                        );
                    ui.selectable_value(&mut self.layout, Layout::Plot, "Plot");
                    if prev_layout == Layout::Record
                        && self.layout == Layout::Table
                        && self.selected_row.is_some()
                    {
                        self.scroll_to_selected = true;
                    }
                    ui.separator();
                    ui.checkbox(&mut self.header, "Header row")
                        .on_hover_text("First row is column names");
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let header_offset_preview = usize::from(self.header).min(rows.len());
                        let total_data_rows = rows.len().saturating_sub(header_offset_preview);
                        let selected_preview_data = self
                            .selected_row
                            .and_then(|raw| raw.checked_sub(header_offset_preview))
                            .filter(|&idx| idx < total_data_rows);
                        let count_label = if filtered_preview && self.filter_header == Some(self.header) {
                            format!(
                                "{} / {} rows · {}",
                                format_count(self.matches.len()),
                                format_count(total_data_rows),
                                counted(columns, "col", "cols")
                            )
                        } else {
                            format!(
                                "{} · {}",
                                counted(total_data_rows, "row", "rows"),
                                counted(columns, "col", "cols")
                            )
                        };
                        let pill_fg = if filtered_preview { p.accent } else { p.muted };
                        telemetry_pill(ui, &count_label, pill_fg, p);
                        if self.layout == Layout::Table {
                            if let Some(sel_idx) = selected_preview_data {
                                let sel_visible_pos = if filtered_preview {
                                    (self.filter_header == Some(self.header))
                                        .then(|| self.matches.iter().position(|&idx| idx == sel_idx))
                                        .flatten()
                                } else if self.order.column.is_some()
                                    && self.filter_header == Some(self.header)
                                {
                                    self.matches.iter().position(|&idx| idx == sel_idx)
                                } else {
                                    Some(sel_idx)
                                };
                                if let Some(pos) = sel_visible_pos {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Clear row selection")
                                        .clicked()
                                    {
                                        self.selected_row = None;
                                        self.selected_col = None;
                                    } else if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!(
                                                    "Row {} · Inspect →",
                                                    format_count(sel_idx + 1)
                                                ))
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.ink(p.accent)),
                                            )
                                            .small(),
                                        )
                                        .on_hover_text("Open detail record for selected row")
                                        .clicked()
                                    {
                                        self.record = pos;
                                        self.page = pos / TABLE_PAGE;
                                        self.layout = Layout::Record;
                                    }
                                } else if filtered_preview && self.filter_header == Some(self.header)
                                {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Clear row selection")
                                        .clicked()
                                    {
                                        self.selected_row = None;
                                        self.selected_col = None;
                                    } else {
                                        telemetry_pill(
                                            ui,
                                            &format!("Row {} · filtered", format_count(sel_idx + 1)),
                                            p.muted,
                                            p,
                                        );
                                    }
                                }
                            }
                        }
                    });
                });
            });
        design::specimen_card_chrome(ui.painter(), top_bar.response.rect, 6.0_f32, None, p, dark);
        ui.add_space(6.0_f32);
        let has_header = self.header;
        let header_offset = usize::from(has_header).min(rows.len());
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
        let data = &rows[header_offset..];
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
            let mut changed = false;
            let mut reordered = false;
            ui.horizontal_wrapped(|ui| {
                let avail = ui.available_width().max(80.0_f32);
                let reserve = if self.filter.is_empty() {
                    24.0_f32
                } else {
                    82.0_f32
                };
                let filter_w = (avail - reserve).min(270.0_f32).max(110.0_f32).min(avail);
                theme::glyph(ui, theme::Icon::Search, p.muted);
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter any column…")
                            .desired_width(filter_w),
                    )
                    .changed();
                if !self.filter.is_empty() && ui.small_button("Clear").clicked() {
                    self.filter.clear();
                    changed = true;
                }
                ui.separator();
                reordered = self.order.controls(ui, columns, &label);
            });
            let filtered = !self.filter.trim().is_empty();
            let indexed = filtered || self.order.column.is_some();
            if changed || reordered || self.filter_header != Some(has_header) {
                self.matches.clear();
                if filtered {
                    let needle = self.filter.trim().to_lowercase();
                    self.matches.extend(data.iter().enumerate().filter_map(|(i, row)| {
                        row.iter()
                            .any(|cell| cell.to_lowercase().contains(&needle))
                            .then_some(i)
                    }));
                } else if indexed {
                    self.matches.extend(0..data.len());
                }
                self.unranked = self.order.apply(&mut self.matches, data);
                self.filter_header = Some(has_header);

                // Preserve selected row identity across sort, filter, and header toggles.
                let preserved_pos = self
                    .selected_row
                    .and_then(|raw| raw.checked_sub(header_offset))
                    .and_then(|data_idx| self.result_position(data_idx, indexed, data.len()));
                if let Some(pos) = preserved_pos {
                    self.record = pos;
                    self.page = pos / TABLE_PAGE;
                    self.scroll_to_selected = true;
                } else {
                    self.page = 0;
                    self.record = 0;
                }
                if changed || reordered {
                    ui.ctx().request_repaint();
                }
            }
            let count = if indexed { self.matches.len() } else { data.len() };
            if filtered || self.unranked > 0 {
                ui.horizontal_wrapped(|ui| {
                    if filtered {
                        telemetry_pill(
                            ui,
                            &format!(
                                "Matched {} / {}",
                                format_count(count),
                                format_count(data.len())
                            ),
                            p.accent,
                            p,
                        );
                    }
                    if self.unranked > 0 {
                        ui.label(
                            RichText::new(format!(
                                "Unranked: {} · kept at end in file order",
                                format_count(self.unranked)
                            ))
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        )
                        .on_hover_text(
                            "Missing or empty cells, or cells that are not decimal numbers in a numeric sort.",
                        );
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
                            ui.ctx().request_repaint();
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
                let mut back_to_table = false;
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("← Table")
                                    .size(theme::SMALL_TEXT)
                                    .color(p.ink(p.accent)),
                            )
                            .small(),
                        )
                        .on_hover_text("Return to table with this row selected")
                        .clicked()
                    {
                        back_to_table = true;
                    }
                    ui.separator();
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
                self.page = self.record / TABLE_PAGE;
                let index = if indexed { self.matches[self.record] } else { self.record };
                self.selected_row = Some(header_offset + index);
                if back_to_table {
                    self.layout = Layout::Table;
                    self.scroll_to_selected = true;
                    ui.ctx().request_repaint();
                    return;
                }
                let focus_col = self.selected_col.or(self.order.column);
                let clear_focus = record_sheet(
                    ui,
                    index,
                    &data[index],
                    columns,
                    &label,
                    focus_col,
                    self.selected_col.is_some(),
                );
                if clear_focus {
                    self.selected_col = None;
                }
                return;
            }
            let pages = count.div_ceil(TABLE_PAGE).max(1);
            self.page = self.page.min(pages - 1);
            let page_start = self.page * TABLE_PAGE;
            let page_end = ((self.page + 1) * TABLE_PAGE).min(count);
            let page_len = page_end.saturating_sub(page_start);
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
                        if self.selected_row.is_none() {
                            self.record = self.page * TABLE_PAGE;
                        }
                    }
                    telemetry_pill(
                        ui,
                        &format!(
                            "Page {} / {}",
                            format_count(self.page + 1),
                            format_count(pages)
                        ),
                        p.text,
                        p,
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
                        if self.selected_row.is_none() {
                            self.record = self.page * TABLE_PAGE;
                        }
                    }
                    ui.label(
                        RichText::new(format!(
                            "Rows {}–{} of {}",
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
            let fields: Vec<usize> = sorted_col
                .into_iter()
                .chain((0..columns).filter(|&c| Some(c) != sorted_col))
                .collect();
            let col_kinds: Vec<ColKind> = fields
                .iter()
                .map(|&c| classify_column(data, indexed, &self.matches, page_start, page_end, c))
                .collect();
            let col_labels: Vec<String> = fields.iter().map(|&c| label(c)).collect();
            let gutter_w = ((format_count(data.len()).len() as f32) * 8.0_f32 + 22.0_f32)
                .clamp(44.0_f32, 72.0_f32);
            let header_font = FontId::proportional(theme::SMALL_TEXT);
            let mono_font = FontId::monospace(12.5_f32);
            let text_font = FontId::proportional(theme::SMALL_TEXT);
            let mut col_widths: Vec<f32> = Vec::with_capacity(fields.len());
            for (idx, &c) in fields.iter().enumerate() {
                let kind = col_kinds[idx];
                let short_hdr = truncate_inline(&col_labels[idx], 32);
                let hdr_w = ui
                    .painter()
                    .layout_no_wrap(short_hdr, header_font.clone(), p.text)
                    .size()
                    .x
                    + 28.0_f32;
                let mut longest_sample: &str = "";
                let mut longest_chars = 0_usize;
                for pos in page_start..page_end.min(page_start + 48) {
                    let row_i = if indexed { self.matches[pos] } else { pos };
                    let raw = data[row_i].get(c).map(String::as_str).unwrap_or("").trim();
                    let chars = raw.chars().count();
                    if chars > longest_chars {
                        longest_chars = chars;
                        longest_sample = raw;
                    }
                }
                let sample_text = if longest_chars > 42 || longest_sample.contains(['\n', '\r']) {
                    cell_excerpt(longest_sample, 42)
                } else {
                    longest_sample.to_owned()
                };
                let sample_font = match kind {
                    ColKind::Numeric | ColKind::Designator | ColKind::CodeToken => {
                        mono_font.clone()
                    }
                    ColKind::Text => text_font.clone(),
                };
                let pill_pad = match kind {
                    ColKind::Designator => 36.0_f32,
                    ColKind::CodeToken => 28.0_f32,
                    ColKind::Numeric => 20.0_f32,
                    ColKind::Text => 18.0_f32,
                };
                let sample_w = if sample_text.is_empty() {
                    0.0_f32
                } else {
                    ui.painter()
                        .layout_no_wrap(sample_text, sample_font, p.text)
                        .size()
                        .x
                        + pill_pad
                };
                let (min_w, max_w) = match kind {
                    ColKind::Numeric => (76.0_f32, 168.0_f32),
                    ColKind::Designator => (92.0_f32, 232.0_f32),
                    ColKind::CodeToken => (96.0_f32, 238.0_f32),
                    ColKind::Text => (108.0_f32, 286.0_f32),
                };
                col_widths.push(hdr_w.max(sample_w).clamp(min_w, max_w));
            }
            let avail_w = (ui.available_width() - 2.0_f32).max(160.0_f32);
            let raw_total_w = gutter_w + col_widths.iter().sum::<f32>();
            if raw_total_w < avail_w && !col_widths.is_empty() {
                let extra = avail_w - raw_total_w;
                let text_count = col_kinds.iter().filter(|&&k| k == ColKind::Text).count();
                if text_count > 0 {
                    let per = extra / text_count as f32;
                    for (w, &k) in col_widths.iter_mut().zip(&col_kinds) {
                        if k == ColKind::Text {
                            *w += per;
                        }
                    }
                } else {
                    let per = extra / col_widths.len() as f32;
                    for w in &mut col_widths {
                        *w += per;
                    }
                }
            }
            let row_w = (gutter_w + col_widths.iter().sum::<f32>()).max(avail_w);
            let needs_hscroll = row_w > avail_w + 1.0_f32;
            let header_h = 30.0_f32;
            let row_h = 26.0_f32;
            let content_h = (page_len as f32) * row_h;
            let hscroll_reserve = if needs_hscroll { 12.0_f32 } else { 0.0_f32 };
            let max_body_h =
                (ui.available_height() - header_h - hscroll_reserve - 6.0_f32).max(120.0_f32);
            let body_h = content_h.min(max_body_h).max(row_h);
            let zebra_fill = if dark {
                p.panel.lerp_to_gamma(p.field, 0.52_f32)
            } else {
                p.panel.lerp_to_gamma(p.header, 0.36_f32)
            };
            let hover_fill = p.hover.gamma_multiply(if dark { 0.55_f32 } else { 0.50_f32 });
            let selected_fill = p.panel.lerp_to_gamma(p.selection, 0.52_f32);
            let selected_hover_fill = p.panel.lerp_to_gamma(p.selection, 0.72_f32);
            let cell_hover_stroke = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.35_f32));
            let cell_selected_stroke = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.68_f32));
            let desig_fill = p.accent.gamma_multiply(if dark { 0.14_f32 } else { 0.11_f32 });
            let desig_stroke = p.accent.gamma_multiply(if dark { 0.38_f32 } else { 0.34_f32 });
            let desig_fg = p.ink(p.accent);
            let token_fill = p.plinth;
            let token_stroke = p.hairline;
            let selected_data_row = self
                .selected_row
                .and_then(|raw| raw.checked_sub(header_offset))
                .filter(|&i| i < data.len());
            let selected_col = self.selected_col;
            let scroll_offset_y = if self.scroll_to_selected {
                self.scroll_to_selected = false;
                selected_data_row
                    .and_then(|data_idx| self.result_position(data_idx, indexed, data.len()))
                    .filter(|&pos| pos >= page_start && pos < page_end)
                    .map(|sel_pos| {
                        let offset_in_page = sel_pos - page_start;
                        let max_scroll = (content_h - body_h).max(0.0_f32);
                        ((offset_in_page as f32) * row_h - (body_h - row_h) * 0.5_f32)
                            .clamp(0.0_f32, max_scroll)
                    })
            } else {
                None
            };
            let mut open_record: Option<(usize, usize, Option<usize>)> = None;
            let mut select_change: Option<Option<(usize, Option<usize>)>> = None;
            let mut sort_toggle: Option<(usize, bool)> = None;

            let table_resp = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    egui::ScrollArea::horizontal()
                        .id_salt("data-table-hscroll")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_min_width(row_w);
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;

                            // Crisp sticky header row pinned above vertical scroll body.
                            let (hdr_rect, _) = ui.allocate_exact_size(
                                egui::vec2(row_w, header_h),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(hdr_rect, 0, p.header);
                            let mut x = hdr_rect.left();
                            let num_hdr_rect = egui::Rect::from_min_size(
                                egui::pos2(x, hdr_rect.top()),
                                egui::vec2(gutter_w, header_h),
                            );
                            let num_hdr_resp = ui.interact(
                                num_hdr_rect,
                                ui.id().with("tbl-hdr-idx"),
                                egui::Sense::hover(),
                            );
                            ui.painter().text(
                                egui::pos2(num_hdr_rect.right() - 10.0_f32, num_hdr_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                "#",
                                FontId::monospace(12.0_f32),
                                p.muted,
                            );
                            num_hdr_resp.on_hover_text(
                                "Original data row number, not its rank. Click any row number or cell to inspect its full record.",
                            );
                            ui.painter().line_segment(
                                [
                                    egui::pos2(num_hdr_rect.right(), hdr_rect.top() + 5.0_f32),
                                    egui::pos2(num_hdr_rect.right(), hdr_rect.bottom() - 5.0_f32),
                                ],
                                Stroke::new(0.75_f32, p.hairline),
                            );
                            x += gutter_w;

                            for (idx, &c) in fields.iter().enumerate() {
                                let w = col_widths[idx];
                                let kind = col_kinds[idx];
                                let cell_rect = egui::Rect::from_min_size(
                                    egui::pos2(x, hdr_rect.top()),
                                    egui::vec2(w, header_h),
                                );
                                let resp = ui
                                    .interact(
                                        cell_rect,
                                        ui.id().with(("tbl-hdr", c)),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if resp.hovered() {
                                    ui.painter().rect_filled(cell_rect, 0, p.hover);
                                }
                                let active = Some(c) == sorted_col;
                                let sort_arrow = self.order.indicator(c);
                                let title_color = if active { p.accent } else { p.text };
                                let title_text = if let Some(arrow) = sort_arrow {
                                    format!("{} {arrow}", col_labels[idx])
                                } else {
                                    col_labels[idx].clone()
                                };
                                let inner_w = (w - 18.0_f32).max(16.0_f32);
                                let mut job = egui::text::LayoutJob::simple_singleline(
                                    title_text,
                                    FontId::proportional(theme::SMALL_TEXT),
                                    title_color,
                                );
                                job.wrap.max_width = inner_w;
                                job.wrap.max_rows = 1;
                                let galley = ui.painter().layout_job(job);
                                let text_x = if kind == ColKind::Numeric {
                                    (cell_rect.right() - 10.0_f32 - galley.size().x)
                                        .max(cell_rect.left() + 8.0_f32)
                                } else {
                                    cell_rect.left() + 9.0_f32
                                };
                                ui.painter().galley(
                                    egui::pos2(
                                        text_x,
                                        cell_rect.center().y - galley.size().y * 0.5_f32,
                                    ),
                                    galley,
                                    title_color,
                                );
                                if active {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(cell_rect.left() + 4.0_f32, cell_rect.bottom() - 1.5_f32),
                                            egui::pos2(cell_rect.right() - 4.0_f32, cell_rect.bottom() - 1.5_f32),
                                        ],
                                        Stroke::new(2.0_f32, p.accent),
                                    );
                                }
                                if idx + 1 < fields.len() {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(cell_rect.right(), hdr_rect.top() + 5.0_f32),
                                            egui::pos2(cell_rect.right(), hdr_rect.bottom() - 5.0_f32),
                                        ],
                                        Stroke::new(0.75_f32, p.hairline),
                                    );
                                }
                                if resp.clicked() {
                                    sort_toggle = Some((c, kind == ColKind::Numeric));
                                }
                                resp.on_hover_text(format!(
                                    "{}\nClick to sort column",
                                    col_labels[idx]
                                ));
                                x += w;
                            }
                            ui.painter().line_segment(
                                [
                                    egui::pos2(hdr_rect.left(), hdr_rect.bottom() - 0.5_f32),
                                    egui::pos2(hdr_rect.right(), hdr_rect.bottom() - 0.5_f32),
                                ],
                                Stroke::new(1.0_f32, p.border),
                            );

                            // Virtualized vertically scrollable engineering table body.
                            let mut vscroll = egui::ScrollArea::vertical()
                                .id_salt("data-table-vscroll")
                                .max_height(body_h)
                                .auto_shrink([false, true]);
                            if let Some(target_y) = scroll_offset_y {
                                vscroll = vscroll.vertical_scroll_offset(target_y);
                            }
                            vscroll.show_rows(ui, row_h, page_len, |ui, row_range| {
                                ui.set_min_width(row_w);
                                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                for offset in row_range {
                                    let position = page_start + offset;
                                    let row_i = if indexed {
                                        self.matches[position]
                                    } else {
                                        position
                                    };
                                    let row = &data[row_i];
                                    let is_selected_row = selected_data_row == Some(row_i);
                                    let (row_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(row_w, row_h),
                                        egui::Sense::hover(),
                                    );
                                    let hovered = ui.rect_contains_pointer(row_rect);
                                    if is_selected_row {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            0,
                                            if hovered { selected_hover_fill } else { selected_fill },
                                        );
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_size(
                                                row_rect.left_top(),
                                                egui::vec2(2.5_f32, row_h),
                                            ),
                                            0,
                                            p.accent,
                                        );
                                    } else if hovered {
                                        ui.painter().rect_filled(row_rect, 0, hover_fill);
                                    } else if offset % 2 == 1 {
                                        ui.painter().rect_filled(row_rect, 0, zebra_fill);
                                    }
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(row_rect.left(), row_rect.bottom() - 0.5_f32),
                                            egui::pos2(row_rect.right(), row_rect.bottom() - 0.5_f32),
                                        ],
                                        Stroke::new(0.5_f32, p.hairline.gamma_multiply(0.70_f32)),
                                    );

                                    // Index gutter cell (#)
                                    let mut cx = row_rect.left();
                                    let idx_rect = egui::Rect::from_min_size(
                                        egui::pos2(cx, row_rect.top()),
                                        egui::vec2(gutter_w, row_h),
                                    );
                                    let idx_resp = ui
                                        .interact(
                                            idx_rect,
                                            ui.id().with(("tbl-row-idx", row_i)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Open full row record");
                                    ui.painter().text(
                                        egui::pos2(idx_rect.right() - 10.0_f32, idx_rect.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        format_count(row_i + 1),
                                        FontId::monospace(12.0_f32),
                                        if idx_resp.hovered() || is_selected_row {
                                            p.ink(p.accent)
                                        } else {
                                            p.muted
                                        },
                                    );
                                    if idx_resp.clicked() {
                                        open_record = Some((position, row_i, None));
                                    }
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(idx_rect.right(), row_rect.top()),
                                            egui::pos2(idx_rect.right(), row_rect.bottom()),
                                        ],
                                        Stroke::new(0.5_f32, p.hairline.gamma_multiply(0.65_f32)),
                                    );
                                    cx += gutter_w;

                                    for (col_pos, &c) in fields.iter().enumerate() {
                                        let w = col_widths[col_pos];
                                        let kind = col_kinds[col_pos];
                                        let raw = row.get(c).map(String::as_str).unwrap_or("");
                                        let trimmed = raw.trim();
                                        let cell_rect = egui::Rect::from_min_size(
                                            egui::pos2(cx, row_rect.top()),
                                            egui::vec2(w, row_h),
                                        );
                                        let cell_clip = cell_rect.intersect(ui.clip_rect());
                                        let is_selected_cell =
                                            is_selected_row && selected_col == Some(c);
                                        let layout = if kind == ColKind::Numeric {
                                            egui::Layout::right_to_left(Align::Center)
                                        } else {
                                            egui::Layout::left_to_right(Align::Center)
                                        };
                                        let cell_inner = egui::Rect::from_min_max(
                                            egui::pos2(cell_rect.left() + 8.0_f32, cell_rect.top()),
                                            egui::pos2(
                                                (cell_rect.right() - 8.0_f32)
                                                    .max(cell_rect.left() + 8.0_f32),
                                                cell_rect.bottom(),
                                            ),
                                        );
                                        let mut cell_ui = ui.new_child(
                                            egui::UiBuilder::new()
                                                .id_salt(("tbl-cell", row_i, c))
                                                .max_rect(cell_inner)
                                                .layout(layout),
                                        );
                                        cell_ui.set_clip_rect(cell_clip);
                                        cell_ui.spacing_mut().item_spacing.x = 4.0_f32;

                                        let cell_tooltip = if trimmed.is_empty() {
                                            cell_ui.add(
                                                egui::Label::new(
                                                    RichText::new("—")
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.muted),
                                                )
                                                .selectable(false),
                                            );
                                            format!(
                                                "{} · empty\nClick to inspect row record",
                                                col_labels[col_pos]
                                            )
                                        } else if kind == ColKind::Numeric {
                                            let neg = trimmed.starts_with('-');
                                            let fg = if neg { p.ink(theme::ACCENT) } else { p.text };
                                            cell_ui.add(
                                                egui::Label::new(
                                                    RichText::new(trimmed)
                                                        .monospace()
                                                        .size(12.5_f32)
                                                        .color(fg),
                                                )
                                                .selectable(false)
                                                .truncate(),
                                            );
                                            format!(
                                                "{} · Click to inspect in record · Right-click to copy",
                                                col_labels[col_pos]
                                            )
                                        } else if kind == ColKind::Designator
                                            && is_designator_cell(trimmed)
                                        {
                                            let tokens: Vec<&str> = trimmed
                                                .split(|ch: char| {
                                                    ch == ',' || ch.is_ascii_whitespace()
                                                })
                                                .map(str::trim)
                                                .filter(|t| !t.is_empty())
                                                .collect();
                                            let max_pills = 3_usize;
                                            let shown = tokens.len().min(max_pills);
                                            for tok in &tokens[..shown] {
                                                let avail = cell_ui.available_width();
                                                if avail < 26.0_f32 {
                                                    break;
                                                }
                                                paint_inline_pill(
                                                    &mut cell_ui,
                                                    tok,
                                                    desig_fill,
                                                    desig_stroke,
                                                    desig_fg,
                                                    avail,
                                                );
                                            }
                                            if tokens.len() > shown {
                                                let avail_w = cell_ui.available_width();
                                                if avail_w >= 24.0_f32 {
                                                    let more =
                                                        format!("+{}", tokens.len() - shown);
                                                    paint_inline_pill(
                                                        &mut cell_ui,
                                                        &more,
                                                        token_fill,
                                                        token_stroke,
                                                        p.muted,
                                                        avail_w,
                                                    );
                                                }
                                            }
                                            format!(
                                                "{}\nClick to inspect in record · Right-click to copy",
                                                hover_excerpt(trimmed, 1200)
                                            )
                                        } else if kind == ColKind::CodeToken
                                            && !raw.contains(['\n', '\r'])
                                            && trimmed.chars().count() <= 40
                                        {
                                            let avail_w = cell_ui.available_width();
                                            paint_inline_pill(
                                                &mut cell_ui,
                                                trimmed,
                                                token_fill,
                                                token_stroke,
                                                p.text,
                                                avail_w,
                                            );
                                            format!(
                                                "{trimmed}\nClick to inspect in record · Right-click to copy"
                                            )
                                        } else {
                                            let long_or_multi = raw.contains(['\n', '\r'])
                                                || raw.chars().count() > 48;
                                            let display_str = if long_or_multi {
                                                cell_excerpt(raw, 64)
                                            } else {
                                                raw.to_owned()
                                            };
                                            cell_ui.add(
                                                egui::Label::new(
                                                    RichText::new(display_str)
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.text),
                                                )
                                                .selectable(false)
                                                .truncate(),
                                            );
                                            if long_or_multi {
                                                format!(
                                                    "{}\n\nClick to inspect in record · Right-click to copy",
                                                    hover_excerpt(raw, 1200)
                                                )
                                            } else {
                                                format!(
                                                    "{} · Click to inspect in record · Right-click to copy",
                                                    col_labels[col_pos]
                                                )
                                            }
                                        };

                                        let cell_resp = ui
                                            .interact(
                                                cell_rect,
                                                ui.id().with(("tbl-cell-hit", row_i, c)),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(cell_tooltip);
                                        if is_selected_cell {
                                            ui.painter().rect_stroke(
                                                cell_rect,
                                                0,
                                                cell_selected_stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                        } else if cell_resp.hovered() {
                                            ui.painter().rect_stroke(
                                                cell_rect,
                                                0,
                                                cell_hover_stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        if cell_resp.clicked() {
                                            open_record = Some((position, row_i, Some(c)));
                                        }
                                        cell_resp.context_menu(|ui| {
                                            if ui.button("Inspect field in record").clicked() {
                                                open_record = Some((position, row_i, Some(c)));
                                                ui.close();
                                            }
                                            if !raw.is_empty()
                                                && ui.button("Copy full cell value").clicked()
                                            {
                                                ui.ctx().copy_text(raw.to_owned());
                                                ui.close();
                                            }
                                            if is_selected_row {
                                                if ui.button("Clear row selection").clicked() {
                                                    select_change = Some(None);
                                                    ui.close();
                                                }
                                            } else if ui.button("Select row in table").clicked() {
                                                select_change =
                                                    Some(Some((header_offset + row_i, Some(c))));
                                                ui.close();
                                            }
                                        });

                                        if col_pos + 1 < fields.len() {
                                            ui.painter().line_segment(
                                                [
                                                    egui::pos2(cell_rect.right(), row_rect.top()),
                                                    egui::pos2(cell_rect.right(), row_rect.bottom()),
                                                ],
                                                Stroke::new(
                                                    0.5_f32,
                                                    p.hairline.gamma_multiply(0.55_f32),
                                                ),
                                            );
                                        }
                                        cx += w;
                                    }
                                }
                            });
                        });
                });
            design::specimen_card_chrome(
                ui.painter(),
                table_resp.response.rect,
                6.0_f32,
                None,
                p,
                dark,
            );
            if let Some((col, numeric)) = sort_toggle {
                self.order.toggle_column(col, numeric);
                self.filter_header = None;
                ui.ctx().request_repaint();
            }
            if let Some(change) = select_change {
                match change {
                    Some((raw_row, col)) => {
                        self.selected_row = Some(raw_row);
                        self.selected_col = col;
                        if let Some(pos) = raw_row
                            .checked_sub(header_offset)
                            .and_then(|data_idx| self.result_position(data_idx, indexed, data.len()))
                        {
                            self.record = pos;
                            self.page = pos / TABLE_PAGE;
                        }
                    }
                    None => {
                        self.selected_row = None;
                        self.selected_col = None;
                    }
                }
            }
            if let Some((pos, row_i, col)) = open_record {
                self.selected_row = Some(header_offset + row_i);
                self.selected_col = col;
                self.record = pos;
                self.page = pos / TABLE_PAGE;
                self.layout = Layout::Record;
                ui.ctx().request_repaint();
            }
        }
    }
}

/// A vertical reading surface for wide registers, including long filenames and
/// hashes. Labels are presentation; copying always takes the parsed cell verbatim.
fn record_sheet(
    ui: &mut Ui,
    index: usize,
    row: &[String],
    columns: usize,
    label: &impl Fn(usize) -> String,
    first: Option<usize>,
    selected_cell: bool,
) -> bool {
    let dark = ui.visuals().dark_mode;
    let palette = theme::palette(ui);
    let populated = (0..columns)
        .filter(|&c| row.get(c).is_some_and(|v| !v.is_empty()))
        .count();
    let focus_fill = palette
        .panel
        .lerp_to_gamma(palette.selection, if dark { 0.34_f32 } else { 0.38_f32 });
    let focus_stroke = Stroke::new(1.0_f32, palette.accent.gamma_multiply(0.45_f32));
    let mut clear_focus = false;
    let render_value = |ui: &mut Ui, cell: Option<&String>| match cell {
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
            let trimmed = v.trim();
            let mono = number(trimmed).is_some()
                || is_numeric_cell(trimmed)
                || is_designator_cell(trimmed)
                || is_code_token_cell(trimmed);
            let text = if mono {
                RichText::new(v.as_str())
                    .monospace()
                    .size(theme::MONO_TEXT)
                    .color(palette.text)
            } else {
                RichText::new(v.as_str())
                    .size(theme::BODY_TEXT)
                    .color(palette.text)
            };
            ui.add(egui::Label::new(text).selectable(true).wrap());
        }
    };
    egui::ScrollArea::vertical()
        .id_salt(("record-sheet", index))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let sheet = egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0_f32, palette.border))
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
                        telemetry_pill(
                            ui,
                            &format!(
                                "{} / {} populated",
                                format_count(populated),
                                counted(columns, "field", "fields")
                            ),
                            palette.muted,
                            palette,
                        );
                        if ui
                            .small_button("Copy row")
                            .on_hover_text("Copy all fields in this row as tab-separated text")
                            .clicked()
                        {
                            ui.ctx().copy_text(row.join("\t"));
                        }
                    });
                    for c in first.into_iter().chain((0..columns).filter(|&c| first != Some(c))) {
                        let is_first = first == Some(c);
                        let name = label(c);
                        let cell = row.get(c);
                        if is_first && selected_cell {
                            ui.add_space(6.0_f32);
                            let plate = egui::Frame::new()
                                .fill(focus_fill)
                                .stroke(focus_stroke)
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width().max(1.0_f32));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&name)
                                                    .size(theme::SMALL_TEXT)
                                                    .strong()
                                                    .color(palette.ink(palette.accent)),
                                            )
                                            .wrap(),
                                        );
                                        telemetry_pill(
                                            ui,
                                            "Selected cell",
                                            palette.ink(palette.accent),
                                            palette,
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
                                        if ui
                                            .small_button("×")
                                            .on_hover_text("Unpin selected field")
                                            .clicked()
                                        {
                                            clear_focus = true;
                                        }
                                    });
                                    ui.add_space(2.0_f32);
                                    render_value(ui, cell);
                                });
                            let rail = egui::Rect::from_min_max(
                                egui::pos2(
                                    plate.response.rect.left() + 1.0_f32,
                                    plate.response.rect.top() + 4.0_f32,
                                ),
                                egui::pos2(
                                    plate.response.rect.left() + 3.5_f32,
                                    plate.response.rect.bottom() - 4.0_f32,
                                ),
                            );
                            if rail.height() > 1.0_f32 {
                                ui.painter().rect_filled(rail, 1, palette.accent);
                            }
                        } else {
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&name)
                                            .size(theme::SMALL_TEXT)
                                            .strong()
                                            .color(if is_first {
                                                palette.ink(palette.accent)
                                            } else {
                                                palette.muted
                                            }),
                                    )
                                    .wrap(),
                                );
                                if is_first {
                                    telemetry_pill(ui, "Sorted", palette.muted, palette);
                                }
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
                            render_value(ui, cell);
                        }
                    }
                });
            design::specimen_card_chrome(
                ui.painter(),
                sheet.response.rect,
                6.0_f32,
                Some(palette.accent),
                palette,
                dark,
            );
        });
    clear_focus
}

fn plot(ui: &mut Ui, series: &[(String, Vec<Option<[f64; 2]>>)], x_label: &str, height: f32) {
    let p = theme::palette(ui);
    let colors = [
        p.ink_on(theme::BLUE, p.field),
        p.ink_on(theme::ACCENT, p.field),
        p.ink_on(theme::GREEN, p.field),
        p.ink_on(egui::Color32::from_rgb(186, 148, 220), p.field),
        p.ink_on(egui::Color32::from_rgb(235, 198, 112), p.field),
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
            let plot_color = colors[i % colors.len()];
            let label_color = p.ink_on(plot_color, p.panel);
            let short = truncate_inline(label, 32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                let (dot, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(8.0_f32), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5_f32, plot_color);
                let resp = ui.label(
                    RichText::new(&short)
                        .size(theme::SMALL_TEXT)
                        .color(label_color),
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
        let guide = Stroke::new(0.75_f32, p.muted.gamma_multiply(0.45_f32));
        plot_painter.line_segment(
            [egui::pos2(point.x, rect.top()), egui::pos2(point.x, rect.bottom())],
            guide,
        );
        plot_painter.line_segment(
            [egui::pos2(rect.left(), point.y), egui::pos2(rect.right(), point.y)],
            guide,
        );
        painter.circle_filled(point, 3.5_f32, color);
        painter.circle_stroke(point, 5.5_f32, Stroke::new(1.2_f32, p.text));
        response.on_hover_text(format!(
            "{label}\n{x_label}: {}\nValue: {}",
            value[0], value[1]
        ));
    }
    let tick = 6.0_f32;
    let tick_stroke = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.55_f32));
    for (cx, cy, dx, dy) in [
        (rect.left(), rect.top(), tick, tick),
        (rect.right(), rect.top(), -tick, tick),
        (rect.left(), rect.bottom(), tick, -tick),
        (rect.right(), rect.bottom(), -tick, -tick),
    ] {
        painter.line_segment(
            [egui::pos2(cx, cy), egui::pos2(cx + dx, cy)],
            tick_stroke,
        );
        painter.line_segment(
            [egui::pos2(cx, cy), egui::pos2(cx, cy + dy)],
            tick_stroke,
        );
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
