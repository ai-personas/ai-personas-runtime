//! An operator-facing reading of the opening brief and the local activity journal.
use super::*;
use ai_personas::neural::intake::{inspect, Page};
use std::path::Path;

const ROWS: usize = 8;
type Report = Result<Value, String>;
pub(super) struct Window {
    work: String,
    reader: Option<mpsc::Receiver<Report>>,
    report: Option<Report>,
}

fn format_utc_stamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(ts) = trimmed.parse::<i64>() {
        if ts > 0 {
            return time_label(ts);
        }
    }
    if let Some((date, rest)) = trimmed.split_once('T') {
        let time = rest
            .trim_end_matches('Z')
            .split('.')
            .next()
            .unwrap_or(rest);
        let hm = if time.len() >= 5 && time.is_char_boundary(5) {
            &time[..5]
        } else {
            time
        };
        if date.len() == 10 && !hm.is_empty() {
            return format!("{date} {hm} UTC");
        }
    }
    trimmed.to_owned()
}

fn actor_display_label<'a>(app: &'a App, id: &'a str) -> &'a str {
    if app.home_index.persona_labels.contains_key(id) {
        app.label(id)
    } else if id == "user" {
        "Operator"
    } else if id.is_empty() {
        "Workspace"
    } else {
        app.label(id)
    }
}

fn paint_actor_micro(ui: &mut Ui, app: &App, id: &str, work: &str) {
    let p = theme::palette(ui);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0_f32), egui::Sense::hover());
    if !id.is_empty() && app.home_index.persona_labels.contains_key(id) {
        app.paint_persona_sigil(ui, rect, id, (!work.is_empty()).then_some(work));
    } else {
        let icon = if id == "user" || id == "operator" {
            Icon::People
        } else {
            Icon::Activity
        };
        let tone = if id == "user" || id == "operator" {
            p.ink(theme::ACCENT)
        } else {
            p.muted
        };
        ui.painter().rect(
            rect,
            4.5_f32,
            p.header,
            Stroke::new(0.85_f32, p.border),
            egui::StrokeKind::Inside,
        );
        theme::paint_icon(ui.painter(), rect.shrink(4.0_f32), icon, tone);
    }
}

fn panel_card(ui: &mut Ui, accent: Option<Color32>, body: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let resp = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
    design::specimen_card_chrome(ui.painter(), resp.response.rect, 8.0_f32, accent, p, dark);
}

