//! An activity's terms, editions and individually attributed responses.
mod form;
use super::*;
use ai_personas::neural::{agreements as model, relationships::Contact};
pub(super) use form::Form;
use std::sync::mpsc::{Receiver, TryRecvError};

const PAGE: usize = 6;

#[derive(Clone, PartialEq)]
struct Selection {
    work: String,
    operator: String,
    edition: Option<String>,
    index_offset: usize,
    response_offset: usize,
    history: bool,
}

#[derive(Clone, Copy, Default)]
struct PositionCounts {
    endorse: u64,
    dissent: u64,
    withdraw: u64,
}

impl PositionCounts {
    fn from_value(v: &Value) -> Self {
        Self {
            endorse: v["endorse"].as_u64().unwrap_or(0),
            dissent: v["dissent"].as_u64().unwrap_or(0),
            withdraw: v["withdraw"].as_u64().unwrap_or(0),
        }
    }

    fn total(self) -> u64 {
        self.endorse + self.dissent + self.withdraw
    }
}

struct Report {
    index: Value,
    detail: Option<Value>,
    positions: BTreeMap<String, PositionCounts>,
}

fn load(root: &std::path::Path, selection: &Selection) -> ai_personas::neural::Result<Report> {
    let db = data::open(root)?;
    let reader = Contact::operator(&selection.operator);
    let read = |edition: Option<String>, offset| {
        model::inspect(
            &db,
            &selection.work,
            &reader,
            &model::Lookup {
                latest_only: edition.is_some() && !selection.history,
                edition,
                offset,
                page_size: PAGE,
            },
        )
    };
    let index = read(None, selection.index_offset)?;
    let selected = selection
        .edition
        .as_deref()
        .or_else(|| index["items"].get(0)?["reference"].as_str());
    let detail = selected
        .map(|edition| read(Some(edition.to_owned()), selection.response_offset))
        .transpose()?;
    let mut positions = BTreeMap::new();
    if let (Some(sel), Some(det)) = (selected, &detail) {
        positions.insert(
            sel.to_owned(),
            PositionCounts::from_value(&det["positions"]),
        );
    }
    for row in index["items"].as_array().into_iter().flatten() {
        let Some(reference) = row["reference"].as_str() else {
            continue;
        };
        if positions.contains_key(reference) {
            continue;
        }
        if let Ok(summary) = model::inspect(
            &db,
            &selection.work,
            &reader,
            &model::Lookup {
                latest_only: true,
                edition: Some(reference.to_owned()),
                offset: 0,
                page_size: 1,
            },
        ) {
            positions.insert(
                reference.to_owned(),
                PositionCounts::from_value(&summary["positions"]),
            );
        }
    }
    Ok(Report {
        index,
        detail,
        positions,
    })
}

#[derive(Default)]
pub(super) struct Book {
    work: String,
    edition: Option<String>,
    index_offset: usize,
    response_offset: usize,
    history: bool,
    reading: bool,
    requested: Option<(Selection, i64)>,
    pending: Option<Receiver<Result<Report, String>>>,
    report: Option<Report>,
    error: Option<String>,
}

enum Action {
    Edition(String),
    IndexPage(usize),
    ResponsePage(usize),
    History(bool),
    Compose(Form),
    Index,
    Inspect(String),
}

impl Book {
    pub(super) fn request_refresh(&mut self) {
        self.requested = None;
    }
    fn open(&mut self, work: &str, edition: Option<String>) {
        if self.work != work {
            *self = Self::default();
            self.work = work.into();
        }
        self.reading = edition.is_some();
        self.edition = edition;
        self.response_offset = 0;
        self.history = false;
    }

