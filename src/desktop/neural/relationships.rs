//! Inspect an account from its author's perspective and trace it back to the exchange.
mod map;
mod reader;
use super::*;
use ai_personas::neural::{
    self,
    relationships::{self as records, Contact, History, Kind, Page},
};
use std::{
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
};

const PAGE: usize = 6;

struct View {
    contacts: Arc<Vec<Value>>,
    selected: Option<Contact>,
    history: Value,
    account: Value,
    trace: Option<Value>,
}

fn fetch(
    root: &Path,
    owner: &str,
    chosen: Option<Contact>,
    cached: Option<Arc<Vec<Value>>>,
    encounter_offset: usize,
    revision_offset: usize,
    trace_reference: Option<&str>,
) -> neural::Result<View> {
    let db = data::open(root)?;
    let contacts = match cached {
        Some(items) => items,
        None => {
            let index = records::contacts(
                &db,
                owner,
                &Page {
                    offset: 0,
                    page_size: usize::MAX,
                },
            )?;
            Arc::new(serde_json::from_value(index["items"].clone())?)
        }
    };
    let selected = match chosen {
        Some(person) => Some(person),
        None => contacts
            .iter()
            .find(|r| r["note"]["status"] == "current")
            .or_else(|| contacts.first())
            .map(|r| serde_json::from_value(r["counterpart"].clone()))
            .transpose()?,
    };
    let mut history = Value::Null;
    let mut account = Value::Null;
    if let Some(person) = &selected {
        history = records::history(
            &db,
            owner,
            &History {
                counterpart: person.clone(),
                page: Page {
                    offset: encounter_offset,
                    page_size: PAGE,
                },
                revision_offset,
            },
        )?;
        if let Some(reference) = history["current"]["reference"].as_str() {
            account = neural::context::read(&db, reference, None, None)?["record"].take();
        }
    }
    Ok(View {
        contacts,
        selected,
        history,
        account,
        trace: trace_reference
            .map(|r| records::trace(&db, r))
            .transpose()?,
    })
}

#[derive(Default)]
pub(super) struct Panel {
    map: map::Map,
    seen_cursor: Option<i64>,
    owner: String,
    selected: Option<Contact>,
    contacts: Option<Arc<Vec<Value>>>,
    result: Option<Result<View, String>>,
    pending: Option<Receiver<Result<View, String>>>,
    filter: String,
    tab: usize,
    tab_user_chosen: bool,
    encounters: usize,
    revisions: usize,
    trace_reference: Option<String>,
    trace_start: usize,
    recipient_start: usize,
    exchanges: Vec<String>,
}

enum Action {
    Agreement { work: String, edition: String },
    Refresh,
    Select(Contact),
    Reverse(String),
    Inspect(String),
    Raw(String),
    Trace(String),
    Page { encounters: usize, revisions: usize },
}

