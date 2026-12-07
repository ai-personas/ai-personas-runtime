use super::{input, theme};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Ui};
use std::{fmt::Write, fs::File, sync::Arc};

const PAGE_BYTES: u64 = 4096;
const WINDOW_4K: usize = 4096;
const WINDOW_16K: usize = 16 * 1024;
const MAX_SEARCH_MATCHES: usize = 4096;

#[derive(Clone)]
struct ByteUiState {
    file_key: (u64, u64, u64),
    window_16k: bool,
    selected: Option<u64>,
    pending_target: Option<u64>,
    scroll_to_row: Option<usize>,
    goto_input: String,
    goto_error: Option<String>,
    search_query: String,
    search_hex: bool,
    match_index: usize,
}

impl ByteUiState {
    fn new(file_key: (u64, u64, u64)) -> Self {
        Self {
            file_key,
            window_16k: false,
            selected: Some(0),
            pending_target: None,
            scroll_to_row: None,
            goto_input: String::new(),
            goto_error: None,
            search_query: String::new(),
            search_hex: false,
            match_index: 0,
        }
    }
}

pub(super) struct Page {
    pub file: Arc<File>,
    pub prefer_text: bool,
    pub length: u64,
    file_key: (u64, u64, u64),
    index: u64,
    bytes: Vec<u8>,
    len_4k: usize,
    len_16k: usize,
    text_4k: String,
    text_16k: String,
}

fn parse_offset(input: &str) -> Option<u64> {
    let s = input.trim().trim_start_matches('+').replace('_', "");
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else if let Some(hex) = s.strip_suffix('h').or_else(|| s.strip_suffix('H')) {
        u64::from_str_radix(hex, 16).ok()
    } else if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<u64>().ok()
    } else if s.bytes().all(|b| b.is_ascii_hexdigit()) {
        u64::from_str_radix(&s, 16).ok()
    } else {
        None
    }
}