    fn refresh(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        operator: &str,
        cursor: i64,
    ) {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    match result {
                        Ok(report) => {
                            self.report = Some(report);
                            self.error = None;
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.report = None;
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.report = None;
                    self.error = Some("The agreement reader closed.".into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let selection = Selection {
            work: self.work.clone(),
            operator: operator.to_owned(),
            edition: self.edition.clone(),
            index_offset: self.index_offset,
            response_offset: self.response_offset,
            history: self.history,
        };
        let same = self
            .requested
            .as_ref()
            .is_some_and(|(s, _)| s == &selection);
        if same
            && (self.pending.is_some()
                || self
                    .requested
                    .as_ref()
                    .is_some_and(|(_, seen)| *seen == cursor))
        {
            return;
        }
        if !same {
            self.report = None;
            self.error = None;
        }
        self.requested = Some((selection.clone(), cursor));
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let (ctx, root) = (ctx.clone(), root.to_owned());
        std::thread::spawn(move || {
            let _ = tx.send(load(&root, &selection).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn page(
        &mut self,
        ui: &mut Ui,
        operator: &str,
        people: &[Value],
        decisions: &[Value],
        sigils: &BTreeMap<String, design::PersonaSigilSpec>,
        participant_count: usize,
    ) -> Option<Action> {
        let mut action = None;
        let wide = ui.available_width() >= 730.0_f32;
        egui::ScrollArea::vertical()
            .id_salt((
                "agreement-book",
                &self.work,
                &self.edition,
                self.reading,
                self.index_offset,
                self.response_offset,
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let palette = theme::palette(ui);
                if self.reading && !wide {
                    if theme::ghost_btn(ui, "← All editions").clicked() {
                        action = Some(Action::Index);
                    }
                    ui.add_space(6.0_f32);
                }
                if let Some(error) = &self.error {
                    let mut retry = false;
                    design::state_card(
                        ui,
                        design::StateKind::Error,
                        "Could not load agreement book",
                        error.as_str(),
                        |ui| {
                            if theme::tinted_btn(ui, "Retry", theme::ACCENT).clicked() {
                                retry = true;
                            }
                        },
                    );
                    if retry {
                        self.requested = None;
                    }
                    ui.add_space(10.0_f32);
                }
                let Some(report) = &self.report else {
                    ui.label(design::caption("Activity  /  Agreement book", palette.muted));
                    ui.add(
                        egui::Label::new(
                            design::display("Agreement book", 26.0_f32).color(palette.text),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0_f32);
                    if self.pending.is_some() {
                        design::state_card(
                            ui,
                            design::StateKind::Loading,
                            "Loading agreement editions…",
                            "Reading recorded editions and signed responses for this activity.",
                            |_| {},
                        );
                    }
                    return;
                };
                let selected = report.detail.as_ref().and_then(|v| v["reference"].as_str());
                let total = report.index["total"].as_u64().unwrap_or(0);
                let ended = report.index["ended"] == true;
                ui.label(design::caption("Activity  /  Agreement book", palette.muted));
                let paint_title_and_pills = |ui: &mut Ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
                        ui.add(
                            egui::Label::new(
                                design::display("Agreement book", 26.0_f32).color(palette.text),
                            )
                            .wrap(),
                        );
                        design::pill_tag(
                            ui,
                            &counted(total, "edition", "editions"),
                            if total > 0 { PURPLE } else { palette.muted },
                            true,
                            total > 0,
                        );
                        if ended {
                            design::pill_tag(ui, "Activity ended", theme::ACCENT, false, true);
                        }
                        if self.pending.is_some() {
                            ui.spinner();
                        }
                    });
                };
                if !ended && ui.available_width() >= 480.0_f32 {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::primary_btn(ui, "Propose terms…").clicked() {
                                action = Some(Action::Compose(Form::proposal(
                                    &self.work,
                                    operator,
                                    &report.index,
                                    None,
                                )));
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                paint_title_and_pills,
                            );
                        });
                    });
                } else {
                    paint_title_and_pills(ui);
                    if !ended {
                        ui.add_space(6.0_f32);
                        if theme::primary_btn(ui, "Propose terms…").clicked() {
                            action = Some(Action::Compose(Form::proposal(
                                &self.work,
                                operator,
                                &report.index,
                                None,
                            )));
                        }
                    }
                }
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(10.0_f32);
                if total == 0 {
                    design::state_card(
                        ui,
                        design::StateKind::Empty,
                        "No agreement editions yet",
                        "People in this activity can propose terms and record their own signed responses.",
                        |ui| {
                            if !ended
                                && theme::tinted_btn(ui, "Propose first edition…", theme::ACCENT)
                                    .clicked()
                            {
                                action = Some(Action::Compose(Form::proposal(
                                    &self.work,
                                    operator,
                                    &report.index,
                                    None,
                                )));
                            }
                        },
                    );
                    return;
                }
                if wide {
                    let gap = 16.0_f32;
                    let width = ui.available_width();
                    let left = (width * 0.29_f32).clamp(210.0_f32, 320.0_f32);
                    let right = (width - left - gap).max(1.0_f32);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.vertical(|ui| {
                            ui.set_width(left);
                            ui.set_max_width(left);
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            index(
                                ui,
                                &report.index,
                                &report.positions,
                                selected,
                                people,
                                sigils,
                                participant_count,
                                &mut action,
                            );
                        });
                        ui.vertical(|ui| {
                            ui.set_width(right);
                            ui.set_max_width(right);
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            if let Some(detail) = &report.detail {
                                reader(
                                    ui,
                                    detail,
                                    operator,
                                    people,
                                    decisions,
                                    sigils,
                                    participant_count,
                                    self.history,
                                    &mut action,
                                );
                            }
                        });
                    });
                } else if self.reading {
                    if let Some(detail) = &report.detail {
                        reader(
                            ui,
                            detail,
                            operator,
                            people,
                            decisions,
                            sigils,
                            participant_count,
                            self.history,
                            &mut action,
                        );
                    }
                } else {
                    index(
                        ui,
                        &report.index,
                        &report.positions,
                        selected,
                        people,
                        sigils,
                        participant_count,
                        &mut action,
                    );
                }
                ui.add_space(14.0_f32);
            });
        action
    }
}

impl App {
    pub(super) fn show_agreements(&mut self, edition: Option<String>) {
        self.agreement_book.open(&self.work, edition);
        self.tool = Some(Tool::Agreements);
    }
    pub(super) fn agreements(&mut self, ui: &mut Ui) {
        if self.work.is_empty() {
            let palette = theme::palette(ui);
            ui.label(design::caption("Activity  /  Agreement book", palette.muted));
            ui.add(
                egui::Label::new(design::display("Agreement book", 26.0_f32).color(palette.text))
                    .wrap(),
            );
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(10.0_f32);
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No activity selected",
                "Open an activity to see its agreements.",
                |_| {},
            );
            return;
        }
        if self.agreement_book.work != self.work {
            self.agreement_book.open(&self.work, None);
        }
        self.agreement_book
            .refresh(ui.ctx(), &self.root, self.operator.trim(), self.cursor);
        let sigils: BTreeMap<String, design::PersonaSigilSpec> = self
            .records("personas")
            .iter()
            .filter_map(|p| {
                let id = p["body"]["id"].as_str()?;
                Some((id.to_owned(), self.persona_sigil_spec(id, Some(&self.work))))
            })
            .collect();
        let participant_count = self
            .records("participation")
            .iter()
            .filter(|r| {
                let b = &r["body"];
                b["work"] == self.work && b["accepted"] == true && b["departure"].is_null()
            })
            .count();
        let people = self.snapshot.status["personas"]
            .as_array()
            .map_or(&[][..], |p| p.as_slice());
        match self.agreement_book.page(
            ui,
            self.operator.trim(),
            people,
            &self.character_decisions,
            &sigils,
            participant_count,
        ) {
            Some(Action::Edition(reference)) => {
                self.agreement_book.open(&self.work, Some(reference))
            }
            Some(Action::IndexPage(offset)) => {
                self.agreement_book.index_offset = offset;
                self.agreement_book.open(&self.work, None);
            }
            Some(Action::History(history)) => {
                self.agreement_book.history = history;
                self.agreement_book.response_offset = 0;
            }
            Some(Action::ResponsePage(offset)) => self.agreement_book.response_offset = offset,
            Some(Action::Index) => self.agreement_book.reading = false,
            Some(Action::Inspect(reference)) => self.open_resource(ui.ctx(), reference),
            Some(Action::Compose(form)) => {
                self.error = None;
                self.dialog = Some(Dialog::Agreement(form));
            }
            None => {}
        }
    }
}

