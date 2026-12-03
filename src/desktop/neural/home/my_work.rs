//! Read-only entry points for the named human at this desk. A task role and
//! a claim on an outside step are independent, even within the same task.
use super::*;
use crate::desktop::neural::home_index::{Activity, HumanRole};

#[derive(Clone, Copy, Default)]
pub(super) struct Pages {
    tasks: usize,
    steps: usize,
}

const PER_PAGE: usize = 5;
const CORAL_URGENT: Color32 = Color32::from_rgb(237, 133, 130);

enum Open {
    Board(String),
    Receipts(String),
    Edition(String, String),
    Report(String, String),
    Request(String),
    FieldDesk,
    FindActivity,
}

impl App {
    pub(super) fn my_work(&mut self, ui: &mut Ui) {
        let operator = self.operator.trim();
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        if operator.is_empty() {
            eyebrow(ui, "My work  /  Local operator");
            ui.weak("This window has no operator name.");
            return;
        }
        if self.snapshot.status.is_null() {
            eyebrow(ui, "My work  /  Local operator");
            ui.label(design::display(operator, 24.0_f32));
            ui.weak(if self.error.is_some() {
                "Workspace data unavailable."
            } else {
                "Opening workspace…"
            });
            return;
        }

        let tasks = self.home_index.roles_for(operator);
        let steps = self.home_index.steps_for(operator);

        let header_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    let (cr, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(34.0_f32), egui::Sense::hover());
                    ui.painter().circle_filled(cr.center(), 17.0_f32, p.field);
                    ui.painter().circle_stroke(
                        cr.center(),
                        16.5_f32,
                        Stroke::new(1.0_f32, p.accent.gamma_multiply(0.50_f32)),
                    );
                    theme::paint_icon(ui.painter(), cr.shrink(8.0_f32), Icon::People, p.accent);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(design::display(operator, 23.0_f32));
                            theme::badge(
                                ui,
                                &counted(tasks.len() as u64, "task role", "task roles"),
                                p.amber,
                            );
                            theme::badge(
                                ui,
                                &counted(steps.len() as u64, "outside step", "outside steps"),
                                if steps.is_empty() { PURPLE } else { CORAL_URGENT },
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0_f32;
                            ui.label(
                                RichText::new("Your declared roles and the requests you’re following through on. Taking a role does not accept a delivery.")
                                    .size(12.5_f32)
                                    .color(p.muted),
                            );
                            ui.label(
                                RichText::new("▪ Urgent")
                                    .size(10.5_f32)
                                    .color(p.ink(CORAL_URGENT)),
                            );
                            ui.label(
                                RichText::new("▪ Awaiting review")
                                    .size(10.5_f32)
                                    .color(p.ink(TEAL)),
                            );
                            ui.label(
                                RichText::new("▪ Active role")
                                    .size(10.5_f32)
                                    .color(p.ink(p.amber)),
                            );
                        });
                    });
                });
            })
            .response;
        design::specimen_card_chrome(ui.painter(), header_resp.rect, 8.0_f32, None, p, dark);
        ui.add_space(10.0_f32);

        let mut pages = self.home.my_work;
        let mut open = None;
        let show_tasks = |ui: &mut Ui, page: &mut usize, open: &mut Option<Open>| {
            let resp = panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                panel_heading(ui, Icon::Task, TEAL, "My task roles", tasks.len());
                *page = (*page).min(last_page(tasks.len(), PER_PAGE));
                for (i, &(a, j)) in tasks
                    .iter()
                    .skip(*page * PER_PAGE)
                    .take(PER_PAGE)
                    .enumerate()
                {
                    let Some(activity) = self.home_index.activities.get(a) else {
                        continue;
                    };
                    let Some(role) = activity.roles.get(j) else {
                        continue;
                    };
                    if i > 0 {
                        ui.add_space(7.0_f32);
                    }
                    ui.push_id(&role.reference, |ui| self.my_task(ui, activity, role, open));
                }
                if tasks.is_empty() {
                    ui.label("No current task role under this name.");
                    ui.weak("On a task, open Participate → Responsibility board → Choose my part… to own the follow-through or contribute.");
                    ui.add_space(4.0_f32);
                    if ui.small_button("Find an activity…").clicked() {
                        *open = Some(Open::FindActivity);
                    }
                }
                pager(ui, page, tasks.len(), PER_PAGE, "task roles");
            }).response;
            design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, Some(TEAL), p, dark);
        };
        let show_steps = |ui: &mut Ui, page: &mut usize, open: &mut Option<Open>| {
            let resp = panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                panel_heading(ui, Icon::Questions, PURPLE, "Outside steps I hold", steps.len());
                *page = (*page).min(last_page(steps.len(), PER_PAGE));
                let requests = self.records("human_requests");
                for (i, &idx) in steps
                    .iter()
                    .skip(*page * PER_PAGE)
                    .take(PER_PAGE)
                    .enumerate()
                {
                    let Some(r) = requests.get(idx) else {
                        continue;
                    };
                    if i > 0 {
                        ui.add_space(7.0_f32);
                    }
                    let b = &r["body"];
                    let handle = inbox::handle(r);
                    let requester = s(b, "requester");
                    ui.push_id(&handle, |ui| {
                        semantic_queue_card(ui, CORAL_URGENT, p, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                theme::badge(ui, "Urgent · In progress", CORAL_URGENT);
                                if !requester.is_empty() {
                                    let (sr, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(ui, sr, requester, Some(s(b, "work")));
                                }
                            });
                            let title = s(b, "title");
                            let display_title = if title.is_empty() {
                                handle.as_str()
                            } else {
                                title
                            };
                            if title_link(ui, display_title, &handle).clicked() {
                                *open = Some(Open::Request(s(&r["reference"], "id").into()));
                            }
                            provenance(
                                ui,
                                "From",
                                self.label(requester),
                                self.home_activity_title(s(b, "work")),
                            );
                            let last = &b["last_report"];
                            if let Some(text) =
                                last["text"].as_str().filter(|t| !t.trim().is_empty())
                            {
                                let author = s(last, "human");
                                let limit = row_limit(ui, 1.6_f32);
                                let note_line = if author.is_empty() {
                                    format!("Last note · {}", short_text(text, limit))
                                } else {
                                    format!("Last note from {author} · {}", short_text(text, limit))
                                };
                                ui.add(egui::Label::new(RichText::new(note_line).small()).wrap())
                                    .on_hover_ui(|ui| {
                                        ui.set_max_width(360.0_f32);
                                        ui.add(egui::Label::new(text).wrap());
                                    });
                            }
                        });
                    });
                }
                if steps.is_empty() {
                    ui.weak("You haven’t taken an active outside step. A task role doesn’t put requests in your name.");
                }
                pager(ui, page, steps.len(), PER_PAGE, "outside steps");
                ui.add_space(6.0_f32);
                if ui.link("Browse the field desk →").clicked() {
                    *open = Some(Open::FieldDesk);
                }
            }).response;
            design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, Some(PURPLE), p, dark);
        };
        let width = ui.available_width();
        if width >= 810.0_f32 {
            let gap = 16.0_f32;
            let left = (width - gap) * 0.5_f32;
            let spacing = ui.spacing().item_spacing.x;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    ui.set_width(left);
                    show_tasks(ui, &mut pages.tasks, &mut open);
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    ui.set_width(width - left - gap);
                    show_steps(ui, &mut pages.steps, &mut open);
                });
            });
        } else {
            show_tasks(ui, &mut pages.tasks, &mut open);
            ui.add_space(10.0_f32);
            show_steps(ui, &mut pages.steps, &mut open);
        }
        ui.add_space(16.0_f32);
        self.home.my_work = pages;
        match open {
            Some(Open::Board(work)) => self.open_task_board(&work),
            Some(Open::Receipts(r)) => self.open_role_receipts(ui.ctx(), r),
            Some(Open::Edition(r, work)) => self.open_home_delivery(&r, &work),
            Some(Open::Report(r, work)) => {
                self.package_reviews.write_for(ui.ctx(), &self.root, &work, &r)
            }
            Some(Open::Request(id)) => self.show_human_request(&id),
            Some(Open::FieldDesk) => {
                self.inbox.active_list();
                self.layout.editor = Editor::Inbox;
            }
            Some(Open::FindActivity) => self.find_activities(ui.ctx()),
            None => {}
        }
    }

    fn my_task(&self, ui: &mut Ui, activity: &Activity, role: &HumanRole, open: &mut Option<Open>) {
        let p = theme::palette(ui);
        let urgent = role.brief != activity.brief || activity.open_requests > 0;
        let card_accent = if urgent { CORAL_URGENT } else { p.amber };
        semantic_queue_card(ui, card_accent, p, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, role.label, p.amber);
                if role.brief != activity.brief {
                    theme::badge(ui, "Brief updated", CORAL_URGENT);
                }
                if activity.open_requests > 0 {
                    theme::badge(
                        ui,
                        &counted(activity.open_requests as u64, "urgent step", "urgent steps"),
                        CORAL_URGENT,
                    );
                }
            });
            if title_link(ui, &activity.title, "Open responsibility board").clicked() {
                *open = Some(Open::Board(activity.id.clone()));
            }
            if !role.note.trim().is_empty() {
                ui.add(egui::Label::new(short_text(&role.note, 240)).wrap())
                    .on_hover_ui(|ui| {
                        ui.set_max_width(360.0_f32);
                        ui.add(egui::Label::new(&role.note).wrap());
                    });
            }
            if role.brief != activity.brief {
                ui.small("The brief has changed since this role was recorded.");
            }
            ui.add_space(2.0_f32);
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Responsibility board →").clicked() {
                    *open = Some(Open::Board(activity.id.clone()));
                }
                if ui
                    .small_button("Who received this?")
                    .on_hover_text(&role.reference)
                    .clicked()
                {
                    *open = Some(Open::Receipts(role.reference.clone()));
                }
            });
            if activity.deliveries.is_empty() {
                return;
            }
            ui.add_space(4.0_f32);
            egui::CollapsingHeader::new(format!(
                "Deliveries on this task · {}",
                activity.deliveries.len()
            ))
            .id_salt("task-deliveries")
            .default_open(activity.deliveries.len() == 1)
            .show(ui, |ui| {
                // These are this activity’s editions, not assignments inferred from
                // recipient prose. Opening a title never substitutes a later issue.
                let key = ui.make_persistent_id("edition-page");
                let total = activity.deliveries.len();
                let mut page = ui
                    .data(|d| d.get_temp::<usize>(key))
                    .unwrap_or(0)
                    .min(last_page(total, PER_PAGE));
                let deliveries = self.records("deliveries");
                for (idx, &i) in activity
                    .deliveries
                    .iter()
                    .skip(page * PER_PAGE)
                    .take(PER_PAGE)
                    .enumerate()
                {
                    let Some(r) = deliveries.get(i) else {
                        continue;
                    };
                    if idx > 0 {
                        ui.add_space(5.0_f32);
                    }
                    let reference = inbox::handle(r);
                    ui.push_id(&reference, |ui| {
                        semantic_queue_card(ui, TEAL, p, |ui| {
                            let b = &r["body"];
                            let title = s(b, "title");
                            let display_title = if title.is_empty() {
                                reference.as_str()
                            } else {
                                title
                            };
                            let prev_wrap = ui.style().wrap_mode;
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            let link = ui
                                .link(short_text(display_title, row_limit(ui, 1.8_f32)))
                                .on_hover_text(format!("{display_title}\n{reference}"));
                            ui.style_mut().wrap_mode = prev_wrap;
                            if link.clicked() {
                                *open = Some(Open::Edition(reference.clone(), activity.id.clone()));
                            }
                            ui.horizontal_wrapped(|ui| {
                                let owner = s(b, "owner");
                                if !owner.is_empty() {
                                    let (sr, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(ui, sr, owner, Some(&activity.id));
                                }
                                let by = if owner.is_empty() {
                                    "Unknown"
                                } else {
                                    self.label(owner)
                                };
                                ui.small(format!("By {by} · {}", edition_scope(s(b, "scope"))));
                                if ui
                                    .small_button("Record my check…")
                                    .on_hover_text(
                                        "Publish a finding and optional evidence files on this edition, without accepting it.",
                                    )
                                    .clicked()
                                {
                                    *open = Some(Open::Report(reference.clone(), activity.id.clone()));
                                }
                            });
                        });
                    });
                }
                pager(ui, &mut page, total, PER_PAGE, "deliveries");
                ui.data_mut(|d| d.insert_temp(key, page));
            });
        });
    }
}

fn semantic_queue_card(
    ui: &mut Ui,
    accent: Color32,
    p: theme::Palette,
    add_contents: impl FnOnce(&mut Ui),
) {
    let ink = p.ink(accent);
    let resp = egui::Frame::new()
        .fill(p.field.lerp_to_gamma(ink, 0.04_f32))
        .stroke(Stroke::new(0.85_f32, p.border.lerp_to_gamma(ink, 0.25_f32)))
        .corner_radius(6)
        .inner_margin(egui::Margin {
            left: 11,
            right: 9,
            top: 7,
            bottom: 7,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        })
        .response;
    let r = resp.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(r.left() + 1.0_f32, r.top() + 5.0_f32),
            egui::pos2(r.left() + 3.5_f32, r.bottom() - 5.0_f32),
        ),
        1.5_f32,
        ink,
    );
}

fn edition_scope(scope: &str) -> &'static str {
    match scope {
        "partial" => "Partial delivery",
        "claimed_complete" => "Author claims complete",
        _ => "Delivery",
    }
}
