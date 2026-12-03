//! Inspect SQLite tables and views through a read-only connection, with schema DDL and bounded pages.
use super::{data_view, design, document, input, native_preview::Cancellation, theme, Source};
use data_view::RichCell;
use eframe::egui::{self, Align, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use std::{
    fs::File,
    io::Seek,
    path::{Path, PathBuf},
    sync::Arc,
};

const ROWS: usize = 150;
const BLOB_PREVIEW_CAP: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectKind {
    Table,
    View,
}

impl ObjectKind {
    fn badge(self) -> &'static str {
        match self {
            Self::Table => "TABLE",
            Self::View => "VIEW",
        }
    }
}

#[derive(Clone)]
struct ColumnInfo {
    cid: i64,
    name: String,
    col_type: String,
    not_null: bool,
    default_value: Option<String>,
    pk: i64,
}

#[derive(Clone)]
struct ExtraDdl {
    name: String,
    kind: String,
    sql: String,
}

#[derive(Clone)]
struct DbObject {
    name: String,
    kind: ObjectKind,
    ddl: String,
    row_count: Option<u64>,
    columns: Vec<ColumnInfo>,
    extras: Vec<ExtraDdl>,
}

pub(super) struct Database {
    id: u64,
    path: PathBuf,
    _staging: Option<tempfile::TempDir>,
    objects: Vec<DbObject>,
}

pub(super) struct Page {
    pub db: Arc<Database>,
    table: usize,
    index: usize,
    rows: Vec<Vec<String>>,
    rich_rows: Vec<Vec<RichCell>>,
    more: bool,
    query_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ViewMode {
    #[default]
    Data,
    Schema,
}

#[derive(Clone, Default)]
struct SqliteUiState {
    sidebar_open: Option<bool>,
    mode: ViewMode,
    sidebar_filter: String,
}

fn path_id(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

fn connect(path: &Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(|e| e.to_string())?;
    Ok(db)
}

fn value_ref_to_opt_string(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(n) => Some(n.to_string()),
        ValueRef::Real(n) => Some(n.to_string()),
        ValueRef::Text(b) => Some(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Some(format!("X'{}'", hex::encode(&b[..b.len().min(32)]))),
    }
}

fn load_columns(connection: &Connection, escaped_name: &str) -> Vec<ColumnInfo> {
    let sql = format!("PRAGMA table_info(\"{escaped_name}\")");
    let Ok(mut stmt) = connection.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(mut rows) = stmt.query([]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let cid = row.get::<_, i64>(0).unwrap_or(out.len() as i64);
        let name = row.get::<_, String>(1).unwrap_or_default();
        let col_type = row.get::<_, String>(2).unwrap_or_default();
        let not_null = row.get::<_, i64>(3).unwrap_or(0) != 0;
        let default_value = row.get_ref(4).ok().and_then(value_ref_to_opt_string);
        let pk = row.get::<_, i64>(5).unwrap_or(0);
        out.push(ColumnInfo {
            cid,
            name,
            col_type,
            not_null,
            default_value,
            pk,
        });
    }
    out
}

fn load_extras(connection: &Connection, obj_name: &str) -> Vec<ExtraDdl> {
    let Ok(mut stmt) = connection.prepare(
        "SELECT name, type, COALESCE(sql, '') \
         FROM sqlite_master \
         WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL \
         ORDER BY type, name",
    ) else {
        return Vec::new();
    };
    let Ok(mapped) = stmt.query_map([obj_name], |row| {
        Ok(ExtraDdl {
            name: row.get(0)?,
            kind: row.get(1)?,
            sql: row.get(2)?,
        })
    }) else {
        return Vec::new();
    };
    mapped.filter_map(Result::ok).collect()
}

fn format_count_u64(n: u64) -> String {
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

fn paint_object_icon(painter: &egui::Painter, rect: Rect, kind: ObjectKind, color: Color32) {
    let at = |x: f32, y: f32| {
        Pos2::new(
            rect.left() + x * rect.width(),
            rect.top() + y * rect.height(),
        )
    };
    let stroke = Stroke::new(1.25_f32, color);
    match kind {
        ObjectKind::Table => {
            painter.rect_stroke(
                Rect::from_min_max(at(0.10, 0.14), at(0.90, 0.86)),
                2,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([at(0.10, 0.38), at(0.90, 0.38)], stroke);
            painter.line_segment([at(0.10, 0.62), at(0.90, 0.62)], stroke);
            painter.line_segment([at(0.45, 0.38), at(0.45, 0.86)], stroke);
        }
        ObjectKind::View => {
            // Crisp eye / lens contour representing a SQL VIEW
            let top_arc: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0_f32;
                    let x = 0.08_f32 + 0.84_f32 * t;
                    let dy = (t * std::f32::consts::PI).sin() * 0.28_f32;
                    at(x, 0.50_f32 - dy)
                })
                .collect();
            let bot_arc: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0_f32;
                    let x = 0.08_f32 + 0.84_f32 * t;
                    let dy = (t * std::f32::consts::PI).sin() * 0.28_f32;
                    at(x, 0.50_f32 + dy)
                })
                .collect();
            painter.add(egui::Shape::line(top_arc, stroke));
            painter.add(egui::Shape::line(bot_arc, stroke));
            painter.circle_filled(at(0.50, 0.50), rect.width() * 0.13_f32, color);
        }
    }
}