fn paint_sigil_for_author(
    ui: &mut Ui,
    author: &Value,
    label: &str,
    mark_size: f32,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) -> Color32 {
    let palette = theme::palette(ui);
    let id = s(author, "id");
    if author["kind"] == "operator" {
        let (mark, _) =
            ui.allocate_exact_size(egui::vec2(mark_size, mark_size), egui::Sense::hover());
        ui.painter()
            .circle_filled(mark.center(), mark_size * 0.5_f32, palette.panel);
        ui.painter().circle_stroke(
            mark.center(),
            mark_size * 0.5_f32 - 0.5_f32,
            Stroke::new(0.8_f32, palette.ink(theme::ACCENT).gamma_multiply(0.55_f32)),
        );
        theme::paint_icon(
            ui.painter(),
            mark.shrink(mark_size * 0.22_f32),
            Icon::People,
            palette.ink(theme::ACCENT),
        );
        palette.ink(theme::ACCENT)
    } else {
        let hue = persona_color(id);
        let (mark, _) =
            ui.allocate_exact_size(egui::vec2(mark_size, mark_size), egui::Sense::hover());
        if let Some(spec) = sigils.get(id) {
            design::persona_sigil(ui, mark, label, hue, spec);
        } else {
            let seeded = design::PersonaSigilSpec::seeded(id);
            design::persona_sigil(ui, mark, label, hue, &seeded);
        }
        palette.ink(hue)
    }
}

fn name(author: &Value, people: &[Value]) -> String {
    let id = s(author, "id");
    if author["kind"] == "operator" {
        return format!("{id} · Operator");
    }
    people
        .iter()
        .find(|person| person["body"]["id"] == id)
        .and_then(|p| p["body"]["label"].as_str())
        .unwrap_or(id)
        .to_owned()
}

fn author_chip_inline(
    ui: &mut Ui,
    author: &Value,
    people: &[Value],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    mark_size: f32,
    small: bool,
    hover_id: bool,
) {
    let label = name(author, people);
    let id = s(author, "id");
    let color = paint_sigil_for_author(ui, author, &label, mark_size, sigils);
    let text = RichText::new(label.as_str()).color(color);
    let styled = if small {
        text.small().strong()
    } else {
        text.strong()
    };
    let resp = ui.add(egui::Label::new(styled).wrap());
    if hover_id && !id.is_empty() {
        resp.on_hover_text(id);
    }
}

fn author_chip(
    ui: &mut Ui,
    author: &Value,
    people: &[Value],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    mark_size: f32,
    small: bool,
    hover_id: bool,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0_f32;
        author_chip_inline(ui, author, people, sigils, mark_size, small, hover_id);
    });
}

fn position_summary_text(counts: PositionCounts, participant_count: usize) -> String {
    let signed = counts.total() as usize;
    let denom = signed.max(participant_count);
    let unsigned = denom.saturating_sub(signed);
    let mut base = if counts.withdraw > 0 {
        format!(
            "{} endorsed · {} dissented · {} withdrew",
            counts.endorse, counts.dissent, counts.withdraw
        )
    } else {
        format!("{} endorsed · {} dissented", counts.endorse, counts.dissent)
    };
    if unsigned > 0 {
        base.push_str(&format!(
            " · {unsigned} unsigned ({signed}/{denom} recorded; silence is not endorsement)"
        ));
    } else if denom > 0 {
        let pct = ((counts.endorse as f64 / denom as f64) * 100.0_f64).round() as u64;
        base.push_str(&format!(" ({pct}% endorsed of {denom})"));
    }
    base
}

fn consensus_readout(counts: PositionCounts, participant_count: usize) -> Option<(String, Option<Color32>)> {
    let signed = counts.total() as usize;
    let denom = signed.max(participant_count);
    if denom == 0 {
        return None;
    }
    let pct = ((counts.endorse as f64 / denom as f64) * 100.0_f64).round() as u64;
    if counts.dissent > 0 {
        Some((format!("{pct}% · {} dissent", counts.dissent), Some(PURPLE)))
    } else if counts.endorse > 0 && counts.endorse as usize == denom && counts.withdraw == 0 {
        Some((format!("100% · {}/{denom}", counts.endorse), Some(theme::GREEN)))
    } else if counts.endorse > 0 {
        Some((format!("{pct}% · {signed}/{denom}"), Some(theme::GREEN)))
    } else if counts.withdraw > 0 {
        Some((format!("{}/{denom} withdrew", counts.withdraw), None))
    } else {
        Some((format!("0/{denom} signed"), None))
    }
}