impl Panel {
    fn select(&mut self, owner: &str, person: Option<Contact>) {
        if self.owner != owner {
            self.map = Default::default();
            self.contacts = None;
        }
        self.owner = owner.into();
        self.selected = person;
        self.encounters = 0;
        self.revisions = 0;
        self.trace_reference = None;
        self.trace_start = 0;
        self.recipient_start = 0;
        self.filter.clear();
        self.exchanges.clear();
        self.tab = 0;
        self.tab_user_chosen = false;
    }
    fn load(&mut self, ctx: &egui::Context, root: &Path) {
        let (sender, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.result = None;
        let (ctx, root, owner, chosen, cached, start, revision) = (
            ctx.clone(),
            root.to_owned(),
            self.owner.clone(),
            self.selected.clone(),
            self.contacts.clone(),
            self.encounters,
            self.revisions,
        );
        let trace = if self.tab == 3 {
            self.trace_reference.clone()
        } else {
            None
        };
        std::thread::spawn(move || {
            let answer = fetch(
                &root,
                &owner,
                chosen,
                cached,
                start,
                revision,
                trace.as_deref(),
            )
            .map_err(|e| e.to_string());
            let _ = sender.send(answer);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        let answer = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The relationship reader closed.".into()),
        };
        if let Ok(view) = &answer {
            self.selected.clone_from(&view.selected);
            self.contacts = Some(view.contacts.clone());
            if !self.tab_user_chosen
                && self.tab == 0
                && view.account.is_null()
                && view.history["total"].as_u64().unwrap_or(0) > 0
            {
                self.tab = 1;
            }
        }
        self.result = Some(answer);
        self.pending = None;
    }
    fn show(
        &mut self,
        ui: &mut Ui,
        status: &Value,
        events: &[Value],
        page_scrolls: bool,
        paint_sigil: &dyn Fn(&Ui, egui::Rect, &str),
    ) -> Option<Action> {
        self.poll();
        let view = match &self.result {
            Some(Ok(report)) => report,
            Some(Err(message)) => {
                ui.colored_label(theme::palette(ui).ink(theme::ACCENT), message);
                return ui.button("Try again").clicked().then_some(Action::Refresh);
            }
            None => {
                ui.horizontal(|ui| {
                    design::inline_calm_spinner(ui, 15.0_f32, theme::palette(ui).accent);
                    ui.label("Reading relationship history…");
                });
                return None;
            }
        };
        let mut action = None;
        let selected = view.selected.as_ref();
        ui.horizontal_wrapped(|ui| {
            ui.label("Counterpart");
            egui::ComboBox::from_id_salt(("relationship-contact", &self.owner))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .selected_text(
                    selected
                        .map(|p| contact_label(status, p))
                        .unwrap_or_else(|| "Choose a person".into()),
                )
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Find a name or role"),
                    );
                    let term = self.filter.trim().to_lowercase();
                    for row in view.contacts.iter() {
                        let Ok(p) = serde_json::from_value::<Contact>(row["counterpart"].clone())
                        else {
                            continue;
                        };
                        let label = contact_label(status, &p);
                        if (label.to_lowercase().contains(&term)
                            || p.id.to_lowercase().contains(&term))
                            && ui.selectable_label(selected == Some(&p), label).clicked()
                        {
                            action = Some(Action::Select(p));
                            ui.close();
                        }
                    }
                });
            if ui.small_button("Refresh").clicked() {
                action = Some(Action::Refresh);
            }
        });
        let Some(person) = selected else {
            ui.add_space(10.0_f32);
            ui.label("No exchanges with a named counterpart have been recorded for this persona.");
            return action;
        };
        let owner = name(status, &self.owner);
        let partner = if person.kind == Kind::Persona {
            name(status, &person.id)
        } else {
            &person.id
        };
        let row = view.contacts.iter().find(|r| {
            r["counterpart"]["id"] == person.id && r["counterpart"]["kind"] == role(person.kind)
        });
        ui.add_space(7.0_f32);
        let section_id = (
            "relationship-content",
            &self.owner,
            &person.id,
            role(person.kind),
            self.tab,
        );
        people::scroll_section(ui, section_id, page_scrolls, |ui| {
            card(ui).show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 1.0_f32).max(0.0_f32));
                let p = theme::palette(ui);
                ui.horizontal_wrapped(|ui| {
                    let (owner_rect, _) =
                        ui.allocate_exact_size(egui::vec2(34.0_f32, 34.0_f32), egui::Sense::hover());
                    paint_sigil(ui, owner_rect, &self.owner);
                    ui.label(RichText::new("→").monospace().size(13.0_f32).color(p.muted));
                    let (partner_rect, _) =
                        ui.allocate_exact_size(egui::vec2(34.0_f32, 34.0_f32), egui::Sense::hover());
                    match person.kind {
                        Kind::Persona => paint_sigil(ui, partner_rect, &person.id),
                        Kind::Operator => {
                            let c = partner_rect.center();
                            let r = 17.0_f32;
                            let blue = p.ink(theme::BLUE);
                            ui.painter().circle_filled(c, r, p.plinth);
                            ui.painter().circle_stroke(
                                c,
                                r - 0.75_f32,
                                Stroke::new(1.25_f32, blue.gamma_multiply(0.7_f32)),
                            );
                            theme::paint_icon(
                                ui.painter(),
                                egui::Rect::from_center_size(c, egui::Vec2::splat(19.0_f32)),
                                theme::Icon::People,
                                blue,
                            );
                        }
                    }
                    ui.label(
                        RichText::new(format!("{owner}’s view of {partner}"))
                            .size(18.0_f32)
                            .strong(),
                    );
                    if person.kind == Kind::Persona
                        && ui
                            .small_button("Switch viewpoint")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Read {partner}’s own account of {owner}"))
                            .clicked()
                    {
                        action = Some(Action::Reverse(person.id.clone()));
                    }
                });
                if let Some(row) = row {
                    ui.add_space(5.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        theme::badge(ui, &format!("{} sent", row["sent"]), TEAL);
                        theme::badge(ui, &format!("{} received", row["received"]), PURPLE);
                        ui.small(format!(
                            "{} activity-wide  ·  {} {}",
                            row["shared_in_activity"],
                            row["activity_count"],
                            if row["activity_count"] == 1 {
                                "activity"
                            } else {
                                "activities"
                            }
                        ));
                        if ui.available_width() > 225.0_f32 {
                            ui.add_space(12.0_f32);
                            reader::markers(ui, &view.history, &mut action);
                        }
                    });
                }
            });
            ui.add_space(6.0_f32);
            let history = &view.history;
            let p = theme::palette(ui);
            let mut tabs: Vec<(usize, &str, Option<usize>)> = vec![
                (0, "Account", None),
                (
                    1,
                    "Encounters",
                    Some(history["total"].as_u64().unwrap_or(0) as usize),
                ),
                (
                    2,
                    "Revisions",
                    Some(history["revision_count"].as_u64().unwrap_or(0) as usize),
                ),
            ];
            let current_trace_ref = history["current"]["reference"].as_str();
            if current_trace_ref.is_some() {
                tabs.push((3, "Decision trace", None));
            }
            if design::segmented_tabs(
                ui,
                ("relationship-tabs", &self.owner, &person.id),
                &mut self.tab,
                &tabs,
                None,
            ) {
                self.tab_user_chosen = true;
                if self.tab == 3 {
                    if let Some(r) = current_trace_ref {
                        action = Some(Action::Trace(r.to_owned()));
                    }
                }
            }
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(8.0_f32);
            match self.tab {
                1 => {
                    for entry in items(history, "encounters") {
                        let ref_str = s(entry, "reference");
                        ui.push_id(ref_str, |ui| {
                            row_card(ui).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let direction = match s(entry, "direction") {
                                    "received" => format!("From {partner}"),
                                    "sent" => format!("To {partner}"),
                                    _ => format!("Shared by {partner}"),
                                };
                                let dir_color = match s(entry, "direction") {
                                    "received" => PURPLE,
                                    "sent" => TEAL,
                                    _ => p.muted,
                                };
                                ui.horizontal_wrapped(|ui| {
                                    theme::badge(ui, &direction, dir_color);
                                    ui.strong(title(s(entry, "kind")));
                                    ui.label(
                                        RichText::new(s(entry, "created_utc"))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                });
                                if let Some(ev) = reader::event(events, ref_str) {
                                    let body = &ev["body"];
                                    if let Some(extract) = [
                                        "text",
                                        "reason",
                                        "title",
                                        "contribution",
                                        "finding",
                                        "description",
                                    ]
                                    .iter()
                                    .find_map(|key| {
                                        body[*key].as_str().filter(|v| !v.trim().is_empty())
                                    }) {
                                        let clean = map::strip_inline_markdown(extract);
                                        ui.add_space(3.0_f32);
                                        ui.add(
                                            egui::Label::new(widgets::short_text(&clean, 150))
                                                .truncate(),
                                        )
                                        .on_hover_text(widgets::short_text(&clean, 480));
                                    }
                                }
                                ui.add_space(2.0_f32);
                                ui.label(
                                    RichText::new(excerpt(
                                        work_name(status, s(entry, "work")),
                                        110,
                                    ))
                                    .small()
                                    .color(p.muted),
                                )
                                .on_hover_text(work_name(status, s(entry, "work")));
                                ui.add_space(4.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    link(ui, "Open exchange ↗", &entry["reference"], &mut action);
                                    link(ui, "In reply to ↗", &entry["linked_to"], &mut action);
                                });
                            });
                            ui.add_space(6.0_f32);
                        });
                    }
                    if let Some(offset) =
                        pager(ui, self.encounters, history["total"].as_u64().unwrap_or(0))
                    {
                        action = Some(Action::Page {
                            encounters: offset,
                            revisions: self.revisions,
                        });
                    }
                }
                2 => {
                    if history["revision_count"] == 0 {
                        ui.weak("No personal account has been recorded.");
                    }
                    for revision in items(history, "revisions") {
                        ui.push_id(s(revision, "reference"), |ui| {
                            row_card(ui).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.strong(format!("Revision {}", revision["revision"]));
                                    let retired = revision["status"] == "retired";
                                    design::pill_tag(
                                        ui,
                                        if retired {
                                            "Retired"
                                        } else {
                                            "Authored account"
                                        },
                                        if retired { p.muted } else { theme::BLUE },
                                        false,
                                        false,
                                    );
                                    if revision["reference"] == history["current"]["reference"] {
                                        theme::badge(ui, "Latest", TEAL);
                                    }
                                    if ui
                                        .small_button("Decision trace")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action =
                                            Some(Action::Trace(s(revision, "reference").into()));
                                    }
                                    link(
                                        ui,
                                        "Read this revision ↗",
                                        &revision["reference"],
                                        &mut action,
                                    );
                                });
                                ui.add_space(3.0_f32);
                                let work = work_name(status, s(revision, "work"));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(work, 110))
                                            .size(theme::SMALL_TEXT)
                                            .color(p.muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(work);
                            });
                            ui.add_space(6.0_f32);
                        });
                    }
                    if let Some(offset) = pager(
                        ui,
                        self.revisions,
                        history["revision_count"].as_u64().unwrap_or(0),
                    ) {
                        action = Some(Action::Page {
                            encounters: self.encounters,
                            revisions: offset,
                        });
                    }
                }
                3 => {
                    if let Some(trace) = &view.trace {
                        let rev = s(trace, "reference").rsplit('@').next().unwrap_or_default();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(format!("Revision {rev}"));
                            theme::badge(
                                ui,
                                &format!("{} cue decisions", trace["cue_decisions"]),
                                PURPLE,
                            );
                            theme::badge(
                                ui,
                                &format!("{} full-body decisions", trace["body_decisions"]),
                                TEAL,
                            );
                        });
                        if let Some(reads) = trace["recipient_inputs"]
                            .as_array()
                            .filter(|v| !v.is_empty())
                        {
                            ui.add_space(6.0_f32);
                            row_card(ui).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                egui::CollapsingHeader::new(format!(
                                    "Shared edition received in {} peer {}",
                                    reads.len(),
                                    if reads.len() == 1 {
                                        "decision"
                                    } else {
                                        "decisions"
                                    }
                                ))
                                .id_salt(("shared-edition-inputs", s(trace, "reference")))
                                .show(ui, |ui| {
                                    for input in reads.iter().skip(self.recipient_start).take(PAGE)
                                    {
                                        ui.push_id(s(input, "decision"), |ui| {
                                            ui.add_space(4.0_f32);
                                            egui::Frame::new()
                                                .fill(p.field)
                                                .stroke(Stroke::new(0.85_f32, p.border))
                                                .corner_radius(6)
                                                .inner_margin(egui::Margin::symmetric(10, 7))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    ui.strong(format!(
                                                        "{} · {}",
                                                        name(status, s(input, "reader")),
                                                        s(input, "accepted_utc")
                                                    ));
                                                    let work = work_name(status, s(input, "work"));
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(excerpt(work, 90))
                                                                .size(theme::SMALL_TEXT)
                                                                .color(p.muted),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(work);
                                                    ui.add_space(3.0_f32);
                                                    ui.horizontal_wrapped(|ui| {
                                                        link(
                                                            ui,
                                                            "Owner’s message ↗",
                                                            &input["shared_via"],
                                                            &mut action,
                                                        );
                                                        link(
                                                            ui,
                                                            "Recipient input ↗",
                                                            &input["input"],
                                                            &mut action,
                                                        );
                                                        link(
                                                            ui,
                                                            "Recipient decision ↗",
                                                            &input["decision"],
                                                            &mut action,
                                                        );
                                                    });
                                                });
                                        });
                                    }
                                    if let Some(next) =
                                        pager(ui, self.recipient_start, reads.len() as u64)
                                    {
                                        self.recipient_start = next;
                                    }
                                });
                            });
                        }
                        ui.add_space(6.0_f32);
                        let decisions = trace["decisions"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        for row in decisions.iter().skip(self.trace_start).take(PAGE) {
                            ui.push_id(s(row, "decision"), |ui| {
                                row_card(ui).show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let work = work_name(status, s(row, "work"));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(excerpt(work, 100)).strong())
                                            .on_hover_text(work);
                                        ui.label(
                                            RichText::new(s(row, "accepted_utc"))
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(p.muted),
                                        );
                                    });
                                    ui.add_space(4.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                                        for signal in
                                            items(row, "signals").filter_map(Value::as_str)
                                        {
                                            let (label, tone) = match signal {
                                                "authored" => ("Authored revision", TEAL),
                                                "cue" => ("Address supplied", PURPLE),
                                                "selected_body" => ("Selected body received", TEAL),
                                                "read_body" => ("Read result received", theme::BLUE),
                                                "returned_body" => {
                                                    ("Write result received", theme::GREEN)
                                                }
                                                "selected_for_next" => {
                                                    ("Selected for next input", theme::ACCENT)
                                                }
                                                "requested_read" => ("Requested read", theme::BLUE),
                                                "revised_from" => {
                                                    ("Revised from this version", PURPLE)
                                                }
                                                "cited_in_message" => {
                                                    ("Cited in peer message", theme::ACCENT)
                                                }
                                                _ => (signal, p.muted),
                                            };
                                            design::pill_tag(ui, label, tone, false, false);
                                        }
                                    });
                                    ui.add_space(5.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        link(ui, "Open input ↗", &row["input"], &mut action);
                                        link(ui, "Open decision ↗", &row["decision"], &mut action);
                                    });
                                });
                                ui.add_space(6.0_f32);
                            });
                        }
                        if let Some(next) = pager(ui, self.trace_start, decisions.len() as u64) {
                            self.trace_start = next;
                        }
                    }
                }
                _ => {
                    let note = &view.account;
                    if note.is_null() {
                        row_card(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(format!(
                                    "{owner} has no saved account of working with {partner}."
                                ))
                                .wrap(),
                            );
                            ui.add_space(6.0_f32);
                            if ui
                                .button("Browse their encounters")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.tab = 1;
                                self.tab_user_chosen = true;
                            }
                        });
                        return;
                    }
                    row_card(ui).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            eyebrow(
                                ui,
                                if note["status"] == "retired" {
                                    "Retired account"
                                } else {
                                    "Personal account"
                                },
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Revision {}",
                                    history["current"]["revision"]
                                ))
                                .monospace()
                                .size(11.0_f32)
                                .color(p.muted),
                            );
                        });
                        ui.add_space(4.0_f32);
                        if note["status"] == "retired" {
                            ui.add(egui::Label::new(s(note, "reason")).wrap());
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(s(note, "interpretation")).size(16.0_f32),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0_f32);
                            eyebrow(ui, "Scope and uncertainty");
                            ui.add(egui::Label::new(s(note, "scope")).wrap());
                            ui.add_space(8.0_f32);
                            eyebrow(ui, "Cited experiences");
                            ui.add_space(2.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                for citation in items(note, "evidence") {
                                    let reference = s(citation, "experience");
                                    let label = format!(
                                        "{} · {}",
                                        title(s(citation, "kind")),
                                        reference
                                            .trim_start_matches("experience:")
                                            .trim_end_matches("@1")
                                    );
                                    link(ui, &label, &citation["experience"], &mut action);
                                }
                            });
                        }
                        if let Some(call) = note["decision"].as_str() {
                            ui.add_space(8.0_f32);
                            if ui
                                .small_button("Open authoring decision ↗")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(Action::Inspect(format!("experience:{call}@1")));
                            }
                        }
                    });
                }
            }
        });
        action
    }
}

