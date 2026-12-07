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

fn membership_status_tint(state: &str, muted: Color32) -> Color32 {
    match state {
        "Ready to continue" | "Participating" => TEAL,
        "Chose to wait" => theme::ACCENT,
        "Resume requested" => PURPLE,
        "Invited" => theme::BLUE,
        _ => muted,
    }
}

fn activity_kind_label(kind: &str) -> Option<&'static str> {
    match kind {
        "task" => Some("Task"),
        "social" => Some("Conversation"),
        _ => None,
    }
}

fn status_pill(ui: &mut Ui, text: &str, color: Color32, with_dot: bool, hover: &str) {
    let resp = design::pill_tag(ui, text, color, false, with_dot);
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn mono_format_pill(ui: &mut Ui, text: &str, color: Color32) {
    let _ = design::pill_tag(ui, text, color, true, false);
}

#[derive(Clone)]
struct PersonaWorkCountsCache {
    generation: u64,
    assets_len: usize,
    decisions_len: usize,
    development_len: usize,
    active_library_files: usize,
    disciplines: Arc<Vec<(&'static str, usize, Color32)>>,
    total_questions: usize,
    open_questions: usize,
    trials_count: usize,
    decisions_count: usize,
}

#[derive(Clone)]
struct AssetPathsCache {
    generation: u64,
    assets_len: usize,
    paths: Arc<BTreeMap<String, String>>,
}

impl App {
    fn persona_work_counts(&self, ui: &Ui, id: &str) -> PersonaWorkCountsCache {
        let cache_id = egui::Id::new(("profile-work-persona-counts", &self.root, id));
        let generation = self.home_index.generation;
        let assets_len = self.snapshot.assets.len();
        let decisions_len = self.character_decisions.len();
        let dev_records = self.records("development");
        let development_len = dev_records.len();
        if let Some(cached) = ui
            .data(|d| d.get_temp::<PersonaWorkCountsCache>(cache_id))
            .filter(|c| {
                c.generation == generation
                    && c.assets_len == assets_len
                    && c.decisions_len == decisions_len
                    && c.development_len == development_len
            })
        {
            return cached;
        }
        let mut discipline_counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
        let mut active_library_files = 0usize;
        for asset in self.snapshot.assets.iter().filter(|a| {
            a["current"] != false && a["body"]["retired"] != true && a["body"]["owner"] == id
        }) {
            active_library_files += 1;
            let path = s(&asset["body"], "path");
            let (tag, col) = widgets::format_pill(path);
            discipline_counts.entry(tag).or_insert((0, col)).0 += 1;
        }
        let mut disciplines: Vec<(&'static str, usize, Color32)> = discipline_counts
            .into_iter()
            .map(|(tag, (count, col))| (tag, count, col))
            .collect();
        disciplines.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

        let mut total_questions = 0usize;
        let mut open_questions = 0usize;
        for q in dev_records {
            if s(&q["body"], "owner") == id {
                total_questions += 1;
                if !matches!(
                    s(&q["body"]["interpretation"], "disposition"),
                    "closed" | "rejected"
                ) {
                    open_questions += 1;
                }
            }
        }
        let mut trials_count = 0usize;
        let mut decisions_count = 0usize;
        for d in &self.character_decisions {
            if d["actor"] == id {
                decisions_count += 1;
                if d["maintenance"]["kind"] == "trial" {
                    trials_count += 1;
                }
            }
        }
        let built = PersonaWorkCountsCache {
            generation,
            assets_len,
            decisions_len,
            development_len,
            active_library_files,
            disciplines: Arc::new(disciplines),
            total_questions,
            open_questions,
            trials_count,
            decisions_count,
        };
        ui.data_mut(|d| d.insert_temp(cache_id, built.clone()));
        built
    }

    fn cached_asset_paths(&self, ui: &Ui) -> Arc<BTreeMap<String, String>> {
        let cache_id = egui::Id::new(("profile-work-asset-paths", &self.root));
        let generation = self.home_index.generation;
        let assets_len = self.snapshot.assets.len();
        if let Some(cached) = ui
            .data(|d| d.get_temp::<AssetPathsCache>(cache_id))
            .filter(|c| c.generation == generation && c.assets_len == assets_len)
        {
            return cached.paths;
        }
        let paths: Arc<BTreeMap<String, String>> = Arc::new(
            self.snapshot
                .assets
                .iter()
                .map(|a| (s(a, "reference").to_owned(), s(&a["body"], "path").to_owned()))
                .collect(),
        );
        ui.data_mut(|d| {
            d.insert_temp(
                cache_id,
                AssetPathsCache {
                    generation,
                    assets_len,
                    paths: Arc::clone(&paths),
                },
            )
        });
        paths
    }

    pub(super) fn profile_telemetry_ribbon(&mut self, ui: &mut Ui, person: &Value) {
        let id = s(person, "id");
        let hue = self.color(id);
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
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
        let other_count = participations
            .iter()
            .filter(|part| !projects.contains_key(s(part, "work")))
            .count();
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
        let live_activities = projects.len();
        let total_activities = live_activities + other_count;
        let owned_deliveries = self.delivered_packages(|body| body["owner"] == id);

        let work_counts = self.persona_work_counts(ui, id);
        let active_library_files = work_counts.active_library_files;
        let disciplines = &work_counts.disciplines;
        let (files_val, files_sub, files_hover) = match self.profile_files.total() {
            Some(verified) => (
                number(verified as u64),
                if active_library_files > 0 {
                    format!("{} current", number(active_library_files as u64))
                } else if verified > 0 {
                    "verified".to_owned()
                } else {
                    "none yet".to_owned()
                },
                format!(
                    "{} ({} current in library)\nClick to open Authored files",
                    counted(
                        verified as u64,
                        "verified file contribution",
                        "verified file contributions"
                    ),
                    number(active_library_files as u64),
                ),
            ),
            None => (
                number(active_library_files as u64),
                if active_library_files > 0 {
                    "in library".to_owned()
                } else {
                    "checking…".to_owned()
                },
                format!(
                    "{} owned by this persona\nClick to open Authored files",
                    counted(
                        active_library_files as u64,
                        "current library file",
                        "current library files"
                    ),
                ),
            ),
        };

        let package_count = owned_deliveries.len();
        let mut checked_packages = 0usize;
        let mut passed_packages = 0usize;
        let mut issue_packages = 0usize;
        for d in &owned_deliveries {
            let tally = self.receiving_check_tally(&inbox::handle(d), None);
            if tally.total > 0 {
                checked_packages += 1;
                if tally.all_passed() {
                    passed_packages += 1;
                } else if tally.issues > 0 {
                    issue_packages += 1;
                }
            }
        }
        let package_files: usize = owned_deliveries
            .iter()
            .map(|d| d["body"]["artifacts"].as_array().map_or(0, Vec::len))
            .sum();
        let (packages_sub, packages_tint) = if issue_packages > 0 {
            (
                counted(issue_packages as u64, "check issue", "check issues"),
                theme::ACCENT,
            )
        } else if passed_packages > 0 && passed_packages == checked_packages {
            (format!("{passed_packages} passed"), TEAL)
        } else if checked_packages > 0 {
            (format!("{checked_packages} checked"), theme::BLUE)
        } else if package_count > 0 {
            (counted(package_files as u64, "file", "files"), p.muted)
        } else {
            ("none yet".to_owned(), p.muted)
        };
        let check_summary = if checked_packages > 0 {
            let mut bits = vec![format!(
                "{} with receiving checks",
                number(checked_packages as u64)
            )];
            if passed_packages > 0 {
                bits.push(format!("{passed_packages} all passed"));
            }
            if issue_packages > 0 {
                bits.push(format!("{issue_packages} with issues"));
            }
            format!(", {}", bits.join(", "))
        } else {
            String::new()
        };
        let packages_hover = format!(
            "{} issued ({}{check_summary})\nClick to open Delivered packages",
            counted(package_count as u64, "package", "packages"),
            counted(package_files as u64, "packaged file", "packaged files"),
        );

        let activities_val = format!("{live_activities}/{total_activities}");
        let activities_sub = if live_activities > 0 {
            if open_activities > 0 {
                format!("live · {open_activities} open")
            } else {
                "live now".to_owned()
            }
        } else if open_activities > 0 {
            format!("{open_activities} open")
        } else if total_activities > 0 {
            "settled".to_owned()
        } else {
            "none".to_owned()
        };
        let activities_hover = format!(
            "{live_activities} live observed · {open_activities} open · {}",
            counted(
                total_activities as u64,
                "total activity",
                "total activities"
            )
        );
        let activities_tint = if live_activities > 0 {
            TEAL
        } else if open_activities > 0 {
            hue
        } else {
            p.muted
        };

        let total_questions = work_counts.total_questions;
        let open_questions = work_counts.open_questions;
        let trials_count = work_counts.trials_count;
        let decisions_count = work_counts.decisions_count;
        let dev_val = format!("{open_questions}Q · {trials_count}T");
        let dev_sub = if decisions_count > 0 {
            counted(decisions_count as u64, "decision", "decisions")
        } else {
            "development".to_owned()
        };
        let dev_hover = format!(
            "{open_questions} open of {} · {} · {}\nClick to open Character Lab",
            counted(
                total_questions as u64,
                "development question",
                "development questions"
            ),
            counted(trials_count as u64, "character trial", "character trials"),
            counted(
                decisions_count as u64,
                "accepted decision",
                "accepted decisions"
            ),
        );

        let chips: [(&str, String, String, String, Color32, Option<Action>); 4] = [
            (
                "Authored files",
                files_val,
                files_sub,
                files_hover,
                theme::BLUE,
                Some(Action::ProfileTab(ProfileView::Files)),
            ),
            (
                "Deliveries",
                number(package_count as u64),
                packages_sub,
                packages_hover,
                packages_tint,
                Some(Action::ProfileTab(ProfileView::Packages)),
            ),
            (
                "Activities",
                activities_val,
                activities_sub,
                activities_hover,
                activities_tint,
                None,
            ),
            (
                "Questions & trials",
                dev_val,
                dev_sub,
                dev_hover,
                PURPLE,
                Some(Action::CharacterLab),
            ),
        ];

        // Flattened telemetry ribbon sitting cleanly on p.canvas without a stacked p.header container
        let mut action: Option<Action> = None;
        let ribbon_w = ui.available_width().max(240.0_f32);
        let inline_disciplines = ribbon_w >= 1140.0_f32;
        let draw_disciplines = |ui: &mut Ui, action: &mut Option<Action>| {
            if disciplines.is_empty() {
                return;
            }
            let summary_hover = format!(
                "Authored disciplines ({} current library {})\n{}\nClick to browse Authored files",
                number(active_library_files as u64),
                if active_library_files == 1 {
                    "file"
                } else {
                    "files"
                },
                disciplines
                    .iter()
                    .map(|(tag, cnt, _)| format!("{cnt} {tag}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            );
            let disc_resp = egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(0.9_f32, p.border))
                .shadow(p.shadow())
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        ui.add(
                            egui::Label::new(
                                RichText::new("Disciplines")
                                    .size(11.0_f32)
                                    .color(p.muted),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                        if disciplines.len() >= 2 && active_library_files > 0 {
                            let (bar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(34.0_f32, 6.0_f32),
                                egui::Sense::hover(),
                            );
                            let total_f = active_library_files as f32;
                            let mut cursor = bar_rect.left();
                            let painter = ui.painter_at(bar_rect);
                            for (idx, &(_, cnt, col)) in disciplines.iter().enumerate() {
                                let frac = (cnt as f32 / total_f).clamp(0.0_f32, 1.0_f32);
                                let seg_w = if idx + 1 == disciplines.len() {
                                    (bar_rect.right() - cursor).max(1.0_f32)
                                } else {
                                    (bar_rect.width() * frac).max(2.0_f32)
                                };
                                let seg_end = (cursor + seg_w).min(bar_rect.right());
                                let seg = egui::Rect::from_min_max(
                                    egui::pos2(cursor, bar_rect.top()),
                                    egui::pos2(seg_end, bar_rect.bottom()),
                                );
                                painter.rect_filled(seg, 1.5_f32, p.ink_on(col, p.panel));
                                cursor = seg_end + 1.0_f32;
                                if cursor >= bar_rect.right() {
                                    break;
                                }
                            }
                        }
                        for &(tag, cnt, col) in disciplines.iter().take(3) {
                            mono_format_pill(ui, &format!("{cnt} {tag}"), col);
                        }
                        if disciplines.len() > 3 {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("+{}", disciplines.len() - 3))
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                        }
                    });
                })
                .response;
            let hit = ui
                .interact(
                    disc_resp.rect,
                    ui.id().with(("profile-disciplines-bar", id)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if hit.hovered() {
                ui.painter().rect_stroke(
                    disc_resp.rect,
                    6.0_f32,
                    Stroke::new(1.0_f32, p.ink_on(theme::BLUE, p.panel)),
                    egui::StrokeKind::Inside,
                );
            }
            let disc_clicked = hit.clicked();
            hit.on_hover_text(summary_hover);
            if disc_clicked {
                *action = Some(Action::ProfileTab(ProfileView::Files));
            }
        };
        ui.allocate_ui_with_layout(
            egui::vec2(ribbon_w, 0.0_f32),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(ribbon_w);
                ui.spacing_mut().item_spacing.y = 5.0_f32;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 5.0_f32);
                    for (label, val, sub, hover_txt, tint, target) in &chips {
                let chip_fill = p
                    .panel
                    .lerp_to_gamma(*tint, if dark { 0.08_f32 } else { 0.045_f32 });
                let ink = p.ink_on(*tint, chip_fill);
                let border = p.border_for(*tint);
                let resp = egui::Frame::new()
                    .fill(chip_fill)
                    .stroke(Stroke::new(0.9_f32, border))
                    .shadow(p.shadow())
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(9, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(*label).size(11.5_f32).color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(val.as_str())
                                        .monospace()
                                        .size(12.0_f32)
                                        .strong()
                                        .color(ink),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("· {sub}"))
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                        });
                    })
                    .response;
                let sense = if target.is_some() {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let mut hit = ui.interact(
                    resp.rect,
                    ui.id().with(("profile-ribbon-chip", *label)),
                    sense,
                );
                if target.is_some() {
                    if hit.hovered() {
                        ui.painter().rect_stroke(
                            resp.rect,
                            6.0_f32,
                            Stroke::new(1.1_f32, ink),
                            egui::StrokeKind::Inside,
                        );
                    }
                    hit = hit.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                let clicked = hit.clicked();
                hit.on_hover_text(hover_txt.as_str());
                if clicked {
                    if let Some(t) = target {
                        action = Some(t.clone());
                    }
                }
            }

            // Dynamic Authored Discipline Pill Bar (inline when wide, dedicated row below otherwise)
            if inline_disciplines && !disciplines.is_empty() {
                design::divider_v(ui, 18.0_f32);
                draw_disciplines(ui, &mut action);
            }
                });
                if !inline_disciplines && !disciplines.is_empty() {
                    ui.horizontal(|ui| {
                        draw_disciplines(ui, &mut action);
                    });
                }
            },
        );

        if let Some(target) = action {
            self.apply_profile_work_action(ui.ctx(), id, target);
        }
    }

    pub(super) fn profile_work_and_deliveries(&mut self, ui: &mut Ui, person: &Value) {
        let id = s(person, "id");
        let person_name = self.label(id).to_owned();
        let p = theme::palette(ui);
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
        let mut projects: Vec<_> = projects.into_iter().collect();
        projects.sort_by_key(|(work, _)| !self.runner_observation.has_worker(work, id));
        let owned_deliveries = self.delivered_packages(|body| body["owner"] == id);
        let mut action: Option<Action> = None;
        let now = ai_personas::neural::now();

        if projects.is_empty() {
            let message = if matches!(
                self.runner_observation,
                RunnerObservation::Unavailable { .. }
            ) {
                "Runner status unavailable."
            } else if other.is_empty() {
                "No activity invitations yet."
            } else {
                "No live runner work observed right now."
            };
            design::section_header(ui, "Live work", Some("Idle"));
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0_f32, p.hairline))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new(message).size(12.0_f32).color(p.muted));
                });
        } else {
            design::section_header(ui, "Current work", Some(&projects.len().to_string()));
        }
        for (work, observations) in &projects {
            let live_worker = self.runner_observation.has_worker(work, id);
            let has_unresolved = observations.iter().any(|obs| {
                matches!(obs, home_live::Observation::UnresolvedCall(_))
                    || matches!(obs, home_live::Observation::Tool(tool) if tool["state"] == "uncertain")
            });
            let (status_label, status_tint, show_dot, status_hover) = if live_worker {
                (
                    "Live now",
                    TEAL,
                    true,
                    "A runner worker is actively executing for this persona on this activity",
                )
            } else if has_unresolved {
                (
                    "Needs attention",
                    theme::ACCENT,
                    false,
                    "An unresolved call or uncertain tool outcome is recorded on this activity",
                )
            } else {
                (
                    "Recorded work",
                    theme::BLUE,
                    false,
                    "Recorded calls or queued tools on this activity without an active worker",
                )
            };
            let kind_label = self
                .home_index
                .activity(work)
                .and_then(|a| activity_kind_label(&a.kind));
            let part_opt = participations
                .iter()
                .copied()
                .find(|part| s(part, "work") == *work);
            let stripe_ink = p.ink_on(status_tint, p.panel);

            ui.push_id(("profile-current", work), |ui| {
                let resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border_for(status_tint)))
                    .shadow(p.shadow())
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 15,
                        right: 11,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        ui.set_width(w);
                        ui.set_max_width(w);
                        self.profile_activity_header(ui, work, id, &mut action);
                        ui.add_space(4.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            status_pill(ui, status_label, status_tint, show_dot, status_hover);
                            if let Some(kind) = kind_label {
                                status_pill(ui, kind, p.muted, false, "Activity type");
                            }
                            if let Some(part) = part_opt {
                                let m_state = self.home_membership_state(part);
                                let summary = self.membership_summary(part);
                                if !live_worker
                                    && matches!(
                                        m_state,
                                        "Resume requested" | "Chose to wait" | "Ready to continue"
                                    )
                                {
                                    status_pill(
                                        ui,
                                        m_state,
                                        membership_status_tint(m_state, p.muted),
                                        false,
                                        "Current participation state",
                                    );
                                }
                                if let Some((_, control_note)) = summary.split_once("  ·  ") {
                                    status_pill(
                                        ui,
                                        control_note,
                                        theme::ACCENT,
                                        false,
                                        "Scheduling control is active on this scope",
                                    );
                                }
                            }
                        });
                        ui.add_space(4.0_f32);
                        if let Some(reference) =
                            self.work_observations(ui, id, work, observations, now)
                        {
                            action = Some(Action::Resource((*work).to_owned(), reference));
                        }
                    })
                    .response;
                let r = resp.rect;
                if r.height() > 16.0_f32 {
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                        egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                    );
                    ui.painter().rect_filled(bar, 2, stripe_ink);
                }
                ui.add_space(6.0_f32);
            });
        }

        if !owned_deliveries.is_empty() {
            ui.add_space(5.0_f32);
            self.profile_latest_deliveries(ui, &person_name, &owned_deliveries, &mut action);
        }

        if !other.is_empty() {
            ui.add_space(5.0_f32);
            let title = if projects.is_empty() {
                "Activities"
            } else {
                "Other activities"
            };
            design::section_header(ui, title, Some(&other.len().to_string()));
            let mut participation = |ui: &mut Ui, part: &Value| {
                let work = s(part, "work");
                let state = self.home_membership_state(part);
                let state_tint = membership_status_tint(state, p.muted);
                let summary = self.membership_summary(part);
                let kind_label = self
                    .home_index
                    .activity(work)
                    .and_then(|a| activity_kind_label(&a.kind));
                let stripe_color = if state_tint == p.muted {
                    p.border
                } else {
                    p.ink_on(state_tint, p.panel)
                };
                ui.push_id(("profile-participation", work), |ui| {
                    let resp = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .shadow(p.shadow())
                        .corner_radius(8)
                        .inner_margin(egui::Margin {
                            left: 15,
                            right: 11,
                            top: 6,
                            bottom: 6,
                        })
                        .show(ui, |ui| {
                            let w = ui.available_width();
                            ui.set_width(w);
                            ui.set_max_width(w);
                            self.profile_activity_header(ui, work, id, &mut action);
                            ui.add_space(3.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                status_pill(
                                    ui,
                                    state,
                                    state_tint,
                                    false,
                                    "Current participation status",
                                );
                                if let Some((_, control_note)) = summary.split_once("  ·  ") {
                                    status_pill(
                                        ui,
                                        control_note,
                                        theme::ACCENT,
                                        false,
                                        "Scheduling control is active on this scope",
                                    );
                                }
                                if let Some(kind) = kind_label {
                                    status_pill(ui, kind, p.muted, false, "Activity type");
                                }
                            });
                            if let Some(reason) = part["continuation"]["reason"]
                                .as_str()
                                .or(part["continuation"]["purpose"].as_str())
                                .filter(|s| !s.is_empty())
                            {
                                ui.add_space(2.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(excerpt(reason, 180))
                                            .size(theme::SMALL_TEXT)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(reason);
                            }
                        })
                        .response;
                    let r = resp.rect;
                    if r.height() > 16.0_f32 {
                        let bar = egui::Rect::from_min_max(
                            egui::pos2(r.left() + 3.0_f32, r.top() + 7.0_f32),
                            egui::pos2(r.left() + 6.5_f32, r.bottom() - 7.0_f32),
                        );
                        ui.painter().rect_filled(bar, 2, stripe_color);
                    }
                    ui.add_space(5.0_f32);
                });
            };
            let shown = other.len().min(5);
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
            self.apply_profile_work_action(ui.ctx(), id, target);
        }
    }

    fn apply_profile_work_action(&mut self, ctx: &egui::Context, id: &str, target: Action) {
        match target {
            Action::Timeline(work) => {
                self.open_home_activity(&work);
                self.live_board.show_person_timeline(&work, id);
            }
            Action::Message(work) => self.open_home_message(&work, id),
            Action::EarlierWork(work) => self.open_sources(ctx, &work, Some(id)),
            Action::Resource(work, reference) => {
                self.open_home_activity(&work);
                self.open_resource(ctx, reference);
            }
            Action::OpenDelivery(reference, work) => {
                self.open_home_delivery(&reference, &work);
            }
            Action::ProfileTab(view) => {
                self.profile_view = view;
            }
            Action::CharacterLab => {
                self.tool = Some(Tool::Character);
            }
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
        let all_label = if ui.available_width() >= 500.0_f32 {
            format!("Delivered packages ({}) →", owned_deliveries.len())
        } else {
            format!("All packages ({}) →", owned_deliveries.len())
        };
        if ui.available_width() >= 420.0_f32 {
            egui::Sides::new()
                .height(20.0_f32)
                .shrink_left()
                .spacing(8.0_f32)
                .show(
                    ui,
                    |ui| {
                        ui.add(egui::Label::new(design::caption(&heading, p.muted)).truncate())
                            .on_hover_text(&heading);
                    },
                    |ui| {
                        if ui
                            .link(RichText::new(&all_label).size(11.5_f32))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("View all packages delivered by this persona")
                            .clicked()
                        {
                            *action = Some(Action::ProfileTab(ProfileView::Packages));
                        }
                    },
                );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Label::new(design::caption(&heading, p.muted)).truncate())
                    .on_hover_text(&heading);
                if ui
                    .link(RichText::new(&all_label).size(11.5_f32))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("View all packages delivered by this persona")
                    .clicked()
                {
                    *action = Some(Action::ProfileTab(ProfileView::Packages));
                }
            });
        }
        ui.add_space(2.0_f32);
        design::divider_h(ui);
        ui.add_space(5.0_f32);

        let asset_paths = self.cached_asset_paths(ui);
        let recent = &owned_deliveries[..owned_deliveries.len().min(2)];
        let avail = ui.available_width().floor().max(160.0_f32);
        let cols = if recent.len() >= 2 && avail >= 680.0_f32 {
            2
        } else {
            1
        };
        let gap = 8.0_f32;
        let usable = (avail - gap * (cols - 1) as f32).max(0.0_f32);
        let base_card_w = (usable / cols as f32).floor().max(150.0_f32);
        let remainder = if base_card_w * cols as f32 <= usable {
            (usable - base_card_w * cols as f32).floor() as usize
        } else {
            0
        };
        let pad_x = 11_i8;
        let base_spacing_x = ui.spacing().item_spacing.x;

        let draw_delivery = |ui: &mut Ui,
                             delivery: &Value,
                             inner_w: f32,
                             action: &mut Option<Action>| {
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
            let check_badge = self.receiving_check_summary_badge(&href, None, false);
            let files: Vec<&str> = b["artifacts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
            for f in &files {
                let path = asset_paths.get(*f).map(String::as_str).unwrap_or(f);
                let (tag, col) = widgets::format_pill(path);
                counts.entry(tag).or_insert((0, col)).0 += 1;
            }
            let activity_name = self.work_name(work);

            ui.push_id(("profile-recent-delivery", &href), |ui| {
                let frame_resp = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .shadow(p.shadow())
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(pad_x, 6))
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal_wrapped(|ui| {
                            status_pill(
                                ui,
                                scope_label,
                                scope_tint,
                                false,
                                "Delivery completion scope",
                            );
                            if let Some((_, rev)) = href.rsplit_once('@') {
                                status_pill(ui, &format!("v{rev}"), p.muted, false, &href);
                            }
                            if let Some((ref label, col, ref hover)) = check_badge {
                                status_pill(ui, label, col, false, hover);
                            }
                        });
                        ui.add_space(2.0_f32);
                        let mut job = egui::WidgetText::from(
                            RichText::new(display_title)
                                .size(13.5_f32)
                                .strong()
                                .color(p.text),
                        )
                        .into_layout_job(
                            ui.style(),
                            egui::FontSelection::Default,
                            egui::Align::Min,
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
                                        .size(11.0_f32)
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&activity_name);
                        }
                        ui.add_space(3.0_f32);
                        egui::Sides::new()
                            .height(22.0_f32)
                            .shrink_left()
                            .spacing(6.0_f32)
                            .show(
                                ui,
                                |ui| {
                                    ui.spacing_mut().interact_size.y = 22.0_f32;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(counted(
                                                files.len() as u64,
                                                "file",
                                                "files",
                                            ))
                                            .small()
                                            .color(p.muted),
                                        );
                                        for (tag, (n, col)) in counts.iter().take(4) {
                                            mono_format_pill(ui, &format!("{n} {tag}"), *col);
                                        }
                                        if counts.len() > 4 {
                                            ui.label(
                                                RichText::new(format!(
                                                    "+{}",
                                                    counted(
                                                        (counts.len() - 4) as u64,
                                                        "type",
                                                        "types"
                                                    )
                                                ))
                                                .small()
                                                .color(p.muted),
                                            );
                                        }
                                    });
                                },
                                |ui| {
                                    if ui
                                        .small_button("Open package →")
                                        .on_hover_text(format!(
                                            "Inspect {display_title} in Delivery Desk"
                                        ))
                                        .clicked()
                                    {
                                        *action = Some(Action::OpenDelivery(
                                            href.clone(),
                                            work.to_owned(),
                                        ));
                                    }
                                },
                            );
                    })
                    .response;
                design::specimen_card_chrome(
                    ui.painter(),
                    frame_resp.rect,
                    8.0_f32,
                    Some(scope_tint),
                    p,
                    p.dark,
                );
            });
        };

        if cols == 2 {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (col_idx, delivery) in recent.iter().enumerate() {
                    let card_w = base_card_w + if col_idx < remainder { 1.0_f32 } else { 0.0_f32 };
                    let inner_w = (card_w - 2.0_f32 * f32::from(pad_x)).max(120.0_f32);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.x = base_spacing_x;
                        ui.set_width(card_w);
                        ui.set_max_width(card_w);
                        draw_delivery(ui, delivery, inner_w, action);
                    });
                }
            });
        } else {
            let inner_w = (base_card_w - 2.0_f32 * f32::from(pad_x)).max(120.0_f32);
            for (i, delivery) in recent.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(base_card_w);
                    ui.set_max_width(base_card_w);
                    draw_delivery(ui, delivery, inner_w, action);
                });
                if i + 1 < recent.len() {
                    ui.add_space(4.0_f32);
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
            let mut job = egui::WidgetText::from(RichText::new(name).strong().size(14.0_f32))
                .into_layout_job(
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Min,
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
        let person = self.label(id);
        let quiet_action = |ui: &mut Ui, caption: &str, description: String| {
            let response = theme::ghost_btn(ui, caption);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    &description,
                )
            });
            response.on_hover_text(description).clicked()
        };
        let message_action = |ui: &mut Ui, description: String| {
            let response = theme::tinted_btn(ui, "Message", TEAL);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    &description,
                )
            });
            response.on_hover_text(description).clicked()
        };
        if ui.available_width() >= 540.0_f32 {
            egui::Sides::new()
                .height(24.0_f32)
                .shrink_left()
                .spacing(8.0_f32)
                .show(
                    ui,
                    |ui| {
                        title(ui);
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        if quiet_action(
                            ui,
                            "Earlier work",
                            format!("Files from earlier activities used by {person} in {name}"),
                        ) {
                            *action = Some(Action::EarlierWork(work.into()));
                        }
                        if member && message_action(ui, format!("Message {person} in {name}")) {
                            *action = Some(Action::Message(work.into()));
                        }
                        if quiet_action(
                            ui,
                            "Timeline",
                            format!("Open {person}’s timeline in {name}"),
                        ) {
                            *action = Some(Action::Timeline(work.into()));
                        }
                    },
                );
        } else {
            title(ui);
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                if quiet_action(
                    ui,
                    "Timeline",
                    format!("Open {person}’s timeline in {name}"),
                ) {
                    *action = Some(Action::Timeline(work.into()));
                }
                if member && message_action(ui, format!("Message {person} in {name}")) {
                    *action = Some(Action::Message(work.into()));
                }
                if quiet_action(
                    ui,
                    "Earlier work",
                    format!("Files from earlier activities used by {person} in {name}"),
                ) {
                    *action = Some(Action::EarlierWork(work.into()));
                }
            });
        }
    }
}