fn paint_consensus_bar(
    ui: &mut Ui,
    width: f32,
    height: f32,
    counts: PositionCounts,
    participant_count: usize,
    show_tooltip: bool,
) {
    let palette = theme::palette(ui);
    let (bar, bar_resp) =
        ui.allocate_exact_size(egui::vec2(width.max(24.0_f32), height), egui::Sense::hover());
    let radius = (height * 0.45_f32).round().max(2.0_f32) as u8;
    let painter = ui.painter();
    painter.rect(
        bar,
        radius,
        palette.plinth,
        Stroke::new(0.8_f32, palette.border),
        egui::StrokeKind::Inside,
    );

    let inner = bar.shrink(1.0_f32);
    let signed = counts.total() as usize;
    let denom = signed.max(participant_count);
    let unsigned = denom.saturating_sub(signed);

    if denom > 0 && inner.width() > 2.0_f32 && inner.height() > 1.0_f32 {
        let mut active = [(0u64, Color32::TRANSPARENT, false); 3];
        let mut active_len = 0usize;
        for (n, color, specular) in [
            (counts.endorse, palette.ink(theme::GREEN), true),
            (counts.dissent, palette.ink(PURPLE), true),
            (counts.withdraw, palette.muted.gamma_multiply(0.74_f32), false),
        ] {
            if n > 0 {
                active[active_len] = (n, color, specular);
                active_len += 1;
            }
        }
        let gap = if active_len > 1 && inner.width() > 30.0_f32 {
            1.2_f32
        } else {
            0.0_f32
        };
        let usable = (inner.width() - gap * (active_len.saturating_sub(1) as f32)).max(0.0_f32);
        let seg_r = radius.saturating_sub(1).max(1);
        let mut x = inner.left();
        for (idx, &(n, color, specular)) in active[..active_len].iter().enumerate() {
            let is_last_filled = idx + 1 == active_len && unsigned == 0;
            let seg_w = if is_last_filled {
                (inner.right() - x).max(0.0_f32)
            } else {
                (usable * (n as f32 / denom as f32)).max(2.0_f32)
            };
            if seg_w > 0.0_f32 {
                let x_end = (x + seg_w).min(inner.right());
                let seg_rect = egui::Rect::from_min_max(
                    egui::pos2(x, inner.top()),
                    egui::pos2(x_end, inner.bottom()),
                );
                let corners = egui::CornerRadius {
                    nw: if idx == 0 { seg_r } else { 1 },
                    sw: if idx == 0 { seg_r } else { 1 },
                    ne: if is_last_filled { seg_r } else { 1 },
                    se: if is_last_filled { seg_r } else { 1 },
                };
                painter.rect_filled(seg_rect, corners, color);
                if specular && seg_rect.height() >= 4.5_f32 && seg_rect.width() > 4.0_f32 {
                    painter.hline(
                        (seg_rect.left() + 1.5_f32)..=(seg_rect.right() - 1.5_f32),
                        seg_rect.top() + 0.6_f32,
                        Stroke::new(0.8_f32, palette.specular),
                    );
                }
            }
            x += seg_w + gap;
        }
        if unsigned > 0 && x < inner.right() - 2.0_f32 {
            let hatch_col = palette.hairline.gamma_multiply(0.95_f32);
            let mut hx = x + 3.0_f32;
            let dy = inner.height();
            while hx < inner.right() - 1.5_f32 {
                let x0 = hx.min(inner.right() - 1.0_f32);
                let x1 = (hx - dy * 0.65_f32).max(x + 1.0_f32);
                painter.line_segment(
                    [egui::pos2(x0, inner.top() + 0.5_f32), egui::pos2(x1, inner.bottom() - 0.5_f32)],
                    Stroke::new(0.65_f32, hatch_col),
                );
                hx += 5.5_f32;
            }
        }
        if denom > 1 && denom <= 12 {
            let tick_col = if ui.visuals().dark_mode {
                palette.canvas.gamma_multiply(0.65_f32)
            } else {
                palette.text.gamma_multiply(0.24_f32)
            };
            for seat in 1..denom {
                let tx = inner.left() + inner.width() * (seat as f32 / denom as f32);
                painter.vline(
                    tx,
                    inner.top()..=inner.bottom(),
                    Stroke::new(0.85_f32, tick_col),
                );
            }
        }
    }
    if show_tooltip {
        bar_resp.on_hover_text(position_summary_text(counts, participant_count));
    }
}

fn consensus_meter_block(
    ui: &mut Ui,
    counts: PositionCounts,
    participant_count: usize,
    bar_height: f32,
    compact: bool,
) {
    let palette = theme::palette(ui);
    let text_size = if compact { 11.5_f32 } else { theme::SMALL_TEXT };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0_f32;
        let endorse_text = RichText::new(format!("{} endorsed", counts.endorse))
            .size(text_size)
            .color(if counts.endorse > 0 {
                palette.ink(theme::GREEN)
            } else {
                palette.muted
            });
        ui.add(
            egui::Label::new(if counts.endorse > 0 {
                endorse_text.strong()
            } else {
                endorse_text
            })
            .wrap(),
        );
        ui.label(RichText::new("·").size(text_size).color(palette.muted));
        let dissent_text = RichText::new(format!("{} dissented", counts.dissent))
            .size(text_size)
            .color(if counts.dissent > 0 {
                palette.ink(PURPLE)
            } else {
                palette.muted
            });
        ui.add(
            egui::Label::new(if counts.dissent > 0 {
                dissent_text.strong()
            } else {
                dissent_text
            })
            .wrap(),
        );
        if counts.withdraw > 0 {
            ui.label(RichText::new("·").size(text_size).color(palette.muted));
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} withdrew", counts.withdraw))
                        .size(text_size)
                        .color(palette.muted),
                )
                .wrap(),
            );
        }
        if let Some((tag, tint)) = consensus_readout(counts, participant_count) {
            let ink = tint.map_or(palette.muted, |c| palette.ink(c));
            ui.label(RichText::new("·").size(text_size).color(palette.muted));
            ui.label(
                RichText::new(tag)
                    .monospace()
                    .size(if compact { 10.5_f32 } else { 11.0_f32 })
                    .strong()
                    .color(ink),
            );
        }
    });
    ui.add_space(if compact { 3.0_f32 } else { 4.0_f32 });
    let bar_width = ui.available_width().max(24.0_f32);
    paint_consensus_bar(ui, bar_width, bar_height, counts, participant_count, !compact);
}

fn split_agreement_clauses(terms: &str) -> Vec<&str> {
    let paragraphs: Vec<&str> = terms
        .split("\n\n")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if paragraphs.len() > 1 {
        return paragraphs;
    }
    let lines: Vec<&str> = terms
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if lines.len() > 1 {
        let structured = lines
            .iter()
            .filter(|l| {
                l.starts_with("- ")
                    || l.starts_with("* ")
                    || l.starts_with("• ")
                    || l.as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_digit)
                        && l.get(1..3)
                            .is_some_and(|s| s.starts_with('.') || s.starts_with(')'))
            })
            .count();
        if structured >= 2 {
            return lines;
        }
    }
    paragraphs
}