fn mini_pill(ui: &mut Ui, text: &str, fill: Color32, stroke: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, stroke))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.0_f32)
                        .color(fg),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

impl Page {
    pub fn open(source: &Source, file: &mut File, cancel: &Cancellation) -> Result<Self, String> {
        let (path, staging) = if let Source::File(path) = source {
            (path.clone(), None)
        } else {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let path = dir.path().join("snapshot.sqlite");
            file.rewind().map_err(|e| e.to_string())?;
            input::copy(
                file,
                &mut File::create(&path).map_err(|e| e.to_string())?,
                cancel,
            )?;
            (path, Some(dir))
        };
        let connection = connect(&path)?;
        let mut query = connection
            .prepare(
                "SELECT name, type, COALESCE(sql, '') \
                 FROM sqlite_master \
                 WHERE type IN ('table', 'view') AND name NOT GLOB 'sqlite_*' \
                 ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END, name",
            )
            .map_err(|e| e.to_string())?;
        let raw_entries: Vec<(String, String, String)> = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .and_then(|items| items.collect())
            .map_err(|e| e.to_string())?;
        drop(query);

        let mut objects = Vec::with_capacity(raw_entries.len());
        for (name, obj_type, ddl) in raw_entries {
            if cancel.is_cancelled() {
                return Err("Cancelled.".into());
            }
            let kind = if obj_type.eq_ignore_ascii_case("view") {
                ObjectKind::View
            } else {
                ObjectKind::Table
            };
            let escaped = name.replace('"', "\"\"");
            let row_count = connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM main.\"{escaped}\""),
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .ok()
                .and_then(|n| u64::try_from(n).ok());
            let columns = load_columns(&connection, &escaped);
            let extras = load_extras(&connection, &name);
            objects.push(DbObject {
                name,
                kind,
                ddl,
                row_count,
                columns,
                extras,
            });
        }

