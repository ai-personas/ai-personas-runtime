//! An index into the loaded rows, never a rewrite of the file. Keep equal
//! keys in source order and unranked cells last in either direction.
use super::super::theme;
use eframe::egui::{self, RichText, Stroke, Ui};
use std::cmp::Reverse;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Largest,
    Smallest,
    TextAscending,
    TextDescending,
}
impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Largest => "Largest first",
            Self::Smallest => "Smallest first",
            Self::TextAscending => "Text · A to Z",
            Self::TextDescending => "Text · Z to A",
        }
    }

    fn flip(&mut self) {
        *self = match *self {
            Self::Largest => Self::Smallest,
            Self::Smallest => Self::Largest,
            Self::TextAscending => Self::TextDescending,
            Self::TextDescending => Self::TextAscending,
        };
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct RowOrder {
    pub(super) column: Option<usize>,
    mode: Mode,
}
impl RowOrder {
    pub(super) fn toggle_column(&mut self, column: usize, numeric: bool) {
        if self.column != Some(column) {
            self.column = Some(column);
            self.mode = if numeric {
                Mode::Largest
            } else {
                Mode::TextAscending
            };
        } else {
            match self.mode {
                Mode::Largest => self.mode = Mode::Smallest,
                Mode::TextAscending => self.mode = Mode::TextDescending,
                Mode::Smallest | Mode::TextDescending => self.column = None,
            }
        }
    }

    pub(super) fn indicator(&self, column: usize) -> Option<&'static str> {
        if self.column != Some(column) {
            return None;
        }
        Some(match self.mode {
            Mode::Largest | Mode::TextDescending => "↓",
            Mode::Smallest | Mode::TextAscending => "↑",
        })
    }

    pub(super) fn controls(
        &mut self,
        ui: &mut Ui,
        columns: usize,
        name: &impl Fn(usize) -> String,
        unranked: usize,
    ) -> bool {
        let before = *self;
        let p = theme::palette(ui);
        let menu_color = if self.column.is_some() {
            p.ink(p.accent)
        } else {
            p.muted
        };
        ui.menu_button(
            RichText::new("Sort ▾").size(12.0_f32).color(menu_color),
            |ui| {
                ui.set_min_width(184.0_f32);
                if self.column.is_some() {
                    for m in [
                        Mode::Largest,
                        Mode::Smallest,
                        Mode::TextAscending,
                        Mode::TextDescending,
                    ] {
                        if ui
                            .selectable_value(&mut self.mode, m, m.label())
                            .on_hover_text(
                                "Largest/smallest compare decimal numbers; text compares original cell strings.",
                            )
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                if ui
                    .selectable_value(&mut self.column, None, "File order")
                    .clicked()
                {
                    ui.close();
                }
                if columns > 0 {
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("order-column-menu")
                        .max_height(240.0_f32)
                        .show(ui, |ui| {
                            for c in 0..columns {
                                let full = name(c);
                                let short = crate::desktop::document::truncate_words(&full, 30);
                                let resp = ui
                                    .selectable_value(
                                        &mut self.column,
                                        Some(c),
                                        format!("{} · {short}", c + 1),
                                    )
                                    .on_hover_text(full);
                                if resp.clicked() {
                                    ui.close();
                                }
                            }
                        });
                }
            },
        )
        .response
        .on_hover_text(
            "Order loaded rows by column. You can also click any column header to sort.",
        );

        if let Some(col) = self.column {
            let full = name(col);
            let short = crate::desktop::document::truncate_words(&full, 14);
            let arrow = self.indicator(col).unwrap_or("↓");
            let mut tip = format!(
                "Sorted by {full} ({})\nClick to flip direction",
                self.mode.label()
            );
            if unranked > 0 {
                tip.push_str(&format!("\n{unranked} unranked kept at end in file order"));
            }
            let fill = p.selection;
            let fg = p.ink_on(p.accent, fill);
            let stroke = Stroke::new(0.75_f32, fg.gamma_multiply(0.42_f32));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0_f32;
                let pill_btn = egui::Button::new(
                    RichText::new(format!("{short} {arrow}"))
                        .size(11.5_f32)
                        .color(fg),
                )
                .small()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(egui::CornerRadius {
                    nw: 4,
                    ne: 0,
                    sw: 4,
                    se: 0,
                });
                if ui.add(pill_btn).on_hover_text(tip).clicked() {
                    self.mode.flip();
                }
                let clear_btn = egui::Button::new(RichText::new("×").size(11.5_f32).color(fg))
                    .small()
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(egui::CornerRadius {
                        nw: 0,
                        ne: 4,
                        sw: 0,
                        se: 4,
                    });
                if ui
                    .add(clear_btn)
                    .on_hover_text("Clear sort (restore file order)")
                    .clicked()
                {
                    self.column = None;
                }
            });
        }
        before != *self
    }

    pub(super) fn apply(&self, indices: &mut [usize], rows: &[Vec<String>]) -> usize {
        let Some(c) = self.column else { return 0 };
        let cell = |i: usize| {
            rows[i]
                .get(c)
                .map(String::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        match self.mode {
            Mode::Largest | Mode::Smallest => {
                order(indices, self.mode == Mode::Largest, |i| decimal(cell(i)?))
            }
            Mode::TextAscending | Mode::TextDescending => {
                order(indices, self.mode == Mode::TextDescending, cell)
            }
        }
    }
}

fn order<T: Ord>(
    indices: &mut [usize],
    descending: bool,
    key: impl Fn(usize) -> Option<T>,
) -> usize {
    // Parse once per row, not once per comparison or repaint.
    let mut ranked: Vec<_> = indices.iter().map(|&i| (key(i), i)).collect();
    ranked.sort_unstable_by(|(a, i), (b, j)| {
        match (a, b) {
            (Some(a), Some(b)) if descending => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
            _ => a.is_none().cmp(&b.is_none()),
        }
        .then(i.cmp(j))
    });
    let missing = ranked.iter().rev().take_while(|(k, _)| k.is_none()).count();
    for (index, (_, i)) in indices.iter_mut().zip(ranked) {
        *index = i;
    }
    missing
}

// Decimal place of the first significant digit, then its significant digits
// (no trailing zeroes). String and integer fields avoid f64 rounding a pair
// of long IDs, near-equal measurements or very small readings to the same key.
type Magnitude = (i128, String);
#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum Decimal {
    Negative(Reverse<Magnitude>),
    Zero,
    Positive(Magnitude),
}
fn decimal(cell: &str) -> Option<Decimal> {
    let s = cell.trim();
    let negative = s.starts_with('-');
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((base, exp)) => (base, exp.parse::<i64>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = [whole, fraction].concat();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(Decimal::Zero);
    }
    let place = i128::from(exponent) + whole.len() as i128
        - digits.len().saturating_sub(significant.len()) as i128;
    let magnitude = (place, significant.trim_end_matches('0').to_owned());
    Some(if negative {
        Decimal::Negative(Reverse(magnitude))
    } else {
        Decimal::Positive(magnitude)
    })
}