fn version(reference: &str) -> &str {
    reference.rsplit_once('@').map_or("?", |(_, v)| v)
}

fn pager(ui: &mut Ui, report: &Value) -> Option<usize> {
    let total = report["total"].as_u64().unwrap_or(0) as usize;
    if total <= PAGE {
        return None;
    }
    let start = report["offset"].as_u64().unwrap_or(0) as usize;
    let range = format!("{}–{} of {total}", start + 1, (start + PAGE).min(total));
    let (prev, next) = design::editorial_pager(ui, &range, start > 0, start + PAGE < total);
    if prev {
        Some(start.saturating_sub(PAGE))
    } else if next {
        Some(start + PAGE)
    } else {
        None
    }
}

fn index(
    ui: &mut Ui,
    report: &Value,
    positions: &BTreeMap<String, PositionCounts>,
    selected: Option<&str>,
    people: &[Value],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    participant_count: usize,
    action: &mut Option<Action>,
) {
    let palette = theme::palette(ui);
    design::section_header(ui, "Editions", None);
    for row in report["items"].as_array().into_iter().flatten() {
        let reference = s(row, "reference");
        let selected = Some(reference) == selected;
        let counts = positions
            .get(reference)
            .copied()
            .unwrap_or_else(|| PositionCounts::from_value(&row["positions"]));
        ui.push_id(reference, |ui| {
            let label = s(row, "title");
            let id = ui.make_persistent_id(("agreement-edition-card", reference));
            let bg_slot = ui.painter().add(egui::Shape::Noop);
            let card_bg = if selected {
                palette.selection
            } else {
                palette.panel
            };
            let rev_ink = if selected {
                palette.ink_on(palette.accent, palette.selection)
            } else {
                palette.muted
            };
            let muted_ink = if selected {
                palette.ink_on(palette.muted, palette.selection)
            } else {
                palette.muted
            };
            let inner = egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 13,
                    right: 11,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    let inner_w = ui.available_width().max(1.0_f32);
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0_f32;
                    let revision = format!(
                        "Edition {}{}",
                        row["revision"],
                        if row["latest"] == false {
                            " · Earlier"
                        } else {
                            ""
                        }
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        ui.add(
                            egui::Label::new(
                                RichText::new(revision)
                                    .size(12.0_f32)
                                    .strong()
                                    .color(rev_ink),
                            )
                            .wrap()
                            .selectable(false),
                        );
                        if let Some(ts) = row["at_unix"].as_i64() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("·").size(12.0_f32).color(muted_ink),
                                )
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(time_label(ts))
                                        .size(12.0_f32)
                                        .color(muted_ink),
                                )
                                .wrap()
                                .selectable(false),
                            );
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .strong()
                                .size(15.5_f32)
                                .color(palette.ink_on(palette.text, card_bg)),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    author_chip(ui, &row["author"], people, sigils, 20.0_f32, true, false);
                    ui.add_space(2.0_f32);
                    consensus_meter_block(ui, counts, participant_count, 7.0_f32, true);
                });
            let r = inner.response.rect;
            let hover_tip = format!(
                "{label}\n{}",
                position_summary_text(counts, participant_count)
            );
            let response = ui
                .interact(r, id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hover_tip);
            let hovered = response.hovered() || response.has_focus();
            let fill = if selected {
                palette.selection
            } else if hovered {
                palette.hover
            } else {
                palette.panel
            };
            let stroke = if selected {
                Stroke::new(1.25_f32, palette.ink_on(palette.accent, palette.selection))
            } else if hovered {
                Stroke::new(1.0_f32, palette.border.lerp_to_gamma(palette.muted, 0.55_f32))
            } else {
                Stroke::new(1.0_f32, palette.border)
            };
            let corner = egui::CornerRadius::same(7);
            ui.painter().set(
                bg_slot,
                egui::Shape::Vec(vec![
                    egui::epaint::RectShape::filled(r, corner, fill).into(),
                    egui::epaint::RectShape::stroke(r, corner, stroke, egui::StrokeKind::Inside)
                        .into(),
                ]),
            );
            if selected {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(r.left() + 1.0_f32, r.top() + 5.0_f32),
                        egui::pos2(r.left() + 3.5_f32, r.bottom() - 5.0_f32),
                    ),
                    1.5_f32,
                    palette.ink_on(palette.accent, palette.selection),
                );
            }
            if response.clicked() {
                *action = Some(Action::Edition(reference.into()));
            }
            ui.add_space(6.0_f32);
        });
    }
    if let Some(offset) = pager(ui, report) {
        *action = Some(Action::IndexPage(offset));
    }
}

struct StanceCue {
    leading: Vec<String>,
    effect: String,
}

fn clean_stance_axis(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['↑', '↓'])
        .trim()
        .replace('_', " ")
}

fn clean_stance_effect(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '“' | '”'))
        .trim()
        .to_owned()
}

fn stance_for_decision(decisions: &[Value], invocation: &str) -> Option<StanceCue> {
    let stance = decisions
        .iter()
        .rev()
        .find(|d| d["invocation"].as_str() == Some(invocation))
        .and_then(|d| d.get("character_stance"))
        .and_then(Value::as_object)?;
    let leading: Vec<String> = stance
        .get("leading_drives")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(clean_stance_axis)
        .filter(|s| !s.is_empty())
        .collect();
    let effect = stance
        .get("discretionary_effect")
        .and_then(Value::as_str)
        .map(clean_stance_effect)
        .unwrap_or_default();
    if leading.is_empty() && effect.is_empty() {
        return None;
    }
    Some(StanceCue { leading, effect })
}

