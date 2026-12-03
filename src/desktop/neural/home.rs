use super::*;
mod loom;
mod my_work;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum View {
    #[default]
    Ecosystem,
    Society,
    WorkDesk,
    MyWork,
}

#[derive(Default)]
pub(super) struct Home {
    pub(super) ecosystem: ecosystem::Ecosystem,
    pub(super) loom: loom::Loom,
    pub(super) society: society::Society,
    view: View,
    my_work: my_work::Pages,
    pub(super) focused_person: String,
    pub(super) all_people: Option<bool>,
    desk_person_filter: Option<String>,
    query: String,
    kind: ActivityFilter,
    activity_page: usize,
    search_generation: Option<u64>,
    matching: Vec<usize>,
    request_page: usize,
    delivery_page: usize,
    pub(super) message_work: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum ActivityFilter {
    #[default]
    All,
    Tasks,
    Conversations,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    People,
    Feed,
    Activities,
    Requests,
    Deliveries,
}

impl Section {
    fn jump_here(self, ui: &Ui, requested: Option<Self>) {
        if requested == Some(self) {
            ui.scroll_to_cursor(Some(egui::Align::Min));
        }
    }
}

enum SelectedDelivery {
    Package(String, String),
    File { file: String, delivery: String, work: String },
    SaveZip(String, String),
    Handoff(String, String, usize),
}

const RECENT_ROWS: usize = 2;
const ACTIVITY_ROWS: usize = 6;

impl App {
    pub(super) fn viewing_society(&self) -> bool {
        self.layout.editor == Editor::Home && self.home.view == View::Society
    }

