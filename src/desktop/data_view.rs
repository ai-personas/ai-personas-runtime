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

#[derive(Clone, Debug, Default)]
pub(crate) enum RichCell {
    #[default]
    Plain,
    SqlNull,
    SqlBlob {
        total_bytes: usize,
        preview: Vec<u8>,
    },
}

pub(crate) fn format_byte_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0_f64)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0_f64 * 1024.0_f64))
    } else {
        format!(
            "{:.2} GB",
            bytes as f64 / (1024.0_f64 * 1024.0_f64 * 1024.0_f64)
        )
    }
}

fn highlighted_layout_job(
    text: &str,
    needle: &str,
    font_id: FontId,
    color: Color32,
    hl_bg: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let base = egui::TextFormat {
        font_id,
        color,
        ..Default::default()
    };
    if needle.is_empty() {
        job.append(text, 0.0_f32, base);
        return job;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        // Non-ASCII case-folding length mismatch: fall back to tinting the whole token if matched.
        if lower.contains(needle) {
            job.append(
                text,
                0.0_f32,
                egui::TextFormat {
                    background: hl_bg,
                    ..base
                },
            );
        } else {
            job.append(text, 0.0_f32, base);
        }
        return job;
    }
    let mut cursor = 0_usize;
    while let Some(pos) = lower[cursor..].find(needle) {
        let start = cursor + pos;
        let end = start + needle.len();
        if start > cursor {
            if let Some(before) = text.get(cursor..start) {
                job.append(before, 0.0_f32, base.clone());
            }
        }
        if let Some(hit) = text.get(start..end) {
            job.append(
                hit,
                0.0_f32,
                egui::TextFormat {
                    background: hl_bg,
                    ..base.clone()
                },
            );
        }
        cursor = end;
    }
    if cursor < text.len() {
        if let Some(tail) = text.get(cursor..) {
            job.append(tail, 0.0_f32, base);
        }
    }
    job
}

#[derive(Clone, Default)]
struct ParamsTreeState {
    filter: String,
}

fn json_subtree_matches(key: &str, value: &serde_json::Value, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if key.to_lowercase().contains(needle) {
        return true;
    }
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .any(|(k, v)| json_subtree_matches(k, v, needle)),
        serde_json::Value::Array(items) => items
            .iter()
            .enumerate()
            .any(|(i, v)| json_subtree_matches(&format!("[{i}]"), v, needle)),
        serde_json::Value::Null => "null".contains(needle),
        serde_json::Value::Bool(b) => (if *b { "true" } else { "false" }).contains(needle),
        serde_json::Value::Number(n) => n.to_string().to_lowercase().contains(needle),
        serde_json::Value::String(s) => s.to_lowercase().contains(needle),
    }
}

fn json_match_count(key: &str, value: &serde_json::Value, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let self_hit = usize::from(key.to_lowercase().contains(needle));
    match value {
        serde_json::Value::Object(map) => {
            self_hit
                + map
                    .iter()
                    .map(|(k, v)| json_match_count(k, v, needle))
                    .sum::<usize>()
        }
        serde_json::Value::Array(items) => {
            self_hit
                + items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| json_match_count(&format!("[{i}]"), v, needle))
                    .sum::<usize>()
        }
        serde_json::Value::Null => usize::from(self_hit > 0 || "null".contains(needle)),
        serde_json::Value::Bool(b) => {
            usize::from(self_hit > 0 || (if *b { "true" } else { "false" }).contains(needle))
        }
        serde_json::Value::Number(n) => {
            usize::from(self_hit > 0 || n.to_string().to_lowercase().contains(needle))
        }
        serde_json::Value::String(s) => {
            usize::from(self_hit > 0 || s.to_lowercase().contains(needle))
        }
    }
}

pub fn parameters(ui: &mut Ui, value: &serde_json::Value) {
    let p = theme::palette(ui);
    let state_id = ui.id().with("json-params-state");
    let mut state = ui
        .data(|d| d.get_temp::<ParamsTreeState>(state_id))
        .unwrap_or_default();
    let has_children = match value {
        serde_json::Value::Object(map) => !map.is_empty(),
        serde_json::Value::Array(items) => !items.is_empty(),
        _ => false,
    };
    let mut force_open: Option<bool> = None;
    let mut needle = state.filter.trim().to_lowercase();
    let mut filtering = !needle.is_empty();
    let mut total_hits = if filtering {
        json_match_count("Parameters", value, &needle)
    } else {
        0
    };

    if has_children {
        let mut filter_changed = false;
        let avail_w = ui.available_width().max(1.0_f32);
        let strip_resp = ui.scope(|ui| {
            ui.set_width(avail_w);
            ui.spacing_mut().interact_size.y = 20.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 2.0_f32);

            let draw_left = |ui: &mut Ui,
                             filter: &mut String,
                             filter_changed: &mut bool,
                             filtering: bool,
                             total_hits: usize| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(egui::vec2(13.0_f32, 13.0_f32), egui::Sense::hover());
                theme::paint_icon(ui.painter(), icon_rect, theme::Icon::Search, p.muted);
                let search_w = (ui.available_width() - if filtering { 92.0_f32 } else { 8.0_f32 })
                    .clamp(96.0_f32, 190.0_f32)
                    .min(ui.available_width().max(48.0_f32));
                if ui
                    .add(
                        egui::TextEdit::singleline(filter)
                            .hint_text("Filter keys or values…")
                            .font(FontId::proportional(12.0_f32))
                            .desired_width(search_w),
                    )
                    .changed()
                {
                    *filter_changed = true;
                }
                if !filter.is_empty()
                    && ui
                        .add(
                            egui::Button::new(RichText::new("×").size(12.0_f32).color(p.muted))
                                .small()
                                .frame(false),
                        )
                        .on_hover_text("Clear filter")
                        .clicked()
                {
                    filter.clear();
                    *filter_changed = true;
                }
                if filtering {
                    ui.label(
                        RichText::new(counted(total_hits, "match", "matches"))
                            .monospace()
                            .size(11.5_f32)
                            .color(if total_hits > 0 { p.accent } else { p.muted }),
                    );
                }
            };

            if avail_w >= 340.0_f32 {
                egui::Sides::new()
                    .height(22.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            draw_left(ui, &mut state.filter, &mut filter_changed, filtering, total_hits);
                        },
                        |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Collapse").size(11.5_f32).color(p.muted),
                                    )
                                    .small()
                                    .frame_when_inactive(false),
                                )
                                .on_hover_text("Collapse all nested objects and arrays")
                                .clicked()
                            {
                                force_open = Some(false);
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Expand").size(11.5_f32).color(p.muted),
                                    )
                                    .small()
                                    .frame_when_inactive(false),
                                )
                                .on_hover_text("Expand all nested objects and arrays")
                                .clicked()
                            {
                                force_open = Some(true);
                            }
                        },
                    );
            } else {
                ui.horizontal_wrapped(|ui| {
                    draw_left(ui, &mut state.filter, &mut filter_changed, filtering, total_hits);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Expand").size(11.5_f32).color(p.muted),
                            )
                            .small()
                            .frame_when_inactive(false),
                        )
                        .on_hover_text("Expand all nested objects and arrays")
                        .clicked()
                    {
                        force_open = Some(true);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Collapse").size(11.5_f32).color(p.muted),
                            )
                            .small()
                            .frame_when_inactive(false),
                        )
                        .on_hover_text("Collapse all nested objects and arrays")
                        .clicked()
                    {
                        force_open = Some(false);
                    }
                });
            }
        });
        let r = strip_resp.response.rect;
        ui.painter().hline(
            r.x_range(),
            r.bottom() + 2.0_f32,
            Stroke::new(1.0_f32, p.hairline),
        );
        ui.add_space(3.0_f32);

        if filter_changed {
            needle = state.filter.trim().to_lowercase();
            filtering = !needle.is_empty();
            total_hits = if filtering {
                json_match_count("Parameters", value, &needle)
            } else {
                0
            };
        }
    }

    let key_col_base = (ui.available_width() * 0.28_f32).clamp(104.0_f32, 184.0_f32);

    #[allow(clippy::too_many_arguments)]
    fn entry(
        ui: &mut Ui,
        key: &str,
        value: &serde_json::Value,
        depth: usize,
        needle: &str,
        force_open: Option<bool>,
        key_col_base: f32,
    ) {
        let p = theme::palette(ui);
        let filtering = !needle.is_empty();
        if filtering && !json_subtree_matches(key, value, needle) {
            return;
        }
        let open_cmd = force_open.or_else(|| filtering.then_some(true));
        let key_w = (key_col_base - (depth as f32) * 10.0_f32)
            .clamp(76.0_f32, key_col_base)
            .min((ui.available_width() * 0.42_f32).max(60.0_f32));

        let render_aligned_leaf = |ui: &mut Ui, val_text: &str, val_color: Color32, italic: bool| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let key_job = highlighted_layout_job(
                    key,
                    needle,
                    FontId::proportional(theme::SMALL_TEXT),
                    p.muted,
                    p.selection,
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(key_w, 18.0_f32),
                    egui::Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.add(egui::Label::new(key_job).wrap());
                    },
                );
                ui.label(
                    RichText::new(":")
                        .monospace()
                        .size(theme::SMALL_TEXT)
                        .color(p.hairline.lerp_to_gamma(p.muted, 0.45_f32)),
                );
                if italic {
                    ui.add(
                        egui::Label::new(
                            RichText::new(val_text)
                                .monospace()
                                .italics()
                                .size(theme::SMALL_TEXT)
                                .color(val_color),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                } else {
                    let val_job = highlighted_layout_job(
                        val_text,
                        needle,
                        FontId::monospace(theme::SMALL_TEXT),
                        val_color,
                        p.selection,
                    );
                    ui.add(egui::Label::new(val_job).selectable(true).wrap());
                }
            });
        };

        match value {
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    render_aligned_leaf(ui, "{}", p.muted, false);
                } else {
                    let mut hdr = egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "{key}  ·  {}",
                            counted(map.len(), "field", "fields")
                        ))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                    )
                    .id_salt(("param-obj", depth, key))
                    .default_open(depth < 2);
                    if let Some(open) = open_cmd {
                        hdr = hdr.open(Some(open));
                    }
                    hdr.show(ui, |ui| {
                        for (k, v) in map {
                            ui.push_id(k, |ui| {
                                entry(ui, k, v, depth + 1, needle, force_open, key_col_base);
                            });
                        }
                    });
                }
            }
            serde_json::Value::Array(items) => {
                if items.is_empty() {
                    render_aligned_leaf(ui, "[]", p.muted, false);
                } else {
                    let mut hdr = egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "{key}  ·  {}",
                            counted(items.len(), "item", "items")
                        ))
                        .size(theme::SMALL_TEXT)
                        .strong(),
                    )
                    .id_salt(("param-arr", depth, key))
                    .default_open(depth < 1);
                    if let Some(open) = open_cmd {
                        hdr = hdr.open(Some(open));
                    }
                    hdr.show(ui, |ui| {
                        for (i, v) in items.iter().enumerate() {
                            ui.push_id(i, |ui| {
                                entry(
                                    ui,
                                    &format!("[{i}]"),
                                    v,
                                    depth + 1,
                                    needle,
                                    force_open,
                                    key_col_base,
                                );
                            });
                        }
                    });
                }
            }
            serde_json::Value::Null => render_aligned_leaf(ui, "null", p.muted, true),
            serde_json::Value::Bool(b) => {
                render_aligned_leaf(ui, if *b { "true" } else { "false" }, p.ink(theme::BLUE), false)
            }
            serde_json::Value::Number(n) => {
                let s = n.to_string();
                render_aligned_leaf(ui, &s, p.ink(p.amber), false);
            }
            serde_json::Value::String(s) => {
                render_aligned_leaf(ui, s.as_str(), p.ink(theme::GREEN), false);
            }
        }
    }

    if filtering && total_hits == 0 {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("No matching fields.")
                    .size(theme::SMALL_TEXT)
                    .color(p.muted),
            );
            if ui.small_button("Clear filter").clicked() {
                state.filter.clear();
            }
        });
    } else {
        entry(ui, "Parameters", value, 0, &needle, force_open, key_col_base);
    }

    ui.data_mut(|d| d.insert_temp(state_id, state));
}