fn parse_hex_needle(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.replace([',', ':'], " ");
    let tokens: Vec<&str> = cleaned.split_ascii_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    for token in tokens {
        let hex = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token);
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if hex.len() == 1 {
            out.push(u8::from_str_radix(hex, 16).ok()?);
        } else if hex.len() % 2 == 0 {
            for pair in hex.as_bytes().chunks_exact(2) {
                let s = std::str::from_utf8(pair).ok()?;
                out.push(u8::from_str_radix(s, 16).ok()?);
            }
        } else {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn find_matches(slice: &[u8], query: &str, hex_mode: bool) -> (Vec<(usize, usize)>, bool) {
    if query.trim().is_empty() || slice.is_empty() {
        return (Vec::new(), true);
    }
    let mut hits = Vec::new();
    if hex_mode {
        let Some(needle) = parse_hex_needle(query) else {
            return (Vec::new(), false);
        };
        if !needle.is_empty() && needle.len() <= slice.len() {
            for (pos, win) in slice.windows(needle.len()).enumerate() {
                if win == needle.as_slice() {
                    hits.push((pos, needle.len()));
                    if hits.len() >= MAX_SEARCH_MATCHES {
                        break;
                    }
                }
            }
        }
        (hits, true)
    } else {
        let needle = query.as_bytes();
        if !needle.is_empty() && needle.len() <= slice.len() {
            for (pos, win) in slice.windows(needle.len()).enumerate() {
                if win.eq_ignore_ascii_case(needle) {
                    hits.push((pos, needle.len()));
                    if hits.len() >= MAX_SEARCH_MATCHES {
                        break;
                    }
                }
            }
        }
        (hits, true)
    }
}

fn format_f32_clean(val: f32) -> String {
    if val.is_nan() {
        "NaN".into()
    } else if val.is_infinite() {
        if val.is_sign_positive() {
            "+inf".into()
        } else {
            "-inf".into()
        }
    } else if val == 0.0_f32 {
        "0".into()
    } else if val.abs() >= 1e6_f32 || val.abs() < 1e-4_f32 {
        format!("{val:.4e}")
    } else {
        let s = format!("{val:.5}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn decode_utf8_preview(tail: &[u8]) -> (String, String) {
    let max_len = tail.len().min(4);
    for len in 1..=max_len {
        if let Ok(s) = std::str::from_utf8(&tail[..len]) {
            if let Some(ch) = s.chars().next() {
                let compact = match ch {
                    '\0' => "NUL".to_owned(),
                    '\t' => "TAB".to_owned(),
                    '\n' => "LF".to_owned(),
                    '\r' => "CR".to_owned(),
                    '\x1b' => "ESC".to_owned(),
                    '\x7f' => "DEL".to_owned(),
                    c if c.is_control() => format!("U+{:04X}", c as u32),
                    c => format!("'{c}'"),
                };
                let verbose = format!(
                    "{compact} (U+{:04X}, {} byte{})",
                    ch as u32,
                    len,
                    if len == 1 { "" } else { "s" }
                );
                return (compact, verbose);
            }
        }
    }
    ("—".to_owned(), "Not a valid UTF-8 sequence start".to_owned())
}

fn compact_tab(ui: &mut Ui, active: bool, label: &str, p: theme::Palette) -> egui::Response {
    let fill = if active {
        p.selection
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        p.ink_on(p.accent, fill)
    } else {
        p.muted
    };
    let mut rt = RichText::new(label).size(12.0_f32).color(fg);
    if active {
        rt = rt.strong();
    }
    ui.add(
        egui::Button::new(rt)
            .small()
            .fill(fill)
            .stroke(if active {
                Stroke::new(0.75_f32, fg.gamma_multiply(0.45_f32))
            } else {
                Stroke::NONE
            })
            .frame_when_inactive(active)
            .corner_radius(4),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn format_hex_dump(base_offset: u64, slice: &[u8]) -> String {
    let mut out = String::with_capacity(slice.len().saturating_mul(4));
    for (row, chunk) in slice.chunks(16).enumerate() {
        let _ = write!(
            out,
            "{:08X}  ",
            base_offset.saturating_add(row.saturating_mul(16) as u64)
        );
        for i in 0..16 {
            if i == 8 {
                out.push(' ');
            }
            if let Some(&b) = chunk.get(i) {
                let _ = write!(out, "{b:02X} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for &b in chunk {
            out.push(if b == b' ' || b.is_ascii_graphic() {
                b as char
            } else {
                '.'
            });
        }
        out.push_str("|\n");
    }
    out
}

fn format_ascii_dump(slice: &[u8]) -> String {
    slice
        .iter()
        .map(|&b| {
            if b == b'\n' || b == b'\r' || b == b'\t' || b == b' ' || b.is_ascii_graphic() {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}

impl Page {
    pub fn read(file: Arc<File>, index: u64) -> Result<Self, String> {
        let meta = file.metadata().map_err(|e| e.to_string())?;
        let length = meta.len();
        let file_key = ai_personas::platform::file_identity_key(&meta);
        let index = index.min(length.saturating_sub(1) / PAGE_BYTES);
        let offset = index.saturating_mul(PAGE_BYTES);
        let bytes = input::read_at(&file, offset, WINDOW_16K + 4)?;
        let len_4k = bytes.len().min(WINDOW_4K);
        let len_16k = bytes.len().min(WINDOW_16K);
        let head = input::read_at(&file, 0, 4)?;
        let bom = &head[..head.len().min(4)];
        let text_4k = page_text(&bytes, len_4k, index, bom);
        let text_16k = page_text(&bytes, len_16k, index, bom);
        Ok(Self {
            file,
            prefer_text: false,
            length,
            file_key,
            index,
            bytes,
            len_4k,
            len_16k,
            text_4k,
            text_16k,
        })
    }

    pub fn ui(&self, ui: &mut Ui, text: &mut bool) -> Option<u64> {
        let p = theme::palette(ui);

        let state_id = ui.id().with("byte-inspector-state");
        let mut state = ui
            .data(|d| d.get_temp::<ByteUiState>(state_id))
            .filter(|s| s.file_key == self.file_key)
            .unwrap_or_else(|| ByteUiState::new(self.file_key));

        let active_len = (if state.window_16k {
            self.len_16k
        } else {
            self.len_4k
        })
        .min(self.bytes.len());
        let slice = &self.bytes[..active_len];
        let base_offset = self.index.saturating_mul(PAGE_BYTES);
        let window_end = base_offset.saturating_add(slice.len() as u64);
        let step_pages: u64 = if state.window_16k { 4 } else { 1 };
        let window_bytes: u64 = step_pages.saturating_mul(PAGE_BYTES);
        let max_page_index = self.length.saturating_sub(1) / PAGE_BYTES;
        let total_windows = self.length.div_ceil(window_bytes).max(1);
        let current_window = (self.index / step_pages)
            .saturating_add(1)
            .min(total_windows);

        let mut requested_page: Option<u64> = None;

        // Apply any deferred cross-page "Go to" target once its page arrives.
        if let Some(target) = state.pending_target {
            if target >= base_offset && target < window_end {
                state.pending_target = None;
                state.selected = Some(target);
                if let Some(local) = target
                    .checked_sub(base_offset)
                    .and_then(|d| usize::try_from(d).ok())
                {
                    state.scroll_to_row = Some(local / 16);
                }
            }
        }

        // Ensure selected byte defaults inside the active window when none is in range.
        if !slice.is_empty() {
            let in_window = state
                .selected
                .is_some_and(|off| off >= base_offset && off < window_end);
            if !in_window {
                state.selected = Some(base_offset);
            }
        } else {
            state.selected = None;
        }

        // Compute search matches inside the active window.
        let (matches, search_valid) = find_matches(slice, &state.search_query, state.search_hex);
        if !matches.is_empty() && state.match_index >= matches.len() {
            state.match_index = 0;
        }

        // Single slim 28px frameless hairline bar:
        // [Hex | Text] · [4K | 16K] · [◀ N/M ▶] · [0x… offset] · [Find… Hex/ASCII] · [Copy ▾]
        let avail_bar_w = ui.available_width().max(1.0_f32);
        let bar_resp = ui.scope(|ui| {
            ui.set_width(avail_bar_w);
            ui.spacing_mut().interact_size.y = 22.0_f32;
            ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 2.0_f32);
            ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 3.0_f32);

            let render_copy_menu = |ui: &mut Ui, selected: Option<u64>| {
                ui.menu_button(RichText::new("Copy ▾").size(12.0_f32).color(p.text), |ui| {
                    if ui
                        .button("Copy Hex dump")
                        .on_hover_text("Copy formatted hex dump of the current window")
                        .clicked()
                    {
                        ui.ctx().copy_text(format_hex_dump(base_offset, slice));
                        ui.close();
                    }
                    if ui
                        .button("Copy ASCII text")
                        .on_hover_text("Copy printable ASCII text of the current window")
                        .clicked()
                    {
                        ui.ctx().copy_text(format_ascii_dump(slice));
                        ui.close();
                    }
                    if let Some(sel) = selected {
                        ui.separator();
                        if ui
                            .button(format!("Copy offset (0x{sel:08X})"))
                            .clicked()
                        {
                            ui.ctx().copy_text(format!("0x{sel:08X}"));
                            ui.close();
                        }
                    }
                });
            };

            let render_left = |ui: &mut Ui,
                               text: &mut bool,
                               state: &mut ByteUiState,
                               requested_page: &mut Option<u64>| {
                if compact_tab(ui, !*text, "Hex", p).clicked() {
                    *text = false;
                }
                if compact_tab(ui, *text, "Text", p).clicked() {
                    *text = true;
                }

                ui.separator();

                for (label, is_16k) in [("4K", false), ("16K", true)] {
                    let active = state.window_16k == is_16k;
                    let fill = if active {
                        p.plinth
                    } else {
                        Color32::TRANSPARENT
                    };
                    let fg = if active {
                        p.ink_on(p.accent, fill)
                    } else {
                        p.muted
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(fg),
                            )
                            .small()
                            .fill(fill)
                            .stroke(if active {
                                Stroke::new(0.75_f32, p.hairline)
                            } else {
                                Stroke::NONE
                            })
                            .frame_when_inactive(active)
                            .corner_radius(4),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Bytes displayed per page window (4 KiB / 16 KiB)")
                        .clicked()
                    {
                        state.window_16k = is_16k;
                    }
                }

                ui.separator();

                // Page navigation: [◀ N/M ▶]
                let mut target_win = current_window;
                if ui
                    .add_enabled(
                        self.index > 0,
                        egui::Button::new(RichText::new("◀").size(11.0_f32)).small(),
                    )
                    .on_hover_text("Previous page")
                    .clicked()
                {
                    state.pending_target = None;
                    *requested_page = Some(self.index.saturating_sub(step_pages));
                }
                if ui
                    .add(egui::DragValue::new(&mut target_win).range(1..=total_windows))
                    .on_hover_text("Jump to page window")
                    .changed()
                {
                    let next_idx = target_win
                        .saturating_sub(1)
                        .saturating_mul(step_pages)
                        .min(max_page_index);
                    if next_idx != self.index {
                        state.pending_target = None;
                        *requested_page = Some(next_idx);
                    }
                }
                ui.label(
                    RichText::new(format!("/{total_windows}"))
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                );
                if ui
                    .add_enabled(
                        window_end < self.length,
                        egui::Button::new(RichText::new("▶").size(11.0_f32)).small(),
                    )
                    .on_hover_text("Next page")
                    .clicked()
                {
                    let next_idx = self.index.saturating_add(step_pages).min(max_page_index);
                    if next_idx != self.index {
                        state.pending_target = None;
                        *requested_page = Some(next_idx);
                    }
                }

                ui.separator();

                // Compact 88px offset input (Enter submits; no separate Go: label or Go button)
                let goto_edit = ui
                    .add(
                        egui::TextEdit::singleline(&mut state.goto_input)
                            .hint_text("0x… offset")
                            .font(FontId::monospace(11.5_f32))
                            .desired_width(88.0_f32),
                    )
                    .on_hover_text("Jump to offset (hex 0x… or decimal) and press Enter");
                if goto_edit.changed() {
                    state.goto_error = None;
                }
                if goto_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    match parse_offset(&state.goto_input) {
                        Some(off) if self.length > 0 => {
                            let clamped = off.min(self.length.saturating_sub(1));
                            state.goto_error = None;
                            let target_idx = (clamped / PAGE_BYTES).min(max_page_index);
                            if clamped >= base_offset && clamped < window_end {
                                state.pending_target = None;
                                state.selected = Some(clamped);
                                if let Some(local) = clamped
                                    .checked_sub(base_offset)
                                    .and_then(|d| usize::try_from(d).ok())
                                {
                                    state.scroll_to_row = Some(local / 16);
                                }
                            } else {
                                state.pending_target = Some(clamped);
                                *requested_page = Some(target_idx);
                            }
                        }
                        Some(_) => {
                            state.goto_error = Some("Empty file".into());
                        }
                        None if state.goto_input.trim().is_empty() => {
                            state.goto_error = None;
                        }
                        None => {
                            state.goto_error = Some("Invalid offset".into());
                        }
                    }
                }
                if let Some(err) = &state.goto_error {
                    ui.label(
                        RichText::new("!")
                            .monospace()
                            .strong()
                            .size(12.0_f32)
                            .color(p.ink(theme::ACCENT)),
                    )
                    .on_hover_text(err);
                }

                if !*text {
                    ui.separator();
                    let find_w = if avail_bar_w >= 820.0_f32 {
                        136.0_f32
                    } else {
                        108.0_f32
                    };
                    let find_edit = ui.add(
                        egui::TextEdit::singleline(&mut state.search_query)
                            .hint_text(if state.search_hex {
                                "Find hex…"
                            } else {
                                "Find…"
                            })
                            .font(FontId::monospace(11.5_f32))
                            .desired_width(find_w),
                    );
                    if !state.search_query.is_empty()
                        && ui
                            .add(
                                egui::Button::new(RichText::new("×").size(12.0_f32).color(p.muted))
                                    .small()
                                    .frame(false),
                            )
                            .on_hover_text("Clear search")
                            .clicked()
                    {
                        state.search_query.clear();
                        state.match_index = 0;
                    }
                    let mode_fill = if state.search_hex {
                        p.selection
                    } else {
                        p.plinth
                    };
                    let mode_fg = if state.search_hex {
                        p.ink_on(p.accent, mode_fill)
                    } else {
                        p.muted
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(if state.search_hex { "Hex" } else { "ASCII" })
                                    .monospace()
                                    .size(11.0_f32)
                                    .color(mode_fg),
                            )
                            .small()
                            .fill(mode_fill)
                            .stroke(Stroke::new(0.75_f32, p.hairline))
                            .corner_radius(4),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Switch search mode between ASCII text and Hex bytes")
                        .clicked()
                    {
                        state.search_hex = !state.search_hex;
                        state.match_index = 0;
                    }
                    if !state.search_query.trim().is_empty() {
                        if !search_valid {
                            ui.label(
                                RichText::new("!")
                                    .monospace()
                                    .strong()
                                    .size(11.5_f32)
                                    .color(p.ink(theme::ACCENT)),
                            )
                            .on_hover_text("Invalid hex byte pattern");
                        } else if matches.is_empty() {
                            ui.label(
                                RichText::new("0")
                                    .monospace()
                                    .size(11.0_f32)
                                    .color(p.muted),
                            )
                            .on_hover_text("0 matches in current window");
                        } else {
                            let enter_find = find_edit.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let prev_hit = ui
                                .add(egui::Button::new(RichText::new("◀").size(10.5_f32)).small())
                                .on_hover_text("Previous match")
                                .clicked();
                            let cap_note = if matches.len() >= MAX_SEARCH_MATCHES {
                                "+"
                            } else {
                                ""
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{}/{}{cap_note}",
                                    state.match_index.saturating_add(1),
                                    matches.len()
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.ink(p.amber)),
                            );
                            let next_hit = ui
                                .add(egui::Button::new(RichText::new("▶").size(10.5_f32)).small())
                                .on_hover_text("Next match (Enter)")
                                .clicked()
                                || enter_find;
                            if prev_hit {
                                state.match_index = state
                                    .match_index
                                    .checked_sub(1)
                                    .unwrap_or_else(|| matches.len().saturating_sub(1));
                            } else if next_hit {
                                state.match_index =
                                    state.match_index.saturating_add(1) % matches.len();
                            }
                            if prev_hit || next_hit || find_edit.changed() {
                                if let Some(&(pos, _)) = matches.get(state.match_index) {
                                    state.pending_target = None;
                                    state.selected =
                                        Some(base_offset.saturating_add(pos as u64));
                                    state.scroll_to_row = Some(pos / 16);
                                }
                            }
                        }
                    }
                }
            };

            let single_row_min_w = if *text {
                470.0_f32
            } else if !state.search_query.trim().is_empty() {
                720.0_f32
            } else {
                640.0_f32
            };
            if avail_bar_w >= single_row_min_w {
                let selected_snapshot = state.selected;
                egui::Sides::new()
                    .height(24.0_f32)
                    .spacing(6.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            render_left(ui, text, &mut state, &mut requested_page);
                        },
                        |ui| {
                            render_copy_menu(ui, selected_snapshot);
                        },
                    );
            } else {
                ui.horizontal_wrapped(|ui| {
                    render_left(ui, text, &mut state, &mut requested_page);
                    ui.separator();
                    render_copy_menu(ui, state.selected);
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

        // Keyboard arrow nudging in Hex mode when not typing in an input.
        if !*text && !slice.is_empty() && !ui.ctx().wants_keyboard_input() {
            if let Some(sel) = state.selected {
                let last_idx = slice.len().saturating_sub(1);
                let local = usize::try_from(sel.saturating_sub(base_offset))
                    .unwrap_or(last_idx)
                    .min(last_idx);
                let mut next_local: Option<usize> = None;
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                    next_local = Some(local.saturating_sub(1));
                } else if ui
                    .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
                {
                    next_local = Some(local.saturating_add(1).min(last_idx));
                } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
                {
                    next_local = Some(local.saturating_sub(16));
                } else if ui
                    .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
                {
                    next_local = Some(local.saturating_add(16).min(last_idx));
                }
                if let Some(nl) = next_local {
                    state.pending_target = None;
                    state.selected = Some(base_offset.saturating_add(nl as u64));
                    state.scroll_to_row = Some(nl / 16);
                }
            }
        }

        // Main content frame with integrated 24px single-line Data Inspector footer in Hex mode
        let show_inspector = !*text && !slice.is_empty();
        let footer_h = if show_inspector { 24.0_f32 } else { 0.0_f32 };
        let main_h = ui.available_height().clamp(160.0_f32, 1600.0_f32);
        let grid_h = (main_h - footer_h).max(110.0_f32);

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(0, 0))
            .show(ui, |ui| {
                let frame_w = ui.available_width().max(1.0_f32);
                ui.set_min_width(frame_w);
                ui.set_min_height(main_h);
                ui.set_max_height(main_h);
                ui.spacing_mut().item_spacing.y = 0.0_f32;
                if slice.is_empty() {
                    ui.add_space(16.0_f32);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0_f32);
                        ui.weak("Empty file");
                    });
                    return;
                }
                if *text {
                    let body = if state.window_16k {
                        &self.text_16k
                    } else {
                        &self.text_4k
                    };
                    egui::ScrollArea::both()
                        .id_salt(("bytes-text", self.index, state.window_16k))
                        .max_height(main_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::new().inner_margin(12).show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(body).monospace())
                                        .selectable(true),
                                );
                            });
                        });
                } else {
                    ui.allocate_ui_with_layout(
                        egui::vec2(frame_w, grid_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            self.hex_grid(ui, slice, base_offset, grid_h, &matches, &mut state);
                        },
                    );
                    if show_inspector {
                        let inspected = state
                            .selected
                            .filter(|&off| off >= base_offset && off < window_end)
                            .unwrap_or(base_offset);
                        self.data_inspector_footer(ui, base_offset, inspected, frame_w, footer_h);
                    }
                }
            });

        ui.data_mut(|d| d.insert_temp(state_id, state));
        requested_page
    }

    fn hex_grid(
        &self,
        ui: &mut Ui,
        slice: &[u8],
        base_offset: u64,
        total_h: f32,
        matches: &[(usize, usize)],
        state: &mut ByteUiState,
    ) {
        let p = theme::palette(ui);
        let mono = FontId::monospace(12.5_f32);
        let header_font = FontId::monospace(11.5_f32);
        let char_w = ui.fonts_mut(|f| f.glyph_width(&mono, '0')).max(6.5_f32);

        let pad_x = 12.0_f32;
        let off_w = char_w * 9.0_f32;
        let sep_w = char_w * 1.4_f32;
        let hex_cell_w = char_w * 2.65_f32;
        let mid_gap = char_w * 0.95_f32;
        let asc_cell_w = char_w * 1.15_f32;

        let x_off = pad_x;
        let x_sep1 = x_off + off_w;
        let x_hex0 = x_sep1 + sep_w;
        let hex_col_x = |col: usize| -> f32 {
            x_hex0 + col as f32 * hex_cell_w + if col >= 8 { mid_gap } else { 0.0_f32 }
        };
        let x_sep2 = hex_col_x(15) + hex_cell_w + char_w * 0.6_f32;
        let x_asc0 = x_sep2 + sep_w;
        let asc_col_x = |col: usize| -> f32 { x_asc0 + col as f32 * asc_cell_w };
        let content_w = (asc_col_x(16) + pad_x).max(ui.available_width());

        let header_h = 26.0_f32;
        let row_h = 21.0_f32;
        let num_rows = slice.len().div_ceil(16);

        let printable_col = p.ink_on(Color32::from_rgb(56, 186, 152), p.panel);
        let ctrl_col = p.ink_on(Color32::from_rgb(224, 154, 86), p.panel);
        let high_col = p.ink_on(Color32::from_rgb(138, 166, 232), p.panel);
        let match_fill = p.amber.gamma_multiply(0.28_f32);
        let hover_fill = p.hover;

        // Build fast lookup for whether a byte index lies in a search match.
        let is_in_match = |byte_idx: usize| -> bool {
            let p_idx = matches.partition_point(|&(start, _)| start <= byte_idx);
            p_idx
                .checked_sub(1)
                .and_then(|i| matches.get(i))
                .is_some_and(|&(start, len)| byte_idx < start.saturating_add(len))
        };

        egui::ScrollArea::horizontal()
            .id_salt(("bytes-hex-h", self.index))
            .max_height(total_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0_f32;

                // Sticky column header
                let (hrect, _) =
                    ui.allocate_exact_size(egui::vec2(content_w, header_h), egui::Sense::hover());
                let hp = ui.painter().with_clip_rect(hrect);
                hp.rect_filled(
                    hrect,
                    egui::CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    },
                    p.header,
                );
                hp.hline(hrect.x_range(), hrect.bottom(), Stroke::new(1.0_f32, p.border));
                let hy = hrect.center().y;
                hp.text(
                    Pos2::new(hrect.left() + x_off, hy),
                    egui::Align2::LEFT_CENTER,
                    "Offset",
                    header_font.clone(),
                    p.muted,
                );
                hp.vline(
                    hrect.left() + x_sep1 + sep_w * 0.35_f32,
                    hrect.y_range(),
                    Stroke::new(0.75_f32, p.hairline),
                );
                for col in 0..16 {
                    let cx = hrect.left() + hex_col_x(col) + hex_cell_w * 0.42_f32;
                    hp.text(
                        Pos2::new(cx, hy),
                        egui::Align2::CENTER_CENTER,
                        format!("{col:02X}"),
                        header_font.clone(),
                        if col % 4 == 0 { p.text } else { p.muted },
                    );
                }
                hp.vline(
                    hrect.left() + x_sep2 + sep_w * 0.35_f32,
                    hrect.y_range(),
                    Stroke::new(0.75_f32, p.hairline),
                );
                hp.text(
                    Pos2::new(hrect.left() + x_asc0, hy),
                    egui::Align2::LEFT_CENTER,
                    "ASCII",
                    header_font,
                    p.muted,
                );

                // Virtualized rows
                let body_h = ui
                    .available_height()
                    .min(total_h - header_h)
                    .max(80.0_f32);
                let mut vscroll = egui::ScrollArea::vertical()
                    .id_salt(("bytes-hex-v", self.index, state.window_16k))
                    .max_height(body_h)
                    .auto_shrink([false, false]);
                if let Some(target_row) = state.scroll_to_row.take() {
                    let row_stride = row_h + ui.spacing().item_spacing.y;
                    vscroll = vscroll
                        .vertical_scroll_offset(target_row.saturating_sub(2) as f32 * row_stride);
                }

                vscroll.show_rows(ui, row_h, num_rows, |ui, row_range| {
                    for row in row_range {
                        let start = row.saturating_mul(16);
                        if start >= slice.len() {
                            break;
                        }
                        let end = start.saturating_add(16).min(slice.len());
                        let chunk = &slice[start..end];
                        let row_abs = base_offset.saturating_add(start as u64);

                        let (rrect, resp) = ui.allocate_exact_size(
                            egui::vec2(content_w, row_h),
                            egui::Sense::click(),
                        );

                        // Hit-test pointer against both Hex and ASCII columns for zero-lag sync!
                        let hit_col = |pos: Pos2| -> Option<usize> {
                            let rx = pos.x - rrect.left();
                            for col in 0..chunk.len() {
                                let hx = hex_col_x(col);
                                if rx >= hx - 1.0_f32 && rx <= hx + hex_cell_w {
                                    return Some(col);
                                }
                                let ax = asc_col_x(col);
                                if rx >= ax && rx <= ax + asc_cell_w {
                                    return Some(col);
                                }
                            }
                            None
                        };

                        let hovered_col = resp.hover_pos().and_then(hit_col);
                        if resp.clicked() {
                            if let Some(col) = resp.interact_pointer_pos().and_then(hit_col) {
                                state.pending_target = None;
                                state.selected = Some(row_abs.saturating_add(col as u64));
                            }
                        }

                        let selected_col = state.selected.and_then(|sel| {
                            sel.checked_sub(row_abs)
                                .and_then(|delta| usize::try_from(delta).ok())
                                .filter(|&col| col < chunk.len())
                        });

                        let rp = ui.painter().with_clip_rect(rrect);
                        let row_bg = if selected_col.is_some() {
                            p.selection.gamma_multiply(0.24_f32)
                        } else if row % 2 == 1 {
                            p.field
                        } else {
                            p.panel
                        };
                        rp.rect_filled(rrect, 0.0_f32, row_bg);

                        // Vertical column dividers
                        rp.vline(
                            rrect.left() + x_sep1 + sep_w * 0.35_f32,
                            rrect.y_range(),
                            Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32)),
                        );
                        rp.vline(
                            rrect.left() + x_sep2 + sep_w * 0.35_f32,
                            rrect.y_range(),
                            Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32)),
                        );

                        let cy = rrect.center().y;
                        const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";
                        let mut row_job = egui::text::LayoutJob::default();
                        row_job.wrap.max_width = f32::INFINITY;

                        let off_color = if selected_col.is_some() {
                            p.accent
                        } else {
                            p.muted
                        };
                        let off_str = format!("{row_abs:08X}");
                        row_job.append(
                            &off_str,
                            0.0_f32,
                            egui::TextFormat::simple(mono.clone(), off_color),
                        );
                        let mut cur_x = x_off + 8.0_f32 * char_w;

                        // Pass 1: cell highlight backgrounds + append hex pairs to single row LayoutJob
                        let mut asc_entries: [(char, Color32); 16] = [('·', p.muted); 16];
                        for (col, &byte) in chunk.iter().enumerate() {
                            let local_idx = start.saturating_add(col);
                            let is_sel = selected_col == Some(col);
                            let is_hov = hovered_col == Some(col);
                            let is_hit = is_in_match(local_idx);

                            let hx = rrect.left() + hex_col_x(col);
                            let hcell = Rect::from_min_max(
                                Pos2::new(hx - 1.5_f32, rrect.top() + 1.5_f32),
                                Pos2::new(hx + hex_cell_w - 2.0_f32, rrect.bottom() - 1.5_f32),
                            );
                            let ax = rrect.left() + asc_col_x(col);
                            let acell = Rect::from_min_max(
                                Pos2::new(ax, rrect.top() + 1.5_f32),
                                Pos2::new(ax + asc_cell_w, rrect.bottom() - 1.5_f32),
                            );

                            if is_hit {
                                rp.rect_filled(hcell, 3.0_f32, match_fill);
                                rp.rect_filled(acell, 2.0_f32, match_fill);
                            }
                            if is_hov && !is_sel {
                                rp.rect_filled(hcell, 3.0_f32, hover_fill);
                                rp.rect_filled(acell, 2.0_f32, hover_fill);
                            }
                            if is_sel {
                                rp.rect_filled(hcell, 3.0_f32, p.selection);
                                rp.rect_stroke(
                                    hcell,
                                    3.0_f32,
                                    Stroke::new(1.0_f32, p.accent),
                                    egui::StrokeKind::Inside,
                                );
                                rp.rect_filled(acell, 2.0_f32, p.selection);
                                rp.rect_stroke(
                                    acell,
                                    2.0_f32,
                                    Stroke::new(1.0_f32, p.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }

                            let (hex_color, asc_color, asc_ch) = if byte == 0 {
                                (
                                    p.muted.gamma_multiply(0.42_f32),
                                    p.muted.gamma_multiply(0.32_f32),
                                    '·',
                                )
                            } else if byte == b' ' || byte.is_ascii_graphic() {
                                (p.text, printable_col, byte as char)
                            } else if byte < 0x20 || byte == 0x7F {
                                (ctrl_col, ctrl_col.gamma_multiply(0.65_f32), '·')
                            } else {
                                (high_col, p.muted.gamma_multiply(0.45_f32), '·')
                            };

                            let hex_buf = [
                                HEX_DIGITS[(byte >> 4) as usize],
                                HEX_DIGITS[(byte & 0x0f) as usize],
                            ];
                            let hex_str = std::str::from_utf8(&hex_buf).unwrap_or("00");
                            let target_hx = hex_col_x(col) + (hex_cell_w - 3.5_f32) * 0.5_f32 - char_w;
                            let lead_h = (target_hx - cur_x).max(0.0_f32);
                            row_job.append(
                                hex_str,
                                lead_h,
                                egui::TextFormat::simple(
                                    mono.clone(),
                                    if is_sel { p.accent } else { hex_color },
                                ),
                            );
                            cur_x += lead_h + 2.0_f32 * char_w;
                            asc_entries[col] = (asc_ch, if is_sel { p.accent } else { asc_color });
                        }

                        // Pass 2: append ASCII glyphs into the same single row LayoutJob
                        let mut char_buf = [0u8; 4];
                        for (col, &(asc_ch, asc_col)) in asc_entries.iter().take(chunk.len()).enumerate() {
                            let target_ax = asc_col_x(col) + (asc_cell_w - char_w) * 0.5_f32;
                            let lead_a = (target_ax - cur_x).max(0.0_f32);
                            let asc_str = asc_ch.encode_utf8(&mut char_buf);
                            row_job.append(
                                asc_str,
                                lead_a,
                                egui::TextFormat::simple(mono.clone(), asc_col),
                            );
                            cur_x += lead_a + char_w;
                        }

                        let galley = ui.fonts_mut(|f| f.layout_job(row_job));
                        rp.galley(
                            Pos2::new(rrect.left() + x_off, cy - galley.size().y * 0.5_f32),
                            galley,
                            p.text,
                        );
                    }
                });
            });
    }

    fn data_inspector_footer(
        &self,
        ui: &mut Ui,
        base_offset: u64,
        selected_offset: u64,
        width: f32,
        height: f32,
    ) {
        let p = theme::palette(ui);
        let (frect, resp) =
            ui.allocate_exact_size(egui::vec2(width.max(1.0_f32), height), egui::Sense::click());
        let fp = ui.painter().with_clip_rect(frect);
        fp.rect_filled(
            frect,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 8,
                se: 8,
            },
            p.header,
        );
        fp.hline(
            frect.x_range(),
            frect.top(),
            Stroke::new(1.0_f32, p.hairline),
        );

        let Some(local) = selected_offset
            .checked_sub(base_offset)
            .and_then(|delta| usize::try_from(delta).ok())
        else {
            return;
        };
        let tail = self.bytes.get(local..).unwrap_or(&[]);
        if tail.is_empty() {
            return;
        }
        let b0 = tail[0];
        let u16_le = tail.get(0..2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let u16_be = tail.get(0..2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        let u32_le = tail
            .get(0..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let u32_be = tail
            .get(0..4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        let f32_le = tail
            .get(0..4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (utf8_short, utf8_verbose) = decode_utf8_preview(tail);

        let mono = FontId::monospace(11.0_f32);
        let inner = frect.shrink2(egui::vec2(10.0_f32, 0.0_f32));
        let cp = ui.painter().with_clip_rect(inner);
        let cy = frect.center().y;
        let mut x = inner.left();

        let draw_text = |x_cur: &mut f32, text: &str, col: Color32| {
            if *x_cur >= inner.right() {
                return;
            }
            let galley = cp.layout_no_wrap(text.to_owned(), mono.clone(), col);
            let w = galley.size().x;
            cp.galley(Pos2::new(*x_cur, cy - galley.size().y * 0.5_f32), galley, col);
            *x_cur += w;
        };
        let draw_sep = |x_cur: &mut f32| {
            *x_cur += 7.0_f32;
            if *x_cur < inner.right() {
                cp.vline(
                    *x_cur,
                    (frect.top() + 5.0_f32)..=(frect.bottom() - 5.0_f32),
                    Stroke::new(0.75_f32, p.hairline),
                );
            }
            *x_cur += 7.0_f32;
        };

        draw_text(&mut x, &format!("0x{selected_offset:08X}"), p.accent);
        draw_sep(&mut x);
        draw_text(&mut x, "u8 ", p.muted);
        draw_text(&mut x, &format!("{b0}"), p.text);
        draw_text(&mut x, " · i8 ", p.muted);
        draw_text(&mut x, &format!("{}", b0 as i8), p.text);
        if let Some(le) = u16_le {
            draw_sep(&mut x);
            draw_text(&mut x, "u16 ", p.muted);
            draw_text(&mut x, &format!("{le}"), p.text);
        }
        if let Some(le) = u32_le {
            draw_sep(&mut x);
            draw_text(&mut x, "u32 ", p.muted);
            draw_text(&mut x, &format!("{le}"), p.text);
        }
        if let Some(f) = f32_le {
            draw_sep(&mut x);
            draw_text(&mut x, "f32 ", p.muted);
            draw_text(&mut x, &format_f32_clean(f), p.text);
        }
        draw_sep(&mut x);
        draw_text(&mut x, "UTF-8 ", p.muted);
        draw_text(
            &mut x,
            &utf8_short,
            p.ink_on(Color32::from_rgb(56, 186, 152), p.header),
        );

        let mut tip = format!(
            "Offset: 0x{selected_offset:08X} ({selected_offset})\nu8: {b0} · i8: {} · bin: 0b{b0:08b}",
            b0 as i8
        );
        if let (Some(le), Some(be)) = (u16_le, u16_be) {
            let _ = write!(tip, "\nu16: {le} (LE) · {be} (BE)");
        }
        if let (Some(le), Some(be)) = (u32_le, u32_be) {
            let _ = write!(tip, "\nu32: {le} (LE) · {be} (BE)");
        }
        if let Some(f) = f32_le {
            let _ = write!(tip, "\nf32: {} (LE)", format_f32_clean(f));
        }
        let _ = write!(tip, "\nUTF-8: {utf8_verbose}\n\nClick to copy decoded inspector values");

        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip.clone())
            .clicked()
        {
            ui.ctx().copy_text(
                tip.strip_suffix("\n\nClick to copy decoded inspector values")
                    .unwrap_or(&tip)
                    .to_owned(),
            );
        }
    }
}

// A Unicode character crossing a page boundary belongs to the page where it starts.
// The hexadecimal presentation always uses exactly the original page's bytes.
fn page_text(bytes: &[u8], end: usize, page: u64, bom: &[u8]) -> String {
    let end = end.min(bytes.len());
    let little = bom.starts_with(&[0xff, 0xfe]);
    if little || bom.starts_with(&[0xfe, 0xff]) {
        let unit = |b: &[u8]| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        };
        let mut words: Vec<_> = bytes[..end].chunks_exact(2).map(unit).collect();
        if matches!(words.last(), Some(0xd800..=0xdbff)) {
            if let Some(next) = end
                .checked_add(2)
                .and_then(|next_end| bytes.get(end..next_end))
                .map(unit)
                .filter(|v| (0xdc00..=0xdfff).contains(v))
            {
                words.push(next);
            }
        }
        let skip = usize::from(words.first().is_some_and(|n| {
            (page == 0 && *n == 0xfeff) || (page > 0 && (0xdc00..=0xdfff).contains(n))
        }));
        return String::from_utf16_lossy(&words[skip..]);
    }
    let start = if page == 0 && bom.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else if page > 0 {
        bytes[..end]
            .iter()
            .take(3)
            .take_while(|b| **b & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    let continuation = bytes[end..]
        .iter()
        .take_while(|b| **b & 0xc0 == 0x80)
        .count();
    let tail_end = end.saturating_add(continuation).min(bytes.len());
    String::from_utf8_lossy(&bytes[start.min(end)..tail_end]).into_owned()
}