    pub(super) fn workspace_home(&mut self, ui: &mut Ui) {
        self.overview_composer(ui);
        self.home_header_ribbon(ui);
        ui.add_space(6.0_f32);
        match self.home.view {
            View::Ecosystem => {
                self.ecosystem_view(ui);
                return;
            }
            View::Society => {
                if ui.available_width() >= 930.0_f32 {
                    self.society_view(ui);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt(("workspace-overview-society-narrow", self.society_reading()))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.society_view(ui);
                            ui.add_space(12.0_f32);
                        });
                }
                return;
            }
            View::MyWork => {
                egui::ScrollArea::vertical()
                    .id_salt("workspace-overview-my-work")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.my_work(ui);
                        ui.add_space(20.0_f32);
                    });
                return;
            }
            View::WorkDesk => {}
        }
        egui::ScrollArea::vertical()
            .id_salt("workspace-overview-work-desk")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let jump = self.home_sections(ui);
                self.home_ensemble_filter_bar(ui);
                ui.add_space(10.0_f32);
                Section::People.jump_here(ui, jump);
                let width = ui.available_width();
                if width >= 920.0_f32 {
                    let gap = 18.0_f32;
                    let left = (width - gap) * 0.49_f32;
                    let spacing = ui.spacing().item_spacing.x;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            ui.set_width(left);
                            self.workspace_live_people(ui);
                            ui.add_space(14.0_f32);
                            self.home_handoffs(ui, jump);
                        });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            ui.set_width(width - left - gap);
                            Section::Feed.jump_here(ui, jump);
                            self.home_feed(ui);
                        });
                    });
                } else {
                    self.workspace_live_people(ui);
                    ui.add_space(12.0_f32);
                    self.home_handoffs(ui, jump);
                    ui.add_space(12.0_f32);
                    Section::Feed.jump_here(ui, jump);
                    self.home_feed(ui);
                }
                ui.add_space(14.0_f32);
                Section::Activities.jump_here(ui, jump);
                self.home_activities(ui);
                ui.add_space(22.0_f32);
            });
    }

    fn home_header_ribbon(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        let paused_control: Option<(String, String)> = self
            .records("controls")
            .iter()
            .find(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
            .map(|c| {
                let scope = s(c, "scope").to_owned();
                let label = scope
                    .strip_prefix("persona:")
                    .map(|id| self.label(id).to_owned())
                    .unwrap_or_else(|| scope.clone());
                (scope, label)
            });
        let paused_total = self
            .records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
            .count();

        let (waiting_count, resumable_work) = self.home_resumable_summary();
        let mut enable_scope: Option<String> = None;
        let mut wake_work: Option<String> = None;

        let ribbon = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let wide = ui.available_width() >= 820.0_f32;
                if wide {
                    ui.horizontal(|ui| {
                        self.home_ribbon_left(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.home_ribbon_right(
                                ui,
                                paused_control.as_ref(),
                                paused_total,
                                waiting_count,
                                resumable_work.as_deref(),
                                &mut enable_scope,
                                &mut wake_work,
                            );
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| self.home_ribbon_left(ui));
                    if !self.snapshot.status.is_null() {
                        ui.add_space(4.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            self.home_ribbon_right(
                                ui,
                                paused_control.as_ref(),
                                paused_total,
                                waiting_count,
                                resumable_work.as_deref(),
                                &mut enable_scope,
                                &mut wake_work,
                            );
                        });
                    }
                }
            })
            .response;
        design::specimen_card_chrome(ui.painter(), ribbon.rect, 8.0_f32, None, p, dark);

        if let Some(scope) = enable_scope {
            self.command(
                ui.ctx(),
                Command::Control {
                    reason: format!("Operator enabled scheduling for {scope} in Studio"),
                    scope,
                    state: "running".into(),
                },
            );
        } else if let Some(work_id) = wake_work {
            self.select_activity(&work_id);
            self.review_resume_all();
        }
    }

    fn home_ribbon_left(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
        overview_tab(
            ui,
            &mut self.home.view,
            View::Ecosystem,
            Icon::Activity,
            "Ecosystem",
            "Live spatial observatory of persona minds, work, and engineering folios",
        );
        overview_tab(
            ui,
            &mut self.home.view,
            View::Society,
            Icon::Map,
            "Society",
            "Orbital harmonic chord observatory and stance-annotated chronicle",
        );
        overview_tab(
            ui,
            &mut self.home.view,
            View::WorkDesk,
            Icon::Workspaces,
            "Work desk",
            "Live people, handoffs, recent deliveries, and activity directory",
        );
        overview_tab(
            ui,
            &mut self.home.view,
            View::MyWork,
            Icon::People,
            "My work",
            "Your declared task roles and the outside steps you hold",
        );

        if self.home.view == View::Ecosystem && self.home_index.activities.len() > 1 {
            ui.separator();
            self.ecosystem_scope_picker(ui);
        } else if self.viewing_society() && !self.home_index.activities.is_empty() {
            ui.separator();
            self.society_activity_picker(ui);
            if !self.home_index.requests.is_empty() {
                let reqs = counted(
                    self.home_index.requests.len() as u64,
                    "outside step",
                    "outside steps",
                );
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(reqs)
                                .size(11.5_f32)
                                .color(p.ink(theme::ACCENT)),
                        )
                        .frame(false),
                    )
                    .on_hover_text("Open active human requests in Needs you")
                    .clicked()
                {
                    self.inbox.active_list();
                    self.layout.editor = Editor::Inbox;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn home_ribbon_right(
        &mut self,
        ui: &mut Ui,
        paused_control: Option<&(String, String)>,
        paused_total: usize,
        waiting_count: usize,
        resumable_work: Option<&str>,
        enable_scope: &mut Option<String>,
        wake_work: &mut Option<String>,
    ) {
        if self.snapshot.status.is_null() {
            return;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        if ui
            .add(
                egui::Button::new(RichText::new("New brief…").size(12.5_f32))
                    .min_size(egui::vec2(0.0_f32, 26.0_f32)),
            )
            .on_hover_text("Start a new task or conversation brief")
            .clicked()
        {
            self.dialog = Some(Dialog::activity(false));
        }
        self.workspace_run_controls(ui);
        if let Some((scope, label)) = paused_control {
            let btn_text = if paused_total > 1 {
                format!("Enable paused ({paused_total})")
            } else {
                format!("Enable {label}")
            };
            let coral = p.ink(Color32::from_rgb(237, 133, 130));
            let btn = egui::Button::new(
                RichText::new(btn_text).size(12.0_f32).strong().color(coral),
            )
            .fill(coral.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }))
            .stroke(Stroke::new(1.0_f32, coral.gamma_multiply(0.55_f32)))
            .min_size(egui::vec2(0.0_f32, 26.0_f32));
            if ui
                .add_enabled(!self.busy, btn)
                .on_hover_text(format!("Re-enable paused scheduling for {scope}"))
                .clicked()
            {
                *enable_scope = Some(scope.clone());
            }
        } else if waiting_count > 0 {
            if let Some(work_id) = resumable_work {
                let amber = p.ink(p.amber);
                let btn = egui::Button::new(
                    RichText::new(format!("Wake waiting ({waiting_count})…"))
                        .size(12.0_f32)
                        .strong()
                        .color(amber),
                )
                .fill(amber.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }))
                .stroke(Stroke::new(1.0_f32, amber.gamma_multiply(0.50_f32)))
                .min_size(egui::vec2(0.0_f32, 26.0_f32));
                if ui
                    .add_enabled(!self.busy && self.dialog.is_none(), btn)
                    .on_hover_text(
                        "Review waiting or stopped participants and request another decision",
                    )
                    .clicked()
                {
                    *wake_work = Some(work_id.to_owned());
                }
            }
        }
    }

    fn home_resumable_summary(&self) -> (usize, Option<String>) {
        let mut waiting_people: BTreeSet<&str> = BTreeSet::new();
        let preferred_work = self.home.ecosystem.activity_filter_ref();
        let mut preferred_match: Option<String> = None;
        let mut first_match: Option<String> = None;
        let parts = self.records("participation");
        for act in &self.home_index.activities {
            if act.phase != "open" {
                continue;
            }
            for record in parts {
                let part = &record["body"];
                if s(part, "work") != act.id.as_str() {
                    continue;
                }
                if part["declined"] == true
                    || !part["departure"].is_null()
                    || !part["closed_by_activity"].is_null()
                    || !part["pending_resume"].is_null()
                {
                    continue;
                }
                let kind = s(&part["continuation"], "kind");
                if !matches!(kind, "wait" | "waiting" | "stop" | "stopped") {
                    continue;
                }
                let pid = s(part, "persona");
                let deciding = self
                    .snapshot
                    .active
                    .iter()
                    .any(|c| c["actor"] == pid && c["work"] == act.id.as_str());
                if deciding {
                    continue;
                }
                if matches!(kind, "wait" | "waiting") {
                    waiting_people.insert(pid);
                }
                if preferred_work == Some(act.id.as_str()) {
                    preferred_match.get_or_insert_with(|| act.id.clone());
                }
                first_match.get_or_insert_with(|| act.id.clone());
            }
        }
        (waiting_people.len(), preferred_match.or(first_match))
    }

    fn home_handoffs(&mut self, ui: &mut Ui, jump: Option<Section>) {
        let requests = !self.home_index.requests.is_empty();
        let deliveries = !self.home_index.deliveries.is_empty();
        if requests {
            Section::Requests.jump_here(ui, jump);
            self.home_requests(ui);
            ui.add_space(10.0_f32);
        }
        if deliveries {
            Section::Deliveries.jump_here(ui, jump);
            self.home_deliveries(ui);
        } else if requests {
            Section::Deliveries.jump_here(ui, jump);
            quiet_queue(ui, Icon::Files, "No packages delivered yet.");
        }
        if !requests {
            Section::Requests.jump_here(ui, jump);
            if !deliveries { Section::Deliveries.jump_here(ui, jump); }
            let state = if deliveries {
                "No active outside steps."
            } else {
                "No active outside steps or delivery packages yet."
            };
            quiet_queue(ui, Icon::Questions, state);
        }
    }

    fn home_feed(&mut self, ui: &mut Ui) {
        let mut open = None;
        if !self.home_index.activities.is_empty() {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                open = self.activity_loom(ui);
            });
            ui.add_space(7.0_f32);
        }
        match open {
            Some((work, Some(seq))) => self.open_home_event(&work, seq),
            Some((work, None)) => self.open_home_activity(&work),
            None => {}
        }
        self.workspace_updates(ui);
    }

    fn home_sections(&self, ui: &mut Ui) -> Option<Section> {
        let p = theme::palette(ui);
        let mut jump = None;
        let items = [
            (
                Section::People,
                "persona",
                "personas",
                self.records("personas").len(),
                Icon::People,
            ),
            (
                Section::Activities,
                "activity",
                "activities",
                self.home_index.activities.len(),
                Icon::Activity,
            ),
            (
                Section::Deliveries,
                "delivery",
                "deliveries",
                self.home_index.deliveries.len(),
                Icon::Files,
            ),
            (
                Section::Requests,
                "human request",
                "human requests",
                self.home_index.requests.len(),
                Icon::Questions,
            ),
        ];
        ui.horizontal_wrapped(|ui| {
            for (target, singular, plural, count, icon) in items {
                let response = ui
                    .scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        ui.horizontal(|ui| {
                            theme::glyph(
                                ui,
                                icon,
                                p.ink(match target {
                                    Section::People => PURPLE,
                                    Section::Deliveries => TEAL,
                                    _ => p.accent,
                                }),
                            );
                            ui.add(
                                egui::Button::new(counted(count as u64, singular, plural))
                                    .frame(false),
                            )
                        })
                        .inner
                    })
                    .inner;
                if response.on_hover_text(format!("Go to {plural}")).clicked() {
                    jump = Some(target);
                }
                ui.add_space(7.0_f32);
            }
            if ui
                .add(egui::Button::new("Timeline ↓").frame(false))
                .clicked()
            {
                jump = Some(Section::Feed);
            }
        });
        ui.separator();
        jump
    }

    fn home_ensemble_filter_bar(&mut self, ui: &mut Ui) {
        let personas = self.records("personas").to_vec();
        if personas.is_empty() {
            return;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let deliveries = self.records("deliveries");
        let total_activities = self.home_index.activities.len();
        let total_deliveries = self.home_index.deliveries.len();

        let current_filter = self.home.desk_person_filter.clone();
        let mut next_filter: Option<Option<String>> = None;

        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
            ui.label(design::caption("Ensemble filter", p.muted));

            let all_selected = current_filter.is_none();
            let all_lbl = format!("All · {}", total_activities + total_deliveries);
            if ensemble_filter_pill(ui, None, &all_lbl, all_selected, p.accent, p, dark)
                .on_hover_text(format!(
                    "Show full workspace ({}, {})",
                    counted(total_activities as u64, "activity", "activities"),
                    counted(total_deliveries as u64, "delivery", "deliveries"),
                ))
                .clicked()
                && !all_selected
            {
                next_filter = Some(None);
            }

            for record in &personas {
                let body = &record["body"];
                let pid = s(body, "id");
                if pid.is_empty() {
                    continue;
                }
                let name = self.label(pid);
                let act_cnt = self
                    .home_index
                    .activities
                    .iter()
                    .filter(|a| a.members.iter().any(|m| m == pid))
                    .count();
                let deliv_cnt = deliveries
                    .iter()
                    .filter(|d| s(&d["body"], "owner") == pid)
                    .count();
                let is_live = self.snapshot.active.iter().any(|c| c["actor"] == pid)
                    || self
                        .snapshot
                        .active_effects
                        .iter()
                        .any(|e| e["actor"] == pid && e["state"] == "dispatched");
                let count = act_cnt + deliv_cnt;
                let selected = current_filter.as_deref() == Some(pid);
                let tint = persona_color(pid);
                let chip_lbl = if is_live {
                    format!("● {name} · {count}")
                } else {
                    format!("{name} · {count}")
                };
                let tip = format!(
                    "{name} — {} · {}{}\nClick to filter Work desk deliveries & activities",
                    counted(act_cnt as u64, "activity", "activities"),
                    counted(deliv_cnt as u64, "authored delivery", "authored deliveries"),
                    if is_live { " · active now" } else { "" },
                );
                if ensemble_filter_pill(
                    ui,
                    Some((self, pid)),
                    &chip_lbl,
                    selected,
                    tint,
                    p,
                    dark,
                )
                .on_hover_text(tip)
                .clicked()
                {
                    next_filter = Some(if selected {
                        None
                    } else {
                        Some(pid.to_owned())
                    });
                }
            }
        });

        if let Some(updated) = next_filter {
            if let Some(ref pid) = updated {
                self.home.focused_person = pid.clone();
            }
            self.home.desk_person_filter = updated;
            self.home.delivery_page = 0;
            self.home.activity_page = 0;
            self.home.search_generation = None;
        }
    }

    fn home_activity_title<'a>(&'a self, work: &'a str) -> &'a str {
        self.home_index
            .activity(work)
            .map(|activity| activity.title.as_str())
            .unwrap_or(work)
    }

    fn home_requests(&mut self, ui: &mut Ui) {
        let indices = &self.home_index.requests;
        let mut page = self
            .home
            .request_page
            .min(last_page(indices.len(), RECENT_ROWS));
        let mut selected = None;
        let mut handoff = None;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            panel_heading(
                ui,
                Icon::Questions,
                theme::ACCENT,
                "Human requests",
                indices.len(),
            );
            if indices.is_empty() {
                ui.weak("No human requests are open or in progress.");
                return;
            }
            let records = self.records("human_requests");
            recent_rows(ui, indices, records, page, |ui, record| {
                let body = &record["body"];
                let id = s(&record["reference"], "id");
                ui.push_id(("home-request", id), |ui| {
                    let (state, color) = if body["state"] == "in_progress" {
                        ("In progress", TEAL)
                    } else {
                        ("Open", theme::ACCENT)
                    };
                    ui.horizontal_wrapped(|ui| {
                        theme::badge(ui, state, color);
                        if let Some(owner) = body["claimed_by"].as_str() {
                            ui.small(format!("Taken by {owner}"));
                        }
                        if ui
                            .small_button("Save handoff…")
                            .on_hover_text("Save the printable request and its attached files")
                            .clicked()
                        {
                            handoff = Some(record.clone());
                        }
                    });
                    if title_link(ui, s(body, "title"), &inbox::handle(record)).clicked() {
                        selected = Some(id.to_owned());
                    }
                    let action = s(body, "action");
                    if !action.is_empty() && action != s(body, "title") {
                        ui.add(
                            egui::Label::new(short_text(action, row_limit(ui, 1.5_f32))).wrap(),
                        )
                        .on_hover_text(action);
                    }
                    provenance(
                        ui,
                        "From",
                        self.label(s(body, "requester")),
                        self.home_activity_title(s(body, "work")),
                    );
                });
            });
            pager(ui, &mut page, indices.len(), RECENT_ROWS, "requests");
        });
        self.home.request_page = page;
        if let Some(id) = selected {
            self.show_human_request(&id);
        } else if let Some(record) = handoff {
            self.save_current_request(&record, true);
        }
    }

    fn home_deliveries(&mut self, ui: &mut Ui) {
        let records = self.records("deliveries");
        let person_filter = self.home.desk_person_filter.clone();
        let filtered_indices: Vec<usize> = match person_filter.as_deref() {
            Some(pid) => self
                .home_index
                .deliveries
                .iter()
                .copied()
                .filter(|&i| records.get(i).is_some_and(|d| s(&d["body"], "owner") == pid))
                .collect(),
            None => self.home_index.deliveries.clone(),
        };
        let indices = filtered_indices.as_slice();
        let mut page = self
            .home
            .delivery_page
            .min(last_page(indices.len(), RECENT_ROWS));
        let mut selected = None;
        let mut clear_person_filter = false;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let panel_resp = panel(ui)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                panel_heading(ui, Icon::Files, TEAL, "Recent deliveries", indices.len());
                if indices.is_empty() {
                    if let Some(pid) = person_filter.as_deref() {
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!(
                                "No packages authored by {} yet.",
                                self.label(pid)
                            ));
                            if ui.small_button("Show all").clicked() {
                                clear_person_filter = true;
                            }
                        });
                    } else {
                        ui.weak("No packages have been delivered in this workspace.");
                    }
                    return;
                }
                recent_rows(ui, indices, records, page, |ui, record| {
                let body = &record["body"];
                let reference = inbox::handle(record);
                let work = s(body, "work");
                ui.push_id(("home-delivery", &reference), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let (scope, color) = match s(body, "scope") {
                            "partial" => ("Partial delivery", theme::ACCENT),
                            "claimed_complete" => ("Author claims complete", TEAL),
                            _ => ("Delivered", TEAL),
                        };
                        theme::badge(ui, scope, color);
                        if let Some(gaps) = body["remaining"]
                            .as_array()
                            .filter(|items| !items.is_empty())
                        {
                            ui.small(format!("{} open at issue", gaps.len()))
                                .on_hover_text(gaps.first().and_then(Value::as_str).unwrap_or_default());
                        }
                        edition_review::summary(ui, &self.snapshot.status["delivery_reviews"][&reference]);
                        ui.menu_button("Export ↓", |ui| {
                        if ui.button("Save handoff…")
                            .on_hover_text("Save the printable delivery sheet and its exact files").clicked() {
                            ui.close();
                            selected = Some(SelectedDelivery::Handoff(reference.clone(), s(body, "title").into(),
                                body["artifacts"].as_array().map_or(0, Vec::len)));
                        }
                        if ui.button("Save files ZIP…")
                            .on_hover_text("Save this edition’s files with their original paths").clicked() {
                            ui.close();
                            selected = Some(SelectedDelivery::SaveZip(
                                reference.clone(),
                                s(body, "title").to_owned(),
                            ));
                        }
                        });
                    });
                    if title_link(ui, s(body, "title"), &reference).clicked() {
                        selected = Some(SelectedDelivery::Package(
                            reference.clone(),
                            work.to_owned(),
                        ));
                    }
                    provenance(
                        ui,
                        "By",
                        self.label(s(body, "owner")),
                        self.home_activity_title(work),
                    );
                    let files = body["artifacts"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if !files.is_empty() {
                        let mut file_list = |ui: &mut Ui| {
                            for file in files.iter().take(6).filter_map(Value::as_str) {
                                let path = self
                                    .snapshot
                                    .assets
                                    .iter()
                                    .find(|asset| asset["reference"] == file)
                                    .and_then(|asset| asset["body"]["path"].as_str())
                                    .unwrap_or(file);
                                ui.horizontal_wrapped(|ui| {
                                    theme::glyph(ui, Icon::Files, theme::palette(ui).muted);
                                    let prev_wrap = ui.style().wrap_mode;
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    let link = ui
                                        .link(excerpt(path, row_limit(ui, 1.4_f32)))
                                        .on_hover_text(format!("{path}\n{file}"));
                                    ui.style_mut().wrap_mode = prev_wrap;
                                    if link.clicked() {
                                        selected = Some(SelectedDelivery::File {
                                            file: file.into(),
                                            delivery: reference.clone(),
                                            work: work.into(),
                                        });
                                    }
                                    if let Some((_, revision)) = file.rsplit_once('@') {
                                        ui.small(format!("rev {revision}"));
                                    }
                                });
                            }
                            if files.len() > 6
                                && ui
                                    .link(format!("Open all {} files in the package", files.len()))
                                    .clicked()
                            {
                                selected = Some(SelectedDelivery::Package(
                                    reference.clone(),
                                    work.to_owned(),
                                ));
                            }
                        };
                        if files.len() == 1 {
                            file_list(ui);
                        } else {
                            ui.collapsing(format!("{} files", files.len()), file_list);
                        }
                    }
                });
            });
            pager(ui, &mut page, indices.len(), RECENT_ROWS, "deliveries");
        })
        .response;
        design::specimen_card_chrome(ui.painter(), panel_resp.rect, 8.0_f32, None, p, dark);
        if clear_person_filter {
            self.home.desk_person_filter = None;
            self.home.search_generation = None;
        }
        self.home.delivery_page = page;
        match selected {
            Some(SelectedDelivery::Package(reference, work)) => {
                self.open_home_delivery(&reference, &work)
            }
            Some(SelectedDelivery::File { file, delivery, work }) => {
                self.open_home_delivery(&delivery, &work);
                self.open_package_file(ui.ctx(), &delivery, &file);
            }
            Some(SelectedDelivery::SaveZip(reference, title)) => {
                self.export_package(&reference, &title)
            }
            Some(SelectedDelivery::Handoff(reference, title, files)) => {
                self.save_delivery_handoff(&reference, &title, files)
            }
            None => {}
        }
    }

    fn home_activities(&mut self, ui: &mut Ui) {
        let mut selected = None;
        let mut create = None;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        // Precompute real event counts per activity in a single linear pass
        let mut event_counts: BTreeMap<String, usize> = BTreeMap::new();
        for ev in &self.events {
            let w = s(ev, "work");
            if !w.is_empty() {
                if let Some(cnt) = event_counts.get_mut(w) {
                    *cnt += 1;
                } else {
                    event_counts.insert(w.to_owned(), 1);
                }
            }
        }
        let max_events = event_counts.values().copied().max().unwrap_or(1).max(1);
        let panel_resp = panel(ui)
            .show(ui, |ui| {
            let activities = &self.home_index.activities;
            ui.set_width(ui.available_width());
            panel_heading(
                ui,
                Icon::Workspaces,
                theme::palette(ui).accent,
                "Activities",
                activities.len(),
            );
            if activities.is_empty() {
                ui.weak("No activities have been created in this workspace.");
                ui.horizontal_wrapped(|ui| {
                    if ui.add(theme::primary("New task…")).clicked() {
                        create = Some(false);
                    }
                    if ui.button("New conversation…").clicked() {
                        create = Some(true);
                    }
                });
                return;
            }
            if activities.len() > ACTIVITY_ROWS
                || !self.home.query.is_empty()
                || self.home.kind != ActivityFilter::All
                || self.home.desk_person_filter.is_some()
            {
                ui.horizontal_wrapped(|ui| {
                    let previous = self.home.kind;
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.home.query)
                            .hint_text("Find an activity or participant…")
                            .desired_width(ui.available_width().min(265.0_f32)),
                    );
                    for (value, label) in [
                        (ActivityFilter::All, "All"),
                        (ActivityFilter::Tasks, "Tasks"),
                        (ActivityFilter::Conversations, "Conversations"),
                    ] {
                        ui.selectable_value(&mut self.home.kind, value, label);
                    }
                    if search.changed() || self.home.kind != previous {
                        self.home.activity_page = 0;
                        self.home.search_generation = None;
                    }
                });
                ui.add_space(5.0_f32);
            }
            let filtered = !self.home.query.trim().is_empty()
                || self.home.kind != ActivityFilter::All
                || self.home.desk_person_filter.is_some();
            if filtered && self.home.search_generation != Some(self.home_index.generation) {
                let query = self.home.query.trim().to_lowercase();
                let person_filter = self.home.desk_person_filter.as_deref();
                let people: BTreeSet<_> = self
                    .records("personas")
                    .iter()
                    .filter_map(|record| {
                        let persona = &record["body"];
                        (!query.is_empty() && s(persona, "label").to_lowercase().contains(&query))
                            .then_some(s(persona, "id"))
                    })
                    .collect();
                self.home.matching = activities
                    .iter()
                    .enumerate()
                    .filter_map(|(index, activity)| {
                        let kind = match self.home.kind {
                            ActivityFilter::All => true,
                            ActivityFilter::Tasks => activity.kind == "task",
                            ActivityFilter::Conversations => activity.kind == "social",
                        };
                        let person_ok = person_filter
                            .is_none_or(|pid| activity.members.iter().any(|m| m == pid));
                        let matches = kind
                            && person_ok
                            && (query.is_empty()
                                || activity.title.to_lowercase().contains(&query)
                                || activity.id.to_lowercase().contains(&query)
                                || activity.roles.iter().any(|r| r.operator.to_lowercase().contains(&query))
                                || activity.members.iter().any(|id| {
                                    people.contains(id.as_str())
                                        || id.to_lowercase().contains(&query)
                                }));
                        matches.then_some(index)
                    })
                    .collect();
                self.home.search_generation = Some(self.home_index.generation);
            }
            let count = if filtered {
                self.home.matching.len()
            } else {
                activities.len()
            };
            self.home.activity_page = self.home.activity_page.min(last_page(count, ACTIVITY_ROWS));
            if count == 0 {
                ui.weak("No activities match this filter.");
                if ui.small_button("Clear filters").clicked() {
                    self.home.query.clear();
                    self.home.kind = ActivityFilter::All;
                    self.home.desk_person_filter = None;
                    self.home.search_generation = None;
                }
            }
            let start = self.home.activity_page * ACTIVITY_ROWS;
            for offset in start..(start + ACTIVITY_ROWS).min(count) {
                let index = if filtered {
                    self.home.matching[offset]
                } else {
                    offset
                };
                let activity = &activities[index];
                if offset > start {
                    divider(ui);
                }
                let live_workers = activity
                    .members
                    .iter()
                    .filter(|pid| {
                        self.runner_observation.has_worker(&activity.id, pid)
                            || self
                                .snapshot
                                .active
                                .iter()
                                .any(|c| c["work"] == activity.id && c["actor"] == pid.as_str())
                            || self.snapshot.active_effects.iter().any(|e| {
                                e["work"] == activity.id
                                    && e["actor"] == pid.as_str()
                                    && e["state"] == "dispatched"
                            })
                    })
                    .count();
                let ev_count = event_counts.get(activity.id.as_str()).copied().unwrap_or(0);
                ui.push_id(("home-activity", &activity.id), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let social = activity.kind == "social";
                        theme::glyph(
                            ui,
                            if social {
                                Icon::Conversation
                            } else {
                                Icon::Task
                            },
                            p.muted,
                        );
                        ui.small(if social { "Conversation" } else { "Task" });
                        let phase = match activity.phase.as_str() {
                            "dissolved" => "Ended",
                            "open" => "Open",
                            other => other,
                        };
                        if !phase.is_empty() {
                            ui.small(format!("· {phase}"));
                        }
                        if live_workers > 0 {
                            theme::badge(
                                ui,
                                &format!("● {live_workers} active"),
                                TEAL,
                            );
                        }
                        if let Some(time) = &activity.latest_utc {
                            ui.small(format!("· {time}"));
                        }
                        if activity.open_requests > 0 {
                            let req_lbl = counted(
                                activity.open_requests as u64,
                                "human request",
                                "human requests",
                            );
                            ui.label(RichText::new(req_lbl).small().color(p.ink(theme::ACCENT)));
                        }
                    });
                    if title_link(ui, &activity.title, &activity.id).clicked() {
                        selected = Some(activity.id.clone());
                    }
                    paint_activity_horizon_bar(
                        ui,
                        activity.phase == "dissolved",
                        live_workers,
                        activity.members.len(),
                        activity.deliveries.len(),
                        activity.open_requests,
                        ev_count,
                        max_events,
                        p,
                    );
                    if !activity.members.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            for pid in activity.members.iter().take(6) {
                                let (sr, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(15.0_f32),
                                    egui::Sense::hover(),
                                );
                                self.paint_persona_sigil(ui, sr, pid, Some(&activity.id));
                                ui.label(
                                    RichText::new(self.label(pid))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                            }
                            if activity.members.len() > 6 {
                                ui.small(format!("+{}", activity.members.len() - 6));
                            }
                        });
                    }
                    if !activity.roles.is_empty() {
                        let humans = activity.roles.iter().map(|r| format!("{} · {}", r.operator, r.label))
                            .collect::<Vec<_>>().join("   /   ");
                        ui.small(short_text(&humans, row_limit(ui, 1.5_f32))).on_hover_text(humans);
                    }
                });
            }
            pager(
                ui,
                &mut self.home.activity_page,
                count,
                ACTIVITY_ROWS,
                "activities",
            );
        })
        .response;
        design::specimen_card_chrome(ui.painter(), panel_resp.rect, 8.0_f32, None, p, dark);
        if let Some(social) = create {
            self.dialog = Some(Dialog::activity(social));
        }
        if let Some(work) = selected {
            self.open_home_activity(&work);
        }
    }
}