type Series = Vec<(String, Vec<Option<[f64; 2]>>)>;
#[derive(Clone, Copy, PartialEq)]
enum Layout { Table, Record, Plot }

#[derive(Clone, PartialEq, Eq)]
struct ColCacheKey {
    rows_ptr: usize,
    rows_len: usize,
    columns: usize,
    sample_hash: u64,
    has_header: bool,
    page: usize,
    indexed: bool,
    matches_len: usize,
    matches_hash: u64,
    font_scale_bits: u32,
    text_size_bits: u32,
}

#[derive(Clone, Default)]
struct ColLayoutCache {
    key: Option<ColCacheKey>,
    kinds: Vec<ColKind>,
    labels: Vec<String>,
    base_widths: Vec<f32>,
}

#[derive(Clone)]
struct PlotState {
    x_range: [f64; 2],
    y_range: [f64; 2],
    log_y: bool,
    series_filter: String,
    series_picker_open: bool,
}

impl Default for PlotState {
    fn default() -> Self {
        Self {
            x_range: [0.0_f64, 1.0_f64],
            y_range: [0.0_f64, 1.0_f64],
            log_y: false,
            series_filter: String::new(),
            series_picker_open: false,
        }
    }
}

impl PlotState {
    fn reset_view(&mut self) {
        self.x_range = [0.0_f64, 1.0_f64];
        self.y_range = [0.0_f64, 1.0_f64];
    }

    fn is_transformed(&self) -> bool {
        self.x_range[0].abs() > 1e-6_f64
            || (self.x_range[1] - 1.0_f64).abs() > 1e-6_f64
            || self.y_range[0].abs() > 1e-6_f64
            || (self.y_range[1] - 1.0_f64).abs() > 1e-6_f64
    }

    fn zoom_display(&self) -> f64 {
        let sx = (self.x_range[1] - self.x_range[0]).abs().max(1e-9_f64);
        let sy = (self.y_range[1] - self.y_range[0]).abs().max(1e-9_f64);
        (1.0_f64 / sx).max(1.0_f64 / sy)
    }
}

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
    col_cache: ColLayoutCache,
    plot_state: PlotState,
    expanded_blob: Option<(usize, usize)>,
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
            col_cache: ColLayoutCache::default(),
            plot_state: PlotState::default(),
            expanded_blob: None,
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
    rich_data: Option<&[Vec<RichCell>]>,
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
        if matches!(
            rich_data.and_then(|rd| rd.get(i)).and_then(|r| r.get(col)),
            Some(RichCell::SqlNull | RichCell::SqlBlob { .. })
        ) {
            continue;
        }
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

fn paint_sql_null_badge(ui: &mut Ui, p: theme::Palette, max_w: f32) {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "NULL",
        0.0_f32,
        egui::TextFormat {
            font_id: FontId::monospace(11.0_f32),
            color: p.muted,
            italics: true,
            ..Default::default()
        },
    );
    job.wrap.max_width = (max_w - 10.0_f32).max(16.0_f32);
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let size = egui::vec2(
        (galley.size().x + 10.0_f32).min(max_w.max(24.0_f32)),
        (galley.size().y + 3.0_f32).clamp(16.0_f32, 19.0_f32),
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 4, p.plinth.gamma_multiply(0.92_f32));
    ui.painter().rect_stroke(
        rect,
        4,
        Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.9_f32)),
        egui::StrokeKind::Inside,
    );
    let pos = egui::pos2(
        rect.left() + 5.0_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(pos, galley, p.muted);
}

fn format_blob_hex_lines(preview: &[u8]) -> String {
    let mut out = String::new();
    for (line_idx, chunk) in preview.chunks(16).enumerate() {
        let offset = line_idx * 16;
        out.push_str(&format!("{offset:08x}  "));
        for i in 0..16 {
            if i == 8 {
                out.push(' ');
            }
            if let Some(&b) = chunk.get(i) {
                out.push_str(&format!("{b:02x} "));
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7e).contains(&b) {
                b as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push('|');
        if (line_idx + 1) * 16 < preview.len() {
            out.push('\n');
        }
    }
    out
}

fn render_blob_hex_preview(
    ui: &mut Ui,
    title: &str,
    total_bytes: usize,
    preview: &[u8],
    p: theme::Palette,
    dark: bool,
    on_close: Option<&mut bool>,
) {
    let frame_resp = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0_f32, p.accent.gamma_multiply(0.45_f32)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0_f32));
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(theme::SMALL_TEXT)
                        .strong()
                        .color(p.ink(p.accent)),
                );
                telemetry_pill(
                    ui,
                    &format!("BLOB · {}", format_byte_size(total_bytes)),
                    p.ink(theme::BLUE),
                    p,
                );
                if preview.len() < total_bytes {
                    ui.label(
                        RichText::new(format!(
                            "showing first {} of {}",
                            format_byte_size(preview.len()),
                            format_byte_size(total_bytes)
                        ))
                        .size(11.5_f32)
                        .color(p.muted),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if let Some(close_flag) = on_close {
                        if ui
                            .small_button("×")
                            .on_hover_text("Close BLOB hex preview")
                            .clicked()
                        {
                            *close_flag = true;
                        }
                    }
                    if ui
                        .small_button("Copy hex")
                        .on_hover_text("Copy raw hexadecimal bytes")
                        .clicked()
                    {
                        ui.ctx().copy_text(hex::encode(preview));
                    }
                });
            });
            ui.add_space(4.0_f32);
            if preview.is_empty() {
                ui.label(
                    RichText::new("(0 bytes)")
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                );
            } else {
                let dump = format_blob_hex_lines(preview);
                egui::ScrollArea::both()
                    .id_salt(("blob-hex-dump", title, total_bytes))
                    .max_height(152.0_f32)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(dump)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.text),
                            )
                            .selectable(true)
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        frame_resp.response.rect,
        6.0_f32,
        Some(theme::BLUE),
        p,
        dark,
    );
}

fn rows_sample_hash(rows: &[Vec<String>]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    rows.len().hash(&mut h);
    let sample_indices = [0_usize, rows.len() / 2, rows.len().saturating_sub(1)];
    for &idx in &sample_indices {
        if let Some(row) = rows.get(idx) {
            row.len().hash(&mut h);
            for cell in row.iter().take(8) {
                cell.hash(&mut h);
            }
        }
    }
    h.finish()
}

fn matches_sample_hash(matches: &[usize], page_start: usize, page_end: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    matches.len().hash(&mut h);
    page_start.hash(&mut h);
    page_end.hash(&mut h);
    for idx in [
        page_start,
        page_start + page_end.saturating_sub(page_start) / 2,
        page_end.saturating_sub(1),
    ] {
        matches.get(idx).hash(&mut h);
    }
    h.finish()
}

const TABLE_PAGE: usize = 200;