        let id = path_id(&path);
        Self::read(
            Arc::new(Database {
                id,
                path,
                _staging: staging,
                objects,
            }),
            0,
            0,
        )
    }

    pub fn read(db: Arc<Database>, table: usize, index: usize) -> Result<Self, String> {
        let mut rows = Vec::new();
        let mut rich_rows = Vec::new();
        let mut more = false;
        let mut query_error = None;
        if let Some(obj) = db.objects.get(table) {
            let connection = connect(&db.path)?;
            let escaped = obj.name.replace('"', "\"\"");
            match connection.prepare(&format!(
                "SELECT * FROM main.\"{escaped}\" LIMIT ? OFFSET ?"
            )) {
                Ok(mut query) => {
                    let header_names: Vec<String> = query
                        .column_names()
                        .into_iter()
                        .map(str::to_owned)
                        .collect();
                    let columns = query.column_count();
                    rows.push(header_names);
                    rich_rows.push(vec![RichCell::Plain; columns]);
                    match query.query([(ROWS + 1) as i64, (index * ROWS) as i64]) {
                        Ok(mut result) => {
                            while let Some(row) = result.next().map_err(|e| e.to_string())? {
                                if rows.len() > ROWS {
                                    more = true;
                                    break;
                                }
                                let mut values = Vec::with_capacity(columns);
                                let mut meta = Vec::with_capacity(columns);
                                for column in 0..columns {
                                    match row.get_ref(column).map_err(|e| e.to_string())? {
                                        ValueRef::Null => {
                                            values.push("NULL".into());
                                            meta.push(RichCell::SqlNull);
                                        }
                                        ValueRef::Integer(n) => {
                                            values.push(n.to_string());
                                            meta.push(RichCell::Plain);
                                        }
                                        ValueRef::Real(n) => {
                                            values.push(n.to_string());
                                            meta.push(RichCell::Plain);
                                        }
                                        ValueRef::Text(bytes) => {
                                            values.push(
                                                String::from_utf8_lossy(bytes).into_owned(),
                                            );
                                            meta.push(RichCell::Plain);
                                        }
                                        ValueRef::Blob(bytes) => {
                                            values.push(format!(
                                                "BLOB · {}",
                                                data_view::format_byte_size(bytes.len())
                                            ));
                                            meta.push(RichCell::SqlBlob {
                                                total_bytes: bytes.len(),
                                                preview: bytes[..bytes.len().min(BLOB_PREVIEW_CAP)]
                                                    .to_vec(),
                                            });
                                        }
                                    }
                                }
                                rows.push(values);
                                rich_rows.push(meta);
                            }
                        }
                        Err(e) => {
                            query_error = Some(e.to_string());
                        }
                    }
                }
                Err(e) => {
                    query_error = Some(e.to_string());
                }
            };
        }
        Ok(Self {
            db,
            table,
            index,
            rows,
            rich_rows,
            more,
            query_error,
        })
    }

    pub fn ui(&self, ui: &mut Ui, table_view: &mut data_view::TableView) -> Option<(usize, usize)> {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        if self.db.objects.is_empty() {
            let plate = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Empty SQLite database")
                                .size(theme::BODY_TEXT)
                                .strong()
                                .color(p.text),
                        );
                        ui.label(
                            RichText::new("This database contains no user tables or views.")
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        );
                    });
                });
            design::specimen_card_chrome(ui.painter(), plate.response.rect, 6.0_f32, None, p, dark);
            return None;
        }

        let state_id = ui.id().with(("sqlite-ui-state", self.db.id));
        let mut state = ui
            .data(|d| d.get_temp::<SqliteUiState>(state_id))
            .unwrap_or_default();
        let avail_w = ui.available_width().max(1.0_f32);
        let sidebar_open = state.sidebar_open.unwrap_or(avail_w >= 540.0_f32);

        let mut next_table = self.table.min(self.db.objects.len() - 1);
        let mut next_index = self.index;
        let active_obj = &self.db.objects[next_table];

        let table_count = self
            .db
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Table)
            .count();
        let view_count = self.db.objects.len().saturating_sub(table_count);

        let narrow_drawer = sidebar_open && avail_w < 400.0_f32;
        if narrow_drawer {
            let drawer = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    ui.horizontal_wrapped(|ui| {
                        for (i, obj) in self.db.objects.iter().enumerate() {
                            let selected = i == self.table;
                            let suffix = obj
                                .row_count
                                .map(|n| format!(" ({})", format_count_u64(n)))
                                .unwrap_or_default();
                            if ui
                                .selectable_label(selected, format!("{}{suffix}", obj.name))
                                .clicked()
                            {
                                next_table = i;
                            }
                        }
                    });
                });
            design::specimen_card_chrome(ui.painter(), drawer.response.rect, 6.0_f32, None, p, dark);
            ui.add_space(6.0_f32);
        }

        let sidebar_w = if sidebar_open && avail_w >= 400.0_f32 {
            (avail_w * 0.27_f32).clamp(172.0_f32, 236.0_f32)
        } else {
            0.0_f32
        };
        let avail_h = ui.available_height().max(240.0_f32);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0_f32;
            if sidebar_w > 0.0_f32 {
                ui.allocate_ui_with_layout(
                    egui::vec2(sidebar_w, avail_h),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        let sb_frame = egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(8, 8))
                            .show(ui, |ui| {
                                ui.set_width((sidebar_w - 18.0_f32).max(120.0_f32));
                                ui.set_min_height((avail_h - 18.0_f32).max(160.0_f32));
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Objects")
                                            .size(theme::SMALL_TEXT)
                                            .strong()
                                            .color(p.text),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let summary = if view_count > 0 {
                                                format!("{table_count}T · {view_count}V")
                                            } else {
                                                format!("{table_count}")
                                            };
                                            mini_pill(ui, &summary, p.plinth, p.hairline, p.muted);
                                        },
                                    );
                                });
                                if self.db.objects.len() > 8 {
                                    ui.add_space(4.0_f32);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.sidebar_filter)
                                            .hint_text("Filter tables & views…")
                                            .desired_width(ui.available_width().max(80.0_f32)),
                                    );
                                }
                                ui.add_space(4.0_f32);
                                ui.separator();
                                ui.add_space(2.0_f32);
                                let q = state.sidebar_filter.trim().to_lowercase();
                                egui::ScrollArea::vertical()
                                    .id_salt(("sqlite-sidebar-list", self.db.id))
                                    .max_height((avail_h - 80.0_f32).max(120.0_f32))
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                                        let mut shown = 0_usize;
                                        for (i, obj) in self.db.objects.iter().enumerate() {
                                            if !q.is_empty()
                                                && !obj.name.to_lowercase().contains(&q)
                                            {
                                                continue;
                                            }
                                            shown += 1;
                                            let selected = i == self.table;
                                            let row_w = ui.available_width().max(80.0_f32);
                                            let row_h = 28.0_f32;
                                            let (row_rect, resp) = ui.allocate_exact_size(
                                                egui::vec2(row_w, row_h),
                                                egui::Sense::click(),
                                            );
                                            let resp = resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if selected {
                                                let fill = p.panel.lerp_to_gamma(p.selection, 0.56_f32);
                                                ui.painter().rect_filled(row_rect, 4, fill);
                                                let rail_color = match obj.kind {
                                                    ObjectKind::Table => p.accent,
                                                    ObjectKind::View => p.ink(theme::BLUE),
                                                };
                                                ui.painter().rect_filled(
                                                    Rect::from_min_size(
                                                        row_rect.left_top() + egui::vec2(0.0, 3.0),
                                                        egui::vec2(2.5_f32, row_h - 6.0_f32),
                                                    ),
                                                    1,
                                                    rail_color,
                                                );
                                            } else if resp.hovered() {
                                                ui.painter().rect_filled(
                                                    row_rect,
                                                    4,
                                                    p.hover.gamma_multiply(0.65_f32),
                                                );
                                            }
                                            let icon_rect = Rect::from_min_size(
                                                Pos2::new(
                                                    row_rect.left() + 7.0_f32,
                                                    row_rect.center().y - 6.5_f32,
                                                ),
                                                egui::vec2(13.0_f32, 13.0_f32),
                                            );
                                            let icon_col = if selected {
                                                match obj.kind {
                                                    ObjectKind::Table => p.ink(p.accent),
                                                    ObjectKind::View => p.ink(theme::BLUE),
                                                }
                                            } else {
                                                p.muted
                                            };
                                            paint_object_icon(
                                                ui.painter(),
                                                icon_rect,
                                                obj.kind,
                                                icon_col,
                                            );

                                            // Right-aligned exact row count pill
                                            let count_str = obj
                                                .row_count
                                                .map(format_count_u64)
                                                .unwrap_or_else(|| "—".to_owned());
                                            let count_galley = ui.painter().layout_no_wrap(
                                                count_str.clone(),
                                                FontId::monospace(10.5_f32),
                                                if selected { p.text } else { p.muted },
                                            );
                                            let pill_w = count_galley.size().x + 10.0_f32;
                                            let pill_h = 17.0_f32;
                                            let pill_rect = Rect::from_min_size(
                                                Pos2::new(
                                                    row_rect.right() - pill_w - 5.0_f32,
                                                    row_rect.center().y - pill_h * 0.5_f32,
                                                ),
                                                egui::vec2(pill_w, pill_h),
                                            );
                                            ui.painter().rect_filled(pill_rect, 4, p.plinth);
                                            ui.painter().rect_stroke(
                                                pill_rect,
                                                4,
                                                Stroke::new(0.75_f32, p.hairline),
                                                egui::StrokeKind::Inside,
                                            );
                                            ui.painter().galley(
                                                Pos2::new(
                                                    pill_rect.left() + 5.0_f32,
                                                    pill_rect.center().y
                                                        - count_galley.size().y * 0.5_f32,
                                                ),
                                                count_galley,
                                                if selected { p.text } else { p.muted },
                                            );

                                            // Truncated object name between icon and count pill
                                            let name_left = icon_rect.right() + 6.0_f32;
                                            let name_max_w =
                                                (pill_rect.left() - name_left - 5.0_f32).max(16.0_f32);
                                            let name_fg = if selected { p.text } else { p.text.gamma_multiply(0.92_f32) };
                                            let mut job = egui::text::LayoutJob::simple_singleline(
                                                obj.name.clone(),
                                                FontId::proportional(theme::SMALL_TEXT),
                                                name_fg,
                                            );
                                            job.wrap.max_width = name_max_w;
                                            job.wrap.max_rows = 1;
                                            let name_galley = ui.painter().layout_job(job);
                                            ui.painter().galley(
                                                Pos2::new(
                                                    name_left,
                                                    row_rect.center().y
                                                        - name_galley.size().y * 0.5_f32,
                                                ),
                                                name_galley,
                                                name_fg,
                                            );

                                            let tip = match obj.row_count {
                                                Some(n) => format!(
                                                    "{} · {}\n{} rows · {} columns",
                                                    obj.kind.badge(),
                                                    obj.name,
                                                    format_count_u64(n),
                                                    obj.columns.len()
                                                ),
                                                None => format!(
                                                    "{} · {}\n{} columns",
                                                    obj.kind.badge(),
                                                    obj.name,
                                                    obj.columns.len()
                                                ),
                                            };
                                            if resp.on_hover_text(tip).clicked() {
                                                next_table = i;
                                            }
                                        }
                                        if shown == 0 {
                                            ui.label(
                                                RichText::new("No matching tables or views.")
                                                    .size(theme::SMALL_TEXT)
                                                    .color(p.muted),
                                            );
                                        }
                                    });
                            });
                        design::specimen_card_chrome(
                            ui.painter(),
                            sb_frame.response.rect,
                            6.0_f32,
                            None,
                            p,
                            dark,
                        );
                    },
                );
            }

            // Main content area (unified single header bar + Data OR Schema DDL)
            let main_w = if sidebar_w > 0.0_f32 {
                (avail_w - sidebar_w - 8.0_f32).max(200.0_f32)
            } else {
                avail_w
            };
            ui.allocate_ui_with_layout(
                egui::vec2(main_w, avail_h),
                egui::Layout::top_down(Align::Min),
                |ui| {
                    let hdr = egui::Frame::new()
                        .fill(p.header)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            ui.horizontal_wrapped(|ui| {
                                let toggle_text = if sidebar_open { "◧ Hide" } else { "◧ Objects" };
                                if ui
                                    .small_button(toggle_text)
                                    .on_hover_text("Toggle tables & views sidebar")
                                    .clicked()
                                {
                                    state.sidebar_open = Some(!sidebar_open);
                                }
                                let (badge_tint, badge_fill) = match active_obj.kind {
                                    ObjectKind::Table => (
                                        p.accent,
                                        p.accent.gamma_multiply(if dark { 0.16 } else { 0.12 }),
                                    ),
                                    ObjectKind::View => (
                                        theme::BLUE,
                                        theme::BLUE.gamma_multiply(if dark { 0.18 } else { 0.11 }),
                                    ),
                                };
                                mini_pill(
                                    ui,
                                    active_obj.kind.badge(),
                                    badge_fill,
                                    badge_tint.gamma_multiply(0.45_f32),
                                    p.ink_on(badge_tint, badge_fill),
                                );
                                ui.label(
                                    RichText::new(&active_obj.name)
                                        .size(theme::SMALL_TEXT)
                                        .strong()
                                        .color(p.text),
                                );
                                if let Some(total) = active_obj.row_count {
                                    mini_pill(
                                        ui,
                                        &format!(
                                            "{} {}",
                                            format_count_u64(total),
                                            if total == 1 { "row" } else { "rows" }
                                        ),
                                        p.plinth,
                                        p.hairline,
                                        p.muted,
                                    );
                                }
                                ui.separator();
                                ui.selectable_value(&mut state.mode, ViewMode::Data, "Data");
                                ui.selectable_value(
                                    &mut state.mode,
                                    ViewMode::Schema,
                                    "Schema (DDL)",
                                );

                                if state.mode == ViewMode::Data {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(
                                                    self.more,
                                                    egui::Button::new(
                                                        RichText::new("Next →")
                                                            .size(theme::SMALL_TEXT),
                                                    )
                                                    .small(),
                                                )
                                                .clicked()
                                            {
                                                next_index += 1;
                                            }
                                            if self.rows.len() > 1 {
                                                let start_row = self.index * ROWS + 1;
                                                let end_row = self.index * ROWS + self.rows.len() - 1;
                                                let range_text = if let Some(total) =
                                                    active_obj.row_count
                                                {
                                                    format!(
                                                        "{}–{} / {}",
                                                        format_count_u64(start_row as u64),
                                                        format_count_u64(end_row as u64),
                                                        format_count_u64(total)
                                                    )
                                                } else {
                                                    format!(
                                                        "{}–{}",
                                                        format_count_u64(start_row as u64),
                                                        format_count_u64(end_row as u64)
                                                    )
                                                };
                                                mini_pill(
                                                    ui,
                                                    &range_text,
                                                    p.plinth,
                                                    p.hairline,
                                                    p.muted,
                                                );
                                            }
                                            if ui
                                                .add_enabled(
                                                    next_index > 0,
                                                    egui::Button::new(
                                                        RichText::new("← Prev")
                                                            .size(theme::SMALL_TEXT),
                                                    )
                                                    .small(),
                                                )
                                                .clicked()
                                            {
                                                next_index -= 1;
                                            }
                                        },
                                    );
                                }
                            });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        hdr.response.rect,
                        6.0_f32,
                        None,
                        p,
                        dark,
                    );
                    ui.add_space(6.0_f32);

                    match state.mode {
                        ViewMode::Data => {
                            if let Some(err) = &self.query_error {
                                let err_card = egui::Frame::new()
                                    .fill(p.panel)
                                    .stroke(Stroke::new(1.0_f32, p.accent.gamma_multiply(0.5_f32)))
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin::same(14))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width().max(1.0_f32));
                                        ui.label(
                                            RichText::new("Could not query rows from this object")
                                                .size(theme::BODY_TEXT)
                                                .strong()
                                                .color(p.ink(p.accent)),
                                        );
                                        ui.add_space(4.0_f32);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(err)
                                                    .monospace()
                                                    .size(theme::SMALL_TEXT)
                                                    .color(p.muted),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                        ui.add_space(6.0_f32);
                                        if ui.small_button("Inspect Schema (DDL)").clicked() {
                                            state.mode = ViewMode::Schema;
                                        }
                                    });
                                design::specimen_card_chrome(
                                    ui.painter(),
                                    err_card.response.rect,
                                    6.0_f32,
                                    Some(p.accent),
                                    p,
                                    dark,
                                );
                            } else {
                                table_view.ui_rich(ui, &self.rows, &self.rich_rows, false);
                            }
                        }
                        ViewMode::Schema => {
                            render_schema_ddl(ui, active_obj, p, dark);
                        }
                    }
                },
            );
        });

        ui.data_mut(|d| d.insert_temp(state_id, state));

        if next_table != self.table {
            Some((next_table, 0))
        } else if next_index != self.index {
            Some((next_table, next_index))
        } else {
            None
        }
    }
}