fn name<'a>(status: &'a Value, id: &'a str) -> &'a str {
    items(status, "personas")
        .find(|p| p["body"]["id"] == id)
        .and_then(|p| p["body"]["label"].as_str())
        .unwrap_or(id)
}
pub(super) fn work_name<'a>(status: &'a Value, id: &'a str) -> &'a str {
    items(status, "work")
        .find(|p| p["body"]["id"] == id)
        .map(|p| activity_title(&p["body"]))
        .unwrap_or(id)
}
fn role(kind: Kind) -> &'static str {
    match kind {
        Kind::Persona => "persona",
        Kind::Operator => "operator",
    }
}
fn contact_label(status: &Value, p: &Contact) -> String {
    match p.kind {
        Kind::Persona => format!("{} · Persona", name(status, &p.id)),
        Kind::Operator => format!("{} · Operator", p.id),
    }
}
fn items<'a>(value: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    value[field].as_array().into_iter().flatten()
}
fn row_card(ui: &Ui) -> egui::Frame {
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .shadow(p.shadow())
}
fn link(ui: &mut Ui, label: &str, reference: &Value, action: &mut Option<Action>) {
    if let Some(reference) = reference.as_str() {
        if ui
            .small_button(label)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(reference)
            .clicked()
        {
            *action = Some(Action::Inspect(reference.into()));
        }
    }
}
fn pager(ui: &mut Ui, start: usize, total: u64) -> Option<usize> {
    if total <= PAGE as u64 {
        return None;
    }
    let range = format!(
        "{}–{} of {total}",
        start + 1,
        (start as u64 + PAGE as u64).min(total)
    );
    let (prev, next) = design::editorial_pager(
        ui,
        &range,
        start > 0,
        (start + PAGE) < total as usize,
    );
    if prev {
        Some(start.saturating_sub(PAGE))
    } else if next {
        Some(start + PAGE)
    } else {
        None
    }
}

