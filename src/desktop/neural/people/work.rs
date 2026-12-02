use super::*;
use ai_personas::neural::live::RunnerObservation;

#[derive(Clone)]
enum Action {
    Timeline(String),
    Message(String),
    EarlierWork(String),
    Resource(String, String),
    OpenDelivery(String, String),
    ProfileTab(ProfileView),
    CharacterLab,
}

impl App {
    pub(super) fn profile_overview(&mut self, ui: &mut Ui, person: &Value) {
        let id = s(person, "id");
        let person_name = self.label(id).to_owned();
        let hue = self.color(id);
        let p = theme::palette(ui);
        let hue_ink = p.ink(hue);
        let projects = self.observed_projects(id);
        let records = self.records("participation");
        let participations: Vec<&Value> = self
            .home_index
            .participations
            .get(id)
            .into_iter()
            .flatten()
            .map(|i| &records[*i]["body"])
            .collect();
        let other: Vec<&Value> = participations
            .iter()
            .copied()
            .filter(|part| !projects.contains_key(s(part, "work")))
            .collect();
        let open_activities = participations
            .iter()
            .filter(|part| {
                part["departure"].is_null()
                    && part["declined"] != true
                    && part["closed_by_activity"].is_null()
                    && self
                        .home_index
                        .activity(s(part, "work"))
                        .is_some_and(|a| a.phase == "open")
            })
            .count();
        let mut projects: Vec<_> = projects.into_iter().collect();
        projects.sort_by_key(|(work, _)| !self.runner_observation.has_worker(work, id));
        let owned_deliveries = self.delivered_packages(|body| body["owner"] == id);
        let mut action: Option<Action> = None;
        let now = ai_personas::neural::now();

        self.profile_telemetry_strip(
            ui,
            id,
            hue,
            projects.len(),
            projects.len() + other.len(),
            open_activities,
            &owned_deliveries,
            &mut action,
        );
        ui.add_space(10.);

        section(ui, "Current work", "");
        if projects.is_empty() {
            let message = if matches!(
                self.runner_observation,
                RunnerObservation::Unavailable { .. }
            ) {
                "Runner status unavailable."
            } else if other.is_empty() {
                "No activity invitations yet."
            } else {
                "No live work observed."
            };
            ui.weak(message);
        }
        for (work, observations) in &projects {
            ui.push_id(("profile-current", work), |ui| {
                let resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border.lerp_to_gamma(hue, 0.22)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 12,
                        top: 12,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.profile_activity_header(ui, work, id, &mut action);
                        ui.add_space(5.);
                        if let Some(reference) =
                            self.work_observations(ui, id, work, observations, now)
                        {
                            action = Some(Action::Resource((*work).to_owned(), reference));
                        }
                    })
                    .response;
                let r = resp.rect;
                if r.height() > 16.0 {
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(r.left() + 3.0, r.top() + 7.0),
                        egui::pos2(r.left() + 6.5, r.bottom() - 7.0),
                    );
                    ui.painter().rect_filled(bar, 2, hue_ink);
                }
                ui.add_space(5.);
            });
        }

        if !owned_deliveries.is_empty() {
            ui.add_space(10.);
            self.profile_latest_deliveries(ui, &person_name, &owned_deliveries, &mut action);
        }

        if !other.is_empty() {
            ui.add_space(10.);
            let title = if projects.is_empty() {
                "Activities"
            } else {
                "Other activities"
            };
            section(ui, title, &other.len().to_string());
            let mut participation = |ui: &mut Ui, part: &Value| {
                let work = s(part, "work");
                ui.push_id(("profile-participation", work), |ui| {
                    card(ui).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.profile_activity_header(ui, work, id, &mut action);
                        ui.add_space(3.);
                        ui.horizontal_wrapped(|ui| {
                            theme::badge(
                                ui,
                                &self.membership_summary(part),
                                theme::palette(ui).muted,
                            );
                        });
                        if let Some(reason) = part["continuation"]["reason"]
                            .as_str()
                            .or(part["continuation"]["purpose"].as_str())
                            .filter(|s| !s.is_empty())
                        {
                            ui.label(excerpt(reason, 225)).on_hover_text(reason);
                        }
                    });
                    ui.add_space(5.);
                });
            };
            let shown = other.len().min(6);
            for part in &other[..shown] {
                participation(ui, part);
            }
            if shown < other.len() {
                let more = counted(
                    (other.len() - shown) as u64,
                    "more activity",
                    "more activities",
                );
                ui.collapsing(more, |ui| {
                    for part in &other[shown..] {
                        participation(ui, part);
                    }
                });
            }
        }
        if let Some(target) = action {
            match target {
                Action::Timeline(work) => {
                    self.open_home_activity(&work);
                    self.live_board.show_person_timeline(&work, id);
                }
                Action::Message(work) => self.open_home_message(&work, id),
                Action::EarlierWork(work) => self.open_sources(ui.ctx(), &work, Some(id)),
                Action::Resource(work, reference) => {
                    self.open_home_activity(&work);
                    self.open_resource(ui.ctx(), reference);
                }
                Action::OpenDelivery(reference, work) => {
                    self.open_home_delivery(&reference, &work);
                }
                Action::ProfileTab(view) => {
                    self.profile_view = view;
                }
                Action::CharacterLab => {
                    self.layout.editor = Editor::Character;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn profile_telemetry_strip(
        &self,
        ui: &mut Ui,
        id: &str,
        hue: Color32,
        live_activities: usize,
        total_activities: usize,
        open_activities: usize,
        owned_deliveries: &[Value],
        action: &mut Option<Action>,
    ) {
        let p = theme::palette(ui);

        let active_library_files = self
            .snapshot
            .assets
            .iter()
            .filter(|a| {
                a["current"] != false
                    && a["body"]["retired"] != true
                    && a["body"]["owner"] == id
            })
            .count();
        let (files_big, files_sub, files_hover) = match self.profile_files.total() {
            Some(verified) => (
                number(verified as u64),
                if active_library_files > 0 {
                    format!("{} current in library", number(active_library_files as u64))
                } else if verified > 0 {
                    "Verified contributions".to_owned()
                } else {
                    "No authored files yet".to_owned()
                },
                format!(
                    "{} verified file contributions ({} current in library)\nClick to open Authored files",
                    number(verified as u64),
                    number(active_library_files as u64),
                ),
            ),
            None => (
                number(active_library_files as u64),
                if active_library_files > 0 {
                    "Current in library".to_owned()
                } else {
                    "Checking catalogue…".to_owned()
                },
                format!(
                    "{} current library files owned by this persona\nClick to open Authored files",
                    number(active_library_files as u64),
                ),
            ),
        };

        let package_count = owned_deliveries.len();
        let checked_packages = owned_deliveries
            .iter()
            .filter(|d| !self.home_index.receiving_checks(&inbox::handle(d)).is_empty())
            .count();
        let package_files: usize = owned_deliveries
            .iter()
            .map(|d| d["body"]["artifacts"].as_array().map_or(0, Vec::len))
            .sum();
        let packages_sub = if checked_packages > 0 {
            format!(
                "{checked_packages} checked · {}",
                counted(package_files as u64, "file", "files")
            )
        } else if package_count > 0 {
            format!("{} packaged", counted(package_files as u64, "file", "files"))
        } else {
            "No packages issued yet".to_owned()
        };
        let packages_hover = format!(
            "{} issued ({} packaged files, {} with receiving checks)\nClick to open Delivered packages",
            counted(package_count as u64, "package", "packages"),
            number(package_files as u64),
            number(checked_packages as u64),
        );

        let activities_big = format!("{live_activities} / {total_activities}");
        let activities_sub = if live_activities > 0 {
            if open_activities > 0 {
                format!("live now · {open_activities} open")
            } else {
                "live now".to_owned()
            }
        } else if open_activities > 0 {
            format!("{open_activities} open · idle")
        } else if total_activities > 0 {
            "All activities settled".to_owned()
        } else {
            "No invitations yet".to_owned()
        };
        let activities_hover = format!(
            "{live_activities} live observed · {open_activities} open · {total_activities} total activities"
        );
        let activities_tint = if live_activities > 0 {
            TEAL
        } else if open_activities > 0 {
            hue
        } else {
            p.muted
        };

        let all_questions = self
            .records("development")
            .iter()
            .filter(|q| s(&q["body"], "owner") == id);
        let total_questions = all_questions.clone().count();
        let open_questions = all_questions
            .filter(|q| {
                !matches!(
                    s(&q["body"]["interpretation"], "disposition"),
                    "closed" | "rejected"
                )
            })
            .count();
        let trials_count = self
            .character_decisions
            .iter()
            .filter(|d| d["actor"] == id && d["maintenance"]["kind"] == "trial")
            .count();
        let decisions_count = self
            .character_decisions
            .iter()
            .filter(|d| d["actor"] == id)
            .count();
        let dev_big = format!("{open_questions}Q · {trials_count}T");
        let dev_sub = if total_questions > open_questions {
            format!(
                "{total_questions} questions · {}",
                counted(trials_count as u64, "trial", "trials")
            )
        } else if total_questions > 0 || trials_count > 0 {
            format!(
                "{} · {}",
                counted(open_questions as u64, "open question", "open questions"),
                counted(trials_count as u64, "trial", "trials")
            )
        } else if decisions_count > 0 {
            format!(
                "{} accepted",
                counted(decisions_count as u64, "decision", "decisions")
            )
        } else {
            "No questions or trials".to_owned()
        };
        let dev_hover = format!(
            "{open_questions} open of {total_questions} development questions · {trials_count} character trials · {decisions_count} accepted decisions\nClick to open Character Lab"
        );

        let stats: [(&str, String, String, String, Color32, Option<Action>); 4] = [
            (
                "AUTHORED FILES",
                files_big,
                files_sub,
                files_hover,
                theme::BLUE,
                Some(Action::ProfileTab(ProfileView::Files)),
            ),
            (
                "DELIVERED PACKAGES",
                number(package_count as u64),
                packages_sub,
                packages_hover,
                theme::ACCENT,
                Some(Action::ProfileTab(ProfileView::Packages)),
            ),
            (
                "ACTIVE / TOTAL ACTIVITIES",
                activities_big,
                activities_sub,
                activities_hover,
                activities_tint,
                None,
            ),
            (
                "QUESTIONS & TRIALS",
                dev_big,
                dev_sub,
                dev_hover,
                PURPLE,
                Some(Action::CharacterLab),
            ),
        ];

        let avail = (ui.available_width() - 6.0).max(120.0);
        let cols = if avail >= 820.0 {
            4
        } else if avail >= 380.0 {
            2
        } else {
            1
        };
        let gap = 8.0;
        let tile_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
            .max(100.0)
            .floor();

        for row in stats.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (eyebrow_txt, big, sub, hover_txt, tint, target_action) in row {
                    let ink = p.ink(*tint);
                    ui.vertical(|ui| {
                        ui.set_width(tile_w);
                        let resp = egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(11, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*eyebrow_txt)
                                            .monospace()
                                            .size(10.0)
                                            .color(p.muted)
                                            .extra_letter_spacing(0.6),
                                    )
                                    .truncate(),
                                );
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(big.as_str()).size(21.0).strong().color(ink),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub.as_str()).size(11.5).color(p.muted),
                                    )
                                    .truncate(),
                                );
                            })
                            .response;
                        let r = resp.rect;
                        let sense = if target_action.is_some() {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        };
                        let mut interact = ui.interact(
                            r,
                            ui.id().with(("profile-stat", *eyebrow_txt)),
                            sense,
                        );
                        if target_action.is_some() {
                            if interact.hovered() {
                                ui.painter().rect_stroke(
                                    r,
                                    8,
                                    Stroke::new(1.0_f32, ink.gamma_multiply(0.75)),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            interact = interact.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                        if r.width() > 16.0 {
                            ui.painter().line_segment(
                                [
                                    egui::pos2(r.left() + 8.0, r.top() + 1.0),
                                    egui::pos2(r.right() - 8.0, r.top() + 1.0),
                                ],
                                Stroke::new(2.0_f32, ink),
                            );
                        }
                        let clicked = interact.clicked();
                        interact.on_hover_text(hover_txt.as_str());
                        if clicked {
                            if let Some(target) = target_action {
                                *action = Some(target.clone());
                            }
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
    }

    fn profile_latest_deliveries(
        &self,
        ui: &mut Ui,
        person_name: &str,
        owned_deliveries: &[Value],
        action: &mut Option<Action>,
    ) {
        if owned_deliveries.is_empty() {
            return;
        }
        let p = theme::palette(ui);
        let heading = format!("Latest deliveries by {person_name}");
        let all_label = if ui.available_width() >= 480.0 {
            format!("Delivered packages ({}) →", owned_deliveries.len())
        } else {
            format!("All packages ({}) →", owned_deliveries.len())
        };
        if ui.available_width() >= 460.0 {
            ui.horizontal(|ui| {
                ui.strong(&heading);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .link(RichText::new(&all_label).small())
                        .on_hover_text("View all packages delivered by this persona")
                        .clicked()
                    {
                        *action = Some(Action::ProfileTab(ProfileView::Packages));
                    }
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&heading);
                if ui
                    .link(RichText::new(&all_label).small())
                    .on_hover_text("View all packages delivered by this persona")
                    .clicked()
                {
                    *action = Some(Action::ProfileTab(ProfileView::Packages));
                }
            });
        }
        ui.add_space(7.0);

        let asset_paths: BTreeMap<&str, &str> = self
            .snapshot
            .assets
            .iter()
            .map(|a| (s(a, "reference"), s(&a["body"], "path")))
            .collect();
        let recent = &owned_deliveries[..owned_deliveries.len().min(2)];
        let avail = (ui.available_width() - 6.0).max(160.0);
        let cols = if recent.len() >= 2 && avail >= 680.0 {
            2
        } else {
            1
        };
        let gap = 8.0;
        let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
            .max(150.0)
            .floor();

        let draw_delivery = |ui: &mut Ui, delivery: &Value, action: &mut Option<Action>| {
            let b = &delivery["body"];
            let href = inbox::handle(delivery);
            let work = s(b, "work");
            let title_txt = s(b, "title");
            let display_title = if title_txt.trim().is_empty() {
                href.as_str()
            } else {
                title_txt
            };
            let (scope_label, scope_tint) = delivery_desk::scope(b);
            let checks = self.home_index.receiving_checks(&href).len();
            let files: Vec<&str> = b["artifacts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
            for f in &files {
                let path = asset_paths.get(f).copied().unwrap_or(f);
                let (tag, col) = ecosystem::format_pill(path);
                counts.entry(tag).or_insert((0, col)).0 += 1;
            }
            let activity_name = self.work_name(work);

            ui.push_id(("profile-recent-delivery", &href), |ui| {
                let frame_resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            theme::badge(ui, scope_label, scope_tint);
                            if let Some((_, rev)) = href.rsplit_once('@') {
                                theme::badge(ui, &format!("v{rev}"), p.muted);
                            }
                            if checks > 0 {
                                theme::badge(ui, &format!("✓ {checks} checked"), theme::GREEN);
                            }
                        });
                        ui.add_space(4.0);
                        let mut job = egui::WidgetText::from(
                            RichText::new(display_title).size(14.5).strong().color(p.text),
                        )
                        .into_layout_job(
                            ui.style(),
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                        Arc::make_mut(&mut job).wrap.max_rows = 2;
                        if ui
                            .add(
                                egui::Label::new(job)
                                    .wrap()
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{display_title}\n{href}\nClick to open package in Delivery Desk"
                            ))
                            .clicked()
                        {
                            *action = Some(Action::OpenDelivery(href.clone(), work.to_owned()));
                        }
                        if !activity_name.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(excerpt(&activity_name, 74))
                                        .size(11.5)
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&activity_name);
                        }
                        ui.add_space(5.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(counted(files.len() as u64, "file", "files"))
                                    .small()
                                    .color(p.muted),
                            );
                            for (tag, (n, col)) in counts.iter().take(5) {
                                theme::badge(ui, &format!("{n} {tag}"), *col);
                            }
                            if counts.len() > 5 {
                                ui.label(
                                    RichText::new(format!("+{} types", counts.len() - 5))
                                        .small()
                                        .color(p.muted),
                                );
                            }
                            if ui
                                .small_button("Open package →")
                                .on_hover_text(format!("Inspect {display_title} in Delivery Desk"))
                                .clicked()
                            {
                                *action = Some(Action::OpenDelivery(href.clone(), work.to_owned()));
                            }
                        });
                    })
                    .response;
                let r = frame_resp.rect;
                if r.width() > 16.0 {
                    ui.painter().line_segment(
                        [
                            egui::pos2(r.left() + 8.0, r.top() + 1.0),
                            egui::pos2(r.right() - 8.0, r.top() + 1.0),
                        ],
                        Stroke::new(2.0_f32, p.ink(scope_tint)),
                    );
                }
            });
        };

        if cols == 2 {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for delivery in recent {
                    ui.vertical(|ui| {
                        ui.set_width(card_w);
                        draw_delivery(ui, delivery, action);
                    });
                }
            });
        } else {
            for (i, delivery) in recent.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    draw_delivery(ui, delivery, action);
                });
                if i + 1 < recent.len() {
                    ui.add_space(6.0);
                }
            }
        }
    }

    fn profile_activity_header(
        &self,
        ui: &mut Ui,
        work: &str,
        id: &str,
        action: &mut Option<Action>,
    ) {
        let activity = self.home_index.activity(work);
        let name = activity
            .map(|a| a.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(work);
        let title = |ui: &mut Ui| {
            // The activity title can be the full original brief. Keep actions and
            // the live reply in reach for activities with a multi-paragraph brief.
            let mut job = egui::WidgetText::from(RichText::new(name).strong().size(16.))
                .into_layout_job(
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
            Arc::make_mut(&mut job).wrap.max_rows = 2;
            ui.add(egui::Label::new(job).wrap())
                .on_hover_text(format!("{name}\n{work}"));
        };
        let Some(activity) = activity else {
            title(ui);
            return;
        };
        let member = activity.members.iter().any(|person| person == id);
        let mut actions = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                let person = self.label(id);
                let mut button = |caption: &str, description: String| {
                    let response = ui.button(caption);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            ui.is_enabled(),
                            &description,
                        )
                    });
                    response.on_hover_text(description).clicked()
                };
                if button("Timeline", format!("Open {person}’s timeline in {name}")) {
                    *action = Some(Action::Timeline(work.into()));
                }
                if member && button("Message", format!("Message {person} in {name}")) {
                    *action = Some(Action::Message(work.into()));
                }
                if button(
                    "Earlier work",
                    format!("Files from earlier activities used by {person} in {name}"),
                ) {
                    *action = Some(Action::EarlierWork(work.into()));
                }
            });
        };
        if ui.available_width() >= 650. {
            ui.horizontal_top(|ui| {
                let spacing = ui.spacing();
                let per_button = 2. * spacing.button_padding.x + spacing.item_spacing.x;
                let mut actions_width = spacing.item_spacing.x + 4.;
                for caption in ["Timeline", "Message", "Earlier work"] {
                    if member || caption != "Message" {
                        let text = egui::WidgetText::from(caption).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Button,
                        );
                        actions_width += text.size().x + per_button;
                    }
                }
                let title_width = ui.available_width() - actions_width;
                ui.allocate_ui_with_layout(
                    egui::vec2(title_width, 0.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(title_width);
                        title(ui);
                    },
                );
                actions(ui);
            });
        } else {
            title(ui);
            actions(ui);
        }
    }
}