fn ensemble_filter_pill(
    ui: &mut Ui,
    sigil: Option<(&App, &str)>,
    label: &str,
    selected: bool,
    tint: Color32,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .size(11.0_f32)
            .strong(),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        180.0_f32,
        egui::TextStyle::Small,
    );
    let sigil_d = if sigil.is_some() { 16.0_f32 } else { 0.0_f32 };
    let gap = if sigil.is_some() { 5.0_f32 } else { 0.0_f32 };
    let pad_x = 7.0_f32;
    let w = pad_x * 2.0_f32 + sigil_d + gap + galley.size().x;
    let h = 22.0_f32;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let ink = p.ink(tint);
    let fill = if selected {
        p.panel
            .lerp_to_gamma(ink, if dark { 0.22_f32 } else { 0.15_f32 })
    } else if resp.hovered() || resp.has_focus() {
        p.hover
    } else {
        p.field
    };
    let text_col = if selected {
        p.ink_on(tint, fill)
    } else if resp.hovered() || resp.has_focus() {
        p.text
    } else {
        p.muted
    };
    let border = if resp.has_focus() {
        if selected { text_col } else { p.accent }
    } else if selected {
        ink.gamma_multiply(0.75_f32)
    } else if resp.hovered() {
        p.border.lerp_to_gamma(ink, 0.45_f32)
    } else {
        p.border.gamma_multiply(0.80_f32)
    };
    ui.painter().rect(
        rect,
        6,
        fill,
        Stroke::new(
            if resp.has_focus() {
                1.4_f32
            } else if selected {
                1.05_f32
            } else {
                0.8_f32
            },
            border,
        ),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + pad_x;
    if let Some((app, pid)) = sigil {
        let sr = egui::Rect::from_center_size(
            egui::pos2(x + sigil_d * 0.5_f32, rect.center().y),
            egui::Vec2::splat(sigil_d),
        );
        app.paint_persona_sigil(ui, sr, pid, None);
        x += sigil_d + gap;
    }
    ui.painter().galley(
        egui::pos2(x, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        text_col,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn paint_activity_horizon_bar(
    ui: &mut Ui,
    ended: bool,
    live_workers: usize,
    members: usize,
    deliveries: usize,
    open_requests: usize,
    events: usize,
    max_events: usize,
    p: theme::Palette,
) {
    ui.add_space(2.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 2.0_f32);
        let bar_w = (ui.available_width() * 0.34_f32).clamp(110.0_f32, 210.0_f32);
        let (bar_r, bar_resp) =
            ui.allocate_exact_size(egui::vec2(bar_w, 6.0_f32), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(bar_r, 3.0_f32, p.plinth);
        let inner = bar_r.shrink(1.0_f32);
        let iw = inner.width();
        let activity_fill = ((events as f32 / max_events.max(1) as f32).sqrt())
            .clamp(if events > 0 { 0.14_f32 } else { 0.0_f32 }, 1.0_f32);
        let filled_w = iw * activity_fill;
        if ended {
            if filled_w > 1.0_f32 {
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        inner.min,
                        egui::pos2(inner.left() + filled_w, inner.bottom()),
                    ),
                    2.0_f32,
                    p.muted.gamma_multiply(0.55_f32),
                );
            }
        } else if filled_w > 1.0_f32 {
            // Proportional horizon breakdown: momentum (teal), folios (emerald), open human steps (coral)
            let w_mom = (live_workers * 3 + members.max(1)) as f32;
            let w_deliv = (deliveries * 2) as f32;
            let w_req = (open_requests * 3) as f32;
            let denom = (w_mom + w_deliv + w_req).max(1.0_f32);
            let segs = [
                (
                    w_mom / denom,
                    if live_workers > 0 {
                        p.ink(TEAL)
                    } else {
                        p.ink(TEAL).gamma_multiply(0.55_f32)
                    },
                ),
                (w_deliv / denom, p.ink(theme::GREEN)),
                (w_req / denom, p.ink(theme::ACCENT)),
            ];
            let mut sx = inner.left();
            let end_x = inner.left() + filled_w;
            for (frac, col) in segs {
                if frac <= 0.001_f32 || sx >= end_x - 0.5_f32 {
                    continue;
                }
                let sw = (filled_w * frac).max(3.0_f32).min(end_x - sx);
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(sx, inner.top()),
                        egui::pos2((sx + sw).min(end_x), inner.bottom()),
                    ),
                    2.0_f32,
                    col,
                );
                sx += sw + 0.75_f32;
            }
        }
        painter.rect_stroke(
            bar_r,
            3.0_f32,
            Stroke::new(0.7_f32, p.border.gamma_multiply(0.85_f32)),
            egui::StrokeKind::Inside,
        );
        let tip = format!(
            "Activity horizon · {} · {} · {}{}",
            counted(events as u64, "event", "events"),
            counted(members as u64, "persona", "personas"),
            counted(deliveries as u64, "folio", "folios"),
            if open_requests > 0 {
                format!(
                    " · {}",
                    counted(open_requests as u64, "open human request", "open human requests")
                )
            } else {
                String::new()
            }
        );
        bar_resp.on_hover_text(tip);

        let mut summary = vec![
            counted(events as u64, "event", "events"),
            counted(deliveries as u64, "folio", "folios"),
        ];
        if open_requests > 0 {
            summary.push(format!("!{open_requests} req"));
        }
        ui.label(
            RichText::new(summary.join(" · "))
                .monospace()
                .size(10.0_f32)
                .color(p.muted),
        );
    });
    ui.add_space(2.0_f32);
}