fn signatory_seal_strip(
    ui: &mut Ui,
    detail: &Value,
    counts: PositionCounts,
    people: &[Value],
    decisions: &[Value],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    participant_count: usize,
    action: &mut Option<Action>,
) {
    let palette = theme::palette(ui);
    let items: Vec<&Value> = detail["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["latest"] != false)
        .collect();
    egui::Frame::new()
        .fill(palette.field)
        .stroke(Stroke::new(0.85_f32, palette.hairline))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            let w = ui.available_width().max(1.0_f32);
            ui.set_width(w);
            ui.set_max_width(w);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                ui.label(design::caption("Signatories", palette.muted));
                let endorse_ink = if counts.endorse > 0 {
                    palette.ink_on(theme::GREEN, palette.field)
                } else {
                    palette.muted
                };
                ui.label(
                    RichText::new(format!("{} endorsed", counts.endorse))
                        .size(12.0_f32)
                        .strong()
                        .color(endorse_ink),
                );
                ui.label(RichText::new("·").size(12.0_f32).color(palette.muted));
                let dissent_ink = if counts.dissent > 0 {
                    palette.ink_on(PURPLE, palette.field)
                } else {
                    palette.muted
                };
                ui.label(
                    RichText::new(format!("{} dissented", counts.dissent))
                        .size(12.0_f32)
                        .strong()
                        .color(dissent_ink),
                );
                if counts.withdraw > 0 {
                    ui.label(RichText::new("·").size(12.0_f32).color(palette.muted));
                    ui.label(
                        RichText::new(format!("{} withdrew", counts.withdraw))
                            .size(12.0_f32)
                            .color(palette.muted),
                    );
                }
                if let Some((tag, tint)) = consensus_readout(counts, participant_count) {
                    let ink = tint.map_or(palette.muted, |c| palette.ink_on(c, palette.field));
                    ui.label(RichText::new("·").size(12.0_f32).color(palette.muted));
                    ui.label(
                        RichText::new(tag)
                            .monospace()
                            .size(11.0_f32)
                            .strong()
                            .color(ink),
                    );
                }
                if (counts.total() > 0 || participant_count > 0)
                    && ui.available_width() >= 84.0_f32
                {
                    let bar_w = ui.available_width().clamp(84.0_f32, 168.0_f32);
                    paint_consensus_bar(ui, bar_w, 9.0_f32, counts, participant_count, true);
                }
            });
            ui.add_space(6.0_f32);
            if items.is_empty() {
                if counts.total() > 0 {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Showing an earlier response history page.")
                                .size(12.0_f32)
                                .color(palette.muted),
                        );
                        if ui.link("View current signatories").clicked() {
                            *action = Some(Action::History(false));
                        }
                    });
                } else {
                    ui.label(
                        RichText::new("No signed responses recorded on this edition yet.")
                            .size(12.0_f32)
                            .color(palette.muted),
                    );
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 5.0_f32);
                    for item in &items {
                        let pos = s(item, "position");
                        let (seal_tag, seal_col) = match pos {
                            "endorse" => ("✓ Endorsed", theme::GREEN),
                            "dissent" => ("× Dissented", PURPLE),
                            _ => ("− Withdrew", palette.muted),
                        };
                        let rest_fill = if matches!(pos, "endorse" | "dissent") {
                            palette.wash(seal_col)
                        } else {
                            palette.panel
                        };
                        let seal_ink = palette.ink_on(seal_col, rest_fill);
                        let author = &item["author"];
                        let who = name(author, people);
                        let author_hue = if author["kind"] == "operator" {
                            theme::ACCENT
                        } else {
                            persona_color(s(author, "id"))
                        };
                        let who_col = palette.ink_on(author_hue, rest_fill);
                        let reason = s(item, "reason");
                        let cue = item["decision"]
                            .as_str()
                            .filter(|c| !c.is_empty())
                            .and_then(|call| stance_for_decision(decisions, call));
                        let mut tip = format!("{who} · {seal_tag}");
                        if let Some(ts) = item["at_unix"].as_i64() {
                            tip.push_str(&format!(" · {}", time_label(ts)));
                        }
                        if !reason.is_empty() {
                            tip.push_str(&format!("\n{reason}"));
                        }
                        if let Some(ref c) = cue {
                            if !c.leading.is_empty() {
                                tip.push_str(&format!("\nStance: ↑ {}", c.leading.join(" · ↑ ")));
                            }
                        }
                        let pill_ref = s(item, "reference");
                        ui.push_id(("signatory-pill", pill_ref), |ui| {
                            let bg_slot = ui.painter().add(egui::Shape::Noop);
                            let pill = egui::Frame::new()
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(7)
                                .inner_margin(egui::Margin::symmetric(7, 4))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                                        let _ = paint_sigil_for_author(
                                            ui,
                                            author,
                                            &who,
                                            22.0_f32,
                                            sigils,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&who)
                                                    .size(12.5_f32)
                                                    .strong()
                                                    .color(who_col),
                                            )
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(seal_tag)
                                                    .size(11.5_f32)
                                                    .strong()
                                                    .color(seal_ink),
                                            )
                                            .selectable(false),
                                        );
                                    });
                                });
                            let rect = pill.response.rect;
                            let id = ui.make_persistent_id(("signatory-pill-hit", pill_ref));
                            let resp = ui
                                .interact(rect, id, egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tip);
                            let hovered = resp.hovered() || resp.has_focus();
                            let fill = if hovered {
                                rest_fill.lerp_to_gamma(palette.hover, 0.45_f32)
                            } else {
                                rest_fill
                            };
                            let border = if resp.has_focus() {
                                Stroke::new(1.25_f32, seal_ink)
                            } else if hovered {
                                Stroke::new(1.0_f32, seal_ink.gamma_multiply(0.75_f32))
                            } else {
                                Stroke::new(0.9_f32, palette.border_for(seal_col))
                            };
                            let corner = egui::CornerRadius::same(7);
                            ui.painter().set(
                                bg_slot,
                                egui::Shape::Vec(vec![
                                    egui::epaint::RectShape::filled(rect, corner, fill).into(),
                                    egui::epaint::RectShape::stroke(
                                        rect,
                                        corner,
                                        border,
                                        egui::StrokeKind::Inside,
                                    )
                                    .into(),
                                ]),
                            );
                            if resp.clicked() {
                                *action = Some(Action::Inspect(pill_ref.into()));
                            }
                        });
                    }
                });
            }
        });
}