fn render_schema_ddl(ui: &mut Ui, obj: &DbObject, p: theme::Palette, dark: bool) {
    egui::ScrollArea::vertical()
        .id_salt(("sqlite-schema-ddl", &obj.name))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Primary CREATE TABLE / CREATE VIEW DDL card
            let ddl_text = if obj.ddl.trim().is_empty() {
                format!("-- No DDL stored in sqlite_master for \"{}\".", obj.name)
            } else {
                let trimmed = obj.ddl.trim();
                if trimmed.ends_with(';') {
                    trimmed.to_owned()
                } else {
                    format!("{trimmed};")
                }
            };
            let ddl_card = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{} Definition (DDL)", obj.kind.badge()))
                                .size(theme::SMALL_TEXT)
                                .strong()
                                .color(p.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button("Copy DDL")
                                .on_hover_text("Copy SQL definition to clipboard")
                                .clicked()
                            {
                                ui.ctx().copy_text(ddl_text.clone());
                            }
                        });
                    });
                    ui.add_space(6.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(1.0_f32, p.hairline))
                        .corner_radius(5)
                        .inner_margin(0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0_f32));
                            document::code_view(ui, &ddl_text, "sql", true, 1);
                        });
                });
            design::specimen_card_chrome(
                ui.painter(),
                ddl_card.response.rect,
                6.0_f32,
                Some(if obj.kind == ObjectKind::Table {
                    p.accent
                } else {
                    theme::BLUE
                }),
                p,
                dark,
            );

            // Column metadata table from PRAGMA table_info
            if !obj.columns.is_empty() {
                ui.add_space(8.0_f32);
                let col_card = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Columns")
                                    .size(theme::SMALL_TEXT)
                                    .strong()
                                    .color(p.text),
                            );
                            mini_pill(
                                ui,
                                &format!("{}", obj.columns.len()),
                                p.plinth,
                                p.hairline,
                                p.muted,
                            );
                        });
                        ui.add_space(6.0_f32);
                        egui::Grid::new(("sqlite-col-grid", &obj.name))
                            .num_columns(5)
                            .striped(true)
                            .spacing([14.0_f32, 5.0_f32])
                            .show(ui, |ui| {
                                for heading in ["#", "Column", "Type", "Flags", "Default"] {
                                    ui.label(
                                        RichText::new(heading)
                                            .size(11.5_f32)
                                            .strong()
                                            .color(p.muted),
                                    );
                                }
                                ui.end_row();
                                for col in &obj.columns {
                                    ui.label(
                                        RichText::new(col.cid.to_string())
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    );
                                    ui.label(
                                        RichText::new(&col.name)
                                            .monospace()
                                            .size(theme::SMALL_TEXT)
                                            .color(p.text),
                                    );
                                    let typ = if col.col_type.is_empty() {
                                        "ANY"
                                    } else {
                                        col.col_type.as_str()
                                    };
                                    ui.label(
                                        RichText::new(typ)
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.ink(theme::BLUE)),
                                    );
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                                        if col.pk > 0 {
                                            let fill = p.accent.gamma_multiply(0.15_f32);
                                            mini_pill(
                                                ui,
                                                "PK",
                                                fill,
                                                p.accent.gamma_multiply(0.45_f32),
                                                p.ink_on(p.accent, fill),
                                            );
                                        }
                                        if col.not_null {
                                            mini_pill(
                                                ui,
                                                "NOT NULL",
                                                p.plinth,
                                                p.hairline,
                                                p.ink(p.amber),
                                            );
                                        }
                                        if col.pk == 0 && !col.not_null {
                                            ui.label(
                                                RichText::new("nullable")
                                                    .size(11.5_f32)
                                                    .italics()
                                                    .color(p.muted),
                                            );
                                        }
                                    });
                                    if let Some(dflt) = &col.default_value {
                                        ui.label(
                                            RichText::new(dflt)
                                                .monospace()
                                                .size(11.5_f32)
                                                .color(p.ink(theme::GREEN)),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new("—")
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    col_card.response.rect,
                    6.0_f32,
                    None,
                    p,
                    dark,
                );
            }

            // Associated Indexes & Triggers
            if !obj.extras.is_empty() {
                ui.add_space(8.0_f32);
                let idx_card = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0_f32));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Indexes & Triggers")
                                    .size(theme::SMALL_TEXT)
                                    .strong()
                                    .color(p.text),
                            );
                            mini_pill(
                                ui,
                                &format!("{}", obj.extras.len()),
                                p.plinth,
                                p.hairline,
                                p.muted,
                            );
                        });
                        for extra in &obj.extras {
                            ui.add_space(6.0_f32);
                            let sql_full = {
                                let t = extra.sql.trim();
                                if t.ends_with(';') {
                                    t.to_owned()
                                } else {
                                    format!("{t};")
                                }
                            };
                            ui.horizontal_wrapped(|ui| {
                                mini_pill(
                                    ui,
                                    &extra.kind.to_ascii_uppercase(),
                                    p.plinth,
                                    p.hairline,
                                    p.ink(p.amber),
                                );
                                ui.label(
                                    RichText::new(&extra.name)
                                        .monospace()
                                        .size(theme::SMALL_TEXT)
                                        .strong()
                                        .color(p.text),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if ui.small_button("Copy").clicked() {
                                            ui.ctx().copy_text(sql_full.clone());
                                        }
                                    },
                                );
                            });
                            ui.add_space(3.0_f32);
                            egui::Frame::new()
                                .fill(p.field)
                                .stroke(Stroke::new(1.0_f32, p.hairline))
                                .corner_radius(5)
                                .inner_margin(0)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width().max(1.0_f32));
                                    document::code_view(ui, &sql_full, "sql", true, 1);
                                });
                        }
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    idx_card.response.rect,
                    6.0_f32,
                    None,
                    p,
                    dark,
                );
            }
        });
}