impl Window {
    pub(super) fn open(ctx: &egui::Context, root: &Path, work: &str) -> Self {
        let mut window = Self { work: work.into(), reader: None, report: None };
        window.read(ctx, root, 0, None);
        window
    }
    fn read(&mut self, ctx: &egui::Context, root: &Path, offset: usize, through_event: Option<i64>) {
        let (tx, rx) = mpsc::channel();
        self.reader = Some(rx);
        self.report = None;
        let (ctx, root, work) = (ctx.clone(), root.to_owned(), self.work.clone());
        std::thread::spawn(move || {
            let page = Page { offset, through_event, page_size: ROWS };
            let result = data::open(&root).and_then(|db| inspect(&db, &work, &page));
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }
    fn draw(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Some(rx) = &self.reader {
            match rx.try_recv() {
                Ok(r) => { self.report = Some(r); self.reader = None; }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.report = Some(Err("Intake reader stopped".into())); self.reader = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(report) = &self.report else {
            ui.add_space(6.0_f32);
            design::state_card(
                ui,
                design::StateKind::Loading,
                "Loading intake record…",
                "Reading the opening brief and local activity journal.",
                |_| {},
            );
            return false;
        };
        let r = match report {
            Ok(r) => r,
            Err(e) => {
                let mut retry = false;
                design::state_card(
                    ui,
                    design::StateKind::Error,
                    "Intake record unavailable",
                    e,
                    |ui| {
                        if theme::tinted_btn(ui, "Retry", theme::ACCENT).clicked() {
                            retry = true;
                        }
                    },
                );
                if retry {
                    self.read(ui.ctx(), &app.root, 0, None);
                }
                return false;
            }
        };
        let opening = &r["opening"];
        let files = opening["files"].as_array().map_or(0, Vec::len);
        let setup = &r["project_at_workspace_setup"]["body"];
        let through = r["through_event"].as_i64().unwrap_or_default();
        let offset = r["offset"].as_u64().unwrap_or_default() as usize;
        let count = r["event_count"].as_u64().unwrap_or_default() as usize;
        let mut next = None;
        let mut selected = None;
        let mut open_edition = false;
        egui::ScrollArea::vertical()
            .id_salt(("activity-intake", &self.work))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                panel_card(ui, Some(theme::ACCENT), |ui| {
                    let p = theme::palette(ui);
                    eyebrow(ui, "ACTIVITY ORIGIN  /  OPENING BRIEF");
                    ui.add_space(2.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(s(opening, "need"))
                                .size(16.0_f32)
                                .strong()
                                .color(p.text),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        let req_id = s(opening, "requester");
                        paint_actor_micro(ui, app, req_id, &self.work);
                        let req_lbl = actor_display_label(app, req_id);
                        ui.label(
                            RichText::new(format!("{req_lbl} · {}", s(opening, "source")))
                                .size(theme::SMALL_TEXT)
                                .color(p.text),
                        )
                        .on_hover_text(req_id);
                        let created_raw = s(opening, "created");
                        let created_fmt = format_utc_stamp(created_raw);
                        if !created_fmt.is_empty() {
                            ui.label(
                                RichText::new(created_fmt)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            )
                            .on_hover_text(created_raw);
                        }
                    });
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        design::pill_tag(
                            ui,
                            &format!("Opening attachments: {files}"),
                            if files > 0 { TEAL } else { p.muted },
                            true,
                            false,
                        );
                    });
                    app.source_file_links(ui, &opening["files"], s(opening, "brief"));
                    if let Some(reference) = opening["from_edition"]["reference"].as_str() {
                        ui.add_space(4.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(design::caption("Starting edition", p.muted));
                            open_edition = ui
                                .link(s(&opening["from_edition"], "title"))
                                .on_hover_text(reference)
                                .clicked();
                        });
                    }
                });

                ui.add_space(8.0_f32);

                panel_card(ui, None, |ui| {
                    let p = theme::palette(ui);
                    design::section_header(ui, "Working folder at workspace creation", None);
                    let (observation, tone) = match s(setup, "entry_state") {
                        "empty" => ("No entries observed", theme::GREEN),
                        "entries_present" => ("At least one entry present", p.amber),
                        "unobserved" => ("Folder could not be inspected", theme::CORAL),
                        _ => ("No setup observation recorded", p.muted),
                    };
                    let dir = s(setup, "directory");
                    ui.horizontal_wrapped(|ui| {
                        let resp = design::pill_tag(ui, observation, tone, false, true);
                        if !dir.is_empty() {
                            resp.on_hover_text(dir);
                        }
                    });
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "This was not an inventory at invitation time. Later changes and other host files are not measured here.",
                            )
                            .size(12.0_f32)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                });

                ui.add_space(8.0_f32);