fn is_relationship_event_kind(kind: &str) -> bool {
    matches!(
        kind,
        "invitation"
            | "invitation_response"
            | "message"
            | "reply"
            | "user_message"
            | "requester_message"
            | "requester_review"
            | "contribution_proposal"
            | "handoff_offered"
            | "handoff_resolved"
            | "asset_feedback"
            | "user_acceptance"
            | "requirements_amended"
            | "commitment_changed"
            | "delivery"
            | "outcome_changed"
            | "package_review"
            | "participation_left"
            | "responsibility_accepted"
            | "agreement_proposed"
            | "agreement_response"
    )
}

impl App {
    fn relationships_affected_since(&self, seen_cursor: i64) -> bool {
        if seen_cursor <= 0 || self.cursor < seen_cursor {
            return true;
        }
        let last_seq = self
            .events
            .last()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0);
        if last_seq < self.cursor {
            return true;
        }
        if let Some(first_seq) = self.events.first().and_then(|e| e["event"].as_i64()) {
            if first_seq > seen_cursor + 1 {
                return true;
            }
        }
        let persona = self.persona.as_str();
        let trace_active =
            self.relationships.tab == 3 && self.relationships.trace_reference.is_some();
        let mut persona_works: Option<BTreeSet<&str>> = None;
        for e in self.events.iter().rev() {
            let Some(seq) = e["event"].as_i64() else {
                continue;
            };
            if seq <= seen_cursor {
                break;
            }
            let actor = s(e, "actor");
            let target = s(e, "target");
            if actor == persona || target == persona {
                return true;
            }
            let kind = s(e, "kind");
            let body = &e["body"];
            if kind == "asset_feedback" && s(body, "recipient") == persona {
                return true;
            }
            if kind == "handoff_resolved"
                && (s(body, "from") == persona || s(body, "to") == persona)
            {
                return true;
            }
            if trace_active && kind == "tool_result" && s(body, "tool") == "asset.read" {
                return true;
            }
            let work_scoped_event = is_relationship_event_kind(kind)
                && (target == "*"
                    || matches!(kind, "asset_feedback" | "handoff_resolved" | "user_acceptance"));
            if work_scoped_event {
                let works = persona_works.get_or_insert_with(|| {
                    self.records("participation")
                        .iter()
                        .filter(|p| p["body"]["persona"] == persona)
                        .map(|p| s(&p["body"], "work"))
                        .filter(|w| !w.is_empty())
                        .collect()
                });
                if works.contains(s(e, "work")) {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn show_relationships(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.relationships.owner != self.persona {
            self.relationships.select(&self.persona, None);
            self.relationships.seen_cursor = Some(self.cursor);
            self.relationships.load(&ctx, &self.root);
        }
        self.relationships.poll();
        if self.relationships.seen_cursor != Some(self.cursor)
            && self.relationships.pending.is_none()
        {
            let should_reload = match self.relationships.seen_cursor {
                None => true,
                Some(seen) => self.relationships_affected_since(seen),
            };
            self.relationships.seen_cursor = Some(self.cursor);
            if should_reload {
                self.relationships.contacts = None;
                let prior = self.relationships.result.take();
                self.relationships.load(&ctx, &self.root);
                self.relationships.result = prior;
            }
        }
        let profile = self.tool == Some(Tool::Profile)
            && self.profile_view == people::ProfileView::Connections;
        let page_scrolls = profile && Self::constrained_sheet_layout(ui);
        let on_map = profile && !self.relationships.map.detail;
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let mut panel = std::mem::take(&mut self.relationships);
        let mut back_to_map = false;
        let selected = if on_map {
            match &panel.result {
                Some(Ok(view)) => panel.map.show(
                    ui,
                    &self.snapshot.status,
                    &self.persona,
                    &view.contacts,
                    &self.events,
                    &self.flow_ledger,
                    page_scrolls,
                    &|ui, rect, id| self.paint_persona_sigil(ui, rect, id, work_filter),
                ),
                Some(Err(error)) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    ui.button("Retry").clicked().then_some(Action::Refresh)
                }
                None => {
                    ui.horizontal(|ui| {
                        design::inline_calm_spinner(ui, 15.0_f32, theme::palette(ui).accent);
                        ui.weak("Loading contacts…");
                    });
                    None
                }
            }
        } else {
            if profile && ui.link("← All contacts").clicked() {
                panel.map.detail = false;
                panel.exchanges.clear();
                back_to_map = true;
                None
            } else {
                panel.show(
                    ui,
                    &self.snapshot.status,
                    &self.events,
                    page_scrolls,
                    &|ui, rect, id| self.paint_persona_sigil(ui, rect, id, work_filter),
                )
            }
        };
        self.relationships = panel;
        if back_to_map {
            return;
        }
        let allow_escape = self.dialog.is_none() && !self.workspace_find.open;
        let reading = reader::show(
            &ctx,
            &self.snapshot.status,
            &self.events,
            &mut self.relationships.exchanges,
            allow_escape,
        );
        match reading.or(selected) {
            Some(Action::Inspect(reference))
                if reader::event(&self.events, &reference).is_some() =>
            {
                if self.relationships.exchanges.last() != Some(&reference) {
                    self.relationships.exchanges.push(reference);
                }
                return;
            }
            Some(Action::Inspect(reference) | Action::Raw(reference)) => {
                self.relationships.exchanges.clear();
                self.open_resource(&ctx, reference);
                return;
            }
            Some(Action::Agreement { work, edition }) => {
                self.relationships.exchanges.clear();
                self.select_activity(&work);
                self.show_agreements(Some(edition));
                return;
            }
            Some(Action::Trace(reference)) => {
                self.relationships.tab = 3;
                self.relationships.trace_reference = Some(reference);
                self.relationships.trace_start = 0;
                self.relationships.recipient_start = 0;
            }
            Some(Action::Refresh) => {
                self.relationships.contacts = None;
            }
            Some(Action::Select(person)) => {
                self.relationships.select(&self.persona, Some(person));
                if on_map {
                    self.relationships.map.detail = true;
                    self.relationships.tab = 1;
                }
            }
            Some(Action::Reverse(next)) => {
                let old = Contact::persona(&self.persona);
                self.persona = next;
                self.relationships.select(&self.persona, Some(old));
                if profile {
                    self.relationships.map.detail = true;
                    self.relationships.tab = 1;
                }
            }
            Some(Action::Page {
                encounters,
                revisions,
            }) => {
                self.relationships.encounters = encounters;
                self.relationships.revisions = revisions;
            }
            None => return,
        }
        self.relationships.load(&ctx, &self.root);
    }
}
