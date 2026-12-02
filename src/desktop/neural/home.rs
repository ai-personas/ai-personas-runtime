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
        egui::ScrollArea::vertical()
            .id_salt(("workspace-overview", self.home.view, self.viewing_society() && self.society_reading()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.home_heading(ui);
                ui.add_space(10.0_f32);
                ui.horizontal_wrapped(|ui| {
                    overview_tab(
                        ui,
                        &mut self.home.view,
                        View::Ecosystem,
                        Icon::Activity,
                        "Ecosystem",
                        "Live spatial overview of persona minds, activities, and produced deliverables",
                    );
                    overview_tab(
                        ui,
                        &mut self.home.view,
                        View::Society,
                        Icon::Map,
                        "Society",
                        "Spatial society map and collaborative thread reader",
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
                    if self.viewing_society() && !self.home_index.activities.is_empty() {
                        ui.separator();
                        self.society_activity_picker(ui);
                    }
                    if self.viewing_society() && !self.home_index.requests.is_empty() {
                        let requests = counted(self.home_index.requests.len() as u64, "active outside step", "active outside steps");
                        if ui.link(requests).clicked() {
                            self.inbox.active_list();
                            self.layout.editor = Editor::Inbox;
                        }
                    }
                });
                ui.separator();
                match self.home.view {
                    View::Ecosystem => {
                        ui.add_space(4.0_f32);
                        return self.ecosystem_view(ui);
                    }
                    View::Society => return self.society_view(ui),
                    View::MyWork => return self.my_work(ui),
                    View::WorkDesk => {}
                }
                ui.add_space(6.0_f32);
                let jump = self.home_sections(ui);
                ui.add_space(16.0_f32);
                Section::People.jump_here(ui, jump);
                let width = ui.available_width();
                if width >= 920.0_f32 {
                    let gap = 20.0_f32;
                    let left = (width - gap) * 0.49_f32;
                    let spacing = ui.spacing().item_spacing.x;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            ui.set_width(left);
                            self.workspace_live_people(ui);
                            ui.add_space(16.0_f32);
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
                    ui.add_space(14.0_f32);
                    self.home_handoffs(ui, jump);
                    ui.add_space(14.0_f32);
                    Section::Feed.jump_here(ui, jump);
                    self.home_feed(ui);
                }
                ui.add_space(16.0_f32);
                Section::Activities.jump_here(ui, jump);
                self.home_activities(ui);
                ui.add_space(8.0_f32);
            });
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

    fn home_heading(&mut self, ui: &mut Ui) {
        let name = self
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let generic = |name: &str| {
            name.is_empty()
                || matches!(
                    name.to_ascii_lowercase().as_str(),
                    "state" | "workspace" | "runtime"
                )
        };
        let title = if generic(name) {
            self.snapshot
                .directory
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !generic(name))
                .unwrap_or("Workspace overview")
        } else {
            name
        }
        .to_owned();
        design::workspace_heading(ui, &title, |ui| {
            if !self.snapshot.status.is_null() {
                if ui.button("New brief…").clicked() { self.dialog = Some(Dialog::activity(false)); }
                self.workspace_run_controls(ui);
            }
        });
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
        let indices = &self.home_index.deliveries;
        let mut page = self
            .home
            .delivery_page
            .min(last_page(indices.len(), RECENT_ROWS));
        let mut selected = None;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            panel_heading(ui, Icon::Files, TEAL, "Recent deliveries", indices.len());
            if indices.is_empty() {
                ui.weak("No packages have been delivered in this workspace.");
                return;
            }
            let records = self.records("deliveries");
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
        });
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
        panel(ui).show(ui, |ui| {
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
            let filtered =
                !self.home.query.trim().is_empty() || self.home.kind != ActivityFilter::All;
            if filtered && self.home.search_generation != Some(self.home_index.generation) {
                let query = self.home.query.trim().to_lowercase();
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
                        let matches = kind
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
                ui.weak("No activities match this search.");
                if ui.small_button("Clear filters").clicked() {
                    self.home.query.clear();
                    self.home.kind = ActivityFilter::All;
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
                ui.push_id(("home-activity", &activity.id), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let social = activity.kind == "social";
                        let p = theme::palette(ui);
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
                        if let Some(time) = &activity.latest_utc {
                            ui.small(format!("· {time}"));
                        }
                        if activity.open_requests > 0 {
                            let count = counted(
                                activity.open_requests as u64,
                                "human request",
                                "human requests",
                            );
                            ui.label(RichText::new(count).small().color(p.ink(theme::ACCENT)));
                        }
                    });
                    if title_link(ui, &activity.title, &activity.id).clicked() {
                        selected = Some(activity.id.clone());
                    }
                    if !activity.members.is_empty() {
                        let people = activity
                            .members
                            .iter()
                            .map(|id| self.label(id))
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.horizontal_wrapped(|ui| {
                            theme::glyph(ui, Icon::People, theme::palette(ui).muted);
                            ui.weak(short_text(&people, row_limit(ui, 1.0_f32)))
                                .on_hover_text(people);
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
        });
        if let Some(social) = create {
            self.dialog = Some(Dialog::activity(social));
        }
        if let Some(work) = selected {
            self.open_home_activity(&work);
        }
    }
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
        RichText::new(label).size(14.0_f32).strong()
    } else {
        RichText::new(label).size(14.0_f32)
    })
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let pad_x = 10.0_f32;
    let icon_w = 14.0_f32;
    let gap = 6.0_f32;
    let width = pad_x * 2.0_f32 + icon_w + gap + galley.size().x;
    let height = 30.0_f32;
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