fn reader(
    ui: &mut Ui,
    detail: &Value,
    operator: &str,
    people: &[Value],
    decisions: &[Value],
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    participant_count: usize,
    history: bool,
    action: &mut Option<Action>,
) {
    let reference = s(detail, "reference");
    let work = s(detail, "work");
    let record = &detail["record"];
    let current = detail["latest"] == reference;
    let current_brief = detail["brief"] == record["brief"];
    let open = detail["ended"] != true;
    let standing = detail["your_position"]["body"]["position"]
        .as_str()
        .is_some_and(|v| v != "withdraw");
    let counts = PositionCounts::from_value(&detail["positions"]);
    let palette = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let sheet = egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(8)
        .inner_margin(egui::Margin {
            left: 16,
            right: 16,
            top: 14,
            bottom: 14,
        })
        .shadow(palette.shadow());
    let surface = sheet
        .show(ui, |ui| {
            let inner_w = ui.available_width().max(1.0_f32);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);

            let can_respond = open && ((current && current_brief) || standing);
            let has_pos = detail["your_position"].is_object();
            let can_revise = open && current;
            let prior_ref = record["previous"].as_str();
            let has_actions = can_respond || can_revise || prior_ref.is_some() || !current;

            let paint_meta_pills = |ui: &mut Ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    design::pill_tag(
                        ui,
                        &format!("Edition {}", version(reference)),
                        theme::ACCENT,
                        true,
                        false,
                    );
                    if !current_brief {
                        design::pill_tag(ui, "Earlier activity brief", palette.muted, false, false);
                    }
                    if let Some(pos) = detail["your_position"]["body"]["position"].as_str() {
                        let (pos_label, pos_color) = match pos {
                            "endorse" => ("Your position · Endorsed", theme::GREEN),
                            "dissent" => ("Your position · Dissented", PURPLE),
                            _ => ("Your position · Withdrew", palette.muted),
                        };
                        design::pill_tag(ui, pos_label, pos_color, false, true);
                    }
                });
            };

            let paint_actions_rtl = |ui: &mut Ui, act: &mut Option<Action>| {
                if can_respond {
                    let clicked = if has_pos {
                        theme::tinted_btn(ui, "Change my position…", theme::ACCENT).clicked()
                    } else {
                        theme::primary_btn(ui, "Record my position…").clicked()
                    };
                    if clicked {
                        *act = Some(Action::Compose(Form::response(
                            work,
                            operator,
                            detail,
                            !current || !current_brief,
                        )));
                    }
                }
                if can_revise
                    && ui
                        .add(
                            egui::Button::new("Revise terms…")
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    *act = Some(Action::Compose(Form::proposal(
                        work,
                        operator,
                        detail,
                        Some(record),
                    )));
                }
                if !current
                    && theme::tinted_btn(ui, "Read latest edition", theme::ACCENT).clicked()
                {
                    *act = Some(Action::Edition(s(detail, "latest").into()));
                }
                if let Some(prior) = prior_ref {
                    if theme::ghost_btn(ui, "Previous edition").clicked() {
                        *act = Some(Action::Edition(prior.into()));
                    }
                }
            };

            if has_actions && inner_w >= 540.0_f32 {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        paint_actions_rtl(ui, action);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), paint_meta_pills);
                    });
                });
            } else {
                paint_meta_pills(ui);
                if has_actions {
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        if can_respond {
                            let clicked = if has_pos {
                                theme::tinted_btn(ui, "Change my position…", theme::ACCENT)
                                    .clicked()
                            } else {
                                theme::primary_btn(ui, "Record my position…").clicked()
                            };
                            if clicked {
                                *action = Some(Action::Compose(Form::response(
                                    work,
                                    operator,
                                    detail,
                                    !current || !current_brief,
                                )));
                            }
                        }
                        if can_revise
                            && ui
                                .add(
                                    egui::Button::new("Revise terms…")
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        {
                            *action = Some(Action::Compose(Form::proposal(
                                work,
                                operator,
                                detail,
                                Some(record),
                            )));
                        }
                        if !current
                            && theme::tinted_btn(ui, "Read latest edition", theme::ACCENT).clicked()
                        {
                            *action = Some(Action::Edition(s(detail, "latest").into()));
                        }
                        if let Some(prior) = prior_ref {
                            if theme::ghost_btn(ui, "Previous edition").clicked() {
                                *action = Some(Action::Edition(prior.into()));
                            }
                        }
                    });
                }
            }

            ui.add_space(8.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(s(record, "title"))
                        .strong()
                        .size(21.0_f32)
                        .color(palette.text),
                )
                .wrap(),
            );
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.label(RichText::new("Proposed by").small().color(palette.muted));
                author_chip_inline(ui, &record["author"], people, sigils, 22.0_f32, true, true);
            });
            ui.add_space(9.0_f32);
            signatory_seal_strip(
                ui,
                detail,
                counts,
                people,
                decisions,
                sigils,
                participant_count,
                action,
            );
            ui.add_space(10.0_f32);
            ui.label(design::caption("Scope", palette.muted));
            ui.add_space(2.0_f32);
            ui.add(egui::Label::new(s(record, "scope")).wrap());
            ui.add_space(9.0_f32);
            let terms_text = s(record, "terms");
            let clauses = split_agreement_clauses(terms_text);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.label(design::caption("Terms", palette.muted));
                if clauses.len() > 1 {
                    ui.label(
                        RichText::new(format!(
                            "· {}",
                            counted(clauses.len() as u64, "clause", "clauses")
                        ))
                        .monospace()
                        .size(10.5_f32)
                        .color(palette.muted),
                    );
                }
            });
            ui.add_space(3.0_f32);
            egui::Frame::new()
                .fill(palette.field)
                .stroke(Stroke::new(0.85_f32, palette.hairline))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.0_f32));
                    if clauses.len() > 1 {
                        for (idx, clause) in clauses.iter().enumerate() {
                            if idx > 0 {
                                ui.add_space(5.0_f32);
                                design::divider_h(ui);
                                ui.add_space(5.0_f32);
                            }
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                ui.label(
                                    RichText::new(format!("{:02}", idx + 1))
                                        .monospace()
                                        .size(11.0_f32)
                                        .strong()
                                        .color(palette.muted),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*clause)
                                            .size(14.5_f32)
                                            .color(palette.text),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(terms_text)
                                    .size(14.5_f32)
                                    .color(palette.text),
                            )
                            .wrap(),
                        );
                    }
                });
        })
        .response
        .rect;
    design::specimen_card_chrome(
        ui.painter(),
        surface,
        8.0_f32,
        Some(theme::ACCENT),
        palette,
        dark,
    );
    ui.add_space(14.0_f32);
    if counts.total() > 0 {
        let mut view_history = history;
        if ui.available_width() >= 420.0_f32 {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if design::segmented_tabs(
                        ui,
                        ("agreement-responses-mode", reference),
                        &mut view_history,
                        &[
                            (false, "Current", Some(counts.total() as usize)),
                            (true, "History", None),
                        ],
                        Some(theme::ACCENT),
                    ) {
                        *action = Some(Action::History(view_history));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(design::caption("Signed responses", palette.muted));
                    });
                });
            });
        } else {
            ui.label(design::caption("Signed responses", palette.muted));
            ui.add_space(4.0_f32);
            if design::segmented_tabs(
                ui,
                ("agreement-responses-mode", reference),
                &mut view_history,
                &[
                    (false, "Current", Some(counts.total() as usize)),
                    (true, "History", None),
                ],
                Some(theme::ACCENT),
            ) {
                *action = Some(Action::History(view_history));
            }
        }
        ui.add_space(4.0_f32);
        design::divider_h(ui);
        ui.add_space(8.0_f32);
    } else {
        design::section_header(ui, "Signed responses", None);
    }
    if detail["total"] == 0 {
        design::state_card(
            ui,
            design::StateKind::Empty,
            "No signed responses yet",
            "No one has recorded a position on this edition.",
            |_| {},
        );
        return;
    }
    for item in detail["items"].as_array().into_iter().flatten() {
        let (label, color) = match s(item, "position") {
            "endorse" => ("Endorsed", theme::GREEN),
            "dissent" => ("Dissented", PURPLE),
            _ => ("Withdrew", palette.muted),
        };
        let accent = palette.ink(color);
        ui.push_id(s(item, "reference"), |ui| {
            let resp_rect = egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(
                    1.0_f32,
                    palette.border.lerp_to_gamma(accent, 0.25_f32),
                ))
                .corner_radius(7)
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .shadow(palette.shadow())
                .show(ui, |ui| {
                    let inner_w = ui.available_width().max(1.0_f32);
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        theme::badge(ui, label, color);
                        author_chip_inline(
                            ui,
                            &item["author"],
                            people,
                            sigils,
                            22.0_f32,
                            false,
                            true,
                        );
                        if let Some(ts) = item["at_unix"].as_i64() {
                            ui.label(
                                RichText::new(time_label(ts))
                                    .small()
                                    .color(palette.muted),
                            );
                        }
                        if item["latest"] == false {
                            theme::badge(ui, "Earlier position", palette.muted);
                        }
                    });
                    let reason = s(item, "reason");
                    if !reason.is_empty() {
                        ui.add_space(5.0_f32);
                        ui.add(egui::Label::new(reason).wrap());
                    }
                    if let Some(cue) = item["decision"]
                        .as_str()
                        .filter(|c| !c.is_empty())
                        .and_then(|call| stance_for_decision(decisions, call))
                    {
                        ui.add_space(6.0_f32);
                        let leading_ink = palette.ink(TEAL);
                        egui::Frame::new()
                            .fill(palette.field)
                            .stroke(Stroke::new(0.75_f32, palette.border))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(1.0_f32));
                                if !cue.leading.is_empty() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                                        ui.label(
                                            RichText::new("STANCE")
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(palette.muted),
                                        );
                                        for drive in cue.leading.iter().take(3) {
                                            ui.label(
                                                RichText::new(format!("↑ {drive}"))
                                                    .small()
                                                    .strong()
                                                    .color(leading_ink),
                                            );
                                        }
                                    });
                                }
                                if !cue.effect.is_empty() {
                                    if !cue.leading.is_empty() {
                                        ui.add_space(2.0_f32);
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("“{}”", cue.effect))
                                                .italics()
                                                .small()
                                                .color(palette.text),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    }
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("View signed record").clicked() {
                            *action = Some(Action::Inspect(s(item, "reference").into()));
                        }
                        if let Some(call) = item["decision"].as_str().filter(|c| !c.is_empty()) {
                            if ui.small_button("Decision ↗").clicked() {
                                *action = Some(Action::Inspect(format!("experience:{call}@1")));
                            }
                        }
                    });
                })
                .response
                .rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(resp_rect.left() + 1.0_f32, resp_rect.top() + 5.0_f32),
                    egui::pos2(resp_rect.left() + 3.5_f32, resp_rect.bottom() - 5.0_f32),
                ),
                1.5_f32,
                accent,
            );
            ui.add_space(6.0_f32);
        });
    }
    if let Some(offset) = pager(ui, detail) {
        *action = Some(Action::ResponsePage(offset));
    }
}