fn recent_rows(
    ui: &mut Ui,
    indices: &[usize],
    records: &[Value],
    page: usize,
    mut row: impl FnMut(&mut Ui, &Value),
) {
    let start = page * RECENT_ROWS;
    let visible = &indices[start..(start + RECENT_ROWS).min(indices.len())];
    if ui.available_width() >= 750.0_f32 && visible.len() > 1 {
        ui.columns(visible.len(), |columns| {
            for (column, &index) in columns.iter_mut().zip(visible) {
                if let Some(record) = records.get(index) {
                    row(column, record);
                }
            }
        });
    } else {
        for (offset, &index) in visible.iter().enumerate() {
            if let Some(record) = records.get(index) {
                if offset > 0 {
                    divider(ui);
                }
                row(ui, record);
            }
        }
    }
}

fn quiet_queue(ui: &mut Ui, icon: Icon, text: &str) {
    ui.add_space(4.0_f32);
    ui.horizontal_wrapped(|ui| {
        theme::glyph(ui, icon, theme::palette(ui).muted);
        ui.small(text);
    });
}

fn overview_tab(
    ui: &mut Ui,
    current: &mut View,
    target: View,
    icon: Icon,
    label: &str,
    hint: &str,
) {
    let p = theme::palette(ui);
    let selected = *current == target;
    let text_col = if selected { p.text } else { p.muted };
    let galley = egui::WidgetText::from(if selected {
        RichText::new(label).size(13.0_f32).strong()
    } else {
        RichText::new(label).size(13.0_f32)
    })
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let pad_x = 9.0_f32;
    let icon_w = 13.0_f32;
    let gap = 5.0_f32;
    let width = pad_x * 2.0_f32 + icon_w + gap + galley.size().x;
    let height = 28.0_f32;
    let (r, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    let hovered = resp.hovered() || resp.has_focus();
    if selected {
        let fill = p.panel.lerp_to_gamma(p.selection, 0.65_f32);
        ui.painter().rect_filled(r, 7, fill);
        ui.painter().rect_stroke(
            r,
            7,
            Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.accent, 0.55_f32)),
            egui::StrokeKind::Inside,
        );
        let bar = egui::Rect::from_min_max(
            egui::pos2(r.left() + 9.0_f32, r.bottom() - 2.5_f32),
            egui::pos2(r.right() - 9.0_f32, r.bottom() - 0.5_f32),
        );
        ui.painter().rect_filled(bar, 1, p.accent);
    } else if hovered {
        ui.painter().rect_filled(r, 7, p.hover);
        ui.painter().rect_stroke(
            r,
            7,
            Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.muted, 0.45_f32)),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(r.left() + pad_x + icon_w * 0.5_f32, r.center().y),
        egui::vec2(icon_w, icon_w),
    );
    let icon_col = if selected {
        p.accent
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    theme::paint_icon(ui.painter(), icon_rect, icon, icon_col);
    ui.painter().galley(
        egui::pos2(
            r.left() + pad_x + icon_w + gap,
            r.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        if hovered { p.text } else { text_col },
    );
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint);
    if resp.clicked() {
        *current = target;
    }
}