fn compact_mode_tab(ui: &mut Ui, active: bool, label: &str, p: theme::Palette) -> egui::Response {
    let fill = if active { p.selection } else { Color32::TRANSPARENT };
    let fg = if active {
        p.ink_on(p.accent, fill)
    } else {
        p.muted
    };
    let mut rt = RichText::new(label).size(12.0_f32).color(fg);
    if active {
        rt = rt.strong();
    }
    let btn = egui::Button::new(rt)
        .small()
        .fill(fill)
        .stroke(if active {
            Stroke::new(0.75_f32, fg.gamma_multiply(0.45_f32))
        } else {
            Stroke::NONE
        })
        .frame_when_inactive(active)
        .corner_radius(4);
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn series_legend_toggle(
    ui: &mut Ui,
    enabled: bool,
    dot_color: Color32,
    short: &str,
    full: &str,
    p: theme::Palette,
) -> bool {
    let font = FontId::proportional(12.0_f32);
    let chip_fill = if enabled {
        dot_color.gamma_multiply(if p.dark { 0.14_f32 } else { 0.10_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if enabled {
        p.ink_on(dot_color, chip_fill)
    } else {
        p.muted
    };
    let galley = ui
        .painter()
        .layout_no_wrap(short.to_owned(), font, text_col);
    let size = egui::vec2(galley.size().x + 22.0_f32, 20.0_f32);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if resp.hovered() {
            if enabled {
                dot_color.gamma_multiply(if p.dark { 0.22_f32 } else { 0.16_f32 })
            } else {
                p.hover
            }
        } else {
            chip_fill
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, 4.0_f32, bg);
        }
        if enabled {
            painter.rect_stroke(
                rect,
                4.0_f32,
                Stroke::new(0.75_f32, dot_color.gamma_multiply(0.42_f32)),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() {
            painter.rect_stroke(
                rect,
                4.0_f32,
                Stroke::new(0.75_f32, p.hairline),
                egui::StrokeKind::Inside,
            );
        }
        let dot_center = egui::pos2(rect.left() + 8.5_f32, rect.center().y);
        if enabled {
            painter.circle_filled(dot_center, 3.8_f32, dot_color);
        } else {
            painter.circle_stroke(
                dot_center,
                3.4_f32,
                Stroke::new(1.2_f32, p.muted.gamma_multiply(0.70_f32)),
            );
        }
        let text_pos = egui::pos2(
            rect.left() + 16.0_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        );
        painter.galley(text_pos, galley, text_col);
    }
    let tip = if short != full {
        format!(
            "{full}\nClick to {}",
            if enabled { "hide series" } else { "plot series" }
        )
    } else if enabled {
        "Click to hide series".to_owned()
    } else {
        "Click to plot series".to_owned()
    };
    resp.on_hover_text(tip).clicked()
}

impl TableView {
    pub fn with_header(header: Option<bool>) -> Self {
        Self {
            header_hint: header,
            ..Self::default()
        }
    }

    pub(crate) fn set_filter(&mut self, query: String) {
        if self.filter != query {
            self.filter = query;
            self.filter_header = None;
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

    fn sync_index(&mut self, data: &[Vec<String>], has_header: bool, header_offset: usize) {
        let filtered = !self.filter.trim().is_empty();
        let indexed = filtered || self.order.column.is_some();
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
    }

    pub fn ui(&mut self, ui: &mut Ui, rows: &[Vec<String>]) {
        self.ui_inner(ui, rows, None, true);
    }

    pub(crate) fn ui_rich(
        &mut self,
        ui: &mut Ui,
        rows: &[Vec<String>],
        rich_rows: &[Vec<RichCell>],
        show_header_toggle: bool,
    ) {
        self.ui_inner(ui, rows, Some(rich_rows), show_header_toggle);
    }

    fn ui_inner(
        &mut self,
        ui: &mut Ui,
        rows: &[Vec<String>],
        rich_rows: Option<&[Vec<RichCell>]>,
        show_header_toggle: bool,
    ) {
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
        if let Some((b_row, b_col)) = self.expanded_blob {
            let valid = rich_rows
                .and_then(|rr| rr.get(b_row))
                .and_then(|r| r.get(b_col))
                .is_some_and(|cell| matches!(cell, RichCell::SqlBlob { .. }));
            if !valid {
                self.expanded_blob = None;
            }
        }
        // Keep filter/sort index synchronized before rendering the single 28px hairline bar
        // so pagination & record steppers reflect accurate counts immediately.
        let initial_header_offset = usize::from(self.header).min(rows.len());
        let initial_data = &rows[initial_header_offset..];
        if self.layout != Layout::Plot && self.filter_header != Some(self.header) {
            self.sync_index(initial_data, self.header, initial_header_offset);
        }
        let bar_has_header = self.header;
        let bar_label = |c: usize| {
            if bar_has_header {
                rows.first()
                    .and_then(|r| r.get(c))
                    .filter(|name| !name.is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("Column {}", c + 1))
            } else {
                format!("Column {}", c + 1)
            }
        };
        let bar_filtered = !self.filter.trim().is_empty();
        let bar_indexed = bar_filtered || self.order.column.is_some();
        let bar_count = if bar_indexed {
            self.matches.len()
        } else {
            initial_data.len()
        };
        let bar_pages = bar_count.div_ceil(TABLE_PAGE).max(1);
        self.page = self.page.min(bar_pages.saturating_sub(1));
        if bar_count > 0 {
            self.record = self.record.min(bar_count.saturating_sub(1));
        } else {
            self.record = 0;
        }

        let mut filter_changed = false;
        let mut reordered = false;
        let avail_bar_w = ui.available_width().max(1.0_f32);
        let bar_resp = ui.scope(|ui| {
            ui.set_width(avail_bar_w);
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
            ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 3.0_f32);

            let render_left = |ui: &mut Ui,
                               layout: &mut Layout,
                               header: &mut bool,
                               order: &mut RowOrder,
                               scroll_to_selected: &mut bool,
                               selected_row: Option<usize>,
                               unranked: usize,
                               reordered: &mut bool| {
                let prev_layout = *layout;
                if compact_mode_tab(ui, *layout == Layout::Table, "Table", p).clicked() {
                    *layout = Layout::Table;
                }
                if compact_mode_tab(ui, *layout == Layout::Record, "Record", p)
                    .on_hover_text("Read one row with its column names and copy individual fields")
                    .clicked()
                {
                    *layout = Layout::Record;
                }
                if compact_mode_tab(ui, *layout == Layout::Plot, "Plot", p).clicked() {
                    *layout = Layout::Plot;
                }
                if prev_layout == Layout::Record
                    && *layout == Layout::Table
                    && selected_row.is_some()
                {
                    *scroll_to_selected = true;
                }
                if show_header_toggle {
                    ui.separator();
                    let hdr_active = *header;
                    let fill = if hdr_active {
                        p.plinth
                    } else {
                        Color32::TRANSPARENT
                    };
                    let fg = if hdr_active { p.text } else { p.muted };
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Hdr").size(11.5_f32).color(fg))
                                .small()
                                .fill(fill)
                                .stroke(if hdr_active {
                                    Stroke::new(0.75_f32, p.hairline)
                                } else {
                                    Stroke::NONE
                                })
                                .frame_when_inactive(hdr_active)
                                .corner_radius(4),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Toggle whether first row is column headers")
                        .clicked()
                    {
                        *header = !*header;
                    }
                }
                if *layout != Layout::Plot {
                    ui.separator();
                    *reordered |= order.controls(ui, columns, &bar_label, unranked);
                }
            };

            let render_right_plot_ltr =
                |ui: &mut Ui, x: &mut Option<usize>, y: &mut BTreeSet<usize>, picker_open: &mut bool| {
                    ui.label(RichText::new("X").size(11.5_f32).color(p.muted));
                    let combo_w = ui.available_width().clamp(84.0_f32, 155.0_f32);
                    egui::ComboBox::from_id_salt("plot-x")
                        .width(combo_w)
                        .truncate()
                        .selected_text(x.map(&bar_label).unwrap_or_else(|| "Row number".into()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(x, None, "Row number");
                            for c in 0..columns {
                                let full = bar_label(c);
                                let short = truncate_inline(&full, 34);
                                let resp = ui.selectable_value(x, Some(c), &short);
                                if short != full {
                                    resp.on_hover_text(full);
                                }
                            }
                        });
                    if columns > 8 {
                        let arrow = if *picker_open { "▾" } else { "▸" };
                        if ui
                            .small_button(format!("Series ({}/{}) {arrow}", y.len(), columns))
                            .on_hover_text("Show or hide searchable series selector")
                            .clicked()
                        {
                            *picker_open = !*picker_open;
                        }
                        if ui.small_button("All").clicked() {
                            y.extend(0..columns);
                        }
                        if ui.small_button("None").clicked() {
                            y.clear();
                        }
                    }
                };

            let single_row_min_w = if self.layout == Layout::Plot {
                if columns > 8 { 580.0_f32 } else { 440.0_f32 }
            } else {
                let mut w = 440.0_f32;
                if show_header_toggle {
                    w += 42.0_f32;
                }
                if self.order.column.is_some() {
                    w += 108.0_f32;
                }
                if bar_filtered {
                    w += 68.0_f32;
                }
                if (self.layout == Layout::Table && bar_pages > 1)
                    || (self.layout == Layout::Record && bar_count > 0)
                {
                    w += 96.0_f32;
                }
                w
            };
            if avail_bar_w >= single_row_min_w {
                let active_layout = self.layout;
                let mut next_layout = self.layout;
                egui::Sides::new()
                    .height(24.0_f32)
                    .spacing(8.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            render_left(
                                ui,
                                &mut next_layout,
                                &mut self.header,
                                &mut self.order,
                                &mut self.scroll_to_selected,
                                self.selected_row,
                                self.unranked,
                                &mut reordered,
                            );
                        },
                        |ui| {
                            if active_layout == Layout::Plot {
                                // Right-to-left order inside Sides right side
                                if columns > 8 {
                                    if ui.small_button("None").clicked() {
                                        self.y.clear();
                                    }
                                    if ui.small_button("All").clicked() {
                                        self.y.extend(0..columns);
                                    }
                                    let arrow = if self.plot_state.series_picker_open {
                                        "▾"
                                    } else {
                                        "▸"
                                    };
                                    if ui
                                        .small_button(format!(
                                            "Series ({}/{}) {arrow}",
                                            self.y.len(),
                                            columns
                                        ))
                                        .on_hover_text("Show or hide searchable series selector")
                                        .clicked()
                                    {
                                        self.plot_state.series_picker_open =
                                            !self.plot_state.series_picker_open;
                                    }
                                }
                                let combo_w = if columns > 8 { 130.0_f32 } else { 155.0_f32 };
                                egui::ComboBox::from_id_salt("plot-x")
                                    .width(combo_w)
                                    .truncate()
                                    .selected_text(
                                        self.x.map(&bar_label).unwrap_or_else(|| "Row number".into()),
                                    )
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut self.x, None, "Row number");
                                        for c in 0..columns {
                                            let full = bar_label(c);
                                            let short = truncate_inline(&full, 34);
                                            let resp = ui.selectable_value(&mut self.x, Some(c), &short);
                                            if short != full {
                                                resp.on_hover_text(full);
                                            }
                                        }
                                    });
                                ui.label(RichText::new("X").size(11.5_f32).color(p.muted))
                                    .on_hover_text(if bar_indexed {
                                        "Horizontal axis (plot uses all loaded rows in file order)"
                                    } else {
                                        "Horizontal axis"
                                    });
                            } else {
                                // Right-to-left order: pagination/record stepper at far right, then Filter
                                if active_layout == Layout::Table && bar_pages > 1 {
                                    let page_start = self.page.saturating_mul(TABLE_PAGE);
                                    let page_end = self
                                        .page
                                        .saturating_add(1)
                                        .saturating_mul(TABLE_PAGE)
                                        .min(bar_count);
                                    if ui
                                        .add_enabled(
                                            self.page + 1 < bar_pages,
                                            egui::Button::new(RichText::new("▶").size(11.0_f32))
                                                .small(),
                                        )
                                        .on_hover_text("Next page")
                                        .clicked()
                                    {
                                        self.page = self.page.saturating_add(1);
                                        if self.selected_row.is_none() {
                                            self.record = self.page.saturating_mul(TABLE_PAGE);
                                        }
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{}/{}",
                                            format_count(self.page + 1),
                                            format_count(bar_pages)
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    )
                                    .on_hover_text(format!(
                                        "Rows {}–{} of {}",
                                        format_count(page_start.saturating_add(1)),
                                        format_count(page_end),
                                        format_count(bar_count)
                                    ));
                                    if ui
                                        .add_enabled(
                                            self.page > 0,
                                            egui::Button::new(RichText::new("◀").size(11.0_f32))
                                                .small(),
                                        )
                                        .on_hover_text("Previous page")
                                        .clicked()
                                    {
                                        self.page = self.page.saturating_sub(1);
                                        if self.selected_row.is_none() {
                                            self.record = self.page.saturating_mul(TABLE_PAGE);
                                        }
                                    }
                                    ui.separator();
                                } else if active_layout == Layout::Record && bar_count > 0 {
                                    if ui
                                        .add_enabled(
                                            self.record + 1 < bar_count,
                                            egui::Button::new(RichText::new("▶").size(11.0_f32))
                                                .small(),
                                        )
                                        .on_hover_text("Next record (↓)")
                                        .clicked()
                                    {
                                        self.record = self.record.saturating_add(1);
                                    }
                                    ui.label(
                                        RichText::new(format!("/{}", format_count(bar_count)))
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    );
                                    let mut position = self.record.saturating_add(1);
                                    ui.add(
                                        egui::DragValue::new(&mut position)
                                            .range(1..=bar_count),
                                    )
                                    .on_hover_text("Jump to a record in current results");
                                    self.record = position.saturating_sub(1);
                                    if ui
                                        .add_enabled(
                                            self.record > 0,
                                            egui::Button::new(RichText::new("◀").size(11.0_f32))
                                                .small(),
                                        )
                                        .on_hover_text("Previous record (↑)")
                                        .clicked()
                                    {
                                        self.record = self.record.saturating_sub(1);
                                    }
                                    ui.separator();
                                }
                                if bar_filtered {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(12.0_f32).color(p.muted),
                                            )
                                            .small()
                                            .frame(false),
                                        )
                                        .on_hover_text("Clear filter")
                                        .clicked()
                                    {
                                        self.filter.clear();
                                        filter_changed = true;
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{}/{}",
                                            format_count(bar_count),
                                            format_count(initial_data.len())
                                        ))
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.accent),
                                    )
                                    .on_hover_text(format!(
                                        "Matched {} of {} rows",
                                        format_count(bar_count),
                                        format_count(initial_data.len())
                                    ));
                                }
                                filter_changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut self.filter)
                                            .hint_text("Filter…")
                                            .font(FontId::proportional(12.0_f32))
                                            .desired_width(140.0_f32),
                                    )
                                    .changed();
                            }
                        },
                    );
                self.layout = next_layout;
            } else {
                ui.horizontal_wrapped(|ui| {
                    render_left(
                        ui,
                        &mut self.layout,
                        &mut self.header,
                        &mut self.order,
                        &mut self.scroll_to_selected,
                        self.selected_row,
                        self.unranked,
                        &mut reordered,
                    );
                    if self.layout == Layout::Plot {
                        ui.separator();
                        render_right_plot_ltr(
                            ui,
                            &mut self.x,
                            &mut self.y,
                            &mut self.plot_state.series_picker_open,
                        );
                    } else {
                        ui.separator();
                        let fw = ui.available_width().clamp(96.0_f32, 140.0_f32);
                        filter_changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut self.filter)
                                    .hint_text("Filter…")
                                    .font(FontId::proportional(12.0_f32))
                                    .desired_width(fw),
                            )
                            .changed();
                        if bar_filtered {
                            ui.label(
                                RichText::new(format!(
                                    "{}/{}",
                                    format_count(bar_count),
                                    format_count(initial_data.len())
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.accent),
                            );
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").size(12.0_f32).color(p.muted),
                                    )
                                    .small()
                                    .frame(false),
                                )
                                .on_hover_text("Clear filter")
                                .clicked()
                            {
                                self.filter.clear();
                                filter_changed = true;
                            }
                        }
                        if self.layout == Layout::Table && bar_pages > 1 {
                            ui.separator();
                            if ui
                                .add_enabled(
                                    self.page > 0,
                                    egui::Button::new(RichText::new("◀").size(11.0_f32)).small(),
                                )
                                .clicked()
                            {
                                self.page = self.page.saturating_sub(1);
                                if self.selected_row.is_none() {
                                    self.record = self.page.saturating_mul(TABLE_PAGE);
                                }
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{}/{}",
                                    format_count(self.page + 1),
                                    format_count(bar_pages)
                                ))
                                .monospace()
                                .size(11.5_f32)
                                .color(p.muted),
                            );
                            if ui
                                .add_enabled(
                                    self.page + 1 < bar_pages,
                                    egui::Button::new(RichText::new("▶").size(11.0_f32)).small(),
                                )
                                .clicked()
                            {
                                self.page = self.page.saturating_add(1);
                                if self.selected_row.is_none() {
                                    self.record = self.page.saturating_mul(TABLE_PAGE);
                                }
                            }
                        } else if self.layout == Layout::Record && bar_count > 0 {
                            ui.separator();
                            if ui
                                .add_enabled(
                                    self.record > 0,
                                    egui::Button::new(RichText::new("◀").size(11.0_f32)).small(),
                                )
                                .clicked()
                            {
                                self.record = self.record.saturating_sub(1);
                            }
                            let mut position = self.record.saturating_add(1);
                            ui.add(egui::DragValue::new(&mut position).range(1..=bar_count));
                            self.record = position.saturating_sub(1);
                            ui.label(
                                RichText::new(format!("/{}", format_count(bar_count)))
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                            if ui
                                .add_enabled(
                                    self.record + 1 < bar_count,
                                    egui::Button::new(RichText::new("▶").size(11.0_f32)).small(),
                                )
                                .clicked()
                            {
                                self.record = self.record.saturating_add(1);
                            }
                        }
                    }
                });
            }
        });
        let bar_rect = bar_resp.response.rect;
        ui.painter().hline(
            bar_rect.x_range(),
            bar_rect.bottom() + 2.0_f32,
            Stroke::new(1.0_f32, p.hairline),
        );
        ui.add_space(4.0_f32);

        let has_header = self.header;
        let header_offset = usize::from(has_header).min(rows.len());
        let label = |c: usize| {
            if has_header {
                rows.first()
                    .and_then(|r| r.get(c))
                    .filter(|name| !name.is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("Column {}", c + 1))
            } else {
                format!("Column {}", c + 1)
            }
        };
        let data = &rows[header_offset..];
        let rich_data = rich_rows.map(|rr| &rr[header_offset.min(rr.len())..]);
        if self.layout == Layout::Plot {
            let plot_colors = plot_series_colors(p);
            if columns <= 8 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                    for c in 0..columns {
                        let full = label(c);
                        let short = truncate_inline(&full, 28);
                        let enabled = self.y.contains(&c);
                        let rank = self.y.iter().take_while(|&&y_col| y_col < c).count();
                        let dot_col = plot_colors[rank % plot_colors.len()];
                        if series_legend_toggle(ui, enabled, dot_col, &short, &full, p) {
                            if enabled {
                                self.y.remove(&c);
                            } else {
                                self.y.insert(c);
                            }
                        }
                    }
                });
            } else if self.plot_state.series_picker_open {
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.horizontal_wrapped(|ui| {
                            theme::glyph(ui, theme::Icon::Search, p.muted);
                            let sw = (ui.available_width() - 90.0_f32)
                                .clamp(96.0_f32, 240.0_f32)
                                .min(ui.available_width().max(40.0_f32));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.plot_state.series_filter)
                                    .hint_text("Filter series columns…")
                                    .desired_width(sw),
                            );
                            if !self.plot_state.series_filter.is_empty()
                                && ui.small_button("Clear").clicked()
                            {
                                self.plot_state.series_filter.clear();
                            }
                        });
                        ui.add_space(4.0_f32);
                        let q = self.plot_state.series_filter.trim().to_lowercase();
                        egui::ScrollArea::vertical()
                            .id_salt("plot-series-picker")
                            .max_height(128.0_f32)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                                    let mut shown = 0_usize;
                                    for c in 0..columns {
                                        let full = label(c);
                                        if !q.is_empty() && !full.to_lowercase().contains(&q) {
                                            continue;
                                        }
                                        shown += 1;
                                        let short = truncate_inline(&full, 28);
                                        let enabled = self.y.contains(&c);
                                        let rank =
                                            self.y.iter().take_while(|&&y_col| y_col < c).count();
                                        let dot_col = plot_colors[rank % plot_colors.len()];
                                        if series_legend_toggle(ui, enabled, dot_col, &short, &full, p)
                                        {
                                            if enabled {
                                                self.y.remove(&c);
                                            } else {
                                                self.y.insert(c);
                                            }
                                        }
                                    }
                                    if shown == 0 {
                                        ui.label(
                                            RichText::new("No columns match series filter.")
                                                .size(theme::SMALL_TEXT)
                                                .color(p.muted),
                                        );
                                    }
                                });
                            });
                    });
            } else if !self.y.is_empty() {
                // Compact color-dot legend chips for active series when picker is collapsed.
                let active_cols: Vec<usize> = self.y.iter().copied().collect();
                let max_chips = 10_usize;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                    for (rank, &c) in active_cols.iter().take(max_chips).enumerate() {
                        let full = label(c);
                        let short = truncate_inline(&full, 24);
                        let dot_col = plot_colors[rank % plot_colors.len()];
                        if series_legend_toggle(ui, true, dot_col, &short, &full, p) {
                            self.y.remove(&c);
                        }
                    }
                    if active_cols.len() > max_chips {
                        let extra = active_cols.len().saturating_sub(max_chips);
                        if ui
                            .small_button(format!("+{extra} more"))
                            .on_hover_text("Open series picker")
                            .clicked()
                        {
                            self.plot_state.series_picker_open = true;
                        }
                    }
                });
            }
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
                self.plot_state.reset_view();
            }
            let x_label_text = self.x.map(label).unwrap_or_else(|| "Row number".into());
            let avail_h = ui.available_height();
            let height = (avail_h - 8.0_f32).clamp(200.0_f32, 640.0_f32);
            if avail_h >= 210.0_f32 {
                plot(ui, &self.series, &x_label_text, height, &mut self.plot_state);
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("plot-viewport")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        plot(ui, &self.series, &x_label_text, height, &mut self.plot_state);
                    });
            }
        } else {
            let filtered = !self.filter.trim().is_empty();
            let indexed = filtered || self.order.column.is_some();
            if filter_changed || reordered || self.filter_header != Some(has_header) {
                self.sync_index(data, has_header, header_offset);
                if filter_changed || reordered {
                    ui.ctx().request_repaint();
                }
            }
            let count = if indexed { self.matches.len() } else { data.len() };
            if count == 0 {
                ui.add_space(6.0_f32);
                let empty_card = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(18, 20))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.vertical_centered(|ui| {
                            theme::glyph(
                                ui,
                                if filtered {
                                    theme::Icon::Search
                                } else {
                                    theme::Icon::Files
                                },
                                p.muted,
                            );
                            ui.add_space(4.0_f32);
                            ui.label(
                                RichText::new(if filtered {
                                    "No rows match the current filter"
                                } else {
                                    "No data rows"
                                })
                                .size(theme::BODY_TEXT)
                                .strong()
                                .color(p.text),
                            );
                            ui.add_space(2.0_f32);
                            let sub = if filtered {
                                format!(
                                    "No rows in {} contain \"{}\".",
                                    counted(data.len(), "row", "rows"),
                                    truncate_inline(self.filter.trim(), 48)
                                )
                            } else if rows.len() == 1 && has_header {
                                format!(
                                    "{} defined in the header row, with 0 data rows below it.",
                                    counted(columns, "column", "columns")
                                )
                            } else if columns > 0 {
                                format!(
                                    "This table defines {} and currently contains 0 rows.",
                                    counted(columns, "column", "columns")
                                )
                            } else {
                                "This dataset is empty.".to_owned()
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(sub)
                                        .size(theme::SMALL_TEXT)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                            if filtered {
                                ui.add_space(8.0_f32);
                                if ui.button("Clear filter").clicked() {
                                    self.filter.clear();
                                    self.filter_header = None;
                                    ui.ctx().request_repaint();
                                }
                            } else if rows.len() == 1 && has_header && show_header_toggle {
                                ui.add_space(8.0_f32);
                                if ui.button("Treat first row as data").clicked() {
                                    self.header = false;
                                    self.filter_header = None;
                                    ui.ctx().request_repaint();
                                }
                            }
                        });
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    empty_card.response.rect,
                    6.0_f32,
                    None,
                    p,
                    dark,
                );
                return;
            }
            if self.layout == Layout::Record {
                self.record = self.record.min(count.saturating_sub(1));
                let mut back_to_table = false;
                if !ui.ctx().wants_keyboard_input() {
                    let (esc, up, down) = ui.input_mut(|i| {
                        (
                            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
                            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                        )
                    });
                    if esc {
                        back_to_table = true;
                    } else if up && self.record > 0 {
                        self.record = self.record.saturating_sub(1);
                    } else if down && self.record + 1 < count {
                        self.record = self.record.saturating_add(1);
                    }
                }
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
                let rich_row = rich_data.and_then(|rd| rd.get(index)).map(Vec::as_slice);
                let clear_focus = record_sheet(
                    ui,
                    index,
                    &data[index],
                    rich_row,
                    columns,
                    &label,
                    focus_col,
                    self.selected_col.is_some(),
                    &mut self.expanded_blob,
                    header_offset + index,
                );
                if clear_focus {
                    self.selected_col = None;
                }
                return;
            }
            let pages = count.div_ceil(TABLE_PAGE).max(1);
            self.page = self.page.min(pages.saturating_sub(1));
            let initial_page_start = self.page.saturating_mul(TABLE_PAGE);
            // Keyboard navigation (Up / Down / Enter / Esc) when no text input is focused.
            if !ui.ctx().wants_keyboard_input() {
                let current_sel_pos = self
                    .selected_row
                    .and_then(|raw| raw.checked_sub(header_offset))
                    .and_then(|data_idx| self.result_position(data_idx, indexed, data.len()));
                let nav = ui.input_mut(|i| {
                    let down = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                    let up = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                    let enter = current_sel_pos.is_some()
                        && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                    let esc = (self.selected_row.is_some() || self.expanded_blob.is_some())
                        && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    (down, up, enter, esc)
                });
                if nav.0 {
                    let next_pos = current_sel_pos
                        .map(|pos| pos.saturating_add(1).min(count.saturating_sub(1)))
                        .unwrap_or_else(|| initial_page_start.min(count.saturating_sub(1)));
                    let data_idx = if indexed { self.matches[next_pos] } else { next_pos };
                    self.selected_row = Some(header_offset + data_idx);
                    self.record = next_pos;
                    self.page = next_pos / TABLE_PAGE;
                    self.scroll_to_selected = true;
                } else if nav.1 {
                    let prev_pos = current_sel_pos
                        .map(|pos| pos.saturating_sub(1))
                        .unwrap_or_else(|| initial_page_start.min(count.saturating_sub(1)));
                    let data_idx = if indexed { self.matches[prev_pos] } else { prev_pos };
                    self.selected_row = Some(header_offset + data_idx);
                    self.record = prev_pos;
                    self.page = prev_pos / TABLE_PAGE;
                    self.scroll_to_selected = true;
                } else if nav.2 {
                    if let Some(pos) = current_sel_pos {
                        self.record = pos;
                        self.page = pos / TABLE_PAGE;
                        self.layout = Layout::Record;
                        ui.ctx().request_repaint();
                        return;
                    }
                } else if nav.3 {
                    if self.expanded_blob.is_some() {
                        self.expanded_blob = None;
                    } else {
                        self.selected_row = None;
                        self.selected_col = None;
                    }
                }
            }
            self.page = self.page.min(pages.saturating_sub(1));
            let page_start = self.page.saturating_mul(TABLE_PAGE);
            let page_end = self
                .page
                .saturating_add(1)
                .saturating_mul(TABLE_PAGE)
                .min(count);
            let page_len = page_end.saturating_sub(page_start);
            let sorted_col = self.order.column;
            let fields: Vec<usize> = sorted_col
                .into_iter()
                .chain((0..columns).filter(|&c| Some(c) != sorted_col))
                .collect();

            // Cache column classification, labels, and measured base widths per dataset/page/font-size.
            let cache_key = ColCacheKey {
                rows_ptr: rows.as_ptr() as usize,
                rows_len: rows.len(),
                columns,
                sample_hash: rows_sample_hash(rows),
                has_header,
                page: self.page,
                indexed,
                matches_len: self.matches.len(),
                matches_hash: if indexed {
                    matches_sample_hash(&self.matches, page_start, page_end)
                } else {
                    0
                },
                font_scale_bits: ui.ctx().zoom_factor().to_bits()
                    ^ ui.ctx().pixels_per_point().to_bits().rotate_left(7),
                text_size_bits: theme::SMALL_TEXT.to_bits()
                    ^ ui.style()
                        .text_styles
                        .get(&egui::TextStyle::Body)
                        .map_or(0, |f| f.size.to_bits())
                        .rotate_left(13),
            };
            if self.col_cache.key.as_ref() != Some(&cache_key) {
                let header_font = FontId::proportional(theme::SMALL_TEXT);
                let mono_font = FontId::monospace(12.5_f32);
                let text_font = FontId::proportional(theme::SMALL_TEXT);
                let mut kinds = Vec::with_capacity(columns);
                let mut labels = Vec::with_capacity(columns);
                let mut base_widths = Vec::with_capacity(columns);
                for c in 0..columns {
                    let kind = classify_column(
                        data,
                        rich_data,
                        indexed,
                        &self.matches,
                        page_start,
                        page_end,
                        c,
                    );
                    let col_label = label(c);
                    let short_hdr = truncate_inline(&col_label, 32);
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
                    kinds.push(kind);
                    labels.push(col_label);
                    base_widths.push(hdr_w.max(sample_w).clamp(min_w, max_w));
                }
                self.col_cache = ColLayoutCache {
                    key: Some(cache_key),
                    kinds,
                    labels,
                    base_widths,
                };
            }
            let col_kinds: Vec<ColKind> = fields
                .iter()
                .map(|&c| self.col_cache.kinds.get(c).copied().unwrap_or(ColKind::Text))
                .collect();
            let col_labels: Vec<String> = fields
                .iter()
                .map(|&c| {
                    self.col_cache
                        .labels
                        .get(c)
                        .cloned()
                        .unwrap_or_else(|| label(c))
                })
                .collect();
            let mut col_widths: Vec<f32> = fields
                .iter()
                .map(|&c| self.col_cache.base_widths.get(c).copied().unwrap_or(112.0_f32))
                .collect();
            let gutter_w = ((format_count(data.len()).len() as f32) * 8.0_f32 + 22.0_f32)
                .clamp(44.0_f32, 72.0_f32);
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
            let blob_reserve = if self.expanded_blob.is_some() {
                196.0_f32
            } else {
                0.0_f32
            };
            let max_body_h = (ui.available_height() - header_h - hscroll_reserve - blob_reserve - 6.0_f32)
                .max(120.0_f32);
            let body_h = content_h.min(max_body_h).max(row_h);
            let blob_fill = theme::BLUE.gamma_multiply(if dark { 0.16_f32 } else { 0.10_f32 });
            let blob_stroke = theme::BLUE.gamma_multiply(if dark { 0.42_f32 } else { 0.34_f32 });
            let blob_active_fill = p.accent.gamma_multiply(if dark { 0.22_f32 } else { 0.16_f32 });
            let blob_active_stroke = p.accent.gamma_multiply(0.62_f32);
            let blob_fg = p.ink_on(theme::BLUE, blob_fill);
            let expanded_blob_now = self.expanded_blob;
            let mut blob_toggle: Option<(usize, usize)> = None;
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
                                "Original data row number, not its rank. Click to select row; double-click or press Enter to inspect its full record.",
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
                                        .on_hover_text("Click to select row · Double-click or Enter to inspect full record");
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
                                    if idx_resp.double_clicked() {
                                        open_record = Some((position, row_i, None));
                                    } else if idx_resp.clicked() {
                                        select_change = Some(Some((header_offset + row_i, None)));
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
                                        let rich_cell = rich_data
                                            .and_then(|rd| rd.get(row_i))
                                            .and_then(|rr| rr.get(c));
                                        let is_blob_cell = matches!(rich_cell, Some(RichCell::SqlBlob { .. }));
                                        let cell_rect = egui::Rect::from_min_size(
                                            egui::pos2(cx, row_rect.top()),
                                            egui::vec2(w, row_h),
                                        );
                                        let cell_clip = cell_rect.intersect(ui.clip_rect());
                                        let is_selected_cell =
                                            is_selected_row && selected_col == Some(c);
                                        let layout = if kind == ColKind::Numeric
                                            && !matches!(
                                                rich_cell,
                                                Some(RichCell::SqlNull | RichCell::SqlBlob { .. })
                                            )
                                        {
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

                                        let cell_tooltip = if matches!(rich_cell, Some(RichCell::SqlNull)) {
                                            let avail_w = cell_ui.available_width();
                                            paint_sql_null_badge(&mut cell_ui, p, avail_w);
                                            format!(
                                                "{} · SQL NULL\nClick to select · Double-click to inspect record",
                                                col_labels[col_pos]
                                            )
                                        } else if let Some(RichCell::SqlBlob { total_bytes, .. }) = rich_cell {
                                            let is_open =
                                                expanded_blob_now == Some((header_offset + row_i, c));
                                            let chip_label = format!(
                                                "BLOB · {}{}",
                                                format_byte_size(*total_bytes),
                                                if is_open { " ▾" } else { " ▸" }
                                            );
                                            let avail_w = cell_ui.available_width();
                                            paint_inline_pill(
                                                &mut cell_ui,
                                                &chip_label,
                                                if is_open { blob_active_fill } else { blob_fill },
                                                if is_open { blob_active_stroke } else { blob_stroke },
                                                if is_open { p.ink(p.accent) } else { blob_fg },
                                                avail_w,
                                            );
                                            format!(
                                                "{} · BLOB ({} bytes)\nClick to {} inline hex preview · Double-click to open record",
                                                col_labels[col_pos],
                                                format_count(*total_bytes),
                                                if is_open { "collapse" } else { "expand" }
                                            )
                                        } else if trimmed.is_empty() {
                                            cell_ui.add(
                                                egui::Label::new(
                                                    RichText::new("—")
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.muted),
                                                )
                                                .selectable(false),
                                            );
                                            format!(
                                                "{} · empty\nClick to select · Double-click to inspect record",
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
                                                "{} · Click to select · Double-click for record · Right-click to copy",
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
                                                "{}\nClick to select · Double-click for record · Right-click to copy",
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
                                                "{trimmed}\nClick to select · Double-click for record · Right-click to copy"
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
                                                    "{}\n\nClick to select · Double-click for record · Right-click to copy",
                                                    hover_excerpt(raw, 1200)
                                                )
                                            } else {
                                                format!(
                                                    "{} · Click to select · Double-click for record · Right-click to copy",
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
                                        if cell_resp.double_clicked() {
                                            open_record = Some((position, row_i, Some(c)));
                                        } else if cell_resp.clicked() {
                                            select_change =
                                                Some(Some((header_offset + row_i, Some(c))));
                                            if is_blob_cell {
                                                blob_toggle = Some((header_offset + row_i, c));
                                            }
                                        }
                                        cell_resp.context_menu(|ui| {
                                            if ui.button("Inspect field in record").clicked() {
                                                open_record = Some((position, row_i, Some(c)));
                                                ui.close();
                                            }
                                            if let Some(RichCell::SqlBlob { preview, .. }) = rich_cell {
                                                if ui.button("Toggle inline hex preview").clicked() {
                                                    blob_toggle = Some((header_offset + row_i, c));
                                                    ui.close();
                                                }
                                                if !preview.is_empty()
                                                    && ui.button("Copy BLOB hex").clicked()
                                                {
                                                    ui.ctx().copy_text(hex::encode(preview));
                                                    ui.close();
                                                }
                                            } else if !raw.is_empty()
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
            if let Some(target) = blob_toggle {
                if self.expanded_blob == Some(target) {
                    self.expanded_blob = None;
                } else {
                    self.expanded_blob = Some(target);
                }
            }
            if let Some((b_raw_row, b_col)) = self.expanded_blob {
                if let Some(RichCell::SqlBlob {
                    total_bytes,
                    preview,
                }) = rich_rows
                    .and_then(|rr| rr.get(b_raw_row))
                    .and_then(|r| r.get(b_col))
                {
                    ui.add_space(6.0_f32);
                    let display_row = b_raw_row.saturating_sub(header_offset) + 1;
                    let title = format!(
                        "Row {} · {}",
                        format_count(display_row),
                        label(b_col)
                    );
                    let mut close_blob = false;
                    render_blob_hex_preview(
                        ui,
                        &title,
                        *total_bytes,
                        preview,
                        p,
                        dark,
                        Some(&mut close_blob),
                    );
                    if close_blob {
                        self.expanded_blob = None;
                    }
                }
            }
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

#[allow(clippy::too_many_arguments)]
fn render_record_value(
    ui: &mut Ui,
    cell: Option<&String>,
    rich: Option<&RichCell>,
    col_name: &str,
    raw_row: usize,
    col: usize,
    expanded_blob: &mut Option<(usize, usize)>,
    palette: theme::Palette,
    dark: bool,
) {
    if matches!(rich, Some(RichCell::SqlNull)) {
        paint_sql_null_badge(ui, palette, ui.available_width().max(64.0_f32));
        return;
    }
    if let Some(RichCell::SqlBlob {
        total_bytes,
        preview,
    }) = rich
    {
        let is_open = *expanded_blob == Some((raw_row, col));
        let label_text = format!(
            "BLOB · {}{}",
            format_byte_size(*total_bytes),
            if is_open { " ▾" } else { " ▸" }
        );
        let fill = if is_open {
            palette.accent.gamma_multiply(if dark { 0.22_f32 } else { 0.16_f32 })
        } else {
            theme::BLUE.gamma_multiply(if dark { 0.16_f32 } else { 0.10_f32 })
        };
        let fg = if is_open {
            palette.ink(palette.accent)
        } else {
            palette.ink_on(theme::BLUE, fill)
        };
        if ui
            .add(
                egui::Button::new(
                    RichText::new(label_text)
                        .monospace()
                        .size(12.0_f32)
                        .color(fg),
                )
                .fill(fill)
                .small(),
            )
            .on_hover_text("Toggle inline hex dump preview")
            .clicked()
        {
            if is_open {
                *expanded_blob = None;
            } else {
                *expanded_blob = Some((raw_row, col));
            }
        }
        if *expanded_blob == Some((raw_row, col)) {
            ui.add_space(4.0_f32);
            let mut close_blob = false;
            render_blob_hex_preview(
                ui,
                col_name,
                *total_bytes,
                preview,
                palette,
                dark,
                Some(&mut close_blob),
            );
            if close_blob {
                *expanded_blob = None;
            }
        }
        return;
    }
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
    }
}

/// A vertical reading surface for wide registers, including long filenames and
/// hashes. Labels are presentation; copying always takes the parsed cell verbatim.
#[allow(clippy::too_many_arguments)]
fn record_sheet(
    ui: &mut Ui,
    index: usize,
    row: &[String],
    rich_row: Option<&[RichCell]>,
    columns: usize,
    label: &impl Fn(usize) -> String,
    first: Option<usize>,
    selected_cell: bool,
    expanded_blob: &mut Option<(usize, usize)>,
    raw_row: usize,
) -> bool {
    let dark = ui.visuals().dark_mode;
    let palette = theme::palette(ui);
    let populated = (0..columns)
        .filter(|&c| {
            let is_null = matches!(
                rich_row.and_then(|rr| rr.get(c)),
                Some(RichCell::SqlNull)
            );
            !is_null && row.get(c).is_some_and(|v| !v.is_empty())
        })
        .count();
    let focus_fill = palette
        .panel
        .lerp_to_gamma(palette.selection, if dark { 0.34_f32 } else { 0.38_f32 });
    let focus_stroke = Stroke::new(1.0_f32, palette.accent.gamma_multiply(0.45_f32));
    let mut clear_focus = false;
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
                        let rich = rich_row.and_then(|rr| rr.get(c));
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
                                            if !matches!(rich, Some(RichCell::SqlNull | RichCell::SqlBlob { .. }))
                                                && ui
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
                                    render_record_value(
                                        ui,
                                        cell,
                                        rich,
                                        &name,
                                        raw_row,
                                        c,
                                        expanded_blob,
                                        palette,
                                        dark,
                                    );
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
                                    if !matches!(rich, Some(RichCell::SqlNull | RichCell::SqlBlob { .. }))
                                        && ui
                                            .small_button("Copy")
                                            .on_hover_text(format!("Copy {name}"))
                                            .clicked()
                                    {
                                        ui.ctx().copy_text(value.clone());
                                    }
                                }
                            });
                            render_record_value(
                                ui,
                                cell,
                                rich,
                                &name,
                                raw_row,
                                c,
                                expanded_blob,
                                palette,
                                dark,
                            );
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

fn plot_series_colors(p: theme::Palette) -> [Color32; 8] {
    [
        p.ink_on(theme::BLUE, p.field),
        p.ink_on(p.accent, p.field),
        p.ink_on(theme::GREEN, p.field),
        p.ink_on(p.amber, p.field),
        p.ink_on(theme::BLUE.lerp_to_gamma(p.accent, 0.50_f32), p.field),
        p.ink_on(theme::GREEN.lerp_to_gamma(theme::BLUE, 0.48_f32), p.field),
        p.ink_on(p.amber.lerp_to_gamma(p.accent, 0.52_f32), p.field),
        p.ink_on(p.muted.lerp_to_gamma(theme::GREEN, 0.45_f32), p.field),
    ]
}

fn plot(
    ui: &mut Ui,
    series: &[(String, Vec<Option<[f64; 2]>>)],
    x_label: &str,
    height: f32,
    state: &mut PlotState,
) {
    let p = theme::palette(ui);
    let colors = plot_series_colors(p);
    let log_y = state.log_y;
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    let mut non_positive_y = 0_usize;
    let mut total_finite = 0_usize;
    for point in series
        .iter()
        .flat_map(|(_, points)| points.iter().flatten())
    {
        total_finite += 1;
        if log_y && point[1] <= 0.0_f64 {
            non_positive_y += 1;
            continue;
        }
        let y_val = if log_y { point[1].log10() } else { point[1] };
        if !y_val.is_finite() {
            non_positive_y += 1;
            continue;
        }
        min[0] = min[0].min(point[0]);
        max[0] = max[0].max(point[0]);
        min[1] = min[1].min(y_val);
        max[1] = max[1].max(y_val);
    }
    if !min[0].is_finite() || !min[1].is_finite() {
        if log_y && total_finite > 0 {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Log Y scale requires positive values (> 0). All selected Y values are zero or negative.",
                        )
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                if ui.small_button("Switch to linear Y").clicked() {
                    state.log_y = false;
                    state.reset_view();
                }
            });
        } else {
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
        }
        return;
    }
    // Normalize before subtracting so finite extreme values cannot overflow.
    let scale = [
        min[0].abs().max(max[0].abs()).max(1.0_f64),
        if log_y {
            1.0_f64
        } else {
            min[1].abs().max(max[1].abs()).max(1.0_f64)
        },
    ];
    for axis in 0..2 {
        min[axis] /= scale[axis];
        max[axis] /= scale[axis];
        if (max[axis] - min[axis]).abs() < 1e-12_f64 {
            min[axis] -= 0.5_f64;
            max[axis] += 0.5_f64;
        }
    }
    let outer_w = ui.available_width().max(1.0_f32);
    let (outer, _) = ui.allocate_exact_size(egui::vec2(outer_w, height), egui::Sense::hover());
    let left_pad = 72.0_f32.min(outer.width() * 0.35_f32);
    let right_pad = 18.0_f32;
    let top_pad = 14.0_f32;
    let bottom_pad = 44.0_f32;
    if outer.width() <= left_pad + right_pad + 32.0_f32
        || outer.height() <= top_pad + bottom_pad + 24.0_f32
    {
        let painter = ui.painter().with_clip_rect(outer);
        painter.rect_filled(outer, 6, p.panel);
        painter.rect_stroke(
            outer,
            6,
            egui::Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );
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

    // Precompute the floating 24px translucent top-right HUD pill bounds so canvas gestures
    // never fight clicks or hovers over `[Fit | Log Y]`.
    let hud_font = FontId::proportional(11.5_f32);
    let transformed = state.is_transformed();
    let fit_label = if transformed {
        format!("Fit {:.1}×", state.zoom_display().clamp(0.1, 9999.0))
    } else {
        "Fit".to_owned()
    };
    let fit_w = ui
        .painter()
        .layout_no_wrap(fit_label.clone(), hud_font.clone(), p.text)
        .size()
        .x
        + 12.0_f32;
    let log_w = ui
        .painter()
        .layout_no_wrap("Log Y".to_owned(), hud_font, p.text)
        .size()
        .x
        + 12.0_f32;
    let hud_h = 24.0_f32;
    let hud_w = fit_w + log_w + 20.0_f32;
    let show_hud = rect.width() >= hud_w + 16.0_f32 && rect.height() >= hud_h + 16.0_f32;
    let hud_rect = egui::Rect::from_min_size(
        egui::pos2((rect.right() - hud_w - 6.0_f32).max(rect.left() + 4.0_f32), rect.top() + 6.0_f32),
        egui::vec2(hud_w, hud_h),
    );
    let pointer_in_hud = show_hud
        && ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|pos| hud_rect.contains(pos));

    let mut response = ui.interact(
        outer,
        ui.id().with("data-plot-canvas"),
        egui::Sense::click_and_drag(),
    );

    // Interactive left-drag pan, scroll-wheel / pinch zoom around cursor, and double-click reset.
    if !pointer_in_hud && response.dragged_by(egui::PointerButton::Primary) {
        response = response.on_hover_cursor(egui::CursorIcon::Grabbing);
        let delta = ui.input(|i| i.pointer.delta());
        if delta.x.abs() > 0.0_f32 || delta.y.abs() > 0.0_f32 {
            let span_x = state.x_range[1] - state.x_range[0];
            let span_y = state.y_range[1] - state.y_range[0];
            let dx = -(f64::from(delta.x) / f64::from(rect.width().max(1.0_f32))) * span_x;
            let dy = (f64::from(delta.y) / f64::from(rect.height().max(1.0_f32))) * span_y;
            state.x_range[0] += dx;
            state.x_range[1] += dx;
            state.y_range[0] += dy;
            state.y_range[1] += dy;
        }
    } else if !pointer_in_hud && response.hover_pos().is_some_and(|c| rect.contains(c)) {
        response = response.on_hover_cursor(egui::CursorIcon::Grab);
    }
    if !pointer_in_hud
        && response.hovered()
        && response.hover_pos().is_some_and(|c| rect.contains(c))
    {
        let (scroll_y, zoom_pinch, modifiers) =
            ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.modifiers));
        let zoom_factor = if zoom_pinch.is_finite() && (zoom_pinch - 1.0_f32).abs() > 1e-3_f32 {
            f64::from(zoom_pinch)
        } else if scroll_y.is_finite() && scroll_y.abs() > 0.01_f32 {
            (f64::from(scroll_y) * 0.0028_f64).exp()
        } else {
            1.0_f64
        };
        if (zoom_factor - 1.0_f64).abs() > 1e-4_f64 {
            let cursor = response.hover_pos().unwrap_or(rect.center());
            let fx = ((cursor.x - rect.left()) / rect.width().max(1.0_f32))
                .clamp(0.0_f32, 1.0_f32) as f64;
            let fy = ((rect.bottom() - cursor.y) / rect.height().max(1.0_f32))
                .clamp(0.0_f32, 1.0_f32) as f64;
            if !modifiers.alt {
                let span = state.x_range[1] - state.x_range[0];
                let anchor = state.x_range[0] + fx * span;
                let next_span = (span / zoom_factor).clamp(1e-5_f64, 50.0_f64);
                state.x_range = [anchor - fx * next_span, anchor + (1.0_f64 - fx) * next_span];
            }
            if !modifiers.shift {
                let span = state.y_range[1] - state.y_range[0];
                let anchor = state.y_range[0] + fy * span;
                let next_span = (span / zoom_factor).clamp(1e-5_f64, 50.0_f64);
                state.y_range = [anchor - fy * next_span, anchor + (1.0_f64 - fy) * next_span];
            }
            ui.input_mut(|i| {
                i.smooth_scroll_delta.y = 0.0_f32;
                i.raw_scroll_delta.y = 0.0_f32;
            });
        }
    }
    if !pointer_in_hud && response.double_clicked() {
        state.reset_view();
    }

    let base_span_x = max[0] - min[0];
    let base_span_y = max[1] - min[1];
    let vmin = [
        min[0] + base_span_x * state.x_range[0],
        min[1] + base_span_y * state.y_range[0],
    ];
    let vmax = [
        min[0] + base_span_x * state.x_range[1],
        min[1] + base_span_y * state.y_range[1],
    ];
    let vspan_x = (vmax[0] - vmin[0]).max(1e-12_f64);
    let vspan_y = (vmax[1] - vmin[1]).max(1e-12_f64);

    let painter = ui.painter().with_clip_rect(outer);
    painter.rect_filled(outer, 6, p.panel);
    painter.rect_stroke(
        outer,
        6,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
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
        let raw_y = (vmin[1] + vspan_y * t as f64) * scale[1];
        let tick_val = if log_y { 10.0_f64.powf(raw_y) } else { raw_y };
        painter.text(
            egui::pos2(rect.left() - 6.0_f32, y),
            egui::Align2::RIGHT_CENTER,
            format_tick(tick_val),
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
        let value = (vmin[0] + vspan_x * t as f64) * scale[0];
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
    let x_caption = if log_y {
        format!("{x_label}  ·  Log₁₀ Y")
    } else {
        x_label.to_owned()
    };
    let x_galley = egui::WidgetText::from(
        RichText::new(x_caption)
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
    let position = |point: [f64; 2]| -> Option<egui::Pos2> {
        let uy = if log_y {
            if point[1] <= 0.0_f64 {
                return None;
            }
            point[1].log10()
        } else {
            point[1] / scale[1]
        };
        if !uy.is_finite() {
            return None;
        }
        let px = rect.left() + ((point[0] / scale[0] - vmin[0]) / vspan_x) as f32 * rect.width();
        let py = rect.bottom() - ((uy - vmin[1]) / vspan_y) as f32 * rect.height();
        if px.is_finite() && py.is_finite() {
            Some(egui::pos2(px, py))
        } else {
            None
        }
    };
    let mut nearest: Option<(f32, &str, egui::Color32, [f64; 2], egui::Pos2)> = None;
    let hover = (!pointer_in_hud)
        .then(|| response.hover_pos().filter(|cursor| rect.contains(*cursor)))
        .flatten();
    let pixels = ui.ctx().pixels_per_point();
    let plot_painter = ui.painter().with_clip_rect(rect);
    let hover_bounds = rect.expand(12.0_f32);
    let dot_bounds = rect.expand(4.0_f32);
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
                let Some(point) = position(*value) else {
                    bin.flush(&mut line);
                    if line.len() > 1 {
                        plot_painter.add(egui::Shape::line(
                            std::mem::take(&mut line),
                            egui::Stroke::new(1.5_f32, color),
                        ));
                    } else {
                        line.clear();
                    }
                    continue;
                };
                if dense {
                    let bin_x = (point.x * pixels)
                        .clamp(-1e9_f32, 1e9_f32)
                        .floor() as i64;
                    bin.push(i, point, bin_x, &mut line);
                } else {
                    if dot_bounds.contains(point) {
                        plot_painter.circle_filled(point, 2.0_f32, color);
                    }
                    line.push(point);
                }
                if let Some(cursor) = hover {
                    if hover_bounds.contains(point) {
                        let distance = cursor.distance_sq(point);
                        if nearest.as_ref().is_none_or(|item| distance < item.0) {
                            nearest = Some((distance, label, color, *value, point));
                        }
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
        plot_painter.circle_filled(point, 3.5_f32, color);
        plot_painter.circle_stroke(point, 5.5_f32, Stroke::new(1.2_f32, p.text));
        let y_suffix = if log_y { " (log Y)" } else { "" };
        response.on_hover_text(format!(
            "{label}\n{x_label}: {}\nValue{y_suffix}: {}\nScroll to zoom · Drag to pan · Double-click to fit",
            value[0], value[1]
        ));
    } else if !pointer_in_hud {
        response.on_hover_text("Scroll to zoom · Drag to pan · Double-click to fit");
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

    // Floating 24px translucent top-right HUD pill `[Fit | Log Y]` inside the plot canvas.
    if show_hud {
        let hud_bg = if p.dark {
            Color32::from_rgba_unmultiplied(p.header.r(), p.header.g(), p.header.b(), 218)
        } else {
            Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 226)
        };
        painter.rect_filled(hud_rect, 6.0_f32, hud_bg);
        painter.rect_stroke(
            hud_rect,
            6.0_f32,
            Stroke::new(0.75_f32, p.border.gamma_multiply(0.92_f32)),
            egui::StrokeKind::Inside,
        );
        let hud_inner = hud_rect.shrink2(egui::vec2(4.0_f32, 2.0_f32));
        let mut hud_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("plot-hud-pill")
                .max_rect(hud_inner)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        hud_ui.set_clip_rect(hud_rect.intersect(ui.clip_rect()));
        hud_ui.spacing_mut().interact_size.y = 20.0_f32;
        hud_ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 1.0_f32);
        hud_ui.spacing_mut().item_spacing.x = 3.0_f32;

        let fit_fg = if transformed { p.ink(p.accent) } else { p.muted };
        if hud_ui
            .add(
                egui::Button::new(RichText::new(&fit_label).size(11.5_f32).color(fit_fg))
                    .small()
                    .frame_when_inactive(false)
                    .corner_radius(4),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Reset pan and zoom to fit all data (or double-click plot)")
            .clicked()
        {
            state.reset_view();
        }
        let div_x = hud_ui.cursor().min.x + 1.0_f32;
        hud_ui.painter().line_segment(
            [
                egui::pos2(div_x, hud_rect.top() + 5.0_f32),
                egui::pos2(div_x, hud_rect.bottom() - 5.0_f32),
            ],
            Stroke::new(0.75_f32, p.hairline),
        );
        hud_ui.add_space(3.0_f32);

        let log_active = state.log_y;
        let log_fill = if log_active {
            p.selection
        } else {
            Color32::TRANSPARENT
        };
        let log_fg = if log_active {
            p.ink_on(p.accent, log_fill)
        } else {
            p.muted
        };
        if hud_ui
            .add(
                egui::Button::new(RichText::new("Log Y").size(11.5_f32).color(log_fg))
                    .small()
                    .fill(log_fill)
                    .frame_when_inactive(log_active)
                    .corner_radius(4),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(
                "Toggle base-10 logarithmic vertical scale (positive values only)",
            )
            .clicked()
        {
            state.log_y = !state.log_y;
            state.reset_view();
        }
    }
    let missing: usize = series
        .iter()
        .map(|(_, v)| v.iter().filter(|p| p.is_none()).count())
        .sum();
    if missing > 0 || non_positive_y > 0 {
        ui.add_space(4.0_f32);
        let mut notes = Vec::new();
        if missing > 0 {
            notes.push(if missing == 1 {
                "1 missing or nonnumeric value is shown as a gap.".to_owned()
            } else {
                format!(
                    "{} missing or nonnumeric values are shown as gaps.",
                    format_count(missing)
                )
            });
        }
        if non_positive_y > 0 {
            notes.push(format!(
                "{} non-positive Y {} omitted in Log Y scale.",
                format_count(non_positive_y),
                if non_positive_y == 1 { "value" } else { "values" }
            ));
        }
        notes.push("Points follow file order.".to_owned());
        ui.add(
            egui::Label::new(
                RichText::new(notes.join(" "))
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