                panel_card(ui, Some(TEAL), |ui| {
                    let p = theme::palette(ui);
                    let meta = format!("Through event #{through}");
                    design::section_header(
                        ui,
                        "Events without a linked persona decision",
                        Some(meta.as_str()),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Includes operator invitations, messages, amendments and host actions for this activity. It does not show what a program read or whether a persona saw a message.",
                            )
                            .size(12.0_f32)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0_f32);
                    let kinds = &r["event_kinds"];
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                        for (key, name, tone) in [
                            ("invitation", "Invitations", theme::ACCENT),
                            ("user_message", "User messages", TEAL),
                            ("requirements_amended", "Amendments", p.amber),
                        ] {
                            let n = kinds[key].as_u64().unwrap_or(0);
                            let tag_tone = if n > 0 { tone } else { p.muted };
                            design::pill_tag(ui, &format!("{name}: {n}"), tag_tone, true, n > 0);
                        }
                    });
                    ui.add_space(6.0_f32);
                    let events = r["events"].as_array();
                    if events.is_none_or(Vec::is_empty) {
                        ui.label(
                            RichText::new("No unlinked events recorded on this page.")
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                        );
                    } else {
                        for (idx, event) in events.into_iter().flatten().enumerate() {
                            if idx > 0 {
                                ui.add_space(2.0_f32);
                                design::divider_h(ui);
                                ui.add_space(2.0_f32);
                            }
                            let seq = event["event"].as_i64().unwrap_or_default();
                            let actor_id = s(event, "actor");
                            let target_id = s(event, "target");
                            let actor_lbl = actor_display_label(app, actor_id);
                            let target_lbl = actor_display_label(app, target_id);
                            let actor_is_persona =
                                app.home_index.persona_labels.contains_key(actor_id);
                            let target_is_persona =
                                app.home_index.persona_labels.contains_key(target_id);
                            let at_raw = s(event, "at");
                            let at_fmt = format_utc_stamp(at_raw);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                if ui
                                    .link(RichText::new(format!("#{seq}")).monospace())
                                    .on_hover_text(s(event, "record"))
                                    .clicked()
                                {
                                    selected = Some(seq);
                                }
                                ui.strong(title(&s(event, "kind").replace('_', " ")));
                                paint_actor_micro(ui, app, actor_id, &self.work);
                                let actor_col = if actor_is_persona {
                                    p.ink(persona_color(actor_id))
                                } else {
                                    p.text
                                };
                                ui.label(RichText::new(actor_lbl).color(actor_col))
                                    .on_hover_text(actor_id);
                                if !target_id.is_empty() {
                                    ui.label(RichText::new("→").color(p.muted));
                                    paint_actor_micro(ui, app, target_id, &self.work);
                                    let target_col = if target_is_persona {
                                        p.ink(persona_color(target_id))
                                    } else {
                                        p.text
                                    };
                                    ui.label(RichText::new(target_lbl).color(target_col))
                                        .on_hover_text(target_id);
                                }
                                if !at_fmt.is_empty() {
                                    ui.label(
                                        RichText::new(at_fmt)
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(p.muted),
                                    )
                                    .on_hover_text(at_raw);
                                }
                            });
                        }
                    }
                    ui.add_space(8.0_f32);
                    design::divider_h(ui);
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        let range_text = if count > 0 {
                            format!("{}–{} of {count}", offset + 1, (offset + ROWS).min(count))
                        } else {
                            "0 events".to_owned()
                        };
                        let (prev, nxt) = design::editorial_pager(
                            ui,
                            &range_text,
                            offset > 0,
                            offset + ROWS < count,
                        );
                        if prev {
                            next = Some((offset.saturating_sub(ROWS), Some(through)));
                        }
                        if nxt {
                            next = Some((offset + ROWS, Some(through)));
                        }
                        if theme::ghost_btn(ui, "Refresh").clicked() {
                            next = Some((0, None));
                        }
                    });
                });
            });
        if let Some(seq) = selected { app.open_home_event(&self.work, seq); return true; }
        if open_edition {
            let edition = &opening["from_edition"];
            app.open_home_delivery(s(edition,"reference"), s(edition,"work"));
            return true;
        }
        if let Some((offset, boundary)) = next { self.read(ui.ctx(), &app.root, offset, boundary); }
        false
    }
}

impl App {
    pub(super) fn intake_window(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.intake.take() else { return; };
        let (mut open, mut jumped) = (true, false);
        let preview = self.preview_generation;
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let scrim_id = egui::Id::new("intake-record-scrim");
        let win_id = egui::Id::new("intake-record");
        let scrim_resp = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        if scrim_resp.clicked() && !popup_open_before && !egui::Popup::is_any_open(ctx) {
            open = false;
        }
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );

        let dark = ctx.style().visuals.dark_mode;
        let p = theme::Palette::new(dark);
        let viewport = ctx.content_rect().shrink(14.0_f32);
        let bounds = viewport.size().max(egui::vec2(1.0_f32, 1.0_f32));
        let default_size = egui::vec2(620.0_f32, 540.0_f32).min(bounds);
        let min_size = egui::vec2(320.0_f32, 240.0_f32).min(bounds);
        let window_frame = egui::Frame::new()
            .fill(p.canvas)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(16, 14))
            .shadow(p.elevated_shadow());

        let win = egui::Window::new("Intake record")
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .constrain_to(viewport)
            .frame(window_frame)
            .default_size(default_size)
            .default_pos(viewport.center() - default_size * 0.5_f32)
            .min_size(min_size)
            .max_size(bounds)
            .show(ctx, |ui| {
                if design::sheet_header_bar(
                    ui,
                    "Intake record",
                    Some("Opening brief & local activity journal"),
                    true,
                ) {
                    open = false;
                }
                jumped = window.draw(ui, self);
            });
        if let Some(resp) = win {
            let layer_painter = ctx.layer_painter(resp.response.layer_id);
            design::specimen_card_chrome(
                &layer_painter,
                resp.response.rect,
                10.0_f32,
                Some(theme::ACCENT),
                p,
                dark,
            );
        }

        if !self.workspace_find.open
            && !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && !ctx.wants_keyboard_input()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            open = false;
        }
        if open && !jumped && self.preview_generation == preview { self.intake = Some(window); }
    }
}