fn panel(ui: &Ui) -> egui::Frame {
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(14)
}

fn panel_heading(ui: &mut Ui, icon: Icon, color: Color32, name: &str, count: usize) {
    ui.horizontal_wrapped(|ui| {
        theme::glyph(ui, icon, theme::palette(ui).ink(color));
        ui.label(design::display(name, 26.0_f32));
        ui.weak(number(count as u64));
    });
    ui.add_space(5.0_f32);
}

fn divider(ui: &mut Ui) {
    ui.add_space(3.0_f32);
    ui.separator();
    ui.add_space(3.0_f32);
}

fn row_limit(ui: &Ui, lines: f32) -> usize {
    (ui.available_width() / 8.0_f32 * lines).clamp(20.0_f32, 140.0_f32) as usize
}

pub(super) fn short_text(value: &str, limit: usize) -> String {
    let mut chars = value
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1);
    let head: String = chars.by_ref().take(limit).collect();
    document::truncate_head(head, chars.next(), limit)
}

fn title_link(ui: &mut Ui, title: &str, reference: &str) -> egui::Response {
    ui.link(
        RichText::new(short_text(title, row_limit(ui, 1.8_f32)))
            .color(theme::palette(ui).accent)
            .size(17.0_f32)
            .strong(),
    )
    .on_hover_ui(|ui| {
        ui.label(title);
        ui.small(reference);
    })
}

fn provenance(ui: &mut Ui, role: &str, person: &str, work: &str) {
    let limit = row_limit(ui, 1.4_f32);
    let line = format!(
        "{role} {} · {}",
        short_text(person, limit),
        short_text(work, limit)
    );
    ui.small(short_text(&line, limit)).on_hover_ui(|ui| {
        ui.label(format!("{role} {person}"));
        ui.label(work);
    });
}

fn last_page(total: usize, size: usize) -> usize {
    total.saturating_sub(1) / size
}

pub(super) fn pager(ui: &mut Ui, page: &mut usize, total: usize, size: usize, noun: &str) {
    if total <= size {
        return;
    }
    ui.add_space(6.0_f32);
    ui.horizontal_wrapped(|ui| {
        let start = *page * size;
        let first = start + 1;
        let last = (start + size).min(total);
        ui.small(if first == last {
            format!("{first} of {total}")
        } else {
            format!("{first}–{last} of {total}")
        });
        let mut go = |direction: &str, enabled: bool| {
            let response = ui.add_enabled(enabled, egui::Button::new(direction).small());
            let label = format!("{direction} {noun}");
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &label)
            });
            response.on_hover_text(label).clicked()
        };
        if go("Previous", *page > 0) {
            *page -= 1;
        }
        if go("Next", *page < last_page(total, size)) {
            *page += 1;
        }
    });
}
